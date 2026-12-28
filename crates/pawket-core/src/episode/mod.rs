//! Explicit, rights-cleared video acquisition for editing.
//!
//! No browser state, cookies, content keys, URL extractors or fallback sites.
//! Only validated local files reach the codec processes.

mod cache;
mod dash;
mod hls;
mod media;
mod protection;
mod provider;
mod transfer;

use crate::captions::{is_plain_language, main_language};
use provider::Source;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use url::Url;

pub const FORMAT: &str = "pawket.episode/1";
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_SEGMENTS: usize = 16_384;
const MAX_SECONDS: f64 = 14_400.;
const MANIFEST_LIMIT: u64 = 2 * 1024 * 1024;

/// Errors are intentionally closed and do not include URLs or remote diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Check the episode request, action and paths.")]
    Invalid,
    #[error("Confirm permission to access this source.")]
    Permission,
    #[error("Choose an explicit public video or VOD manifest. A watch page is not a file.")]
    Offer,
    #[error(
        "Only same-origin public HTTPS or files within the selected local folder are supported."
    )]
    Blocked,
    #[error("The provider restricted access or asked to slow down.")]
    Restricted,
    #[error("Encrypted or rights-protected media cannot be acquired.")]
    Protected,
    #[error(
        "Choose a complete on-demand presentation. Live and changing playlists are unsupported."
    )]
    Live,
    #[error("Unsupported or malformed media presentation.")]
    Unsupported,
    #[error("The requested language, subtitle or resolution is unavailable.")]
    Selection,
    #[error("Inspect this source again. Its revision changed or is missing.")]
    Changed,
    #[error("The source exceeded the duration, size or segment budget.")]
    Limit,
    #[error("Media integrity checks failed.")]
    Integrity,
    #[error("The selected tracks do not share a supported presentation clock.")]
    Timing,
    #[error("The provider did not honor byte ranges.")]
    RangeIgnored,
    #[error("A transfer failed or was interrupted. Retry with the same cache.")]
    Network,
    #[error("Check available space, the cache and the new destination directory.")]
    Storage,
    #[error("The destination already exists. Choose a new directory.")]
    Exists,
    #[error("This source cache is busy.")]
    Busy,
    #[error("FFmpeg or ffprobe is unavailable, or the selected streams could not be decoded.")]
    Codec,
    #[error("The acquisition timed out.")]
    Timeout,
    #[error("The acquisition was cancelled. Retry with the same cache to resume.")]
    Cancelled,
}
impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Permission => "permission",
            Self::Offer => "offer_required",
            Self::Blocked => "blocked",
            Self::Restricted => "restricted",
            Self::Protected => "protected",
            Self::Live => "live",
            Self::Unsupported => "unsupported",
            Self::Selection => "selection",
            Self::Changed => "changed",
            Self::Limit => "limit",
            Self::Integrity => "integrity",
            Self::Timing => "timing",
            Self::RangeIgnored => "range_ignored",
            Self::Network => "network",
            Self::Storage => "storage",
            Self::Exists => "exists",
            Self::Busy => "busy",
            Self::Codec => "codec",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
        }
    }
}
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::Storage
    }
}
impl From<crate::PawketError> for Error {
    fn from(e: crate::PawketError) -> Self {
        use crate::PawketError::*;
        match e {
            BlockedAddress | InvalidUrl | ProxyUnsupported | RedirectLimit => Self::Blocked,
            Http(401 | 403 | 429) | RateLimited => Self::Restricted,
            Http(_) | Network(_) => Self::Network,
            Storage(_) => Self::Storage,
            TooLarge { .. } => Self::Limit,
            _ => Self::Unsupported,
        }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Inspect,
    Acquire,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    pub action: Action,
    pub source: String,
    #[serde(default)]
    pub authorized: bool,
    pub out: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub height: Option<u32>,
    pub audio: Option<String>,
    pub subtitle: Option<String>,
    pub revision: Option<String>,
    /// Optional expected SHA-256 of the finished Kreate-compatible MP4.
    pub expected_sha256: Option<String>,
}

/// Original container stream numbering, never an ordinal within a language.
#[derive(Debug, Serialize)]
pub struct EmbeddedTrack {
    pub index: u32,
    pub kind: &'static str,
    pub language: String,
    pub codec: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Tracks {
    pub audio: Vec<String>,
    pub subtitles: Vec<String>,
    pub heights: Vec<u32>,
    pub codecs: Vec<String>,
    /// Local files only. Keep ffprobe order and duplicate languages.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub embedded: Vec<EmbeddedTrack>,
}
impl Tracks {
    fn tidy(&mut self) {
        for labels in [&mut self.audio, &mut self.subtitles, &mut self.codecs] {
            labels.sort();
            labels.dedup();
        }
        self.heights.sort_unstable();
        self.heights.dedup();
    }
    fn codecs(&mut self, codecs: &str) {
        for c in codecs.split(',').take(12) {
            let label = c
                .trim()
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let codec = match label.as_str() {
                "avc1" | "avc3" => "h264",
                "hvc1" | "hev1" => "hevc",
                "av01" => "av1",
                "mp4a" => "aac",
                other => other,
            };
            if is_plain_language(codec) {
                self.codecs.push(codec.into());
            }
        }
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub parts: usize,
    pub cache_hits: usize,
    pub cached_bytes: u64,
    pub transferred_bytes: u64,
    pub resumed: bool,
    pub peak_parallel: usize,
    pub transport_ms: u64,
    pub conversion_ms: u64,
    pub verify_ms: u64,
    pub elapsed_ms: u64,
    pub video_mode: String,
    pub audio_mode: String,
    pub fallback: bool,
    /// Empty display intervals omitted from the derived MOV text sidecar.
    pub zero_length_cues: usize,
}
#[derive(Debug, Serialize)]
pub struct Receipt {
    pub ok: bool,
    pub provider: &'static str,
    pub kind: &'static str,
    pub revision: String,
    pub tracks: Tracks,
    pub deferred: bool,
    /// Language of the audio actually selected, including a provider default.
    #[serde(rename = "selectedAudio", skip_serializing_if = "Option::is_none")]
    pub selected_audio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub movie: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<Stats>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Video,
    Audio,
    Subtitle,
}
#[derive(Debug, Clone)]
struct Piece {
    url: Url,
    range: Option<(u64, u64)>,
    seconds: f64,
    /// The HLS discontinuity run. Other inputs always use one clock.
    run: usize,
}
#[derive(Debug)]
struct Track {
    role: Role,
    pieces: Vec<Piece>,
    /// A manifest identifies the selected track even when a codec omits a language tag.
    language: Option<String>,
}
impl Track {
    fn seconds(&self) -> f64 {
        self.pieces.iter().map(|piece| piece.seconds).sum()
    }
}

// Allow rounded segment ends and codec padding. A longer episode must not
// turn a multi-second mismatch into an accepted rounding error.
fn same_duration(actual: f64, expected: f64) -> bool {
    actual.is_finite()
        && expected.is_finite()
        && expected > 0.
        && (actual - expected).abs() <= (0.1 * expected).min(0.25)
}

#[derive(Debug, Default)]
struct Presentation {
    tracks: Tracks,
    streams: Vec<Track>,
    fallback: bool,
}

fn hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    hex_bytes(&Sha256::digest(bytes))
}
fn version(url: &Url, bytes: &[u8]) -> String {
    let mut sha = Sha256::new();
    sha.update(FORMAT);
    sha.update([0]);
    sha.update(url.as_str());
    sha.update([0]);
    sha.update(bytes);
    hex_bytes(&sha.finalize())
}
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
// Reserve the stream prefix so malformed selectors cannot fall back to a
// language match. FFmpeg is capped at 128 streams, indexed from zero.
fn stream_index(value: Option<&str>) -> Result<Option<u32>> {
    let Some(value) = value else { return Ok(None) };
    if !is_plain_language(value) {
        return Err(Error::Invalid);
    }
    if !value
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("stream"))
    {
        return Ok(None);
    }
    let suffix = value.strip_prefix("stream-").ok_or(Error::Invalid)?;
    let index = suffix.parse::<u32>().map_err(|_| Error::Invalid)?;
    if index >= 128 || (suffix.len() > 1 && suffix.starts_with('0')) {
        return Err(Error::Invalid);
    }
    Ok(Some(index))
}
fn language(raw: Option<&str>) -> String {
    raw.filter(|s| stream_index(Some(s)) == Ok(None))
        .unwrap_or("und")
        .to_ascii_lowercase()
}
// MP4 stores a three-letter language. Use the same known aliases for
// matching and tagging. Preserve the original regional tag in the receipt.
fn code(tag: &str) -> String {
    let primary = main_language(tag);
    match primary.as_str() {
        "en" => "eng",
        "ja" => "jpn",
        "es" => "spa",
        "de" | "ger" => "deu",
        "fr" | "fre" => "fra",
        "pt" => "por",
        "zh" | "chi" => "zho",
        "ko" => "kor",
        "ru" => "rus",
        "ar" => "ara",
        "it" => "ita",
        "hi" => "hin",
        "nl" | "dut" => "nld",
        "pl" => "pol",
        "tr" => "tur",
        "th" => "tha",
        "vi" => "vie",
        "id" => "ind",
        "uk" => "ukr",
        _ => return primary,
    }
    .to_owned()
}
fn same_language(a: &str, b: &str) -> bool {
    code(a) == code(b)
}
fn supported_video(codecs: &str) -> bool {
    codecs.is_empty()
        || codecs.split(',').any(|c| {
            matches!(
                c.trim().to_ascii_lowercase().split('.').next(),
                Some(
                    "avc1"
                        | "avc3"
                        | "hvc1"
                        | "hev1"
                        | "av01"
                        | "vp09"
                        | "vp9"
                        | "h264"
                        | "hevc"
                        | "av1"
                )
            )
        })
}
fn height_allowed(height: Option<u32>, q: &Request) -> bool {
    q.height.zip(height).is_none_or(|(max, v)| v <= max)
}
fn millis(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

pub async fn run(request: Request) -> Result<Receipt> {
    let limit = match request.action {
        Action::Inspect => 120,
        Action::Acquire => 7200,
    };
    tokio::time::timeout(Duration::from_secs(limit), execute(request))
        .await
        .map_err(|_| Error::Timeout)?
}

async fn execute(q: Request) -> Result<Receipt> {
    let start = Instant::now();
    if !q.authorized {
        return Err(Error::Permission);
    }
    let audio_index = stream_index(q.audio.as_deref())?;
    let subtitle_index = stream_index(q.subtitle.as_deref())?;
    if [&q.expected_sha256, &q.revision]
        .iter()
        .any(|s| s.as_deref().is_some_and(|h| !hex(h)))
        || q.height.is_some_and(|v| v == 0 || v > 8192)
        || (q.action == Action::Acquire) != q.out.is_some()
        || q.out
            .as_ref()
            .zip(q.cache.as_ref())
            .is_some_and(|(out, cache)| cache.starts_with(out))
        || q.action == Action::Inspect && (q.cache.is_some() || q.expected_sha256.is_some())
    {
        return Err(Error::Invalid);
    }
    let src = Source::open(&q.source)?;
    if (audio_index.is_some() || subtitle_index.is_some())
        && (src.remote() || src.kind()? != "file")
    {
        return Err(Error::Selection);
    }
    if src.remote() && q.action == Action::Acquire && q.revision.is_none() {
        return Err(Error::Changed);
    }
    let kind = src.kind()?;
    let mut direct = None;
    let (revision, mut plan) = match kind {
        "file" => {
            let mut p = Presentation::default();
            let rev = if src.remote() {
                let got = src.fetch(&src.url, None, None).await?;
                let rev = provider::file_revision(&src.url, &got.response)?;
                direct = Some(got);
                rev
            } else {
                let path = src.local(&src.url)?;
                if path.metadata()?.len() > MAX_BYTES {
                    return Err(Error::Limit);
                }
                p.tracks = media::inspect(&path, Some(&q)).await?;
                version(&src.url, cache::hash_file(&path).await?.as_bytes())
            };
            (rev, p)
        }
        _ => {
            let text = src.manifest(&src.url).await?;
            let rev = version(&src.url, text.as_bytes());
            if q.revision.as_ref().is_some_and(|s| s != &rev) {
                return Err(Error::Changed);
            }
            let p = if kind == "hls" {
                hls::parse(&src, &q, &text).await?
            } else {
                dash::parse(&src, &q, &text)?
            };
            (rev, p)
        }
    };
    if q.revision.as_ref().is_some_and(|s| s != &revision) {
        return Err(Error::Changed);
    }
    if let Some(audio) = plan.streams.iter().find(|t| t.role == Role::Audio) {
        let picture = plan.streams.first().ok_or(Error::Unsupported)?;
        if !same_duration(audio.seconds(), picture.seconds()) {
            return Err(Error::Timing);
        }
    }
    plan.tracks.tidy();
    let mut receipt = Receipt {
        ok: true,
        provider: src.name(),
        kind,
        revision,
        tracks: plan.tracks,
        deferred: direct.is_some(),
        selected_audio: None,
        movie: None,
        subtitles: None,
        bytes: None,
        sha256: None,
        stats: None,
    };
    let Some(out) = q.out.as_deref() else {
        return Ok(receipt);
    };
    let (out, work) = cache::staging(out)?;
    let cache = cache::Cache::open(q.cache.as_deref(), work.path(), &receipt.revision)?;
    let mut stats = Stats {
        fallback: plan.fallback,
        ..Stats::default()
    };
    let t = Instant::now();
    let files = cache.checked(
        transfer::materialize(&src, &plan.streams, direct, &cache, work.path(), &mut stats).await,
    )?;
    stats.transport_ms = millis(t);
    let t = Instant::now();
    let movie = work.path().join("movie.mp4");
    let side = work.path().join("subtitles.vtt");
    if receipt.deferred {
        receipt.tracks = cache.checked(media::inspect(&files[0].file, None).await)?;
        receipt.tracks.tidy();
        receipt.deferred = false;
    }
    receipt.selected_audio =
        cache.checked(media::normalize(&files, &q, &movie, &side, &mut stats).await)?;
    stats.conversion_ms = millis(t);
    let t = Instant::now();
    let bytes = media::verify(&movie, &plan.streams).await?;
    let sha = cache::hash_file(&movie).await?;
    if q.expected_sha256.as_ref().is_some_and(|s| s != &sha) {
        return Err(Error::Integrity);
    }
    stats.verify_ms = millis(t);
    let captions = q.subtitle.as_ref().map(|_| side.as_path());
    cache.completed()?;
    cache::publish(&out, &movie, captions)?;
    receipt.movie = Some(out.join("movie.mp4"));
    receipt.subtitles = captions.map(|_| out.join("subtitles.vtt"));
    receipt.sha256 = Some(sha);
    receipt.bytes = Some(bytes);
    stats.elapsed_ms = millis(start);
    receipt.stats = Some(stats);
    Ok(receipt)
}
