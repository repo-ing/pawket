//! One media engine shared by Pawket's CLI, HTTP API, and MCP server.
//!
//! Supports public HTTPS media, HTML media and public X posts. The default
//! saves source bytes, with explicit conversions if a local encoder is enabled.

mod captions;
mod choice;
mod convert;
mod edit;
pub mod episode;
mod facts;
#[cfg(any(test, feature = "bench-fixtures"))]
mod fixture;
mod hls;
mod network;
mod parse;
mod providers;
mod routed;
mod routing;
mod scenes;
mod sniff;
mod speech;
mod storage;
mod subtitle;
mod tags;
#[cfg(test)]
mod testserver;
mod transfer;
mod x;
mod youtube;
mod ytdlp;

pub use captions::{choose_caption, CaptionTrack, Segment, Transcript};
pub use choice::{easy_format, AudioFormat, Choice};
pub use edit::{is_audio_extension, AudioOutput, ClipOutput};
pub use facts::FileFacts;
pub use routing::{Route, RouteReport, RouteStanding, RouteSummary};
pub use scenes::{Scenes, SCENE_GAP_MS};
pub use speech::Speech;
pub use storage::{save_document, temporary_folder, Locked};
pub use subtitle::{MAX_SEGMENTS, MAX_TRANSCRIPT_BYTES};
pub use ytdlp::CookieSource;

use reqwest::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use url::Url;

pub const MAX_HTML_BYTES: u64 = 2 * 1024 * 1024;
/// The `download` selection for a quick 128 kbps MP3 of any supported link.
pub const QUICK_MP3: &str = "mp3";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    #[default]
    Video,
    Audio,
    Image,
}

/// A source file or an explicit conversion of a source file.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MediaFormat {
    pub id: String,
    pub url: String,
    pub extension: String,
    pub mime_type: String,
    pub kind: MediaKind,
    pub size_bytes: Option<u64>,
    /// Short human-readable description, e.g. "1280×720 · 2.2 Mbps".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Bits per second as reported by the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// `Some(false)` when the source states the file has no audio track
    /// (video-only). `None` means the source does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_audio: Option<bool>,
    /// Which media item of a multi-item post this file belongs to (1-based).
    /// Formats sharing an `item` are alternative qualities of the same media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversion: Option<Conversion>,
    /// Additional clear audio track when joining a YouTube MP4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_source_url: Option<String>,
    /// What this format is, for pickers: video or audio, quality, sound and
    /// audio format. Filled in for every format `Engine::inspect` returns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<Choice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Conversion {
    Mp3,
    /// H.264/AAC MP4 that plays in every common player.
    Mp4,
    Wav,
    Flac,
    Opus,
    /// The video track alone, copied without re-encoding.
    Mute,
}

/// A stream the source offers that this version cannot save, reported so
/// clients can explain it instead of silently hiding it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsupportedStream {
    /// Stream type, e.g. "hls".
    pub kind: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MediaInfo {
    pub source_url: String,
    pub title: String,
    pub formats: Vec<MediaFormat>,
    /// Provider that produced this result: `direct_https`, `html_media`, `x`
    /// or `hls`.
    #[serde(default)]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported: Vec<UnsupportedStream>,
    /// The picture the site shows for this media, when it offers one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    /// Caption tracks the site publishes, for pawket_transcript.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captions: Vec<CaptionTrack>,
}

/// Shared byte counters for one transfer. Cheap to read from another task.
#[derive(Debug, Default)]
pub struct Progress {
    written: AtomicU64,
    /// Zero means the source did not state a size.
    total: AtomicU64,
}

impl Progress {
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    /// The full size, when the source stated one.
    pub fn total(&self) -> Option<u64> {
        Some(self.total.load(Ordering::Relaxed)).filter(|total| *total > 0)
    }

    fn set_written(&self, bytes: u64) {
        self.written.store(bytes, Ordering::Relaxed);
    }

    fn set_total(&self, bytes: Option<u64>) {
        self.total.store(bytes.unwrap_or(0), Ordering::Relaxed);
    }
}

/// Providers this build implements, in the order they are tried.
pub const PROVIDERS: [&str; 5] = ["direct_https", "html_media", "x", "hls", "soundcloud"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadResult {
    pub filename: String,
    pub path: String,
    pub bytes: u64,
    pub source_url: String,
    /// Something about how the file was saved that is worth telling the
    /// person, e.g. that yt-dlp saved a stream Pawket's own engine couldn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Error)]
pub enum PawketError {
    #[error("That link doesn’t look right. Use a full link starting with https://")]
    InvalidUrl,
    #[error("Pawket only saves from public websites, so it can’t open that link.")]
    BlockedAddress,
    #[error(
        "This network needs a proxy, which Pawket doesn’t support yet. Try a different network."
    )]
    ProxyUnsupported,
    #[error("Couldn’t reach that site. Check the link and your connection. ({0})")]
    Network(String),
    #[error("That site answered with an error ({0}). The link may be wrong or private.")]
    Http(u16),
    #[error("That link redirects too many times to follow.")]
    RedirectLimit,
    #[error("No files found on that page. Try a direct link to the video, audio or image.")]
    Unsupported,
    #[error("That file is no longer listed. Find the link’s files again and pick one.")]
    FormatUnavailable,
    #[error("That’s too big for Pawket. The limit here is {} MB.", .limit / (1024 * 1024))]
    TooLarge { limit: u64 },
    #[error("That link didn’t return a video, audio or image file.")]
    NotMedia,
    #[error("This needs FFmpeg, which isn’t on this computer or didn’t work. {}, then start Pawket again.", providers::GET_FFMPEG)]
    ConverterUnavailable,
    #[error("Couldn’t convert this file. Check that the source has the required tracks and try saving the original.")]
    ConversionFailed,
    #[error("{}", providers::unsupported_words(.0))]
    UnsupportedProvider(&'static str),
    #[error("That site is asking us to slow down. Wait a minute and try again.")]
    RateLimited,
    #[error("{0}")]
    SourceUnavailable(String),
    #[error("Couldn’t save the file: {0}")]
    Storage(String),
    #[error("The configured yt-dlp didn’t run. Check the --yt-dlp path and try again.")]
    BackendUnavailable,
    #[error("Login cookies aren’t set up: {0}")]
    CookiesUnavailable(String),
    #[error("Speech can’t be transcribed: {0}")]
    SpeechUnavailable(String),
    #[error("Couldn’t transcribe the speech: {0}")]
    SpeechFailed(String),
}

impl PawketError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid_url",
            Self::BlockedAddress => "blocked_address",
            Self::ProxyUnsupported => "proxy_unsupported",
            Self::Network(_) => "network_error",
            Self::Http(_) => "http_error",
            Self::RedirectLimit => "redirect_limit",
            Self::Unsupported => "unsupported_source",
            Self::FormatUnavailable => "format_unavailable",
            Self::TooLarge { .. } => "too_large",
            Self::NotMedia => "not_media",
            Self::ConverterUnavailable => "converter_unavailable",
            Self::ConversionFailed => "conversion_failed",
            Self::UnsupportedProvider(_) => "unsupported_provider",
            Self::RateLimited => "rate_limited",
            Self::SourceUnavailable(_) => "source_unavailable",
            Self::Storage(_) => "storage_error",
            Self::BackendUnavailable => "backend_unavailable",
            Self::CookiesUnavailable(_) => "cookies_unavailable",
            Self::SpeechUnavailable(_) => "speech_unavailable",
            Self::SpeechFailed(_) => "speech_failed",
        }
    }
}

impl From<std::io::Error> for PawketError {
    fn from(error: std::io::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

impl From<reqwest::Error> for PawketError {
    fn from(error: reqwest::Error) -> Self {
        // Omit request URLs because query strings can contain signed tokens.
        Self::Network(error.without_url().to_string())
    }
}

pub type Result<T> = std::result::Result<T, PawketError>;

#[derive(Clone, Debug)]
pub struct Engine {
    ffmpeg: Option<PathBuf>,
    encoders: convert::Encoders,
    youtube_preview: bool,
    ytdlp: ytdlp::Slot,
    routes: routing::Memory,
    whisper: Option<speech::Whisper>,
}

impl Engine {
    pub fn new() -> Result<Self> {
        Ok(Self {
            ffmpeg: None,
            encoders: convert::Encoders::default(),
            youtube_preview: false,
            ytdlp: ytdlp::Slot::default(),
            routes: routing::Memory::default(),
            whisper: None,
        })
    }

    /// Keep what the engine learns about routes in this JSON file, so it
    /// survives restarts. Without it, learning lasts until the process exits.
    pub async fn with_route_memory(mut self, path: PathBuf) -> Self {
        self.routes = routing::Memory::load(path).await;
        self
    }

    /// Which routes the engine prefers for each site on this network.
    pub fn route_summary(&self) -> RouteSummary {
        self.routes.summary()
    }

    pub async fn with_ffmpeg(mut self, executable: PathBuf) -> Result<Self> {
        let (executable, encoders) = convert::check_executable(executable).await?;
        self.ffmpeg = Some(executable);
        self.encoders = encoders;
        Ok(self)
    }

    /// Use an FFmpeg that an earlier `with_ffmpeg` check accepted, without
    /// starting it again; `opus` is whether that check found libopus. The
    /// caller vouches that the file is unchanged since that check. If it no
    /// longer works, the first conversion reports the error.
    pub async fn with_ffmpeg_known(mut self, executable: PathBuf, opus: bool) -> Result<Self> {
        let executable = tokio::fs::canonicalize(executable)
            .await
            .map_err(|_| PawketError::ConverterUnavailable)?;
        self.ffmpeg = Some(executable);
        self.encoders = convert::Encoders { opus };
        Ok(self)
    }

    /// The configured FFmpeg executable, when one is configured.
    pub fn ffmpeg_executable(&self) -> Option<PathBuf> {
        self.ffmpeg.clone()
    }

    pub fn can_convert(&self) -> bool {
        self.ffmpeg.is_some()
    }

    pub fn with_youtube_preview(mut self, enabled: bool) -> Self {
        self.youtube_preview = enabled;
        self
    }

    pub fn youtube_preview_enabled(&self) -> bool {
        self.youtube_preview
    }

    /// Use a local yt-dlp executable for sites, streams and playlists the
    /// built-in providers do not cover.
    pub async fn with_ytdlp(mut self, executable: PathBuf) -> Result<Self> {
        let backend = ytdlp::check_executable(executable).await?;
        self.ytdlp = self.ytdlp.detached(Some(backend));
        Ok(self)
    }

    /// Use a local yt-dlp whose version an earlier check found, without
    /// running it again. The caller vouches that the file is unchanged since
    /// that check; if it no longer runs, the first run reports the error.
    pub async fn with_ytdlp_known(mut self, executable: PathBuf, version: String) -> Result<Self> {
        let backend = ytdlp::known_executable(executable, version).await?;
        self.ytdlp = self.ytdlp.detached(Some(backend));
        Ok(self)
    }

    /// Switch every clone of this engine to another yt-dlp executable, for
    /// example a newer copy the updater installed. Runs already started
    /// keep the old one; logins carry over. On error nothing changes.
    /// Returns the new version.
    pub async fn replace_ytdlp(&self, executable: PathBuf) -> Result<String> {
        let backend = ytdlp::check_executable(executable).await?;
        let version = backend.version().to_string();
        self.ytdlp.replace(backend);
        Ok(version)
    }

    /// The configured yt-dlp executable, when one is configured.
    pub fn ytdlp_executable(&self) -> Option<PathBuf> {
        self.ytdlp
            .get()
            .map(|backend| backend.executable().to_path_buf())
    }

    /// Wakes once after one or more yt-dlp runs exit with an error, for
    /// example so the application can look for a newer yt-dlp.
    pub fn ytdlp_failures(&self) -> std::sync::Arc<tokio::sync::Notify> {
        self.ytdlp.failures()
    }

    /// How many yt-dlp runs have exited with an error so far, so the
    /// application can tell whether yt-dlp is what failed.
    pub fn ytdlp_failure_count(&self) -> u64 {
        self.ytdlp.failure_count()
    }

    /// Sign yt-dlp runs in with a browser session or cookies file, so
    /// private, members-only and login-gated media can be saved.
    pub fn with_cookies(mut self, source: CookieSource) -> Result<Self> {
        let backend = self.ytdlp.get().ok_or_else(|| {
            PawketError::CookiesUnavailable("logins need the yt-dlp backend (--yt-dlp).".into())
        })?;
        self.ytdlp = self.ytdlp.detached(Some(backend.with_cookies(source)));
        Ok(self)
    }

    /// Which login source is configured: a browser name or "file".
    pub fn cookies_kind(&self) -> Option<String> {
        self.ytdlp
            .get()
            .as_ref()
            .and_then(ytdlp::Backend::cookies)
            .map(CookieSource::kind)
    }

    /// Version of the configured yt-dlp, when one is configured.
    pub fn ytdlp_version(&self) -> Option<String> {
        self.ytdlp
            .get()
            .map(|backend| backend.version().to_string())
    }

    pub async fn warm_audio(&self) {
        if let Some(backend) = self.ytdlp.get() {
            backend.warm_audio().await;
        }
    }

    /// Begins on a YouTube link that is being looked up, so that a save
    /// chosen from it has less to wait for. Other links are left alone.
    pub fn read_ahead(&self, input: &str) {
        let id = Url::parse(input.trim())
            .ok()
            .and_then(|url| youtube::video_id(&url));
        if let (Some(backend), Some(id)) = (self.ytdlp.get(), id) {
            backend.read_ahead(&id);
        }
    }

    pub async fn mp3_selection(&self, input: &str) -> Result<(MediaInfo, MediaFormat)> {
        self.audio_selection(input, false).await
    }

    /// Resolve an audio shortcut. For individual YouTube videos
    /// the downloader can discover the title and audio in one invocation.
    pub async fn audio_selection(
        &self,
        input: &str,
        original: bool,
    ) -> Result<(MediaInfo, MediaFormat)> {
        let source = network::validate_url(input)?;
        if !original && !self.can_convert() {
            // A site that also needs yt-dlp says so now, rather than after
            // FFmpeg is installed.
            let site = providers::needs_ytdlp(&source)
                .filter(|_| self.ytdlp.get().is_none() && !self.youtube_preview);
            return Err(site.map_or(
                PawketError::ConverterUnavailable,
                PawketError::UnsupportedProvider,
            ));
        }
        if self.ytdlp.get().is_some() && youtube::video_id(&source).is_some() {
            let base = MediaFormat {
                url: source.to_string(),
                kind: MediaKind::Audio,
                ..Default::default()
            };
            let format = if original {
                MediaFormat {
                    id: "ytdlp-quick-original".into(),
                    label: Some("Original audio".into()),
                    ..base
                }
            } else {
                MediaFormat {
                    id: "ytdlp-quick-mp3".into(),
                    conversion: Some(Conversion::Mp3),
                    label: Some("MP3 · 128 kbps".into()),
                    bitrate: Some(128000),
                    extension: "mp3".into(),
                    mime_type: "audio/mpeg".into(),
                    ..base
                }
            };
            let info = MediaInfo {
                source_url: source.to_string(),
                title: "YouTube audio".into(),
                provider: ytdlp::PROVIDER.into(),
                formats: vec![format.clone()],
                unsupported: vec![],
                thumbnail_url: None,
                captions: Vec::new(),
            };
            return Ok((info, format));
        }
        let info = self.inspect(input).await?;
        let mut format = info
            .formats
            .iter()
            .find(|f| {
                if original {
                    f.kind == MediaKind::Audio && f.conversion.is_none()
                } else {
                    f.conversion == Some(Conversion::Mp3) && f.bitrate == Some(128000)
                }
            })
            .ok_or(PawketError::FormatUnavailable)?
            .clone();
        if !original && info.provider != ytdlp::PROVIDER {
            let quick = if hls::is_provider(&info.provider) {
                hls::QUICK_MP3
            } else {
                "quick-mp3"
            };
            format.id = quick.into();
        }
        Ok((info, format))
    }

    /// Inspect a public HTTPS media file or an HTML page containing media.
    pub async fn inspect(&self, input: &str) -> Result<MediaInfo> {
        let mut info = self.inspect_originals(input).await?;
        // yt-dlp and HLS results already list their own conversions.
        let listed = info.provider == ytdlp::PROVIDER || hls::is_provider(&info.provider);
        if self.can_convert() && !listed {
            convert::add_formats(&mut info, self.encoders);
        }
        for format in info.formats.iter_mut().filter(|f| f.choice.is_none()) {
            format.choice = Some(choice::infer(format, &info.provider));
        }
        Ok(info)
    }

    pub(crate) fn abilities(&self) -> ytdlp::Abilities {
        ytdlp::Abilities {
            merge: self.can_convert(),
            opus: self.can_convert() && self.encoders.opus,
        }
    }

    /// Optional encoders found in the configured FFmpeg, e.g. `["opus"]`.
    pub fn optional_encoders(&self) -> Vec<&'static str> {
        self.encoders.opus.then_some("opus").into_iter().collect()
    }

    async fn inspect_originals(&self, input: &str) -> Result<MediaInfo> {
        let source = network::validate_url(input)?;
        let stream = hls::Origin::of(&source).filter(|_| self.hls_obstacle().is_none());
        if let Some(origin) = stream {
            match self.inspect_stream(&origin).await {
                Err(error) if hls::falls_back(&error) => {}
                answer => return answer,
            }
        }
        if let Some(backend) = self.ytdlp.get() {
            return self.inspect_routed(source, &backend).await;
        }
        // Without yt-dlp each link has one route; there is nothing to learn.
        match x::post_id(&source) {
            Some(post_id) => x::inspect(&source, &post_id).await,
            None => self.inspect_native(source).await,
        }
    }

    pub(crate) async fn inspect_native(&self, source: Url) -> Result<MediaInfo> {
        if self.youtube_preview {
            if let Some(video_id) = youtube::video_id(&source) {
                return youtube::inspect(&source, &video_id, self.can_convert()).await;
            }
        }
        if let Some(name) = providers::unsupported_provider(&source) {
            return Err(PawketError::UnsupportedProvider(name));
        }
        let (final_url, response) = network::fetch(source.clone()).await?;
        let mime = normalized_mime(&response);
        if hls::is_mime(&mime) && self.can_convert() {
            return self.inspect_stream(&hls::Origin::Playlist(source)).await;
        }
        let length = response.content_length();
        if let Some(format) = parse::direct_format(&final_url, &mime, length) {
            return Ok(MediaInfo {
                source_url: final_url.to_string(),
                title: parse::title_from_url(&final_url),
                formats: vec![format],
                provider: "direct_https".into(),
                unsupported: Vec::new(),
                thumbnail_url: None,
                captions: Vec::new(),
            });
        }
        if mime != "text/html" && mime != "application/xhtml+xml" {
            return Err(PawketError::Unsupported);
        }
        let data = network::read_limited(response, MAX_HTML_BYTES).await?;
        parse::parse_html(&final_url, &String::from_utf8_lossy(&data))
    }

    /// Whether saved files can be measured: there is an ffprobe beside the
    /// configured FFmpeg.
    pub fn can_measure_files(&self) -> bool {
        self.ffmpeg
            .as_deref()
            .and_then(facts::ffprobe_beside)
            .is_some()
    }

    /// Measure a saved file's length, picture and tracks. None without an
    /// ffprobe, or when it can't read the file.
    pub async fn measure_file(&self, path: &Path) -> Option<FileFacts> {
        let ffprobe = facts::ffprobe_beside(self.ffmpeg.as_deref()?)?;
        facts::measure(&ffprobe, path).await
    }

    /// Download an inspected format, converting only when explicitly selected.
    /// Files are streamed and committed without replacing existing files.
    ///
    /// `selection` is a format ID from `inspect`, or [`QUICK_MP3`] for the
    /// 128 kbps MP3 the app's Save MP3 button makes. A yt-dlp ID that spells
    /// out its selection, such as `ytdlp-1080p`, goes straight to yt-dlp
    /// without listing the link's formats first.
    pub async fn download(
        &self,
        input: &str,
        directory: &Path,
        selection: Option<&str>,
    ) -> Result<DownloadResult> {
        if let Some(saved) = self.save_link(input, directory, selection).await? {
            return Ok(saved);
        }
        if selection == Some(QUICK_MP3) {
            let (info, format) = self.mp3_selection(input).await?;
            return self.download_format(&info, &format, directory).await;
        }
        // Some saves need nothing a look-up would tell, so yt-dlp finds the
        // link's streams as it saves instead of reading the link twice.
        let shortcut = match selection {
            None => self.quick_video(input)?,
            Some(id) => self.ytdlp_selection(input, id)?,
        };
        if let Some((info, format)) = shortcut {
            return self.download_format(&info, &format, directory).await;
        }
        let info = self.inspect(input).await?;
        let format = match selection {
            Some(id) => info.formats.iter().find(|format| format.id == id),
            None => info.formats.first(),
        }
        .ok_or(PawketError::FormatUnavailable)?;
        self.download_format(&info, format, directory).await
    }

    /// With no format chosen, a YouTube video needn't be looked up first:
    /// yt-dlp finds it and its best format in one run, as the look-up's first
    /// offer would. Saves the look-up's time, about 0.7 s.
    fn quick_video(&self, input: &str) -> Result<Option<(MediaInfo, MediaFormat)>> {
        let source = network::validate_url(input)?;
        if self.ytdlp.get().is_none() || youtube::video_id(&source).is_none() {
            return Ok(None);
        }
        let format = MediaFormat {
            id: ytdlp::QUICK_VIDEO.into(),
            url: source.to_string(),
            kind: MediaKind::Video,
            label: Some("Best video".into()),
            extension: "mp4".into(),
            mime_type: "video/mp4".into(),
            ..Default::default()
        };
        let info = MediaInfo {
            source_url: source.to_string(),
            title: "YouTube video".into(),
            provider: ytdlp::PROVIDER.into(),
            formats: vec![format.clone()],
            unsupported: vec![],
            thumbnail_url: None,
            captions: Vec::new(),
        };
        Ok(Some((info, format)))
    }

    /// A save of yt-dlp format `id` without a look-up first, when `id`
    /// spells out its own selection and yt-dlp is configured. yt-dlp then
    /// reads the link once, as it saves, instead of once to list formats
    /// and again to save. The empty title marks the skipped look-up: yt-dlp
    /// refuses a live stream, and its file name supplies the title.
    fn ytdlp_selection(&self, input: &str, id: &str) -> Result<Option<(MediaInfo, MediaFormat)>> {
        if self.ytdlp.get().is_none() || !ytdlp::names_selection(id, self.can_convert()) {
            return Ok(None);
        }
        let source = network::validate_url(input)?;
        let format = MediaFormat {
            id: id.into(),
            url: source.to_string(),
            ..Default::default()
        };
        let info = MediaInfo {
            source_url: source.to_string(),
            provider: ytdlp::PROVIDER.into(),
            formats: vec![format.clone()],
            ..Default::default()
        };
        Ok(Some((info, format)))
    }

    /// Download a previously inspected format. The URL and destination are
    /// revalidated; callers cannot use this method to bypass network checks.
    pub async fn download_format(
        &self,
        info: &MediaInfo,
        format: &MediaFormat,
        directory: &Path,
    ) -> Result<DownloadResult> {
        self.download_format_tracked(info, format, directory, &Progress::default())
            .await
    }

    /// Like `download_format`, and reports bytes written to `progress` as
    /// they arrive so another task can show how far along the transfer is.
    pub async fn download_format_tracked(
        &self,
        info: &MediaInfo,
        format: &MediaFormat,
        directory: &Path,
        progress: &Progress,
    ) -> Result<DownloadResult> {
        let ours = hls::is_provider(&info.provider);
        if ours || info.provider == ytdlp::PROVIDER {
            let link = network::validate_url(&format.url)?;
            // A playlist whose link doesn't say so was found by its answer.
            let origin =
                hls::Origin::of(&link).or_else(|| ours.then_some(hls::Origin::Playlist(link)));
            if let Some(origin) = origin {
                let saved = self
                    .save_stream(origin, &format.id, &info.title, directory, progress)
                    .await?;
                match saved {
                    Some(saved) => return Ok(saved),
                    None if ours => return Err(PawketError::NotMedia),
                    None => {}
                }
            }
        }
        if info.provider == ytdlp::PROVIDER {
            let backend = self.ytdlp.get().ok_or(PawketError::FormatUnavailable)?;
            if ytdlp::is_quick_audio(format) && backend.cookies().is_none() {
                return self
                    .save_audio_routed(&backend, info, format, directory, progress)
                    .await;
            }
            return ytdlp::download_with_options(
                &backend,
                self.ffmpeg.as_deref(),
                info,
                format,
                directory,
                progress,
                false,
            )
            .await;
        }
        let separate_audio = match &format.audio_source_url {
            Some(audio)
                if info.provider == "youtube" && format.conversion == Some(Conversion::Mp4) =>
            {
                Some(network::validate_url(audio)?)
            }
            Some(_) => return Err(PawketError::FormatUnavailable),
            None => None,
        };
        let conversion = format
            .conversion
            .map(|output| {
                self.ffmpeg
                    .as_deref()
                    .map(|ffmpeg| (output, ffmpeg))
                    .ok_or(PawketError::ConverterUnavailable)
            })
            .transpose()?;
        let source = network::validate_url(&format.url)?;
        let allowed: fn(&Url) -> bool = if info.provider == "youtube" {
            youtube::media_url_allowed
        } else {
            |_| true
        };
        let connections = network::Connections::shared();
        let fetched = connections.fetch(source, allowed).await?;
        let (final_url, response) = (&fetched.url, &fetched.response);
        if separate_audio.is_none() {
            progress.set_total(response.content_length());
        }
        let mime = normalized_mime(response);
        let actual = parse::direct_format(final_url, &mime, response.content_length())
            .or_else(|| {
                if info.provider == "youtube"
                    && matches!(
                        mime.as_str(),
                        "" | "application/octet-stream" | "binary/octet-stream"
                    )
                {
                    parse::direct_format(final_url, &format.mime_type, response.content_length())
                } else {
                    None
                }
            })
            .ok_or(PawketError::NotMedia)?;
        let job = |already| transfer::Job {
            connections,
            allowed,
            directory,
            progress,
            already,
            plan: &transfer::PLAN,
        };
        let (temp_path, written) = transfer::save(&job(0), fetched).await?;
        let audio_path = if let Some(audio) = separate_audio {
            let fetched = connections.fetch(audio, allowed).await?;
            if !matches!(
                normalized_mime(&fetched.response).as_str(),
                "audio/mp4"
                    | "audio/x-m4a"
                    | ""
                    | "application/octet-stream"
                    | "binary/octet-stream"
            ) {
                return Err(PawketError::NotMedia);
            }
            Some(transfer::save(&job(written), fetched).await?.0)
        } else {
            None
        };

        let (temp_path, extension, bytes) = match conversion {
            Some((output, ffmpeg)) => {
                progress.set_total(None);
                let kbps = format.bitrate.map(|bits| (bits / 1000) as u32);
                let (converted, bytes) = convert::run_with_effort(
                    ffmpeg,
                    &temp_path,
                    audio_path.as_deref(),
                    directory,
                    output,
                    kbps,
                    (format.id == "quick-mp3").then_some(7),
                    &tags::Tags::default(),
                )
                .await?;
                (converted, output.extension(), bytes)
            }
            None => {
                // FFmpeg rejects junk when converting; unconverted files are checked here.
                sniff::require_media(&temp_path).await?;
                (temp_path, actual.extension.as_str(), written)
            }
        };
        let path = storage::commit_temporary(&temp_path, directory, &info.title, extension).await?;
        Ok(DownloadResult::new(&path, bytes, &info.source_url))
    }

    /// What keeps the HLS engine from being used at all, if anything.
    fn hls_obstacle(&self) -> Option<PawketError> {
        let signed_in = self.ytdlp.get().is_some_and(|b| b.cookies().is_some());
        if !self.can_convert() {
            Some(PawketError::ConverterUnavailable)
        } else if signed_in {
            Some(PawketError::CookiesUnavailable(
                "Pawket’s HLS engine doesn’t use them.".into(),
            ))
        } else {
            None
        }
    }

    async fn inspect_stream(&self, origin: &hls::Origin) -> Result<MediaInfo> {
        hls::inspect(origin, network::Connections::shared(), self.abilities()).await
    }

    /// Save a link the HLS engine knows without looking it up first: the save
    /// reads the page or playlists itself. None when the link or the selection isn't
    /// for the HLS engine.
    async fn save_link(
        &self,
        input: &str,
        directory: &Path,
        selection: Option<&str>,
    ) -> Result<Option<DownloadResult>> {
        let link = network::validate_url(input)?;
        let id = match selection {
            None => hls::BEST,
            Some(QUICK_MP3) => hls::QUICK_MP3,
            Some(id) => id,
        };
        match hls::Origin::of(&link) {
            Some(origin) if hls::names_selection(id) && self.can_convert() => {
                self.save_stream(origin, id, "", directory, &Progress::default())
                    .await
            }
            _ => Ok(None),
        }
    }

    /// Save an HLS stream with Pawket's own engine, or with yt-dlp when the
    /// engine can't, which the result's note then says. None when the link
    /// doesn't lead to a stream.
    async fn save_stream(
        &self,
        origin: hls::Origin,
        id: &str,
        title: &str,
        directory: &Path,
        progress: &Progress,
    ) -> Result<Option<DownloadResult>> {
        let source_url = origin.link().to_string();
        let reason = match (self.hls_obstacle(), &self.ffmpeg) {
            (None, Some(ffmpeg)) => {
                let job = hls::Job {
                    connections: network::Connections::shared(),
                    ffmpeg,
                    directory,
                    progress,
                };
                match hls::save(&job, &origin, id, title).await {
                    Ok((path, bytes)) => {
                        return Ok(Some(DownloadResult::new(&path, bytes, &source_url)))
                    }
                    Err(failure) if !failure.found => return Ok(None),
                    Err(failure) if failure.kept || !hls::falls_back(&failure.error) => {
                        return Err(failure.error)
                    }
                    Err(failure) => failure.error,
                }
            }
            (obstacle, _) => obstacle.unwrap_or(PawketError::ConverterUnavailable),
        };
        let Some(backend) = self.ytdlp.get() else {
            return Err(reason);
        };
        let format = MediaFormat {
            id: hls::ytdlp_id(id),
            url: source_url.clone(),
            ..Default::default()
        };
        let info = MediaInfo {
            source_url,
            title: title.into(),
            provider: hls::PROVIDER.into(),
            ..Default::default()
        };
        let ffmpeg = self.ffmpeg.as_deref();
        let saved = ytdlp::download_with_options(
            &backend, ffmpeg, &info, &format, directory, progress, false,
        )
        .await?;
        hls::discard(directory, &origin);
        Ok(Some(DownloadResult {
            note: Some(hls::fallback_note(&reason)),
            ..saved
        }))
    }
}

impl DownloadResult {
    fn new(path: &Path, bytes: u64, source_url: &str) -> Self {
        Self {
            filename: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.to_string_lossy().into_owned(),
            bytes,
            source_url: source_url.into(),
            note: None,
        }
    }
}

fn normalized_mime(response: &reqwest::Response) -> String {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|header| header.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// URL syntax and literal-address validation without an outbound request.
/// DNS names are additionally resolved, validated and pinned before fetching.
pub fn validate_public_url(input: &str) -> Result<Url> {
    network::validate_url(input)
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    async fn with_ytdlp() -> Engine {
        // Any existing file stands in for yt-dlp; nothing here runs it.
        let stand_in = std::env::current_exe().unwrap();
        Engine::new()
            .unwrap()
            .with_ytdlp_known(stand_in, "2026.12.12".into())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_spelled_out_ytdlp_id_skips_the_look_up() {
        let engine = with_ytdlp().await;
        let url = "https://www.youtube.com/watch?v=SkVqJ1SGeL0";
        let (info, format) = engine.ytdlp_selection(url, "ytdlp-1080p").unwrap().unwrap();
        assert_eq!(
            (info.provider.as_str(), info.title.as_str()),
            (ytdlp::PROVIDER, "")
        );
        assert_eq!(
            (format.id.as_str(), format.url.as_str()),
            ("ytdlp-1080p", url)
        );
        // Conversions need FFmpeg, which this engine lacks: list first, as before.
        assert!(engine
            .ytdlp_selection(url, "ytdlp-mp3-128")
            .unwrap()
            .is_none());
        assert!(engine.ytdlp_selection(url, "original").unwrap().is_none());
    }

    #[tokio::test]
    async fn the_short_cut_keeps_the_network_rules_and_needs_yt_dlp() {
        let engine = with_ytdlp().await;
        assert!(matches!(
            engine.ytdlp_selection("https://127.0.0.1/a.mp4", "ytdlp-1080p"),
            Err(PawketError::BlockedAddress)
        ));
        let without = Engine::new().unwrap();
        let url = "https://www.youtube.com/watch?v=SkVqJ1SGeL0";
        assert!(without
            .ytdlp_selection(url, "ytdlp-1080p")
            .unwrap()
            .is_none());
    }
}

#[cfg(test)]
mod progress_tests {
    use super::Progress;

    #[test]
    fn reports_bytes_and_treats_a_missing_size_as_unknown() {
        let progress = Progress::default();
        assert_eq!((progress.written(), progress.total()), (0, None));
        progress.set_total(Some(100));
        progress.set_written(40);
        assert_eq!((progress.written(), progress.total()), (40, Some(100)));
        progress.set_total(None);
        assert_eq!(progress.total(), None);
    }
}
