//! What a saved file actually contains, measured with ffprobe.
//!
//! Inspection reports what a site says about its media. After a save, agents
//! need what arrived: the real duration, picture size and tracks. ffprobe
//! ships beside FFmpeg, so Pawket uses the one next to its configured FFmpeg.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Reading a file's header is quick; a stuck ffprobe must not hold a save.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// ffprobe's JSON for one file is small; anything bigger is not trusted.
const MAX_PROBE_OUTPUT: usize = 256 * 1024;

/// Facts read from a saved file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileFacts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub has_audio: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
}

/// The ffprobe beside `ffmpeg`, if there is one.
pub(crate) fn ffprobe_beside(ffmpeg: &Path) -> Option<PathBuf> {
    let probe = ffmpeg.with_file_name(format!("ffprobe{}", std::env::consts::EXE_SUFFIX));
    probe.is_file().then_some(probe)
}

/// Measure `file`, or None when ffprobe can't read it.
pub(crate) async fn measure(ffprobe: &Path, file: &Path) -> Option<FileFacts> {
    let mut command = Command::new(ffprobe);
    command
        // Only the local file: a saved playlist must not send ffprobe online.
        .args(["-v", "error", "-protocol_whitelist", "file", "-of", "json", "-show_entries"])
        .arg("format=duration:stream=codec_type,codec_name,width,height:stream_disposition=attached_pic")
        .arg("--")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let read = async {
        let mut child = command.spawn().ok()?;
        let mut output = Vec::new();
        child
            .stdout
            .take()?
            .take(MAX_PROBE_OUTPUT as u64 + 1)
            .read_to_end(&mut output)
            .await
            .ok()?;
        let status = child.wait().await.ok()?;
        (status.success() && output.len() <= MAX_PROBE_OUTPUT).then_some(output)
    };
    let output = tokio::time::timeout(PROBE_TIMEOUT, read).await.ok()??;
    parse(&output)
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    format: Option<Container>,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default)]
    disposition: Option<Disposition>,
}

#[derive(Deserialize)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Deserialize)]
struct Container {
    duration: Option<String>,
}

fn parse(json: &[u8]) -> Option<FileFacts> {
    let probe: Probe = serde_json::from_slice(json).ok()?;
    let is = |stream: &&Stream, kind: &str| stream.codec_type.as_deref() == Some(kind);
    // Cover art travels as a video stream; it is not the picture.
    let cover = |stream: &&Stream| {
        stream
            .disposition
            .as_ref()
            .is_some_and(|d| d.attached_pic == 1)
    };
    let picture = probe.streams.iter().find(|s| is(s, "video") && !cover(s));
    let audio = probe.streams.iter().find(|s| is(s, "audio"));
    let duration_ms = probe
        .format
        .and_then(|format| format.duration)
        .and_then(|seconds| seconds.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64);
    Some(FileFacts {
        duration_ms,
        width: picture.and_then(|s| s.width).filter(|w| *w > 0),
        height: picture.and_then(|s| s.height).filter(|h| *h > 0),
        has_audio: audio.is_some(),
        video_codec: picture.and_then(|s| s.codec_name.clone()),
        audio_codec: audio.and_then(|s| s.codec_name.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_picture_sound_and_length() {
        let facts = parse(
            br#"{"streams":[
                {"codec_type":"video","codec_name":"h264","width":1280,"height":720,"disposition":{"attached_pic":0}},
                {"codec_type":"audio","codec_name":"aac","disposition":{"attached_pic":0}}],
              "format":{"duration":"12.3456"}}"#,
        )
        .unwrap();
        assert_eq!(
            facts,
            FileFacts {
                duration_ms: Some(12346),
                width: Some(1280),
                height: Some(720),
                has_audio: true,
                video_codec: Some("h264".into()),
                audio_codec: Some("aac".into()),
            }
        );
    }

    #[test]
    fn cover_art_is_not_a_picture_and_silence_is_stated() {
        let song = parse(
            br#"{"streams":[
                {"codec_type":"audio","codec_name":"mp3"},
                {"codec_type":"video","codec_name":"mjpeg","width":600,"height":600,"disposition":{"attached_pic":1}}],
              "format":{"duration":"200.0"}}"#,
        )
        .unwrap();
        assert_eq!(
            (song.width, song.video_codec, song.has_audio),
            (None, None, true)
        );
        let silent = parse(br#"{"streams":[{"codec_type":"video","codec_name":"vp9","width":640,"height":360}],"format":{}}"#).unwrap();
        assert_eq!((silent.has_audio, silent.duration_ms), (false, None));
    }

    #[test]
    fn junk_output_is_not_a_measurement() {
        assert_eq!(parse(b"not json"), None);
        let odd = parse(br#"{"streams":[],"format":{"duration":"N/A"}}"#).unwrap();
        assert_eq!(odd.duration_ms, None);
    }

    #[tokio::test]
    async fn measures_a_real_file_when_ffmpeg_is_installed() {
        let Some(ffmpeg) = [
            "/opt/homebrew/bin/ffmpeg",
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
        ]
        .into_iter()
        .map(Path::new)
        .find(|path| path.is_file()) else {
            return;
        };
        let Some(ffprobe) = ffprobe_beside(ffmpeg) else {
            return;
        };
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("tone.mp4");
        let made = Command::new(ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=10:duration=2",
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=duration=2",
                "-shortest",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&file)
            .status()
            .await
            .unwrap();
        assert!(made.success());
        let facts = measure(&ffprobe, &file).await.unwrap();
        assert_eq!(
            (facts.width, facts.height, facts.has_audio),
            (Some(320), Some(240), true)
        );
        assert!((1900..=2100).contains(&facts.duration_ms.unwrap()));
        assert_eq!(
            measure(&ffprobe, &directory.path().join("missing.mp4")).await,
            None
        );
    }
}
