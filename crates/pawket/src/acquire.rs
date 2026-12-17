//! Saving links for an agent: one at a time or in a batch, within the
//! operator's limits, each ending in a typed artifact or a coded error.

use crate::artifact::{self, Artifact};
use crate::policy::{Budget, Policy, Refusal};
use futures_util::{stream, StreamExt};
use pawket_core::{Engine, MediaFormat, MediaInfo, MediaKind, PawketError, Progress};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Links of one batch saved at the same time.
pub const BATCH_CONCURRENCY: usize = 3;

/// A kind of file to save, for agents that don't want to pick a format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Want {
    /// The best video, with sound when there is a version with sound.
    Video,
    /// The best sound on its own.
    Audio,
    /// A picture: a photo, or a GIF from X.
    Image,
}

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveRequest {
    /// A public link: a media file, a page, a post or a video.
    pub url: String,
    /// A format ID from pawket_inspect. Leave out to use `want`, or the first format.
    pub format_id: Option<String>,
    /// Save the best file of this kind without inspecting first. Can't be used with format_id.
    pub want: Option<Want>,
}

/// A failure an agent can act on: a stable code and a plain message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolError {
    pub code: String,
    pub message: String,
}

impl From<PawketError> for ToolError {
    fn from(error: PawketError) -> Self {
        Self {
            code: error.code().to_string(),
            message: error.to_string(),
        }
    }
}

impl From<Refusal> for ToolError {
    fn from(refusal: Refusal) -> Self {
        Self {
            code: refusal.code.to_string(),
            message: refusal.message,
        }
    }
}

impl ToolError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

/// One line of a batch result, in the order the links were given.
#[derive(Debug, Serialize)]
pub struct BatchItem {
    pub url: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolError>,
}

#[derive(Debug, Serialize)]
pub struct BatchResult {
    pub saved: usize,
    pub failed: usize,
    pub results: Vec<BatchItem>,
}

/// What the agent works within: the engine, its folder and its limits.
#[derive(Clone)]
pub struct Agent {
    pub engine: Engine,
    pub output: std::path::PathBuf,
    pub policy: Policy,
    pub budget: Budget,
}

impl Agent {
    /// Inspect a link on an allowed site. The page it ends up on, after
    /// any redirect, must be on an allowed site too.
    pub async fn inspect(&self, url: &str) -> Result<MediaInfo, ToolError> {
        self.policy.check_site(url)?;
        let info = self.engine.inspect(url).await?;
        self.policy.check_site(&info.source_url)?;
        Ok(info)
    }

    /// Save one link and describe what was saved.
    pub async fn save(&self, request: &SaveRequest) -> Result<Artifact, ToolError> {
        if request.format_id.is_some() && request.want.is_some() {
            return Err(ToolError::new(
                "invalid_request",
                "Give a format_id or a want, not both.",
            ));
        }
        // Limits that need no network are checked before any request.
        self.policy.check_site(&request.url)?;
        let mut reservation = self.budget.reserve(&self.policy)?;
        let info = self.inspect(&request.url).await?;
        let format = pick(&info, request.format_id.as_deref(), request.want)?;
        reservation.claim(&self.policy, format.size_bytes)?;
        let progress = Progress::default();
        let saved = match self
            .engine
            .download_format_tracked(&info, format, &self.output, &progress)
            .await
        {
            Ok(saved) => saved,
            Err(error) => {
                // What was downloaded is spent even though nothing was kept.
                reservation.finish(false, progress.written());
                return Err(error.into());
            }
        };
        reservation.finish(true, progress.written().max(saved.bytes));
        let path = Path::new(&saved.path).to_path_buf();
        let sha256 = artifact::sha256_file(&path).await.map_err(|error| {
            ToolError::new(
                "storage_error",
                format!(
                    "Saved {}, but couldn't read it back to describe it: {error}",
                    saved.filename
                ),
            )
        })?;
        let measured = self.engine.measure_file(&path).await;
        Ok(artifact::build(&info, format, saved, sha256, measured))
    }

    /// Save several links, a few at a time. One link failing doesn't stop
    /// the others.
    pub async fn save_batch(&self, requests: &[SaveRequest]) -> Result<BatchResult, ToolError> {
        if requests.is_empty() {
            return Err(ToolError::new("invalid_request", "Give at least one link."));
        }
        if requests.len() > self.policy.max_batch {
            return Err(ToolError::new(
                "batch_too_large",
                format!(
                    "A batch can hold {} links here; this one has {}. Split it up.",
                    self.policy.max_batch,
                    requests.len()
                ),
            ));
        }
        // Each link gets owned copies, so the futures borrow nothing and the
        // batch can run on any thread.
        let results: Vec<BatchItem> = stream::iter(requests.to_vec())
            .map(|request| {
                let agent = self.clone();
                async move {
                    let outcome = agent.save(&request).await;
                    BatchItem {
                        url: request.url,
                        ok: outcome.is_ok(),
                        error: outcome.as_ref().err().cloned(),
                        artifact: outcome.ok(),
                    }
                }
            })
            .buffered(BATCH_CONCURRENCY)
            .collect()
            .await;
        let saved = results.iter().filter(|item| item.ok).count();
        Ok(BatchResult {
            saved,
            failed: results.len() - saved,
            results,
        })
    }
}

/// The format to save: the one named, the best of the wanted kind, or the
/// first. Formats come best first, so the first match is the best.
pub fn pick<'a>(
    info: &'a MediaInfo,
    format_id: Option<&str>,
    want: Option<Want>,
) -> Result<&'a MediaFormat, ToolError> {
    let found = match (format_id, want) {
        (Some(id), _) => info.formats.iter().find(|format| format.id == id),
        (None, Some(Want::Video)) => {
            let videos = || {
                info.formats
                    .iter()
                    .filter(|f| artifact::saved_kind(f) == MediaKind::Video)
            };
            videos().find(|f| has_sound(f)).or_else(|| videos().next())
        }
        (None, Some(Want::Audio)) => kind(info, MediaKind::Audio),
        (None, Some(Want::Image)) => kind(info, MediaKind::Image),
        (None, None) => info.formats.first(),
    };
    found.ok_or_else(|| match (format_id, want) {
        (Some(id), _) => ToolError::new(
            "format_unavailable",
            format!("This link has no format {id:?}. Use an ID from pawket_inspect."),
        ),
        (None, Some(want)) => ToolError::new(
            "format_unavailable",
            format!(
                "This link has no {} to save.",
                format!("{want:?}").to_lowercase()
            ),
        ),
        (None, None) => PawketError::FormatUnavailable.into(),
    })
}

fn kind(info: &MediaInfo, wanted: MediaKind) -> Option<&MediaFormat> {
    info.formats
        .iter()
        .find(|format| artifact::saved_kind(format) == wanted)
}

fn has_sound(format: &MediaFormat) -> bool {
    format
        .choice
        .as_ref()
        .map_or(format.has_audio == Some(true), |choice| choice.sound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawket_core::Choice;

    fn format(id: &str, mode: MediaKind, sound: bool) -> MediaFormat {
        MediaFormat {
            id: id.into(),
            kind: mode,
            choice: Some(Choice {
                mode,
                sound,
                ..Choice::default()
            }),
            ..MediaFormat::default()
        }
    }

    fn post() -> MediaInfo {
        MediaInfo {
            formats: vec![
                format("silent-1080", MediaKind::Video, false),
                format("sound-720", MediaKind::Video, true),
                format("original-as-mp3", MediaKind::Audio, false),
                format("photo", MediaKind::Image, false),
            ],
            ..MediaInfo::default()
        }
    }

    #[test]
    fn want_picks_the_best_of_each_kind_preferring_video_with_sound() {
        let info = post();
        let id = |want| pick(&info, None, Some(want)).unwrap().id.as_str();
        assert_eq!(id(Want::Video), "sound-720");
        assert_eq!(id(Want::Audio), "original-as-mp3");
        assert_eq!(id(Want::Image), "photo");
        assert_eq!(pick(&info, None, None).unwrap().id, "silent-1080");
        assert_eq!(pick(&info, Some("photo"), None).unwrap().id, "photo");
    }

    #[test]
    fn silent_video_is_used_when_nothing_has_sound() {
        let info = MediaInfo {
            formats: vec![format("gif", MediaKind::Video, false)],
            ..MediaInfo::default()
        };
        assert_eq!(pick(&info, None, Some(Want::Video)).unwrap().id, "gif");
    }

    #[test]
    fn missing_kinds_and_ids_explain_themselves() {
        let info = MediaInfo {
            formats: vec![format("photo", MediaKind::Image, false)],
            ..MediaInfo::default()
        };
        let error = pick(&info, None, Some(Want::Audio)).unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("format_unavailable", "This link has no audio to save.")
        );
        assert!(pick(&info, Some("nope"), None)
            .unwrap_err()
            .message
            .contains("\"nope\""));
    }
}
