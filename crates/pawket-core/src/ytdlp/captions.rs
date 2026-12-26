//! Caption tracks in yt-dlp's `-J` output, read leniently: an extractor
//! that gives them in an odd shape loses its captions, not its inspection.

use super::{fetch_captions, parse, parse::clean_title, Backend, CAPTIONS_TIMEOUT};
use crate::captions::{captions_to_keep, language_in_files, main_language, CaptionTrack};
use crate::{convert, subtitle};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tempfile::TempPath;
use tokio::time::timeout;

/// The most that is read of what yt-dlp wrote down about a video.
const MAX_DETAILS_BYTES: u64 = 16 * 1024 * 1024;

/// Captions ready to go inside a video.
pub(super) struct Captions {
    language: &'static str,
    /// As an SRT file.
    text: String,
}

/// The captions of the video that yt-dlp described in the file `details`. A
/// video without them is still worth having, so nothing here is an error.
pub(super) async fn read(backend: &Backend, details: &Path) -> Vec<Captions> {
    let mut found = Vec::new();
    let _ = timeout(CAPTIONS_TIMEOUT, async {
        let is_small = tokio::fs::metadata(details)
            .await
            .is_ok_and(|file| file.len() <= MAX_DETAILS_BYTES);
        let json = match is_small {
            true => tokio::fs::read(details).await.unwrap_or_default(),
            false => Vec::new(),
        };
        let Ok(info) = serde_json::from_slice::<parse::Info>(&json) else {
            return;
        };
        for track in captions_to_keep(&info.captions()) {
            let source = vec!["--load-info-json".into(), details.into()];
            let Ok(data) = fetch_captions(backend, source, &track.lang, track.automatic).await
            else {
                continue;
            };
            let text = subtitle::to_srt(&subtitle::every_segment(&track, &data));
            if !text.is_empty() {
                let language = language_in_files(&track.lang);
                found.push(Captions { language, text });
            }
        }
    })
    .await;
    found
}

/// Put `captions` inside `video`, and say which file has them and how big it
/// is. Where that can't be done, it is the video as it was. The file lasts as
/// long as the last part of the answer.
pub(super) async fn put_in(
    ffmpeg: &Path,
    video: PathBuf,
    bytes: u64,
    extension: &str,
    captions: &[Captions],
    work: &Path,
) -> (PathBuf, u64, Vec<TempPath>) {
    let mut kept = (video, bytes, Vec::new());
    for one in captions {
        let made = async {
            let file = tempfile::NamedTempFile::new_in(work).ok()?.into_temp_path();
            tokio::fs::write(&file, &one.text).await.ok()?;
            let nth = kept.2.len();
            convert::add_captions(ffmpeg, &kept.0, extension, &file, one.language, nth, work)
                .await
                .ok()
        };
        if let Some((path, size)) = made.await {
            kept.0 = path.to_path_buf();
            kept.1 = size;
            kept.2.push(path);
        }
    }
    kept
}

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
