//! Transcripts for the agent, from the captions a site publishes.

use crate::acquire::{Agent, ToolError};
use pawket_core::{MediaInfo, PawketError, Transcript};
use serde::Serialize;

/// A transcript, with where it came from and what else is available.
#[derive(Debug, Serialize)]
pub struct TranscriptResult {
    #[serde(flatten)]
    pub transcript: Transcript,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Every caption track the link offers, by language.
    pub available: Vec<String>,
    pub source: TranscriptSource,
}

/// The title is the site's text: untrusted data.
#[derive(Debug, Serialize)]
pub struct TranscriptSource {
    pub url: String,
    pub title: String,
    pub provider: String,
}

impl Agent {
    /// The transcript of a link from the captions its site publishes. Saves
    /// no file, so read-only servers allow it and it uses no saves.
    pub async fn transcript(
        &self,
        url: &str,
        lang: Option<&str>,
    ) -> Result<TranscriptResult, ToolError> {
        self.policy.check_site(url)?;
        let info = self.engine.inspect_captions(url).await?;
        // The page it ended up on must be allowed too, before any fetch.
        self.policy.check_site(&info.source_url)?;
        let transcript = match self.engine.transcript(&info, lang).await {
            Ok(transcript) => transcript,
            Err(PawketError::FormatUnavailable) => return Err(no_captions(&info, lang)),
            Err(error) => return Err(error.into()),
        };
        let label = info
            .captions
            .iter()
            .find(|track| track.lang == transcript.lang && track.automatic == transcript.automatic)
            .and_then(|track| track.label.clone());
        Ok(TranscriptResult {
            label,
            available: info
                .captions
                .iter()
                .map(|track| track.lang.clone())
                .collect(),
            source: TranscriptSource {
                url: info.source_url,
                title: info.title,
                provider: info.provider,
            },
            transcript,
        })
    }
}

/// Why there is no transcript: no captions at all, or none in that language.
fn no_captions(info: &MediaInfo, lang: Option<&str>) -> ToolError {
    let available: Vec<&str> = info
        .captions
        .iter()
        .map(|track| track.lang.as_str())
        .collect();
    let message = match (lang, available.is_empty()) {
        (_, true) => "This link has no captions to read.".to_string(),
        (Some(lang), false) => format!(
            "No {lang:?} captions here. Available: {}.",
            available.join(", ")
        ),
        (None, false) => format!("Available captions: {}.", available.join(", ")),
    };
    ToolError::new("no_captions", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Budget, Policy};
    use pawket_core::Engine;

    fn agent_in(directory: &std::path::Path, policy: Policy) -> Agent {
        Agent {
            engine: Engine::new().unwrap(),
            output: directory.canonicalize().unwrap(),
            policy,
            budget: Budget::default(),
        }
    }

    fn with_tracks(langs: &[&str]) -> MediaInfo {
        MediaInfo {
            captions: langs
                .iter()
                .map(|lang| pawket_core::CaptionTrack {
                    lang: (*lang).into(),
                    ..pawket_core::CaptionTrack::default()
                })
                .collect(),
            ..MediaInfo::default()
        }
    }

    #[test]
    fn a_missing_transcript_says_what_is_available() {
        let none = no_captions(&with_tracks(&[]), Some("en"));
        assert_eq!(
            (none.code.as_str(), none.message.as_str()),
            ("no_captions", "This link has no captions to read.")
        );
        let other = no_captions(&with_tracks(&["en", "de"]), Some("ja"));
        assert_eq!(other.message, "No \"ja\" captions here. Available: en, de.");
    }

    #[tokio::test]
    async fn transcripts_check_the_site_before_any_work() {
        let folder = tempfile::tempdir().unwrap();
        let sites = agent_in(
            folder.path(),
            Policy::new(&["example.com".into()], true, None, None, None).unwrap(),
        );
        let refused = sites
            .transcript("https://other.org/video", None)
            .await
            .unwrap_err();
        assert_eq!(refused.code, "site_not_allowed");
    }
}
