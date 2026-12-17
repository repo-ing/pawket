//! Captions a site publishes, turned into a transcript an agent can read.
//!
//! No speech recognition: the text is what the site's own subtitles or
//! automatic captions say. WebVTT and SRT are read; styling, voice tags and
//! the repeated lines of YouTube's rolling captions are removed.

use crate::{network, ytdlp, Engine, MediaInfo, PawketError, Result};
use serde::{Deserialize, Serialize};

/// The most text a transcript carries; longer ones are cut and marked.
pub const MAX_TRANSCRIPT_CHARS: usize = 400_000;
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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Transcript {
    pub lang: String,
    pub automatic: bool,
    /// The whole text, one segment per line.
    pub text: String,
    pub segments: Vec<Segment>,
    /// True when the captions were longer than `MAX_TRANSCRIPT_CHARS`.
    pub truncated: bool,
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

/// The track to use: the one asked for (exactly, or by its main language,
/// so `en` finds `en-US`), uploaded before automatic; or, with no request,
/// the first uploaded track, then the first automatic one.
pub fn choose<'a>(tracks: &'a [CaptionTrack], wanted: Option<&str>) -> Option<&'a CaptionTrack> {
    let ranked = || {
        tracks
            .iter()
            .filter(|t| !t.automatic)
            .chain(tracks.iter().filter(|t| t.automatic))
    };
    let Some(wanted) = wanted.map(str::to_ascii_lowercase) else {
        return ranked().next();
    };
    let main = |lang: &str| {
        lang.split(['-', '_'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    ranked()
        .find(|t| t.lang.eq_ignore_ascii_case(&wanted))
        .or_else(|| ranked().find(|t| main(&t.lang) == main(&wanted)))
}

/// Read WebVTT or SRT into a transcript.
pub fn transcript(track: &CaptionTrack, data: &str) -> Transcript {
    let mut segments: Vec<Segment> = Vec::new();
    let mut recent: Vec<String> = Vec::new();
    let mut chars = 0;
    let mut truncated = false;
    for (start_ms, end_ms, lines) in cues(data) {
        // Rolling captions repeat the last line or two of the previous cue.
        let cleaned: Vec<String> = lines
            .iter()
            .map(|line| clean_line(line))
            .filter(|line| !line.is_empty())
            .collect();
        let fresh: Vec<String> = cleaned
            .iter()
            .filter(|line| !recent.contains(line))
            .cloned()
            .collect();
        if !cleaned.is_empty() {
            recent = cleaned.iter().rev().take(2).cloned().collect();
        }
        if fresh.is_empty() {
            continue;
        }
        let text = fresh.join(" ");
        chars += text.len() + 1;
        if chars > MAX_TRANSCRIPT_CHARS {
            truncated = true;
            break;
        }
        segments.push(Segment {
            start_ms,
            end_ms,
            text,
        });
    }
    let text = segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Transcript {
        lang: track.lang.clone(),
        automatic: track.automatic,
        text,
        segments,
        truncated,
    }
}

/// Each cue's times and text lines, for WebVTT and SRT alike.
fn cues(data: &str) -> Vec<(u64, u64, Vec<String>)> {
    let data = data.replace("\r\n", "\n");
    data.split("\n\n")
        .filter_map(|block| {
            let mut lines = block.lines().skip_while(|line| !line.contains("-->"));
            let (start, end) = timing(lines.next()?)?;
            Some((start, end, lines.map(str::to_string).collect()))
        })
        .collect()
}

/// `00:01:02.500 --> 00:01:04.000 align:start` (or SRT's commas).
fn timing(line: &str) -> Option<(u64, u64)> {
    let (start, rest) = line.split_once("-->")?;
    let end = rest.split_whitespace().next()?;
    Some((timestamp(start.trim())?, timestamp(end)?))
}

fn timestamp(text: &str) -> Option<u64> {
    let text = text.replace(',', ".");
    let (clock, fraction) = text.split_once('.').unwrap_or((&text, "0"));
    let parts: Vec<u64> = clock
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    let millis: u64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    Some(seconds * 1000 + millis)
}

/// A caption line without tags, entities or extra spaces.
fn clean_line(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut in_tag = false;
    for c in line.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Caption files a page links are text; anything bigger is not captions.
const MAX_CAPTION_BYTES: u64 = 8 * 1024 * 1024;

impl Engine {
    /// Inspect a link with its caption tracks listed. A quicker route may
    /// answer without them, so yt-dlp is asked again when it is configured.
    pub async fn inspect_captions(&self, input: &str) -> Result<MediaInfo> {
        let info = self.inspect(input).await?;
        if !info.captions.is_empty() {
            return Ok(info);
        }
        let Some(backend) = self.ytdlp.get() else {
            return Ok(info);
        };
        let source = network::validate_url(&info.source_url)?;
        match ytdlp::inspect(&backend, &source, self.abilities()).await {
            Ok((full, _)) if !full.captions.is_empty() => Ok(full),
            _ => Ok(info),
        }
    }

    /// The transcript of an inspected link from the captions its site
    /// publishes: the track asked for by language, or the first uploaded
    /// one. `FormatUnavailable` when there is no such track.
    pub async fn transcript(&self, info: &MediaInfo, lang: Option<&str>) -> Result<Transcript> {
        let track = choose(&info.captions, lang)
            .ok_or(PawketError::FormatUnavailable)?
            .clone();
        let text = match &track.url {
            Some(link) => {
                let (_, response) = network::fetch(network::validate_url(link)?).await?;
                let bytes = network::read_limited(response, MAX_CAPTION_BYTES).await?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            None => {
                let backend = self.ytdlp.get().ok_or(PawketError::BackendUnavailable)?;
                let source = network::validate_url(&info.source_url)?;
                ytdlp::caption_text(&backend, &source, &track.lang, track.automatic).await?
            }
        };
        let transcript = transcript(&track, &text);
        if transcript.segments.is_empty() {
            return Err(PawketError::SourceUnavailable(
                "Those captions have no text.".into(),
            ));
        }
        Ok(transcript)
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
    fn reads_uploaded_webvtt_with_styling_and_settings() {
        let vtt = "WEBVTT\nKind: captions\nLanguage: en\n\n00:00:01.200 --> 00:00:03.360 align:start position:0%\n<v Jawed>All right, so here we are, in front of the\nelephants\n\nNOTE a comment\n\n1\n00:01:05.318 --> 00:01:07.974\nthe cool thing &amp; <c.yellow>trunks</c>\n";
        let result = transcript(&track("en", false), vtt);
        assert_eq!(result.segments.len(), 2);
        assert_eq!(
            result.segments[0],
            Segment {
                start_ms: 1200,
                end_ms: 3360,
                text: "All right, so here we are, in front of the elephants".into(),
            }
        );
        assert_eq!(
            (
                result.segments[1].start_ms,
                result.segments[1].text.as_str()
            ),
            (65_318, "the cool thing & trunks")
        );
        assert_eq!(result.text.lines().count(), 2);
        assert!(!result.truncated);
    }

    #[test]
    fn reads_srt() {
        let srt = "1\r\n00:00:00,500 --> 00:00:02,000\r\nHello there\r\n\r\n2\r\n01:00:02,000 --> 01:00:04,250\r\n<i>General Kenobi</i>\r\n";
        let result = transcript(&track("en", false), srt);
        assert_eq!(result.text, "Hello there\nGeneral Kenobi");
        assert_eq!(result.segments[1].start_ms, 3_602_000);
        assert_eq!(result.segments[1].end_ms, 3_604_250);
    }

    #[test]
    fn rolling_automatic_captions_are_not_repeated() {
        let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nhello everyone<00:00:01.000><c> and</c>\n\n00:00:02.000 --> 00:00:02.010\nhello everyone and\n\n00:00:02.010 --> 00:00:04.000\nhello everyone and\nwelcome back\n\n00:00:04.000 --> 00:00:06.000\nwelcome back\nto the show\n";
        let result = transcript(&track("en", true), vtt);
        assert_eq!(result.text, "hello everyone and\nwelcome back\nto the show");
        assert!(result.automatic);
    }

    #[test]
    fn long_captions_are_cut_and_marked() {
        let line = "word ".repeat(1000);
        let vtt: String = (0..200)
            .map(|n| {
                format!(
                    "{n}\n00:00:{:02}.000 --> 00:00:{:02}.500\n{line}{n}\n\n",
                    n % 60,
                    n % 60
                )
            })
            .collect();
        let result = transcript(&track("en", false), &vtt);
        assert!(result.truncated);
        assert!(result.text.len() <= MAX_TRANSCRIPT_CHARS);
    }

    #[test]
    fn chooses_by_exact_name_then_main_language_uploaded_first() {
        let tracks = [
            track("de", false),
            track("en-US", false),
            track("en-orig", true),
            track("fr", true),
        ];
        assert_eq!(choose(&tracks, None).unwrap().lang, "de");
        assert_eq!(choose(&tracks, Some("en")).unwrap().lang, "en-US");
        assert_eq!(choose(&tracks, Some("EN-orig")).unwrap().lang, "en-orig");
        assert_eq!(choose(&tracks, Some("fr-CA")).unwrap().lang, "fr");
        assert_eq!(choose(&tracks, Some("ja")), None);
        assert_eq!(choose(&[track("en", true)], None).unwrap().lang, "en");
        assert_eq!(choose(&[], None), None);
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

    #[test]
    fn bad_timings_are_skipped_not_fatal() {
        let vtt = "WEBVTT\n\nnot --> a time\ntext\n\n00:00:01.000 --> 00:00:02.000\nkept\n";
        assert_eq!(transcript(&track("en", false), vtt).text, "kept");
    }
}
