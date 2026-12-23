//! Saving links for an agent: one at a time or in a batch, within the
//! operator's limits, each ending in a typed artifact or a coded error.

use crate::artifact::{self, Artifact, Derivation};
use crate::policy::{Budget, Policy, Refusal, Reservation};
use crate::ytdlp_update::{self, Updater};
use futures_util::{stream, StreamExt};
use pawket_core::{
    is_audio_extension, ClipOutput, DownloadResult, Engine, FileFacts, MediaFormat, MediaInfo,
    MediaKind, PawketError,
};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    pub(crate) fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }

    pub(crate) fn cancelled() -> Self {
        Self::new("cancelled", "The call was cancelled.")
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
    /// Gets a newer yt-dlp when an old one fails. None when the person chose
    /// the copy to use, or turned updates off.
    pub updater: Option<Arc<Updater>>,
    /// Cancelled once the agent's app has closed its side: nobody waits for
    /// long work any more.
    pub client_left: CancellationToken,
}

impl Agent {
    pub fn new(engine: Engine, output: PathBuf, policy: Policy) -> Self {
        Self {
            engine,
            output,
            policy,
            budget: Budget::default(),
            updater: None,
            client_left: CancellationToken::new(),
        }
    }

    /// The same agent, keeping yt-dlp current with `updater`.
    pub fn with_updater(self, updater: Option<Arc<Updater>>) -> Self {
        Self { updater, ..self }
    }

    /// Do `work`, and do it once more if yt-dlp failed at it and a newer
    /// yt-dlp could be had: sites change, and old copies stop working.
    pub(crate) async fn with_working_ytdlp<T, W>(
        &self,
        work: impl Fn() -> W,
    ) -> Result<T, ToolError>
    where
        W: Future<Output = Result<T, ToolError>>,
    {
        let used = self.engine.ytdlp_version();
        let failures = self.engine.ytdlp_failure_count();
        let error = match work().await {
            Ok(done) => return Ok(done),
            Err(error) => error,
        };
        match &self.updater {
            Some(updater)
                if self.engine.ytdlp_failure_count() > failures
                    && ytdlp_update::replaced(&self.engine, updater, used.as_deref()).await =>
            {
                work().await
            }
            _ => Err(error),
        }
    }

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
        let reservation = self.budget.reserve(&self.policy)?;
        let info = self.inspect(&request.url).await?;
        let format = pick(&info, request.format_id.as_deref(), request.want)?;
        self.keep(&info, format, reservation).await
    }

    /// Save one format of an inspected link to the output folder, in the
    /// place reserved for it, and describe the file.
    pub(crate) async fn keep(
        &self,
        info: &MediaInfo,
        format: &MediaFormat,
        mut reservation: Reservation,
    ) -> Result<Artifact, ToolError> {
        reservation.claim(&self.policy, format.size_bytes)?;
        let progress = reservation.watch();
        let saved = self
            .engine
            .download_format_tracked(info, format, &self.output, &progress)
            .await?;
        reservation.finish(true, progress.written().max(saved.bytes));
        let (sha256, measured) = self.describe_file(&saved).await?;
        Ok(artifact::build(info, format, saved, sha256, measured))
    }

    /// Save the picture the site shows for a link.
    pub async fn thumbnail(&self, url: &str) -> Result<Artifact, ToolError> {
        self.policy.check_site(url)?;
        let reservation = self.budget.reserve(&self.policy)?;
        let info = self.inspect(url).await?;
        if info.thumbnail_url.is_none() {
            return Err(ToolError::new(
                "no_thumbnail",
                "This link has no picture of its own. Save the video, then use pawket_frame.",
            ));
        }
        let saved = self.engine.save_thumbnail(&info, &self.output).await?;
        reservation.finish(true, saved.bytes);
        let (sha256, measured) = self.describe_file(&saved).await?;
        Ok(artifact::build_thumbnail(&info, saved, sha256, measured))
    }

    /// Cut part of a saved video or sound file into a new file.
    pub async fn clip(
        &self,
        file: &str,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<Artifact, ToolError> {
        if end_ms <= start_ms {
            return Err(ToolError::new(
                "invalid_request",
                "end_ms must be after start_ms.",
            ));
        }
        check_time(end_ms)?;
        let source = self.resolve_file(file)?;
        let reservation = self.budget.reserve(&self.policy)?;
        let facts = self.source_facts(&source).await;
        if facts.is_image {
            return Err(ToolError::new(
                "invalid_request",
                "A picture has no length to clip.",
            ));
        }
        let end_ms = match facts.duration_ms {
            Some(duration) if start_ms >= duration => {
                return Err(past_the_end(start_ms, duration));
            }
            Some(duration) => end_ms.min(duration),
            None => end_ms,
        };
        let output = ClipOutput::for_source(facts.has_picture, &extension_of(&source));
        let kind = match output {
            ClipOutput::Video => MediaKind::Video,
            ClipOutput::Audio(_) => MediaKind::Audio,
        };
        let made = self
            .engine
            .clip_file(&source, &self.output, output, start_ms, end_ms)
            .await;
        let derived = Derivation {
            file: file.into(),
            start_ms: Some(start_ms),
            end_ms: Some(end_ms),
            at_ms: None,
        };
        self.finish_made(reservation, made, kind, derived).await
    }

    /// Save the picture at one moment of a saved video as a JPEG.
    pub async fn frame(&self, file: &str, at_ms: u64) -> Result<Artifact, ToolError> {
        check_time(at_ms)?;
        let source = self.resolve_file(file)?;
        let reservation = self.budget.reserve(&self.policy)?;
        let facts = self.source_facts(&source).await;
        if !facts.has_picture || facts.is_image {
            return Err(ToolError::new(
                "invalid_request",
                "Only a saved video has frames to take.",
            ));
        }
        if let Some(duration) = facts.duration_ms.filter(|duration| at_ms >= *duration) {
            return Err(past_the_end(at_ms, duration));
        }
        let made = self.engine.frame_file(&source, &self.output, at_ms).await;
        let derived = Derivation {
            file: file.into(),
            start_ms: None,
            end_ms: None,
            at_ms: Some(at_ms),
        };
        self.finish_made(reservation, made, MediaKind::Image, derived)
            .await
    }

    async fn finish_made(
        &self,
        reservation: Reservation,
        made: Result<DownloadResult, PawketError>,
        kind: MediaKind,
        derived: Derivation,
    ) -> Result<Artifact, ToolError> {
        let saved = made?;
        // A new file counts against the megabytes too: clips can be large.
        reservation.finish(true, saved.bytes);
        let (sha256, measured) = self.describe_file(&saved).await?;
        Ok(artifact::build_derived(
            saved, sha256, measured, kind, derived,
        ))
    }

    async fn describe_file(
        &self,
        saved: &DownloadResult,
    ) -> Result<(String, Option<FileFacts>), ToolError> {
        let path = Path::new(&saved.path);
        let sha256 = artifact::sha256_file(path).await.map_err(|error| {
            ToolError::new(
                "storage_error",
                format!(
                    "Saved {}, but couldn't read it back to describe it: {error}",
                    saved.filename
                ),
            )
        })?;
        Ok((sha256, self.engine.measure_file(path).await))
    }

    /// What a saved file holds, measured when possible and otherwise guessed
    /// from its extension.
    async fn source_facts(&self, source: &Path) -> SourceFacts {
        let extension = extension_of(source);
        let still = matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif");
        match self.engine.measure_file(source).await {
            Some(facts) => SourceFacts {
                has_picture: facts.width.is_some(),
                // A missing length doesn't make a picture: recordings often
                // have none. The codec says what it is.
                is_image: still
                    || facts
                        .video_codec
                        .as_deref()
                        .is_some_and(|codec| IMAGE_CODECS.contains(&codec)),
                duration_ms: facts.duration_ms,
            },
            None => SourceFacts {
                has_picture: !is_audio_extension(&extension),
                is_image: still,
                duration_ms: None,
            },
        }
    }

    /// A file in the output folder, by its name alone. Paths, hidden files
    /// and links that lead outside the folder are refused.
    pub fn resolve_file(&self, name: &str) -> Result<PathBuf, ToolError> {
        let refuse = || {
            ToolError::new(
                "file_not_found",
                format!(
                    "There is no saved file named {name:?}. Use a filename from a saved artifact."
                ),
            )
        };
        if !is_plain_name(name) {
            return Err(refuse());
        }
        let path = self
            .output
            .join(name)
            .canonicalize()
            .map_err(|_| refuse())?;
        let inside = path.parent() == Some(self.output.as_path());
        // A link inside the folder must not lead to a hidden or partial file.
        let visible = path
            .file_name()
            .and_then(|real| real.to_str())
            .is_some_and(is_plain_name);
        if inside && visible && path.is_file() {
            Ok(path)
        } else {
            Err(refuse())
        }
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

/// Codecs of still pictures, as ffprobe names them.
const IMAGE_CODECS: [&str; 6] = ["mjpeg", "png", "gif", "webp", "bmp", "tiff"];
/// No saved media is this long: a week, in milliseconds.
const MAX_TIME_MS: u64 = 7 * 24 * 3600 * 1000;
/// Names Windows reserves for devices, with or without an extension.
const WINDOWS_DEVICES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A plain, visible file name that means the same on every system.
fn is_plain_name(name: &str) -> bool {
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', '\0', ':'])
        && !WINDOWS_DEVICES.contains(&device.as_str())
        && Path::new(name).file_name().is_some_and(|only| only == name)
}

fn check_time(ms: u64) -> Result<(), ToolError> {
    if ms > MAX_TIME_MS {
        return Err(ToolError::new(
            "invalid_request",
            format!("{ms} ms is longer than any saved file can be."),
        ));
    }
    Ok(())
}

struct SourceFacts {
    has_picture: bool,
    is_image: bool,
    duration_ms: Option<u64>,
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn past_the_end(at_ms: u64, duration_ms: u64) -> ToolError {
    ToolError::new(
        "invalid_request",
        format!("The file is {duration_ms} ms long, so {at_ms} ms is past its end."),
    )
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

pub(crate) fn has_sound(format: &MediaFormat) -> bool {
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

    fn agent_in(directory: &Path, policy: Policy) -> Agent {
        let output = directory.canonicalize().unwrap();
        Agent::new(Engine::new().unwrap(), output, policy)
    }

    #[test]
    fn only_plain_names_of_files_in_the_folder_resolve() {
        let folder = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("clip.mp4"), b"x").unwrap();
        std::fs::write(folder.path().join(".pawket-part-1"), b"x").unwrap();
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        std::fs::write(outside.path().join("secret.mp4"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            outside.path().join("secret.mp4"),
            folder.path().join("link.mp4"),
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            folder.path().join(".pawket-part-1"),
            folder.path().join("hidden.mp4"),
        )
        .unwrap();
        let agent = agent_in(folder.path(), Policy::default());
        assert!(agent
            .resolve_file("clip.mp4")
            .unwrap()
            .ends_with("clip.mp4"));
        for refused in [
            "",
            ".",
            "..",
            "../secret.mp4",
            "sub",
            "sub/clip.mp4",
            ".pawket-part-1",
            "missing.mp4",
            "link.mp4",
            "clip.mp4:stream",
            "CON",
            "con.mp4",
            "Lpt1.txt",
            "clip.mp4.",
            "clip.mp4 ",
            "hidden.mp4",
            "/etc/passwd",
            "clip.mp4\0",
            "..\\clip.mp4",
        ] {
            let error = agent.resolve_file(refused).unwrap_err();
            assert_eq!(error.code, "file_not_found", "{refused:?}");
        }
        let absolute = outside.path().join("secret.mp4");
        assert!(agent.resolve_file(absolute.to_str().unwrap()).is_err());
    }

    #[tokio::test]
    async fn edits_check_their_request_and_the_policy_before_working() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("clip.mp4"), b"x").unwrap();
        let agent = agent_in(folder.path(), Policy::default());
        assert_eq!(
            agent.clip("clip.mp4", 5000, 5000).await.unwrap_err().code,
            "invalid_request"
        );
        assert_eq!(
            agent.clip("../x.mp4", 0, 1000).await.unwrap_err().code,
            "file_not_found"
        );
        let too_long = agent.clip("clip.mp4", 0, u64::MAX).await.unwrap_err();
        assert_eq!(too_long.code, "invalid_request");
        let too_late = agent.frame("clip.mp4", u64::MAX).await.unwrap_err();
        assert_eq!(too_late.code, "invalid_request");
        let read_only = agent_in(
            folder.path(),
            Policy::new(&[], true, None, None, None).unwrap(),
        );
        assert_eq!(
            read_only.clip("clip.mp4", 0, 1000).await.unwrap_err().code,
            "read_only"
        );
        assert_eq!(
            read_only.frame("clip.mp4", 0).await.unwrap_err().code,
            "read_only"
        );
        assert_eq!(
            read_only
                .thumbnail("https://example.com/a")
                .await
                .unwrap_err()
                .code,
            "read_only"
        );
        let sites = agent_in(
            folder.path(),
            Policy::new(&["x.com".into()], false, None, None, None).unwrap(),
        );
        assert_eq!(
            sites
                .thumbnail("https://example.com/a")
                .await
                .unwrap_err()
                .code,
            "site_not_allowed"
        );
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

#[cfg(test)]
mod recording_tests {
    use super::*;
    use std::process::Stdio;

    /// A WebM written to a pipe, as browser recorders make them: it has no
    /// stated length.
    async fn recording(ffmpeg: &Path, folder: &Path) -> PathBuf {
        let path = folder.join("recording.webm");
        let output = std::fs::File::create(&path).unwrap();
        let made = tokio::process::Command::new(ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=10:duration=3",
            ])
            .args(["-c:v", "libvpx-vp9", "-f", "webm", "-"])
            .stdout(Stdio::from(output))
            .status()
            .await
            .unwrap();
        assert!(made.success());
        path
    }

    #[tokio::test]
    async fn a_recording_without_a_stated_length_is_still_a_video() {
        let Some(ffmpeg) = ["/opt/homebrew/bin/ffmpeg", "/usr/bin/ffmpeg"]
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
        else {
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        recording(&ffmpeg, folder.path()).await;
        let engine = Engine::new().unwrap().with_ffmpeg(ffmpeg).await.unwrap();
        let output = folder.path().canonicalize().unwrap();
        let agent = Agent::new(engine, output, Policy::default());
        let facts = agent
            .engine
            .measure_file(&agent.output.join("recording.webm"))
            .await
            .unwrap();
        assert_eq!(
            facts.duration_ms, None,
            "the sample should have no stated length"
        );
        let frame = agent.frame("recording.webm", 1000).await.unwrap();
        assert_eq!(frame.kind, MediaKind::Image);
        let clip = agent.clip("recording.webm", 0, 2000).await.unwrap();
        assert_eq!(
            (clip.kind, clip.extension.as_str()),
            (MediaKind::Video, "mp4")
        );
    }
}
