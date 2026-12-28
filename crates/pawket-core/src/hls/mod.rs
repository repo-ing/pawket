//! Pawket's own HLS engine: public, unencrypted or AES-128 streams that
//! have ended, saved as one MP4, M4A or MP3.
//!
//! - `playlist` reads playlists and refuses DRM; `source` picks what to
//!   save from them and gets fresh links when the old ones run out.
//! - `fetch` downloads the pieces side by side, through the same pinned,
//!   public-HTTPS-only connections as every other download.
//! - `store` keeps each track's pieces in order in a file that a later save
//!   can carry on from. `clock` (with `ts` and `mp4`) puts pieces from
//!   either side of a discontinuity on one timeline on the way in.
//! - `soundcloud` finds the stream behind a SoundCloud track's page.
//! - `join` feeds those files to FFmpeg as they grow, which copies the
//!   streams into the finished file.
//!
//! Whatever is beyond this engine ends in an error that sends the link to
//! yt-dlp; see `falls_back`.

pub(crate) mod clock;
mod fetch;
mod join;
mod mp4;
pub(crate) mod playlist;
mod sniff;
mod soundcloud;
mod source;
mod store;
mod ts;

#[cfg(test)]
mod engine_tests;

use crate::network::Connections;
use crate::{
    convert, parse, storage, ytdlp, Conversion, MediaFormat, MediaInfo, PawketError, Progress,
    Result,
};
use clock::{Clock, Shifts};
use fetch::{is_passing, is_refusal, Fetcher, Waits, WAITS};
use join::{Input, Join, Output};
use source::{Links, Source, Track};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use store::{Feed, Store};
use tempfile::TempPath;
use tokio::sync::watch;
use url::Url;

pub(crate) const PROVIDER: &str = "hls";
/// The engine's format IDs are yt-dlp's with this in place of `ytdlp-`.
const PREFIX: &str = "hls-";
const YTDLP_PREFIX: &str = "ytdlp-";
/// The best quality there is.
pub(crate) const BEST: &str = "hls-best";
/// A 128 kbps MP3, encoded for speed.
pub(crate) const QUICK_MP3: &str = "hls-quick-mp3";

const EXPIRED: &str = "This stream’s links stopped working before the save finished. \
     Copy a fresh link and save it again: Pawket carries on from where it stopped.";
const MISSING: &str = "A piece of this stream is missing on the site, \
     so Pawket can’t save it whole.";

fn drm() -> PawketError {
    PawketError::SourceUnavailable("This video is DRM-protected, so it can’t be saved.".into())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Bytes to fetch: a whole file or a range of one, and the key to it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub(crate) url: Url,
    /// The first and last byte.
    pub(crate) range: Option<(u64, u64)>,
    key: Option<Key>,
}

impl Part {
    pub(crate) fn encrypted(&self) -> bool {
        self.key.is_some()
    }
}

/// An AES-128 key's address, and the IV it is used with.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    url: Url,
    iv: [u8; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tracks {
    Both,
    VideoOnly,
    AudioOnly,
}

/// Which of a stream's qualities and tracks to save.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    tracks: Tracks,
    /// The tallest picture allowed.
    cap: Option<u32>,
}

/// Where a stream's playlist comes from, now and again later when the links
/// in it run out.
#[derive(Clone, Debug)]
pub(crate) enum Origin {
    /// A link to the playlist itself.
    Playlist(Url),
    /// A link to a SoundCloud track's page.
    SoundCloud(Url),
}

impl Origin {
    /// What a link is to this engine, going by the link alone.
    pub(crate) fn of(link: &Url) -> Option<Self> {
        if soundcloud::is_track(link) {
            Some(Self::SoundCloud(link.clone()))
        } else {
            is_link(link).then(|| Self::Playlist(link.clone()))
        }
    }

    pub(crate) fn link(&self) -> &Url {
        match self {
            Self::Playlist(link) | Self::SoundCloud(link) => link,
        }
    }

    /// The playlist's address now, and the stream's name if the site gave it
    /// one.
    async fn playlist(&self, connections: &Connections) -> Result<(Url, Option<String>)> {
        match self {
            Self::Playlist(link) => Ok((link.clone(), None)),
            Self::SoundCloud(link) => {
                let page = soundcloud::read(connections, link).await?;
                Ok((page.playlist(connections).await?, Some(page.title)))
            }
        }
    }

    /// Names this stream's files in the output folder. Links to one stream
    /// differ in their query, which holds the tokens sites sign them with.
    fn tag(&self) -> String {
        let mut hash = Fnv::default();
        hash.feed(self.link().host_str().unwrap_or_default().as_bytes());
        hash.feed(self.link().path().as_bytes());
        hash.hex()
    }
}

/// 128-bit FNV-1a: for names and records, which must stay the same from one
/// build of Pawket to the next. Not for anything an attacker gains by.
struct Fnv(u128);

impl Default for Fnv {
    fn default() -> Self {
        Self(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d)
    }
}

impl Fnv {
    fn feed(&mut self, data: &[u8]) {
        // The length keeps "ab", "c" apart from "a", "bc".
        for byte in (data.len() as u64).to_be_bytes().iter().chain(data) {
            self.0 ^= u128::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_0000_0000_0000_013b);
        }
    }

    fn hex(&self) -> String {
        format!("{:032x}", self.0)
    }
}

/// Whether this engine lists and saves what `provider` finds.
pub(crate) fn is_provider(provider: &str) -> bool {
    [PROVIDER, soundcloud::PROVIDER].contains(&provider)
}

/// Whether a link says it is an HLS playlist.
fn is_link(url: &Url) -> bool {
    let named = |text: &str| text.to_ascii_lowercase().contains(".m3u8");
    named(url.path()) || url.query().is_some_and(named)
}

/// Whether a server's answer may be an HLS playlist, going by its type.
pub(crate) fn is_mime(mime: &str) -> bool {
    mime.contains("mpegurl") || mime == "text/plain"
}

/// Whether yt-dlp may still manage what this engine failed at with `error`.
/// A stream that is live or protected, a link outside Pawket's rules and a
/// full disk are the same for both.
pub(crate) fn falls_back(error: &PawketError) -> bool {
    !matches!(
        error,
        PawketError::SourceUnavailable(_)
            | PawketError::InvalidUrl
            | PawketError::BlockedAddress
            | PawketError::ProxyUnsupported
            | PawketError::Storage(_)
            | PawketError::TooLarge { .. }
    )
}

/// What to tell someone whose stream yt-dlp saved instead, and why.
pub(crate) fn fallback_note(reason: &PawketError) -> String {
    let why = match reason {
        PawketError::Unsupported => "the stream uses an HLS feature it doesn’t have".to_string(),
        PawketError::ConverterUnavailable => "it needs FFmpeg".to_string(),
        PawketError::ConversionFailed => "FFmpeg couldn’t join the stream".to_string(),
        PawketError::FormatUnavailable => "it didn’t find that quality".to_string(),
        PawketError::NotMedia => "the link didn’t lead to a playlist it can read".to_string(),
        PawketError::CookiesUnavailable(_) => "it doesn’t use login cookies".to_string(),
        PawketError::Http(status) => format!("the site answered it with an error ({status})"),
        other => other.code().replace('_', " "),
    };
    format!("Saved with yt-dlp, not Pawket’s own HLS engine: {why}.")
}

/// The same choice by yt-dlp's name, for handing a save over to it.
pub(crate) fn ytdlp_id(id: &str) -> String {
    match id.strip_prefix(PREFIX) {
        Some(choice) => format!("{YTDLP_PREFIX}{choice}"),
        None => id.to_owned(),
    }
}

/// Whether a format ID spells out what this engine should save.
pub(crate) fn names_selection(id: &str) -> bool {
    plan(id).is_some()
}

/// A conversion to run on what was saved, and its kbps.
type Post = (Conversion, Option<u32>);

/// What a format ID asks for, by this engine's name for it or yt-dlp's:
/// the tracks to save, and a conversion to run on them afterwards.
fn plan(id: &str) -> Option<(Wanted, Option<Post>)> {
    let id = ytdlp_id(id);
    if ytdlp::is_item(&id) {
        return None;
    }
    let post = ytdlp::plan(&id, true)?.post;
    let choice = id.strip_prefix(YTDLP_PREFIX)?;
    let cap = choice
        .split_once('p')
        .and_then(|(height, _)| height.parse().ok());
    let sound_only = post.is_some_and(|(conversion, _)| conversion.audio_format().is_some())
        || choice.starts_with("audio")
        || choice == "quick-original";
    let (tracks, post) = match post {
        Some((Conversion::Mute, _)) => (Tracks::VideoOnly, None),
        post if sound_only => (Tracks::AudioOnly, post),
        post => (Tracks::Both, post),
    };
    Some((Wanted { tracks, cap }, post))
}

/// List what can be saved from a link.
pub(crate) async fn inspect(
    origin: &Origin,
    connections: &Connections,
    abilities: ytdlp::Abilities,
) -> Result<MediaInfo> {
    match origin {
        Origin::Playlist(link) => inspect_playlist(link, connections, abilities).await,
        Origin::SoundCloud(link) => {
            let page = soundcloud::read(connections, link).await?;
            let base = MediaFormat {
                url: link.to_string(),
                duration_ms: page.duration_ms,
                ..Default::default()
            };
            Ok(MediaInfo {
                source_url: link.to_string(),
                formats: offers(&base, &[page.track()], abilities),
                title: page.title,
                provider: soundcloud::PROVIDER.into(),
                thumbnail_url: page.artwork,
                ..Default::default()
            })
        }
    }
}

/// The picker's choices for a stream, under this engine's names.
fn offers(
    base: &MediaFormat,
    tracks: &[ytdlp::Track],
    abilities: ytdlp::Abilities,
) -> Vec<MediaFormat> {
    let mut formats = ytdlp::single(base, tracks, abilities);
    for format in &mut formats {
        if let Some(choice) = format.id.strip_prefix(YTDLP_PREFIX) {
            format.id = format!("{PREFIX}{choice}");
        }
    }
    formats
}

/// Reads the best quality's own playlist too, which is what says whether the
/// stream has ended and how long it is.
async fn inspect_playlist(
    link: &Url,
    connections: &Connections,
    abilities: ytdlp::Abilities,
) -> Result<MediaInfo> {
    let (url, text) = source::read(connections, link).await?;
    let (tracks, media) = if playlist::is_master(&text) {
        let master = playlist::master(&text)?;
        let best = master
            .choose(None)
            .or_else(|| master.best_audio_variant())
            .ok_or(PawketError::Unsupported)?;
        let (found, text) = source::read(connections, &playlist::join(&url, &best.uri)?).await?;
        (listed(&master), playlist::media(&text, &found)?)
    } else {
        let unknown = ytdlp::Track {
            has_video: true,
            ..Default::default()
        };
        (vec![unknown], playlist::media(&text, &url)?)
    };
    let seconds = Track::new(media, String::new())?.seconds;
    let base = MediaFormat {
        url: link.to_string(),
        duration_ms: Some((seconds * 1000.0).round() as u64),
        ..Default::default()
    };
    Ok(MediaInfo {
        source_url: url.to_string(),
        title: title(&url),
        formats: offers(&base, &tracks, abilities),
        provider: PROVIDER.into(),
        ..Default::default()
    })
}

/// A master playlist's streams, as the picker's choices are made from.
fn listed(master: &playlist::Master) -> Vec<ytdlp::Track> {
    let variants = master.variants.iter().map(|variant| {
        let has_audio = match () {
            () if variant.audio.is_some() => Some(true),
            () if variant.codecs.is_empty() => None,
            () => Some(playlist::has_audio_codec(&variant.codecs)),
        };
        ytdlp::Track {
            height: variant.height,
            has_video: !variant.is_audio_only(),
            audio_only: variant.is_audio_only(),
            has_audio,
            // Streams that don't name their codec are H.264 in practice.
            h264: variant.codecs.is_empty() || variant.codecs.contains("avc"),
            extension: Some(
                if variant.is_audio_only() {
                    "m4a"
                } else {
                    "mp4"
                }
                .into(),
            ),
            ..Default::default()
        }
    });
    let sound = master
        .audio
        .iter()
        .find(|rendition| rendition.uri.is_some())
        .map(|_| ytdlp::Track {
            audio_only: true,
            has_audio: Some(true),
            extension: Some("m4a".into()),
            ..Default::default()
        });
    variants.chain(sound).collect()
}

/// A playlist's file name without its extension, as yt-dlp names it.
fn title(url: &Url) -> String {
    let name = parse::name_from_url(url);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
        _ => name,
    }
}

/// What a save needs besides the stream.
pub(crate) struct Job<'a> {
    pub connections: &'a Connections,
    pub ffmpeg: &'a Path,
    pub directory: &'a Path,
    pub progress: &'a Progress,
}

/// Why a save failed, and whether part of it is on disk for another try.
/// yt-dlp would start from nothing, so such a save isn't handed to it.
#[derive(Debug)]
pub(crate) struct Failure {
    pub error: PawketError,
    pub kept: bool,
    /// The link led to a playlist at all.
    pub found: bool,
}

impl From<PawketError> for Failure {
    fn from(error: PawketError) -> Self {
        Self {
            error,
            kept: false,
            found: true,
        }
    }
}

/// Why fetching or joining stopped.
#[derive(Debug)]
enum Trouble {
    /// The stream isn't the one an earlier save began.
    Changed,
    Failed(PawketError),
}

/// Save a stream into the job's folder. An empty `name` is filled in from
/// the playlist's own.
pub(crate) async fn save(
    job: &Job<'_>,
    origin: &Origin,
    id: &str,
    name: &str,
) -> std::result::Result<(PathBuf, u64), Failure> {
    save_with(job, origin, id, name, WAITS).await
}

async fn save_with(
    job: &Job<'_>,
    origin: &Origin,
    id: &str,
    name: &str,
    waits: Waits,
) -> std::result::Result<(PathBuf, u64), Failure> {
    let (wanted, post) = plan(id).ok_or(PawketError::FormatUnavailable)?;
    // Sound is encoded as it arrives. The quick MP3 has a faster way of its
    // own once it has the whole file.
    let quick = id.ends_with("quick-mp3");
    let (encode, post) = match post {
        Some((conversion, kbps)) if conversion.audio_format().is_some() && !quick => {
            (Some(Output::Encoded(conversion, kbps)), None)
        }
        post => (None, post),
    };
    let mut changed = false;
    loop {
        let source = source::load(job.connections, origin, &wanted)
            .await
            .map_err(|error| Failure {
                found: !matches!(error, PawketError::NotMedia),
                ..error.into()
            })?;
        let mut stores = open_stores(job.directory, &origin.tag(), &source)?;
        let (error, begun) =
            match run(job, origin, &wanted, &source, encode, &mut stores, waits).await {
                Ok((file, bytes, output)) => {
                    let title = if name.is_empty() {
                        source.title.clone()
                    } else {
                        name.to_owned()
                    };
                    // The stores go after this: a save stopped while converting
                    // still has everything it fetched.
                    return Ok(finish(job, file, bytes, output, post, &title, id).await?);
                }
                // Its files go, and the stream as it is now is saved instead.
                Err(Trouble::Changed) if !changed => {
                    changed = true;
                    continue;
                }
                Err(Trouble::Changed) => (PawketError::Unsupported, false),
                Err(Trouble::Failed(error)) => {
                    let begun = stores.iter().any(|store| store.length() > 0);
                    (error, begun)
                }
            };
        let kept = begun && (is_passing(&error) || is_refusal(&error));
        if !kept {
            return Err(error.into());
        }
        let gone = matches!(error, PawketError::Http(404 | 410));
        stores.into_iter().for_each(Store::keep);
        let error = match error {
            _ if gone => PawketError::SourceUnavailable(MISSING.into()),
            error if is_refusal(&error) => PawketError::SourceUnavailable(EXPIRED.into()),
            error => error,
        };
        return Err(Failure {
            kept,
            ..error.into()
        });
    }
}

/// Remove what stopped saves of this stream left in `directory`.
pub(crate) fn discard(directory: &Path, origin: &Origin) {
    store::discard(directory, &origin.tag());
}

struct Shared {
    shifts: Arc<Shifts>,
    /// Each track's file, and how much of it is there to read.
    files: Vec<Arc<std::fs::File>>,
    feeds: Vec<Arc<Feed>>,
    /// Where the joined file goes, if it has a name of its own.
    joined: Option<PathBuf>,
    stop: watch::Sender<bool>,
    /// The first thing that went wrong; what it stopped fails after it.
    trouble: Mutex<Option<Trouble>>,
}

impl Shared {
    fn halt(&self, trouble: Trouble) {
        lock(&self.trouble).get_or_insert(trouble);
        self.close();
    }

    fn close(&self) {
        self.stop.send_replace(true);
        self.shifts.close();
        self.feeds.iter().for_each(|feed| feed.stop());
    }
}

/// Threads wait on the feeds and shifts; a save dropped half-way lets go of
/// them too.
impl Drop for Shared {
    fn drop(&mut self) {
        self.close();
    }
}

fn open_stores(directory: &Path, tag: &str, source: &Source) -> Result<Vec<Store>> {
    let uneven = source.tracks.iter().any(|track| track.uneven);
    let shifts = Arc::new(Shifts::default());
    source
        .tracks
        .iter()
        .enumerate()
        .map(|(at, track)| {
            let clock = Clock::new(uneven, at > 0, shifts.clone());
            let name = format!("{tag}-{}", track.name);
            Store::open(directory, &name, &track.fingerprint(), clock)
        })
        .collect()
}

/// Fetch every track and join them, both at once.
async fn run(
    job: &Job<'_>,
    origin: &Origin,
    wanted: &Wanted,
    source: &Source,
    encode: Option<Output>,
    stores: &mut Vec<Store>,
    waits: Waits,
) -> std::result::Result<(TempPath, u64, Output), Trouble> {
    let links = Links::new(job.connections, origin, wanted, source.tracks.clone());
    let seconds = source.tracks.iter().map(|track| track.seconds).sum();
    let fetcher = Fetcher::new(job.connections, &links, job.progress, seconds, waits);
    let (stop, stopped) = watch::channel(false);
    // What each track turns out to hold.
    let contents: Vec<_> = stores.iter().map(|_| watch::channel(None)).collect();
    let (tell, mut found): (Vec<_>, Vec<_>) = contents.into_iter().unzip();
    let (fed, all_fed) = watch::channel(false);
    let shared = Shared {
        shifts: stores[0].shifts(),
        files: stores.iter().map(Store::file).collect(),
        feeds: stores.iter().map(Store::feed).collect(),
        joined: stores[0].joined(),
        stop,
        trouble: Mutex::default(),
    };

    let fetching = async {
        let tracks = std::mem::take(stores).into_iter().enumerate();
        let tracks = tracks.map(|(at, store)| {
            let tell = tell[at].clone();
            let (fetcher, shared, stopped) = (&fetcher, &shared, stopped.clone());
            async move {
                let pieces = &source.tracks[at].pieces;
                let (store, result) = fetcher.track(at, pieces, store, tell, stopped).await;
                match result {
                    Ok(()) => shared.feeds[at].end(),
                    Err(trouble) => shared.halt(trouble),
                }
                if at == 0 {
                    // Every shift there is has been published by now.
                    shared.shifts.close();
                }
                store
            }
        });
        let left = futures_util::future::join_all(tracks).await;
        fed.send_replace(true);
        left
    };
    let joining = async {
        let joined = join(job, wanted, source, encode, &shared, &mut found, all_fed);
        let mut stopped = stopped.clone();
        let joined = tokio::select! {
            joined = joined => joined,
            _ = stopped.wait_for(|stop| *stop) => Err(PawketError::ConversionFailed),
        };
        joined
            .map_err(|error| shared.halt(Trouble::Failed(error)))
            .ok()
    };
    let (left, joined) = tokio::join!(fetching, joining);
    stores.extend(left.into_iter().flatten());
    let trouble = lock(&shared.trouble).take();
    match (trouble, joined) {
        (Some(trouble), _) => Err(trouble),
        (None, Some(joined)) => Ok(joined),
        (None, None) => Err(Trouble::Failed(PawketError::ConversionFailed)),
    }
}

/// Join the tracks as they arrive, once it is clear what they hold.
async fn join(
    job: &Job<'_>,
    wanted: &Wanted,
    source: &Source,
    encode: Option<Output>,
    shared: &Shared,
    contents: &mut [watch::Receiver<Option<sniff::Contents>>],
    mut all_fed: watch::Receiver<bool>,
) -> Result<(TempPath, u64, Output)> {
    let mut inputs = Vec::new();
    let mut found = None;
    for (at, track) in source.tracks.iter().enumerate() {
        let spliced = track.runs > 1;
        // The first track decides the kind of file, unless the playlist
        // already did.
        let decides = at == 0 && !source.expects_video;
        let holds = if spliced || decides {
            *contents[at]
                .wait_for(Option::is_some)
                .await
                .map_err(|_| PawketError::ConversionFailed)?
        } else {
            None
        };
        if decides {
            found = holds;
        }
        inputs.push(Input {
            file: shared.files[at].clone(),
            feed: shared.feeds[at].clone(),
            spliced_ts: spliced && holds.is_some_and(|h| h.container == sniff::Container::Ts),
        });
    }
    let has_video = found.is_none_or(|found| found.video);
    let output = encode.unwrap_or(match wanted.tracks {
        Tracks::VideoOnly => Output::VideoOnly,
        Tracks::Both if has_video => Output::Video,
        _ if found.is_some_and(|found| found.mp3) => Output::Mp3,
        _ => Output::Audio,
    });
    let join = Join::start(
        job.ffmpeg,
        inputs,
        output,
        job.directory,
        shared.joined.as_deref(),
    )
    .await?;
    let fed = async move {
        let _ = all_fed.wait_for(|fed| *fed).await;
    };
    let (file, bytes) = join.finish(fed).await?;
    Ok((file, bytes, output))
}

/// Convert the joined file if asked to, and give it its name.
async fn finish(
    job: &Job<'_>,
    file: TempPath,
    bytes: u64,
    output: Output,
    post: Option<Post>,
    title: &str,
    id: &str,
) -> Result<(PathBuf, u64)> {
    let (file, bytes, extension) = match post {
        None => (file, bytes, output.extension()),
        Some((conversion, kbps)) => {
            job.progress.set_total(None);
            let effort = id.ends_with("quick-mp3").then_some(7);
            let (file, bytes) = convert::run_with_effort(
                job.ffmpeg,
                &file,
                None,
                job.directory,
                conversion,
                kbps,
                effort,
                &crate::tags::Tags::default(),
            )
            .await?;
            (file, bytes, conversion.extension())
        }
    };
    job.progress.set_written(bytes);
    job.progress.set_total(Some(bytes));
    let path = storage::commit_temporary(&file, job.directory, title, extension).await?;
    Ok((path, bytes))
}
