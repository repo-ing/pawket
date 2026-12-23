//! The typed record an agent gets for each saved file.
//!
//! Inspection says what a site offers; an artifact says what was saved:
//! where it is, its checksum, and its length, picture and tracks, measured
//! from the file when ffprobe is available.

use pawket_core::{DownloadResult, FileFacts, MediaFormat, MediaInfo, MediaKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::io::AsyncReadExt;

const HASH_CHUNK: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub path: String,
    pub filename: String,
    pub bytes: u64,
    pub sha256: String,
    /// video, audio or image: what the saved file is, after any conversion.
    pub kind: MediaKind,
    pub mime_type: String,
    pub extension: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// None when neither the file nor the site says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_audio: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    /// True when the facts above were read from the saved file; false when
    /// they are what the site stated.
    pub measured: bool,
    /// The link a download or thumbnail came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// The saved file a clip or frame was cut from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derived_from: Option<Derivation>,
    /// Kept for clients written before artifacts: the same as `source.url`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Something about how it was saved that is worth passing on, e.g. that
    /// yt-dlp saved a stream Pawket's own engine couldn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How a clip or frame was made from a saved file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Derivation {
    /// The filename in the output folder.
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
}

/// Where a file came from. The title is the site's text: untrusted data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub url: String,
    pub title: String,
    pub provider: String,
    pub format_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_label: Option<String>,
}

/// What kind of file a format saves, after any conversion.
pub fn saved_kind(format: &MediaFormat) -> MediaKind {
    format
        .choice
        .as_ref()
        .map_or(format.kind, |choice| choice.mode)
}

/// Build the record for a finished save. `measured` comes from the file.
pub fn build(
    info: &MediaInfo,
    format: &MediaFormat,
    saved: DownloadResult,
    sha256: String,
    measured: Option<FileFacts>,
) -> Artifact {
    let is_measured = measured.is_some();
    let facts = measured.unwrap_or_else(|| stated_facts(format));
    // A file stated as video that turns out to hold no picture is audio.
    let kind = match saved_kind(format) {
        MediaKind::Video if is_measured && facts.width.is_none() => MediaKind::Audio,
        kind => kind,
    };
    let has_audio = if is_measured {
        Some(facts.has_audio)
    } else {
        format.has_audio
    };
    let source_url = saved.source_url.clone();
    Artifact {
        source: Some(source_of(info, &format.id, format.label.clone())),
        source_url: Some(source_url),
        has_audio,
        ..describe(saved, sha256, facts, is_measured, kind, &format.mime_type)
    }
}

/// The record for a site's thumbnail.
pub fn build_thumbnail(
    info: &MediaInfo,
    saved: DownloadResult,
    sha256: String,
    measured: Option<FileFacts>,
) -> Artifact {
    let is_measured = measured.is_some();
    let source_url = saved.source_url.clone();
    Artifact {
        source: Some(source_of(info, "thumbnail", None)),
        source_url: Some(source_url),
        ..describe(
            saved,
            sha256,
            measured.unwrap_or_default(),
            is_measured,
            MediaKind::Image,
            "",
        )
    }
}

/// The record for a clip or frame made from a saved file.
pub fn build_derived(
    saved: DownloadResult,
    sha256: String,
    measured: Option<FileFacts>,
    kind: MediaKind,
    derived_from: Derivation,
) -> Artifact {
    let is_measured = measured.is_some();
    Artifact {
        derived_from: Some(derived_from),
        ..describe(
            saved,
            sha256,
            measured.unwrap_or_default(),
            is_measured,
            kind,
            "",
        )
    }
}

fn source_of(info: &MediaInfo, format_id: &str, format_label: Option<String>) -> Source {
    Source {
        url: info.source_url.clone(),
        title: info.title.clone(),
        provider: info.provider.clone(),
        format_id: format_id.into(),
        format_label,
    }
}

/// The fields every artifact has, from the saved file and its facts.
fn describe(
    saved: DownloadResult,
    sha256: String,
    facts: FileFacts,
    is_measured: bool,
    kind: MediaKind,
    stated_mime: &str,
) -> Artifact {
    let extension = Path::new(&saved.filename)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime_type =
        mime_for(&extension, kind).map_or_else(|| stated_mime.to_string(), str::to_string);
    Artifact {
        path: saved.path,
        filename: saved.filename,
        bytes: saved.bytes,
        sha256,
        kind,
        mime_type,
        extension,
        // A still has no length, whatever ffprobe says about one frame.
        duration_ms: facts.duration_ms.filter(|_| kind != MediaKind::Image),
        width: facts.width,
        height: facts.height,
        has_audio: is_measured.then_some(facts.has_audio),
        video_codec: facts.video_codec,
        audio_codec: facts.audio_codec,
        measured: is_measured,
        source: None,
        derived_from: None,
        source_url: None,
        note: saved.note,
    }
}

/// What the site said, for when the file can't be measured. A conversion
/// to sound keeps the length but not the picture.
fn stated_facts(format: &MediaFormat) -> FileFacts {
    let picture = saved_kind(format) != MediaKind::Audio;
    FileFacts {
        duration_ms: format.duration_ms,
        width: format.width.filter(|_| picture),
        height: format.height.filter(|_| picture),
        has_audio: format.has_audio.unwrap_or(false),
        video_codec: None,
        audio_codec: None,
    }
}

fn mime_for(extension: &str, kind: MediaKind) -> Option<&'static str> {
    let audio = kind == MediaKind::Audio;
    Some(match extension {
        "mp4" | "m4v" if audio => "audio/mp4",
        "webm" if audio => "audio/webm",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "ogv" => "video/ogg",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/ogg; codecs=opus",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "weba" => "audio/webm",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// SHA-256 of a file, as lowercase hex.
pub async fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_CHUNK];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawket_core::Choice;

    fn info() -> MediaInfo {
        MediaInfo {
            source_url: "https://example.com/clip".into(),
            title: "Clip".into(),
            provider: "direct_https".into(),
            ..MediaInfo::default()
        }
    }

    fn saved(name: &str) -> DownloadResult {
        DownloadResult {
            filename: name.into(),
            path: format!("/downloads/{name}"),
            bytes: 1234,
            source_url: "https://example.com/clip".into(),
            note: None,
        }
    }

    fn video_format() -> MediaFormat {
        MediaFormat {
            id: "original".into(),
            extension: "mp4".into(),
            mime_type: "video/mp4".into(),
            kind: MediaKind::Video,
            width: Some(1920),
            height: Some(1080),
            duration_ms: Some(5000),
            has_audio: Some(true),
            ..MediaFormat::default()
        }
    }

    #[test]
    fn measured_facts_win_over_what_the_site_said() {
        let measured = FileFacts {
            duration_ms: Some(4980),
            width: Some(1280),
            height: Some(720),
            has_audio: false,
            video_codec: Some("h264".into()),
            audio_codec: None,
        };
        let artifact = build(
            &info(),
            &video_format(),
            saved("Clip.mp4"),
            "ab".into(),
            Some(measured),
        );
        assert!(artifact.measured);
        assert_eq!(
            (artifact.width, artifact.has_audio, artifact.duration_ms),
            (Some(1280), Some(false), Some(4980))
        );
        assert_eq!(
            (artifact.kind, artifact.mime_type.as_str()),
            (MediaKind::Video, "video/mp4")
        );
        let source = artifact.source.as_ref().unwrap();
        assert_eq!(source.format_id, "original");
        assert_eq!(artifact.source_url.as_deref(), Some(source.url.as_str()));
    }

    #[test]
    fn a_conversion_to_sound_is_typed_as_audio_without_a_picture() {
        let mp3 = MediaFormat {
            id: "original-as-mp3".into(),
            choice: Some(Choice {
                mode: MediaKind::Audio,
                ..Choice::default()
            }),
            ..video_format()
        };
        let artifact = build(&info(), &mp3, saved("Clip.mp3"), "ab".into(), None);
        assert!(!artifact.measured);
        assert_eq!(
            (
                artifact.kind,
                artifact.mime_type.as_str(),
                artifact.extension.as_str()
            ),
            (MediaKind::Audio, "audio/mpeg", "mp3")
        );
        assert_eq!(
            (artifact.width, artifact.height, artifact.duration_ms),
            (None, None, Some(5000))
        );
    }

    #[test]
    fn an_unknown_extension_keeps_the_site_type_and_unstated_sound_stays_unknown() {
        let format = MediaFormat {
            has_audio: None,
            ..video_format()
        };
        let artifact = build(&info(), &format, saved("Clip.bin"), "ab".into(), None);
        assert_eq!(
            (artifact.mime_type.as_str(), artifact.has_audio),
            ("video/mp4", None)
        );
    }

    #[test]
    fn a_measured_video_with_no_picture_is_typed_as_audio() {
        let measured = FileFacts {
            has_audio: true,
            audio_codec: Some("aac".into()),
            ..FileFacts::default()
        };
        let artifact = build(
            &info(),
            &video_format(),
            saved("Clip.mp4"),
            "ab".into(),
            Some(measured),
        );
        assert_eq!(
            (artifact.kind, artifact.mime_type.as_str()),
            (MediaKind::Audio, "audio/mp4")
        );
    }

    #[test]
    fn clips_name_their_source_file_and_stills_have_no_length() {
        let frame = FileFacts {
            width: Some(320),
            height: Some(240),
            duration_ms: Some(40),
            ..FileFacts::default()
        };
        let derived = Derivation {
            file: "Clip.mp4".into(),
            start_ms: None,
            end_ms: None,
            at_ms: Some(2000),
        };
        let artifact = build_derived(
            saved("Clip-frame-2000ms.jpg"),
            "ab".into(),
            Some(frame),
            MediaKind::Image,
            derived,
        );
        assert_eq!(
            (artifact.kind, artifact.mime_type.as_str()),
            (MediaKind::Image, "image/jpeg")
        );
        assert_eq!((artifact.duration_ms, artifact.width), (None, Some(320)));
        assert_eq!(artifact.derived_from.as_ref().unwrap().at_ms, Some(2000));
        assert!(artifact.source.is_none() && artifact.source_url.is_none());
        let json = serde_json::to_value(&artifact).unwrap();
        assert!(json.get("source").is_none() && json.get("source_url").is_none());
    }

    #[test]
    fn a_thumbnail_names_the_link_it_came_from() {
        let artifact = build_thumbnail(&info(), saved("Clip-thumbnail.jpg"), "ab".into(), None);
        assert_eq!(artifact.source.unwrap().format_id, "thumbnail");
        assert_eq!(
            (artifact.kind, artifact.measured, artifact.has_audio),
            (MediaKind::Image, false, None)
        );
    }

    #[tokio::test]
    async fn hashes_files_in_chunks() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("a");
        tokio::fs::write(&file, b"abc").await.unwrap();
        assert_eq!(
            sha256_file(&file).await.unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        tokio::fs::write(&file, vec![b'a'; HASH_CHUNK * 2 + 7])
            .await
            .unwrap();
        assert_eq!(sha256_file(&file).await.unwrap().len(), 64);
    }
}
