//! Transcripts for the agent, from the captions a site publishes.

use crate::acquire::{Agent, ToolError};
use crate::policy::Policy;
use pawket_core::{choose_caption, CaptionTrack, MediaInfo, Transcript};
use serde::{Deserialize, Serialize};

/// Longest requested language echoed back in an error.
pub(crate) const MAX_ECHO_CHARS: usize = 32;

/// What the agent asked for.
#[derive(Debug, Default)]
pub struct TranscriptRequest {
    pub lang: Option<String>,
    /// Start the page at the first segment starting at or after this time.
    pub from_ms: u64,
    /// Include timed segments, not only the text.
    pub timed: bool,
}

/// A transcript, with where it came from and what else is available.
#[derive(Debug, Serialize)]
pub struct TranscriptResult {
    #[serde(flatten)]
    pub transcript: Transcript,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Every caption track the link offers.
    pub available: Vec<CaptionTrack>,
    pub source: TranscriptSource,
}

/// The title is the site's text: untrusted data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSource {
    pub url: String,
    pub title: String,
    pub provider: String,
}

impl Agent {
    /// One page of the transcript of a link, from the captions its site
    /// publishes. Saves no file, so read-only servers allow it and it uses
    /// no saves.
    pub async fn transcript(
        &self,
        url: &str,
        request: &TranscriptRequest,
    ) -> Result<TranscriptResult, ToolError> {
        self.policy.check_site(url)?;
        let info = self.engine.inspect(url).await?;
        // The page it ended up on must be allowed before Pawket fetches
        // anything more from it, captions or yt-dlp's look at the page.
        self.policy.check_site(&info.source_url)?;
        let info = self.engine.with_captions(info).await?;
        self.policy.check_site(&info.source_url)?;
        let track = chosen_track(&self.policy, &info, request.lang.as_deref())?;
        let transcript = self
            .engine
            .transcript(&info, track, request.from_ms)
            .await?;
        let transcript = if request.timed {
            transcript
        } else {
            Transcript {
                segments: Vec::new(),
                ..transcript
            }
        };
        Ok(TranscriptResult {
            label: track.label.clone(),
            available: info.captions.clone(),
            source: TranscriptSource {
                url: info.source_url,
                title: info.title,
                provider: info.provider,
            },
            transcript,
        })
    }
}

/// The track asked for. A caption file a page links must be on an allowed
/// site too.
fn chosen_track<'a>(
    policy: &Policy,
    info: &'a MediaInfo,
    lang: Option<&str>,
) -> Result<&'a CaptionTrack, ToolError> {
    let track = choose_caption(&info.captions, lang).ok_or_else(|| no_captions(info, lang))?;
    if let Some(link) = &track.url {
        policy.check_site(link)?;
    }
    Ok(track)
}

/// Why there is no transcript: no captions at all, or none in that language.
fn no_captions(info: &MediaInfo, lang: Option<&str>) -> ToolError {
    let available: Vec<String> = info
        .captions
        .iter()
        .map(|track| match track.automatic {
            true => format!("{} (automatic)", track.lang),
            false => track.lang.clone(),
        })
        .collect();
    let message = match (lang, available.is_empty()) {
        (_, true) => "This link has no captions to read. pawket_ingest can write down the \
                      speech instead, when Whisper is set up."
            .to_string(),
        (Some(lang), false) => {
            let lang: String = lang.chars().take(MAX_ECHO_CHARS).collect();
            format!(
                "No {lang:?} captions here. Available: {}.",
                available.join(", ")
            )
        }
        (None, false) => format!("Available captions: {}.", available.join(", ")),
    };
    ToolError::new("no_captions", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Budget;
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
            (
                "no_captions",
                "This link has no captions to read. pawket_ingest can write down the speech \
                 instead, when Whisper is set up."
            )
        );
        let mut tracks = with_tracks(&["en", "de"]);
        tracks.captions[1].automatic = true;
        let other = no_captions(&tracks, Some(&"ja".repeat(40)));
        let echoed = "ja".repeat(16);
        assert_eq!(
            other.message,
            format!("No {echoed:?} captions here. Available: en, de (automatic).")
        );
    }

    #[test]
    fn a_page_caption_file_must_be_on_an_allowed_site() {
        let mut info = with_tracks(&["en"]);
        info.captions[0].url = Some("https://other.org/en.vtt".into());
        let open = Policy::default();
        assert_eq!(chosen_track(&open, &info, None).unwrap().lang, "en");
        let sites = Policy::new(&["example.com".into()], false, None, None, None).unwrap();
        let refused = chosen_track(&sites, &info, None).unwrap_err();
        assert_eq!(refused.code, "site_not_allowed");
        info.captions[0].url = Some("https://cdn.example.com/en.vtt".into());
        assert!(chosen_track(&sites, &info, Some("en")).is_ok());
    }

    #[tokio::test]
    async fn transcripts_check_the_site_before_any_work() {
        let folder = tempfile::tempdir().unwrap();
        let sites = agent_in(
            folder.path(),
            Policy::new(&["example.com".into()], true, None, None, None).unwrap(),
        );
        let refused = sites
            .transcript("https://other.org/video", &TranscriptRequest::default())
            .await
            .unwrap_err();
        assert_eq!(refused.code, "site_not_allowed");
    }
}
