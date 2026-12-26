//! Captions a site publishes, turned into a transcript an agent can read.
//!
//! No speech recognition: the text is what the site's own subtitles or
//! automatic captions say. Reading the files is in `subtitle`.

use crate::{network, ytdlp, Engine, MediaInfo, PawketError, Result};
use serde::{Deserialize, Serialize};

/// Caption files are text; anything bigger is not captions.
pub(crate) const MAX_CAPTION_BYTES: u64 = 8 * 1024 * 1024;
/// Longest track name Pawket accepts from a site.
const MAX_LANGUAGE_CHARS: usize = 32;

/// One caption track a link offers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionTrack {
    /// The site's name for the track, such as `en`, `pt-BR` or `en-orig`.
    pub lang: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Made by the site's speech recognition rather than uploaded.
    #[serde(default)]
    pub automatic: bool,
    /// Where to fetch it directly, for tracks a page links itself.
    #[serde(skip)]
    pub url: Option<String>,
}

/// One timed piece of a transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// One page of a transcript.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Transcript {
    pub lang: String,
    pub automatic: bool,
    /// The page's text, one segment per line.
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment>,
    /// True when there is more after this page.
    pub truncated: bool,
    /// Where the next page starts, to pass back as `from_ms`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_from_ms: Option<u64>,
}

/// Whether a site's track name is safe to pass to yt-dlp and show.
pub(crate) fn is_plain_language(lang: &str) -> bool {
    !lang.is_empty()
        && lang.len() <= MAX_LANGUAGE_CHARS
        && lang
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && lang != "live_chat"
}

/// `pt-BR`, `en-eEY6OEpapPo` and `en_US` name the languages `pt` and `en`.
pub(crate) fn main_language(lang: &str) -> String {
    lang.split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The track to use: the one asked for (exactly, or by its main language,
/// so `en` finds `en-US`), uploaded before automatic; or, with no request,
/// the first uploaded track, then the first automatic one.
pub fn choose_caption<'a>(
    tracks: &'a [CaptionTrack],
    wanted: Option<&str>,
) -> Option<&'a CaptionTrack> {
    let ranked = || {
        tracks
            .iter()
            .filter(|t| !t.automatic)
            .chain(tracks.iter().filter(|t| t.automatic))
    };
    let Some(wanted) = wanted else {
        return ranked().next();
    };
    ranked()
        .find(|t| t.lang.eq_ignore_ascii_case(wanted))
        .or_else(|| ranked().find(|t| main_language(&t.lang) == main_language(wanted)))
}

/// The captions that go inside a saved video: what people wrote, and what is
/// said when they wrote it in another language only.
pub(crate) fn captions_to_keep(tracks: &[CaptionTrack]) -> Vec<CaptionTrack> {
    let written = tracks.iter().find(|track| !track.automatic);
    let heard = tracks.iter().find(|track| track.automatic);
    let is_same =
        |a: &CaptionTrack, b: &CaptionTrack| main_language(&a.lang) == main_language(&b.lang);
    written
        .into_iter()
        .chain(heard.filter(|heard| !written.is_some_and(|written| is_same(written, heard))))
        .cloned()
        .collect()
}

/// Languages by their two letters and the three that video files name them by.
const LANGUAGES: [(&str, &str); 48] = [
    ("ar", "ara"),
    ("bg", "bul"),
    ("bn", "ben"),
    ("ca", "cat"),
    ("cs", "ces"),
    ("da", "dan"),
    ("de", "deu"),
    ("el", "ell"),
    ("en", "eng"),
    ("es", "spa"),
    ("et", "est"),
    ("fa", "fas"),
    ("fi", "fin"),
    ("fil", "fil"),
    ("fr", "fra"),
    ("gu", "guj"),
    ("he", "heb"),
    ("hi", "hin"),
    ("hr", "hrv"),
    ("hu", "hun"),
    ("id", "ind"),
    ("it", "ita"),
    ("iw", "heb"),
    ("ja", "jpn"),
    ("kn", "kan"),
    ("ko", "kor"),
    ("lt", "lit"),
    ("lv", "lav"),
    ("ml", "mal"),
    ("mr", "mar"),
    ("ms", "msa"),
    ("nl", "nld"),
    ("no", "nor"),
    ("pa", "pan"),
    ("pl", "pol"),
    ("pt", "por"),
    ("ro", "ron"),
    ("ru", "rus"),
    ("sk", "slk"),
    ("sl", "slv"),
    ("sv", "swe"),
    ("ta", "tam"),
    ("te", "tel"),
    ("th", "tha"),
    ("tr", "tur"),
    ("uk", "ukr"),
    ("vi", "vie"),
    ("zh", "zho"),
];

/// How a video file names the language of a track; `und` when it can't.
pub(crate) fn language_in_files(lang: &str) -> &'static str {
    let main = main_language(lang);
    LANGUAGES
        .iter()
        .find(|(short, long)| *short == main || *long == main)
        .map_or("und", |(_, long)| long)
}

impl Engine {
    /// The same inspection with its caption tracks listed. A quicker route,
    /// such as YouTube's own catalog, may have answered without them, so
    /// yt-dlp is asked when it is configured. Call it only once the final
    /// page is known to be allowed: it fetches that page.
    pub async fn with_captions(&self, info: MediaInfo) -> Result<MediaInfo> {
        if !info.captions.is_empty() {
            return Ok(info);
        }
        let Some(backend) = self.ytdlp.get() else {
            return Ok(info);
        };
        let source = network::validate_url(&info.source_url)?;
        match ytdlp::inspect(&backend, &source, self.abilities()).await {
            Ok((full, _)) if !full.captions.is_empty() => Ok(full),
            // A refusal is worth reporting; yt-dlp not knowing the site isn't.
            Err(PawketError::RateLimited) => Err(PawketError::RateLimited),
            _ => Ok(info),
        }
    }

    /// One page of the transcript of `track`, one of `info`'s captions,
    /// from the first segment starting at `from_ms`.
    pub async fn transcript(
        &self,
        info: &MediaInfo,
        track: &CaptionTrack,
        from_ms: u64,
    ) -> Result<Transcript> {
        let text = self.caption_file(info, track).await?;
        let transcript = crate::subtitle::transcript(track, &text, from_ms);
        if transcript.segments.is_empty() {
            let reason = if from_ms > 0 {
                "Those captions have no text from that time on."
            } else {
                "Those captions have no text."
            };
            return Err(PawketError::SourceUnavailable(reason.into()));
        }
        Ok(transcript)
    }

    /// Every segment of `track`, one of `info`'s captions, from one fetch,
    /// and how many bytes that took.
    pub async fn caption_segments(
        &self,
        info: &MediaInfo,
        track: &CaptionTrack,
    ) -> Result<(Vec<Segment>, u64)> {
        let text = self.caption_file(info, track).await?;
        let segments = crate::subtitle::every_segment(track, &text);
        if segments.is_empty() {
            return Err(PawketError::SourceUnavailable(
                "Those captions have no text.".into(),
            ));
        }
        Ok((segments, text.len() as u64))
    }

    /// The text of a caption file.
    async fn caption_file(&self, info: &MediaInfo, track: &CaptionTrack) -> Result<String> {
        match &track.url {
            Some(link) => {
                let (_, response) = network::fetch(network::validate_url(link)?).await?;
                let bytes = network::read_limited(response, MAX_CAPTION_BYTES).await?;
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }
            None => {
                let backend = self.ytdlp.get().ok_or(PawketError::BackendUnavailable)?;
                let source = network::validate_url(&info.source_url)?;
                ytdlp::caption_text(&backend, &source, &track.lang, track.automatic).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(lang: &str, automatic: bool) -> CaptionTrack {
        CaptionTrack {
            lang: lang.into(),
            automatic,
            ..CaptionTrack::default()
        }
    }

    #[test]
    fn chooses_by_exact_name_then_main_language_uploaded_first() {
        let tracks = [
            track("de", false),
            track("en-US", false),
            track("en-orig", true),
            track("fr", true),
        ];
        assert_eq!(choose_caption(&tracks, None).unwrap().lang, "de");
        assert_eq!(choose_caption(&tracks, Some("en")).unwrap().lang, "en-US");
        assert_eq!(
            choose_caption(&tracks, Some("EN-orig")).unwrap().lang,
            "en-orig"
        );
        assert_eq!(choose_caption(&tracks, Some("fr-CA")).unwrap().lang, "fr");
        assert_eq!(choose_caption(&tracks, Some("ja")), None);
        assert_eq!(
            choose_caption(&[track("en", true)], None).unwrap().lang,
            "en"
        );
        assert_eq!(choose_caption(&[], None), None);
    }

    #[test]
    fn a_video_keeps_what_was_written_and_what_is_said() {
        let kept = |tracks: &[CaptionTrack]| {
            captions_to_keep(tracks)
                .iter()
                .map(|track| track.lang.clone())
                .collect::<Vec<_>>()
        };
        let own = [
            track("en", false),
            track("de", false),
            track("en-orig", true),
        ];
        assert_eq!(kept(&own), ["en"]);
        // Only a translation was written: what is said comes along.
        let foreign = [track("en", false), track("ja-orig", true)];
        assert_eq!(kept(&foreign), ["en", "ja-orig"]);
        assert_eq!(kept(&[track("en-orig", true)]), ["en-orig"]);
        assert!(kept(&[]).is_empty());
    }

    #[test]
    fn languages_are_named_as_in_video_files() {
        let named = ["en-orig", "pt-BR", "ES", "spa", "tlh"].map(language_in_files);
        assert_eq!(named, ["eng", "por", "spa", "spa", "und"]);
    }

    #[test]
    fn only_plain_track_names_are_accepted() {
        for good in ["en", "pt-BR", "zh-Hans", "en_US", "en-orig"] {
            assert!(is_plain_language(good), "{good}");
        }
        for bad in [
            "",
            "live_chat",
            "en.*",
            "--exec=x",
            "en us",
            "a/b",
            &"x".repeat(33),
        ] {
            assert!(!is_plain_language(bad), "{bad}");
        }
    }
}
