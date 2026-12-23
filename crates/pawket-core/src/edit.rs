//! New files made for agents: a site's thumbnail, and a clip or still frame
//! cut from a file Pawket already saved.
//!
//! FFmpeg gets the same protection as for conversions: it receives only
//! opened file descriptors, network protocols are off, and only common media
//! containers are read. Every result is checked to be media and committed
//! without replacing an existing file.

use crate::{network, sniff, storage, DownloadResult, Engine, MediaInfo, PawketError, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempPath;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

/// Thumbnails are small; anything bigger is not a thumbnail.
const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;
/// A long clip re-encodes for a while, but never for this long.
pub(crate) const EDIT_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// The containers FFmpeg may read when clipping. The same list as conversions.
const INPUT_FORMATS: &str = "mov,matroska,webm,ogg,mp3,aac,wav,flac";
/// Containers whose files hold only sound, by extension.
const AUDIO_EXTENSIONS: [&str; 9] = [
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wav", "weba",
];

/// What a clip should be encoded as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipOutput {
    /// H.264 and AAC in MP4: plays everywhere.
    Video,
    /// Sound only, in the same family as the source where that is common.
    Audio(AudioOutput),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioOutput {
    Mp3,
    Flac,
    Wav,
    M4a,
}

impl ClipOutput {
    /// The output for a source: video when it has a picture, otherwise sound
    /// in the source's own format when that is MP3, FLAC or WAV, else AAC.
    pub fn for_source(has_picture: bool, extension: &str) -> Self {
        if has_picture {
            return Self::Video;
        }
        Self::Audio(match extension.to_ascii_lowercase().as_str() {
            "mp3" => AudioOutput::Mp3,
            "flac" => AudioOutput::Flac,
            "wav" => AudioOutput::Wav,
            _ => AudioOutput::M4a,
        })
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Video => "mp4",
            Self::Audio(AudioOutput::Mp3) => "mp3",
            Self::Audio(AudioOutput::Flac) => "flac",
            Self::Audio(AudioOutput::Wav) => "wav",
            Self::Audio(AudioOutput::M4a) => "m4a",
        }
    }

    fn encode_args(self) -> &'static [&'static str] {
        match self {
            Self::Video => &[
                "-map", "0:V:0", "-map", "0:a:0?", "-c:v", "libx264", "-preset", "veryfast",
                "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "160k", "-f", "mp4",
            ],
            Self::Audio(AudioOutput::Mp3) => &[
                "-map",
                "0:a:0",
                "-c:a",
                "libmp3lame",
                "-q:a",
                "2",
                "-f",
                "mp3",
            ],
            Self::Audio(AudioOutput::Flac) => &["-map", "0:a:0", "-c:a", "flac", "-f", "flac"],
            Self::Audio(AudioOutput::Wav) => &["-map", "0:a:0", "-c:a", "pcm_s16le", "-f", "wav"],
            Self::Audio(AudioOutput::M4a) => {
                &["-map", "0:a:0", "-c:a", "aac", "-b:a", "192k", "-f", "ipod"]
            }
        }
    }
}

/// Whether a file of this extension usually has no picture.
pub fn is_audio_extension(extension: &str) -> bool {
    AUDIO_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
}

impl Engine {
    /// Save the picture the site shows for this media.
    pub async fn save_thumbnail(
        &self,
        info: &MediaInfo,
        directory: &Path,
    ) -> Result<DownloadResult> {
        let link = info
            .thumbnail_url
            .as_deref()
            .ok_or(PawketError::FormatUnavailable)?;
        let (_, response) = network::fetch(network::validate_url(link)?).await?;
        let image = network::read_limited(response, MAX_THUMBNAIL_BYTES).await?;
        let extension = sniff::image_extension(&image).ok_or(PawketError::NotMedia)?;
        let (mut file, temporary) = storage::create_temporary(directory).await?;
        file.write_all(&image).await?;
        file.sync_all().await?;
        drop(file);
        let title = storage::with_ending(&info.title, "thumbnail");
        let path = storage::commit_temporary(&temporary, directory, &title, extension).await?;
        Ok(DownloadResult::new(
            &path,
            image.len() as u64,
            &info.source_url,
        ))
    }

    /// Cut `start_ms..end_ms` of a saved file into a new file.
    pub async fn clip_file(
        &self,
        source: &Path,
        directory: &Path,
        output: ClipOutput,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<DownloadResult> {
        let length = end_ms
            .checked_sub(start_ms)
            .filter(|ms| *ms > 0)
            .ok_or(PawketError::FormatUnavailable)?;
        let args = [
            "-ss".to_string(),
            seconds(start_ms),
            "-t".to_string(),
            seconds(length),
        ];
        let ending = format!("clip {start_ms}ms-{end_ms}ms");
        let name = storage::with_ending(&stem(source), &ending);
        let encode: Vec<String> = output
            .encode_args()
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        self.make(source, directory, &args, &encode, &name, output.extension())
            .await
    }

    /// Save the picture at `at_ms` of a saved video as a JPEG.
    pub async fn frame_file(
        &self,
        source: &Path,
        directory: &Path,
        at_ms: u64,
    ) -> Result<DownloadResult> {
        self.frame_named(source, directory, at_ms, &stem(source))
            .await
    }

    /// Like `frame_file`, naming the picture after `title` instead of the
    /// video's file.
    pub async fn frame_named(
        &self,
        source: &Path,
        directory: &Path,
        at_ms: u64,
        title: &str,
    ) -> Result<DownloadResult> {
        let seek = ["-ss".to_string(), seconds(at_ms)];
        let encode: Vec<String> = [
            "-map",
            "0:V:0",
            "-frames:v",
            "1",
            "-q:v",
            "2",
            "-c:v",
            "mjpeg",
            "-f",
            "image2",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        let name = storage::with_ending(title, &format!("frame {at_ms}ms"));
        self.make(source, directory, &seek, &encode, &name, "jpg")
            .await
    }

    /// Run FFmpeg from `source` (seeking with `input_args`) to a new file.
    async fn make(
        &self,
        source: &Path,
        directory: &Path,
        input_args: &[String],
        encode_args: &[String],
        name: &str,
        extension: &str,
    ) -> Result<DownloadResult> {
        let (temporary, bytes) = self
            .encode(source, directory, input_args, encode_args)
            .await?;
        let path = storage::commit_temporary(&temporary, directory, name, extension).await?;
        Ok(DownloadResult::new(&path, bytes, ""))
    }

    /// Like `make`, leaving the new file temporary: it goes when dropped.
    pub(crate) async fn encode(
        &self,
        source: &Path,
        directory: &Path,
        input_args: &[String],
        encode_args: &[String],
    ) -> Result<(TempPath, u64)> {
        let mut command = self.reading(source, input_args).await?;
        let (output, temporary) = storage::create_temporary(directory).await?;
        command
            .args(["-map_metadata", "-1", "-map_chapters", "-1"])
            .args(encode_args)
            .args(["-fd", "1", "fd:"])
            .stdout(Stdio::from(output.into_std().await));
        let status = timeout(EDIT_TIMEOUT, command.status())
            .await
            .map_err(|_| PawketError::ConversionFailed)?
            .map_err(|_| PawketError::ConverterUnavailable)?;
        let bytes = tokio::fs::metadata(&temporary).await?.len();
        if !status.success() || bytes == 0 {
            return Err(PawketError::ConversionFailed);
        }
        sniff::require_media(&temporary).await?;
        Ok((temporary, bytes))
    }

    /// FFmpeg reading `source`, with the protection every run here gets: it
    /// receives an opened file, may not use the network or open other files,
    /// and reads only common media containers. The caller adds the output.
    pub(crate) async fn reading(&self, source: &Path, input_args: &[String]) -> Result<Command> {
        let executable = self
            .ffmpeg
            .as_deref()
            .ok_or(PawketError::ConverterUnavailable)?;
        let input = File::open(source).await?.into_std().await;
        let mut command = Command::new(executable);
        command
            .args(["-hide_banner", "-loglevel", "quiet", "-nostdin", "-xerror"])
            .args([
                "-abort_on",
                "empty_output+empty_output_stream",
                "-threads",
                "2",
            ])
            .args([
                "-protocol_whitelist",
                "fd",
                "-format_whitelist",
                INPUT_FORMATS,
            ])
            .args(["-max_pixels", "67108864", "-fd", "0"])
            .args(input_args)
            .args(["-i", "fd:"])
            .stdin(Stdio::from(input))
            .stderr(Stdio::null())
            .kill_on_drop(true);
        Ok(command)
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Milliseconds as FFmpeg seconds, without needless zeros: 1500 is "1.5".
fn seconds(ms: u64) -> String {
    let whole = ms / 1000;
    match ms % 1000 {
        0 => whole.to_string(),
        rest => format!("{whole}.{rest:03}")
            .trim_end_matches('0')
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_are_written_without_needless_zeros() {
        assert_eq!(
            (seconds(0), seconds(1500), seconds(12_050), seconds(7)),
            ("0".into(), "1.5".into(), "12.05".into(), "0.007".into())
        );
    }

    #[test]
    fn sources_keep_their_audio_family_and_video_becomes_mp4() {
        assert_eq!(ClipOutput::for_source(true, "webm"), ClipOutput::Video);
        assert_eq!(
            ClipOutput::for_source(false, "MP3"),
            ClipOutput::Audio(AudioOutput::Mp3)
        );
        assert_eq!(ClipOutput::for_source(false, "flac").extension(), "flac");
        assert_eq!(ClipOutput::for_source(false, "opus").extension(), "m4a");
        assert!(is_audio_extension("M4A") && !is_audio_extension("mp4"));
    }

    fn ffmpeg() -> Option<std::path::PathBuf> {
        [
            "/opt/homebrew/bin/ffmpeg",
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
        ]
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.is_file())
    }

    /// A 4-second 320x240 test video with a tone, made with FFmpeg.
    async fn sample(ffmpeg: &Path, directory: &Path) -> std::path::PathBuf {
        let file = directory.join("sample.mp4");
        let made = Command::new(ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=25:duration=4",
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=duration=4",
                "-shortest",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ])
            .arg(&file)
            .status()
            .await
            .unwrap();
        assert!(made.success());
        file
    }

    #[tokio::test]
    async fn clips_and_frames_are_real_files_with_the_requested_length() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let directory = tempfile::tempdir().unwrap();
        let source = sample(&ffmpeg, directory.path()).await;
        let engine = Engine::new()
            .unwrap()
            .with_ffmpeg(ffmpeg.clone())
            .await
            .unwrap();
        let clip = engine
            .clip_file(&source, directory.path(), ClipOutput::Video, 1000, 2500)
            .await
            .unwrap();
        assert_eq!(clip.filename, "sample-clip-1000ms-2500ms.mp4");
        let facts = engine.measure_file(Path::new(&clip.path)).await.unwrap();
        assert_eq!((facts.width, facts.has_audio), (Some(320), true));
        assert!(
            (1400..=1600).contains(&facts.duration_ms.unwrap()),
            "{facts:?}"
        );
        let sound = engine
            .clip_file(
                &source,
                directory.path(),
                ClipOutput::Audio(AudioOutput::Mp3),
                0,
                2000,
            )
            .await
            .unwrap();
        let facts = engine.measure_file(Path::new(&sound.path)).await.unwrap();
        assert_eq!((facts.width, facts.has_audio), (None, true));
        let frame = engine
            .frame_file(&source, directory.path(), 2000)
            .await
            .unwrap();
        assert_eq!(frame.filename, "sample-frame-2000ms.jpg");
        let head = tokio::fs::read(&frame.path).await.unwrap();
        assert_eq!(sniff::image_extension(&head), Some("jpg"));
        // Past the end there is no picture, so nothing is saved.
        assert!(engine
            .frame_file(&source, directory.path(), 60_000)
            .await
            .is_err());
    }
}
