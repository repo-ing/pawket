//! Caption tracks in yt-dlp's `-J` output, read leniently: an extractor
//! that gives them in an odd shape loses its captions, not its inspection.

use super::parse::clean_title;
use crate::captions::{main_language, CaptionTrack};
use serde::Deserialize;
use std::collections::BTreeMap;

/// A value of the expected shape, or none.
pub(super) fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// Caption tracks, keeping each track that has the expected shape.
pub(super) fn lenient_tracks<'de, D>(deserializer: D) -> Result<Option<Tracks>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    let serde_json::Value::Object(map) = value else {
        return Ok(None);
    };
    let tracks = map
        .into_iter()
        .filter_map(|(lang, formats)| {
            let serde_json::Value::Array(formats) = formats else {
                return None;
            };
            let formats = formats
                .into_iter()
                .filter_map(|format| serde_json::from_value(format).ok())
                .collect();
            Some((lang, formats))
        })
        .collect();
    Ok(Some(tracks))
}

#[derive(Default, Deserialize)]
pub(super) struct SubtitleFormat {
    #[serde(default, deserialize_with = "lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    name: Option<String>,
}

/// The most caption tracks listed for one link.
pub(super) const MAX_CAPTION_TRACKS: usize = 40;
/// The language taken as spoken when a site doesn't say. Tracks arrive sorted
/// by name, and any guess is better than whichever comes first.
const LIKELY_LANGUAGE: &str = "en";
/// More automatic tracks than this, with no original marked, are machine
/// translations.
const MAX_PLAIN_AUTOMATIC: usize = 10;

pub(super) type Tracks = BTreeMap<String, Vec<SubtitleFormat>>;

/// Tracks with a plain name and a WebVTT or SRT version.
fn usable(map: &Option<Tracks>) -> Vec<(&String, &Vec<SubtitleFormat>)> {
    map.iter()
        .flatten()
        .filter(|(lang, formats)| {
            crate::captions::is_plain_language(lang)
                && formats
                    .iter()
                    .any(|f| matches!(f.ext.as_deref(), Some("vtt" | "srt")))
        })
        .collect()
}

/// Caption tracks worth offering: every uploaded track, and the automatic
/// track in the video's own language rather than its many translations.
pub(super) fn caption_tracks(
    subtitles: &Option<Tracks>,
    automatic_captions: &Option<Tracks>,
    language: Option<&str>,
) -> Vec<CaptionTrack> {
    let track = |(lang, formats): (&String, &Vec<SubtitleFormat>), automatic: bool| CaptionTrack {
        lang: lang.clone(),
        label: formats
            .iter()
            .find_map(|f| f.name.clone())
            .map(|name| clean_title(Some(&name), lang)),
        automatic,
        url: None,
    };
    let mut uploaded = usable(subtitles);
    let automatic = usable(automatic_captions);
    let originals: Vec<_> = automatic
        .iter()
        .filter(|(lang, _)| lang.ends_with("-orig"))
        .copied()
        .collect();
    let mut automatic = if !originals.is_empty() {
        originals
    } else if automatic.len() <= MAX_PLAIN_AUTOMATIC {
        automatic
    } else {
        let language = language.unwrap_or_default();
        automatic
            .into_iter()
            .filter(|(lang, _)| lang.as_str() == language)
            .collect()
    };
    // Tracks in the spoken language come first, so the default is the one
    // that matches what is said rather than whichever sorts first. Speech
    // recognition writes down what is said, so a lone automatic track tells.
    let spoken = language
        .map(String::from)
        .or_else(|| {
            automatic
                .iter()
                .find_map(|(lang, _)| lang.strip_suffix("-orig").map(String::from))
        })
        .or_else(|| match automatic.as_slice() {
            [(lang, _)] => Some(lang.to_string()),
            _ => None,
        })
        .map_or(LIKELY_LANGUAGE.into(), |lang| main_language(&lang));
    for tracks in [&mut uploaded, &mut automatic] {
        tracks.sort_by_key(|(lang, _)| main_language(lang) != spoken);
    }
    uploaded
        .into_iter()
        .take(MAX_CAPTION_TRACKS)
        .map(|entry| track(entry, false))
        // The cap on uploaded tracks never pushes out the automatic ones.
        .chain(
            automatic
                .into_iter()
                .take(MAX_PLAIN_AUTOMATIC)
                .map(|entry| track(entry, true)),
        )
        .collect()
}
