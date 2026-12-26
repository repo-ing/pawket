//! Optional yt-dlp backend: site extractors, streamed formats and playlists.
//!
//! Pawket runs a local yt-dlp executable the operator configured. Every
//! connection yt-dlp makes goes through a loopback proxy that applies the
//! same public-HTTPS rules as native downloads (see `proxy`). Files are committed through Pawket’s no-overwrite storage.

mod ahead;
mod captions;
mod cookies;
mod offer;
mod parse;
pub(crate) mod process;
mod proxy;
mod routes;
mod select;
mod worker;

pub use cookies::CookieSource;
pub(crate) use offer::{single, Abilities, Track};
pub(crate) use parse::{MAX_ENTRIES, PROVIDER};
pub(crate) use select::{is_item, plan};

use crate::captions::MAX_CAPTION_BYTES;
use crate::{
    convert, network, storage, tags, DownloadResult, MediaFormat, MediaInfo, PawketError, Progress,
    Result,
};
use process::{read_capped, Run};
use proxy::GuardProxy;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, RwLock,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::Notify,
    time::timeout,
};
use url::Url;

const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const INSPECT_TIMEOUT: Duration = Duration::from_secs(90);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How long a process may linger after closing its output.
/// Captions are small, and nobody should wait long for them.
const CAPTIONS_TIMEOUT: Duration = Duration::from_secs(20);
const EXIT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const OUTPUT_TEMPLATE: &str = "%(title).120B.%(ext)s";
const PROGRESS_TEMPLATE: &str = "download:PAWKET %(progress.downloaded_bytes)s \
     %(progress.total_bytes)s %(progress.total_bytes_estimate)s";
/// Partial-file suffixes yt-dlp leaves while it works.
const PARTIAL_SUFFIXES: [&str; 4] = [".part", ".ytdl", ".temp", ".frag"];
/// Variables that change which Python code yt-dlp loads.
const PYTHON_VARIABLES: [&str; 5] = [
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "PYTHONUSERBASE",
    "PYTHONINSPECT",
];
/// Options that keep local configuration out of Pawket's runs: config
/// files can add --exec, cookies or output paths, and plugins run code.
const ISOLATION: [&str; 2] = ["--ignore-config", "--no-plugin-dirs"];

/// A checked yt-dlp executable.
#[derive(Clone, Debug)]
pub(crate) struct Backend {
    worker: Arc<worker::AudioWorker>,
    ahead: Arc<ahead::Ahead>,
    executable: PathBuf,
    version: String,
    cookies: Option<CookieSource>,
    failures: Arc<Failures>,
}

/// Runs that ended with an error, for the application to look into.
#[derive(Debug, Default)]
struct Failures {
    count: AtomicU64,
    news: Arc<Notify>,
}

/// The engine's yt-dlp, shared by its clones so a newer executable can be
/// switched in while the server runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct Slot {
    current: Arc<RwLock<Option<Backend>>>,
    failures: Arc<Failures>,
}

impl Slot {
    /// A snapshot of the current backend. Runs keep the snapshot they
    /// started with, so a switch never changes a run halfway.
    pub(crate) fn get(&self) -> Option<Backend> {
        self.current
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// A slot that no longer shares its backend with this one's clones,
    /// for the engine's builder methods.
    pub(crate) fn detached(&self, backend: Option<Backend>) -> Self {
        let backend = backend.map(|backend| self.adopt(backend));
        Self {
            current: Arc::new(RwLock::new(backend)),
            failures: self.failures.clone(),
        }
    }

    /// Switch every clone to `backend`, keeping the configured logins.
    pub(crate) fn replace(&self, backend: Backend) {
        let mut current = self
            .current
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let backend = match current.as_ref().and_then(Backend::cookies) {
            Some(cookies) => backend.with_cookies(cookies.clone()),
            None => backend,
        };
        *current = Some(self.adopt(backend));
    }

    pub(crate) fn failures(&self) -> Arc<Notify> {
        self.failures.news.clone()
    }

    pub(crate) fn failure_count(&self) -> u64 {
        self.failures.count.load(Ordering::Relaxed)
    }

    fn adopt(&self, backend: Backend) -> Backend {
        Backend {
            failures: self.failures.clone(),
            ..backend
        }
    }
}

impl Backend {
    pub(crate) async fn warm_audio(&self) {
        if self.cookies.is_none() {
            self.worker.warm(self).await;
        }
    }

    /// Begin on a YouTube video before anyone asks to save it.
    pub(crate) fn read_ahead(&self, video_id: &str) {
        self.ahead.start(self, video_id);
    }

    pub(crate) fn version(&self) -> &str {
        &self.version
    }

    pub(crate) fn executable(&self) -> &Path {
        &self.executable
    }

    /// Sign runs in with these cookies.
    pub(crate) fn with_cookies(self, cookies: CookieSource) -> Self {
        Self {
            cookies: Some(cookies),
            ..self
        }
    }

    pub(crate) fn cookies(&self) -> Option<&CookieSource> {
        self.cookies.as_ref()
    }

    fn error_from(&self, stderr: &[u8]) -> PawketError {
        // A run that fails may need a newer yt-dlp; let the app look.
        self.failures.count.fetch_add(1, Ordering::Relaxed);
        self.failures.news.notify_one();
        parse::error_from(&String::from_utf8_lossy(stderr), self.cookies.is_some())
    }

    fn base_command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        for variable in PYTHON_VARIABLES {
            command.env_remove(variable);
        }
        command.args(ISOLATION).stdin(Stdio::null());
        command
    }

    /// A run whose every connection goes through `proxy`. Native
    /// downloaders only, so no external tool fetches around the proxy.
    fn command(&self, proxy: &GuardProxy) -> Command {
        let mut command = self.base_command();
        command
            .args(["--no-warnings", "--color", "never", "--no-playlist"])
            .args([
                "--socket-timeout",
                "30",
                "--downloader",
                "native",
                "--proxy",
            ])
            .arg(proxy.url())
            .args(self.cookies.iter().flat_map(CookieSource::args))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

/// A backend for `executable` whose version is known from an earlier
/// check, without running it.
pub(crate) async fn known_executable(executable: PathBuf, version: String) -> Result<Backend> {
    if !plausible_version(&version) {
        return Err(PawketError::BackendUnavailable);
    }
    let backend = unchecked(executable).await?;
    Ok(Backend { version, ..backend })
}

pub(crate) async fn check_executable(executable: PathBuf) -> Result<Backend> {
    let backend = unchecked(executable).await?;
    let mut command = backend.base_command();
    command.arg("--version").kill_on_drop(true);
    let output = timeout(VERSION_TIMEOUT, command.output())
        .await
        .map_err(|_| PawketError::BackendUnavailable)?
        .map_err(|_| PawketError::BackendUnavailable)?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    // Builds too old for --no-plugin-dirs fail here and must be updated.
    if !output.status.success() || !plausible_version(&version) {
        return Err(PawketError::BackendUnavailable);
    }
    Ok(Backend { version, ..backend })
}

async fn unchecked(executable: PathBuf) -> Result<Backend> {
    let executable = tokio::fs::canonicalize(executable)
        .await
        .map_err(|_| PawketError::BackendUnavailable)?;
    Ok(Backend {
        worker: Default::default(),
        ahead: Default::default(),
        executable,
        version: String::new(),
        cookies: None,
        failures: Default::default(),
    })
}

/// What yt-dlp prints for `--version`: a date such as 2026.12.12.
fn plausible_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 32
        && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// Inspect a link. The flag is true when only yt-dlp's generic page scan
/// recognised it.
pub(crate) async fn inspect(
    backend: &Backend,
    source: &Url,
    abilities: Abilities,
) -> Result<(MediaInfo, bool)> {
    by_route(backend, source.as_str(), |url, args| {
        look_up(backend, url, args, abilities)
    })
    .await
}

async fn look_up(
    backend: &Backend,
    url: Url,
    route_args: Vec<String>,
    abilities: Abilities,
) -> Result<(MediaInfo, bool)> {
    let proxy = GuardProxy::start().await?;
    let mut command = backend.command(&proxy);
    command
        .args(["-J", "--flat-playlist", "--playlist-end"])
        .arg(MAX_ENTRIES.to_string())
        .args(&route_args)
        .arg("--")
        .arg(url.as_str());
    let mut run = Run::spawn(command)?;
    let (stdout, stderr) = (run.stdout()?, run.stderr()?);
    let read = async {
        tokio::join!(
            read_capped(stdout, MAX_JSON_BYTES),
            read_capped(stderr, MAX_STDERR_BYTES)
        )
    };
    let ((json, json_overflowed), (errors, _)) = timeout(INSPECT_TIMEOUT, read)
        .await
        .map_err(|_| PawketError::Network("yt-dlp took too long to read that link".into()))?;
    let status = run.finish(EXIT_TIMEOUT).await?;
    if !status.success() {
        return Err(backend.error_from(&errors));
    }
    if json_overflowed {
        return Err(PawketError::TooLarge {
            limit: MAX_JSON_BYTES as u64,
        });
    }
    let info: parse::Info = serde_json::from_slice(&json).map_err(|_| {
        PawketError::SourceUnavailable("yt-dlp returned unreadable details.".into())
    })?;
    let generic = info.is_generic();
    parse::to_media_info(&url, info, abilities).map(|media| (media, generic))
}

/// Fetch one caption track as WebVTT or SRT text, without the video. Like
/// every yt-dlp run, all connections go through the guard proxy.
pub(crate) async fn caption_text(
    backend: &Backend,
    source: &Url,
    lang: &str,
    automatic: bool,
) -> Result<String> {
    // yt-dlp reads --sub-langs as a pattern; only plain names reach it.
    if !crate::captions::is_plain_language(lang) {
        return Err(PawketError::FormatUnavailable);
    }
    by_route(backend, source.as_str(), |url, args| {
        let source = args.into_iter().chain(["--".into(), url.into()]);
        fetch_captions(
            backend,
            source.map(OsString::from).collect(),
            lang,
            automatic,
        )
    })
    .await
}

async fn fetch_captions(
    backend: &Backend,
    source: Vec<OsString>,
    lang: &str,
    automatic: bool,
) -> Result<String> {
    let work = tempfile::Builder::new()
        .prefix("pawket-captions-")
        .tempdir()?;
    let proxy = GuardProxy::start().await?;
    let mut command = backend.command(&proxy);
    command
        // Captions don't need a downloadable format, and only the one
        // video counts even if the site answers with a playlist.
        .args([
            "--skip-download",
            "--ignore-no-formats-error",
            "--playlist-end",
            "1",
        ])
        .arg(if automatic {
            "--write-auto-subs"
        } else {
            "--write-subs"
        })
        .arg("--sub-langs")
        .arg(format!("^{lang}$"))
        .args(["--sub-format", "vtt/srt", "-P"])
        .arg(work.path())
        .args(["-o", "captions.%(ext)s"])
        .args(&source);
    let mut run = Run::spawn(command)?;
    let (stdout, stderr) = (run.stdout()?, run.stderr()?);
    let read = async {
        tokio::join!(
            read_capped(stdout, MAX_STDERR_BYTES),
            read_capped(stderr, MAX_STDERR_BYTES)
        )
    };
    let (_, (errors, _)) = timeout(INSPECT_TIMEOUT, read)
        .await
        .map_err(|_| PawketError::Network("yt-dlp took too long to fetch the captions".into()))?;
    let status = run.finish(EXIT_TIMEOUT).await?;
    if !status.success() {
        return Err(backend.error_from(&errors));
    }
    read_caption_file(work.path(), lang).await
}

/// The caption file yt-dlp wrote into `work`: `captions.<lang>.vtt`, or
/// `.srt` when the site has no WebVTT.
async fn read_caption_file(work: &Path, lang: &str) -> Result<String> {
    for ext in ["vtt", "srt"] {
        let path = work.join(format!("captions.{lang}.{ext}"));
        let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if metadata.len() > MAX_CAPTION_BYTES {
            return Err(PawketError::TooLarge {
                limit: MAX_CAPTION_BYTES,
            });
        }
        let bytes = tokio::fs::read(&path).await?;
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    Err(PawketError::SourceUnavailable(
        "The site listed captions, but yt-dlp couldn't fetch them.".into(),
    ))
}

/// A link that passes Pawket's URL rules and whose host is public now. The
/// proxy re-checks every connection, including this one.
async fn checked_link(link: &str) -> Result<Url> {
    let url = network::validate_url(link)?;
    network::public_addresses(&url).await?;
    Ok(url)
}

/// A checked link moved to the site's public route where it has one (for
/// example Vimeo's player), with the arguments that route needs.
async fn routed_link(link: &str, signed_in: bool) -> Result<(Url, Vec<String>)> {
    let source = checked_link(link).await?;
    let (url, args) = routes::public_route(&source, signed_in);
    if url != source {
        checked_link(url.as_str()).await?;
    }
    Ok((url, args))
}

/// Run `attempt` with the link's route and its arguments. With a login that
/// is the site's own page; when the page refuses, because the login is for
/// another site, the public route gets a turn too.
async fn by_route<T, F, Attempt>(backend: &Backend, link: &str, attempt: F) -> Result<T>
where
    F: Fn(Url, Vec<String>) -> Attempt,
    Attempt: std::future::Future<Output = Result<T>>,
{
    let signed_in = backend.cookies().is_some();
    let (page, args) = routed_link(link, signed_in).await?;
    let refused = match attempt(page.clone(), args).await {
        Err(error @ PawketError::SourceUnavailable(_)) if signed_in => error,
        answer => return answer,
    };
    let (public, args) = routed_link(link, false).await?;
    if public == page {
        return Err(refused);
    }
    attempt(public, args).await.map_err(|_| refused)
}

/// Bytes across the files of one run; yt-dlp restarts its counter for each
/// track it fetches before joining them.
#[derive(Default)]
struct Tally {
    finished: u64,
    current: u64,
}

impl Tally {
    fn update(&mut self, downloaded: u64) -> u64 {
        if downloaded < self.current {
            self.finished = self.finished.saturating_add(self.current);
        }
        self.current = downloaded;
        self.finished.saturating_add(downloaded)
    }
}

/// Save a YouTube video in its best format with no look-up first.
pub(crate) const QUICK_VIDEO: &str = "ytdlp-quick-video";

/// Said when a link is a live stream or one that hasn't started.
pub(crate) const LIVE: &str =
    "This is a live or upcoming stream. Pawket can save it once it has ended.";

/// A save without a look-up: a shortcut, or a format ID that names its own
/// selection, whose info has no title (a looked-up title is never empty).
/// The title comes from yt-dlp's file, and yt-dlp itself must skip live
/// streams, as there was no look-up to.
fn skips_look_up(format: &MediaFormat, info: &MediaInfo) -> bool {
    is_quick_audio(format) || format.id == QUICK_VIDEO || info.title.is_empty()
}

/// The quick audio choices, whose engine-level routing picks between the
/// direct-audio client and yt-dlp's full set of clients.
pub(crate) fn is_quick_audio(format: &MediaFormat) -> bool {
    matches!(
        format.id.as_str(),
        "ytdlp-quick-mp3" | "ytdlp-quick-original"
    )
}

/// Save with one route: `direct_audio` uses the quick direct-audio client.
pub(crate) async fn download_with_options(
    backend: &Backend,
    ffmpeg: Option<&Path>,
    info: &MediaInfo,
    format: &MediaFormat,
    directory: &Path,
    progress: &Progress,
    direct_audio: bool,
) -> Result<DownloadResult> {
    by_route(backend, &format.url, |url, args| {
        save(
            backend,
            ffmpeg,
            info,
            format,
            directory,
            progress,
            direct_audio,
            (url, args),
        )
    })
    .await
}

#[allow(clippy::too_many_arguments)]
async fn save(
    backend: &Backend,
    ffmpeg: Option<&Path>,
    info: &MediaInfo,
    format: &MediaFormat,
    directory: &Path,
    progress: &Progress,
    direct_audio: bool,
    (url, route_args): (Url, Vec<String>),
) -> Result<DownloadResult> {
    let plan = select::plan(&format.id, ffmpeg.is_some()).ok_or(if ffmpeg.is_none() {
        PawketError::ConverterUnavailable
    } else {
        PawketError::FormatUnavailable
    })?;
    let work = storage::temporary_folder(directory)?;
    // Isolate partial files from a worker that exits or declines a source.
    let worker_dir = tempfile::tempdir_in(work.path())?;
    let used_worker = if direct_audio {
        match crate::youtube::video_id(&url) {
            Some(id) => {
                backend
                    .worker
                    .download(backend, &id, &worker_dir.path().canonicalize()?, progress)
                    .await?
                    && finished_file(worker_dir.path()).await.is_ok()
            }
            None => false,
        }
    } else {
        false
    };
    // Lives in the worker's folder, so it is never taken for the saved file.
    let details = worker_dir.path().join("details.json");
    let wants_tags = matches!(plan.post, Some((conversion, _)) if conversion.is_audio());
    let video = crate::youtube::video_id(&url);
    let early = match &video {
        Some(id) if !direct_audio && !select::is_item(&format.id) => {
            backend.ahead.details(id).await
        }
        _ => None,
    };
    // Its own folder too: when it fails, nothing of it is in the way.
    let early_dir = tempfile::tempdir_in(work.path())?;
    let mut is_early = false;
    let wants_captions = ffmpeg.is_some() && select::is_video(&format.id);
    let mut captions = Vec::new();
    if !used_worker {
        let mut args: Vec<OsString> = [
            "--newline",
            "--progress",
            "--progress-template",
            PROGRESS_TEMPLATE,
            "--no-mtime",
            "--concurrent-fragments",
            "4",
            "--playlist-items",
            "1",
            "-o",
            OUTPUT_TEMPLATE,
        ]
        .map(OsString::from)
        .into();
        args.extend(route_args.iter().map(OsString::from));
        if let Some(ffmpeg) = ffmpeg {
            args.extend(["--ffmpeg-location".into(), ffmpeg.into()]);
        }
        if wants_tags {
            args.extend(["--print-to-file", tags::TEMPLATE].map(OsString::from));
            args.push(tags::template_path(&details.to_string_lossy()).into());
        }
        if info.provider == crate::hls::PROVIDER {
            // yt-dlp leaves out pieces it can't fetch and calls the save a
            // success; an error beats a file with a hole in it.
            args.push("--abort-on-unavailable-fragments".into());
        }
        if skips_look_up(format, info) {
            args.extend(
                [
                    "--match-filter",
                    "live_status!=?is_live & live_status!=?is_upcoming",
                ]
                .map(OsString::from),
            );
        }
        if direct_audio {
            // Prefer a direct audio track for the shortcut. A manifest-only video
            // is retried with yt-dlp's full default set of clients and protocols.
            args.extend(
                [
                    "--extractor-args",
                    "youtube:player_client=tv_samsung;skip=hls,dash",
                ]
                .map(OsString::from),
            );
        }
        args.extend(plan.args.iter().map(OsString::from));

        if let (Some(id), Some(early)) = (&video, early) {
            let file = worker_dir.path().join("video.json");
            tokio::fs::write(&file, early.as_slice()).await?;
            let source = ["--load-info-json".into(), file.clone().into()];
            let (saved, found) = tokio::join!(
                fetch(backend, &args, early_dir.path(), &source, progress),
                async {
                    match wants_captions {
                        true => captions::read(backend, &file).await,
                        false => Vec::new(),
                    }
                }
            );
            is_early = saved?.is_ok();
            captions = found;
            if !is_early {
                backend.ahead.forget(id);
                progress.set_written(0);
            }
        }
        if !is_early {
            // Which captions there are, for after the save.
            let listing = std::path::absolute(worker_dir.path())?.join("listing");
            if wants_captions && captions.is_empty() {
                let template = tags::template_path(&listing.to_string_lossy());
                args.extend(["--write-info-json", "--no-write-playlist-metafiles"].map(Into::into));
                args.extend(["-o".into(), format!("infojson:{template}").into()]);
            }
            let source = ["--".into(), url.as_str().into()];
            if let Err(errors) = fetch(backend, &args, work.path(), &source, progress).await? {
                if direct_audio {
                    let message = String::from_utf8_lossy(&errors);
                    if message.contains("Requested format is not available")
                        || message.contains("No video formats found")
                        || message.contains("HTTP Error 403")
                    {
                        return Err(PawketError::FormatUnavailable);
                    }
                }
                return Err(backend.error_from(&errors));
            }
            if wants_captions && captions.is_empty() {
                captions = captions::read(backend, &listing.with_extension("info.json")).await;
            }
        }
    }
    let saved = finished_file(if used_worker {
        worker_dir.path()
    } else if is_early {
        early_dir.path()
    } else {
        work.path()
    })
    .await;
    let (file, bytes) = match saved {
        // A clean exit with nothing saved is yt-dlp skipping a live stream.
        Err(PawketError::SourceUnavailable(_)) if skips_look_up(format, info) && !used_worker => {
            return Err(PawketError::SourceUnavailable(LIVE.into()));
        }
        saved => saved?,
    };
    let title = if skips_look_up(format, info) || select::is_item(&format.id) {
        file.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(&info.title)
            .to_string()
    } else {
        info.title.clone()
    };
    let (file, extension, bytes, _converted) = match (plan.post, ffmpeg) {
        (None, _) => {
            // yt-dlp can exit cleanly after saving a site's refusal as the file.
            crate::sniff::require_media(&file).await?;
            let extension = file
                .extension()
                .and_then(|ext| ext.to_str())
                .ok_or(PawketError::NotMedia)?
                .to_string();
            (file, extension, bytes, None)
        }
        (Some((conversion, kbps)), Some(ffmpeg)) => {
            progress.set_total(None);
            let (converted, bytes) = convert::run_with_effort(
                ffmpeg,
                &file,
                None,
                work.path(),
                conversion,
                kbps,
                (format.id == "ytdlp-quick-mp3").then_some(7),
                &read_tags(&details).await,
            )
            .await?;
            let path = converted.to_path_buf();
            (
                path,
                conversion.extension().to_string(),
                bytes,
                Some(converted),
            )
        }
        (Some(_), None) => return Err(PawketError::ConverterUnavailable),
    };
    let (file, bytes, _captioned) = match ffmpeg {
        Some(ffmpeg) if !captions.is_empty() => {
            progress.set_total(None);
            captions::put_in(ffmpeg, file, bytes, &extension, &captions, work.path()).await
        }
        _ => (file, bytes, Vec::new()),
    };
    progress.set_written(bytes);
    progress.set_total(Some(bytes));
    let path = storage::commit_temporary(&file, directory, &title, &extension).await?;
    // `work` is removed on drop; the committed hard link keeps the file.
    drop(work);
    Ok(DownloadResult::new(&path, bytes, &info.source_url))
}

/// One yt-dlp run that saves `source` into `folder`; what it complained about
/// when it didn't.
async fn fetch(
    backend: &Backend,
    args: &[OsString],
    folder: &Path,
    source: &[OsString],
    progress: &Progress,
) -> Result<std::result::Result<(), Vec<u8>>> {
    let proxy = GuardProxy::start().await?;
    let mut command = backend.command(&proxy);
    // -P takes a plain path; only the -o template is expanded.
    command.args(args).arg("-P").arg(folder).args(source);
    let mut run = Run::spawn(command)?;
    let (stdout, stderr) = (run.stdout()?, run.stderr()?);
    let errors = tokio::spawn(read_capped(stderr, MAX_STDERR_BYTES));
    timeout(DOWNLOAD_TIMEOUT, watch_progress(stdout, progress))
        .await
        .map_err(|_| PawketError::Network("The download took too long".into()))??;
    // Any error above drops `run`, which stops yt-dlp and its FFmpeg.
    let status = run.finish(EXIT_TIMEOUT).await?;
    let (errors, _) = errors.await.unwrap_or_default();
    Ok(if status.success() {
        Ok(())
    } else {
        Err(errors)
    })
}

/// Whether a format ID spells out its own yt-dlp selection (such as
/// `ytdlp-1080p` or `ytdlp-mp3-128`), so a save can hand the link straight
/// to yt-dlp, which finds the streams as it saves, without reading the link
/// once more beforehand to list them. Playlist item IDs need that listing.
pub(crate) fn names_selection(id: &str, can_merge: bool) -> bool {
    !select::is_item(id) && select::plan(id, can_merge).is_some()
}

/// Follow yt-dlp's progress lines.
async fn watch_progress(stdout: tokio::process::ChildStdout, progress: &Progress) -> Result<()> {
    let mut lines = BufReader::new(stdout).lines();
    let mut tally = Tally::default();
    while let Some(line) = lines.next_line().await? {
        let Some((downloaded, total)) = parse::progress_line(&line) else {
            continue;
        };
        let written = tally.update(downloaded);
        progress.set_written(written);
        progress.set_total(if tally.finished == 0 { total } else { None });
    }
    Ok(())
}

/// The song's names yt-dlp wrote down, if it did.
async fn read_tags(details: &Path) -> tags::Tags {
    match tokio::fs::metadata(details).await {
        Ok(file) if file.len() <= tags::MAX_BYTES => tokio::fs::read_to_string(details)
            .await
            .map(|text| tags::Tags::from_details(&text))
            .unwrap_or_default(),
        _ => tags::Tags::default(),
    }
}

/// The one finished file yt-dlp left in its work directory.
async fn finished_file(work: &Path) -> Result<(PathBuf, u64)> {
    let mut entries = tokio::fs::read_dir(work).await?;
    let mut best: Option<(PathBuf, u64)> = None;
    while let Some(entry) = entries.next_entry().await? {
        let metadata = entry.metadata().await?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let partial = PARTIAL_SUFFIXES.iter().any(|suffix| name.ends_with(suffix));
        if !metadata.is_file() || partial {
            continue;
        }
        if best.as_ref().is_none_or(|(_, size)| metadata.len() > *size) {
            best = Some((entry.path(), metadata.len()));
        }
    }
    let (path, bytes) = best.ok_or_else(|| {
        PawketError::SourceUnavailable("yt-dlp finished without saving a file.".into())
    })?;
    if bytes == 0 {
        return Err(PawketError::NotMedia);
    }
    Ok((path, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_that_spell_out_a_selection_skip_the_look_up() {
        for id in [
            "ytdlp-1080p",
            "ytdlp-720p-mute",
            "ytdlp-mp3-128",
            "ytdlp-audio-m4a",
            "ytdlp-best",
            "ytdlp-quick-mp3",
        ] {
            assert!(names_selection(id, true), "{id}");
        }
        // Conversions need FFmpeg; other providers' IDs and items need a listing.
        assert!(!names_selection("ytdlp-mp3-128", false));
        assert!(names_selection("ytdlp-audio-m4a", false));
        for id in [
            "original",
            "original-as-mp3-128",
            "x-1-1280x720",
            "mp3",
            "ytdlp-",
            "ytdlp-99999p",
        ] {
            assert!(!names_selection(id, true), "{id}");
        }
        assert!(!names_selection(
            &format!("{}2-best", offer::ITEM_PREFIX),
            true
        ));
    }

    #[test]
    fn saves_that_skipped_the_look_up_are_told_apart() {
        let listed = MediaInfo {
            title: "Listed title".into(),
            ..Default::default()
        };
        let skipped = MediaInfo::default();
        let named = MediaFormat {
            id: "ytdlp-1080p".into(),
            ..Default::default()
        };
        assert!(!skips_look_up(&named, &listed));
        assert!(skips_look_up(&named, &skipped));
        for id in [QUICK_VIDEO, "ytdlp-quick-mp3", "ytdlp-quick-original"] {
            let quick = MediaFormat {
                id: id.into(),
                ..Default::default()
            };
            assert!(skips_look_up(&quick, &listed), "{id}");
        }
    }

    #[test]
    fn tally_adds_up_separate_tracks() {
        let mut tally = Tally::default();
        assert_eq!(tally.update(100), 100);
        assert_eq!(tally.update(300), 300);
        // The audio track starts from zero after the video finished.
        assert_eq!(tally.update(50), 350);
        assert_eq!(tally.update(80), 380);
    }

    #[tokio::test]
    async fn picks_the_finished_file_and_ignores_partials() {
        let dir = tempfile::tempdir().unwrap();
        tokio::fs::write(dir.path().join("clip.mp4"), b"video")
            .await
            .unwrap();
        tokio::fs::write(dir.path().join("clip.f137.mp4.part"), b"partial-bigger")
            .await
            .unwrap();
        let (path, bytes) = finished_file(dir.path()).await.unwrap();
        assert_eq!(
            (path.file_name().unwrap().to_str(), bytes),
            (Some("clip.mp4"), 5)
        );
    }

    #[tokio::test]
    async fn an_empty_work_directory_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(finished_file(dir.path()).await.is_err());
    }

    #[cfg(unix)]
    fn fake_ytdlp(dir: &Path, version: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(format!("yt-dlp-{version}"));
        std::fs::write(&path, format!("#!/bin/sh\necho {version}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_switched_yt_dlp_reaches_every_clone_and_keeps_logins() {
        let dir = tempfile::tempdir().unwrap();
        let engine = crate::Engine::new()
            .unwrap()
            .with_ytdlp(fake_ytdlp(dir.path(), "2026.11.23"))
            .await
            .unwrap()
            .with_cookies(CookieSource::browser("firefox").unwrap())
            .unwrap();
        let serving = engine.clone();
        let version = engine
            .replace_ytdlp(fake_ytdlp(dir.path(), "2026.12.12"))
            .await
            .unwrap();
        assert_eq!(version, "2026.12.12");
        assert_eq!(serving.ytdlp_version().as_deref(), Some("2026.12.12"));
        assert_eq!(serving.cookies_kind().as_deref(), Some("firefox"));
        // A copy that doesn't run changes nothing.
        let broken = dir.path().join("broken");
        std::fs::write(&broken, "#!/bin/sh\nexit 1\n").unwrap();
        assert!(engine.replace_ytdlp(broken).await.is_err());
        assert_eq!(serving.ytdlp_version().as_deref(), Some("2026.12.12"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_known_version_is_used_without_running_yt_dlp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let path = dir.path().join("yt-dlp");
        std::fs::write(
            &path,
            format!("#!/bin/sh\ntouch {}\necho 2026.11.23\n", ran.display()),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let engine = crate::Engine::new()
            .unwrap()
            .with_ytdlp_known(path.clone(), "2026.12.12".into())
            .await
            .unwrap();
        assert_eq!(engine.ytdlp_version().as_deref(), Some("2026.12.12"));
        assert!(!ran.exists(), "yt-dlp ran");
        // Still refused: a missing file, or a version yt-dlp would never print.
        let engine = crate::Engine::new().unwrap();
        let missing = dir.path().join("missing");
        assert!(engine
            .clone()
            .with_ytdlp_known(missing, "2026.12.12".into())
            .await
            .is_err());
        assert!(engine
            .with_ytdlp_known(path, "v1; rm".into())
            .await
            .is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn builder_calls_on_a_clone_leave_the_original_alone() {
        let dir = tempfile::tempdir().unwrap();
        let original = crate::Engine::new()
            .unwrap()
            .with_ytdlp(fake_ytdlp(dir.path(), "2026.11.23"))
            .await
            .unwrap();
        let other = original
            .clone()
            .with_ytdlp(fake_ytdlp(dir.path(), "2026.12.12"))
            .await
            .unwrap();
        assert_eq!(original.ytdlp_version().as_deref(), Some("2026.11.23"));
        assert_eq!(other.ytdlp_version().as_deref(), Some("2026.12.12"));
    }

    /// A stand-in for yt-dlp that writes down each link it's given, and
    /// answers only for links holding `serves`; others get Vimeo's refusal.
    #[cfg(unix)]
    async fn vimeo_backend(dir: &Path, serves: &str, login: bool) -> Backend {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("yt-dlp");
        let script = format!(
            r#"#!/bin/sh
for link; do :; done
[ "$link" = --version ] && echo 2026.12.12 && exit
echo "$link" >> '{}/asked'
case "$link" in
*{serves}*) echo '{{"title":"Clip","extractor_key":"Vimeo","url":"https://cdn.example.com/a.mp4","ext":"mp4","vcodec":"h264","acodec":"aac","height":360}}' ;;
*) echo 'ERROR: [vimeo] 1: Unable to download webpage: HTTP Error 401: Unauthorized' >&2; exit 1 ;;
esac
"#,
            dir.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let backend = check_executable(path).await.unwrap();
        if login {
            backend.with_cookies(CookieSource::browser("firefox").unwrap())
        } else {
            backend
        }
    }

    /// Looks a video up and says which links yt-dlp was given.
    #[cfg(unix)]
    async fn vimeo_look_up(serves: &str, login: bool) -> (Result<MediaInfo>, String) {
        let dir = tempfile::tempdir().unwrap();
        let backend = vimeo_backend(dir.path(), serves, login).await;
        let source = Url::parse("https://vimeo.com/76979871").unwrap();
        let answer = inspect(&backend, &source, Abilities::default()).await;
        let asked = std::fs::read_to_string(dir.path().join("asked")).unwrap();
        (
            answer.map(|(info, _)| info),
            asked.lines().collect::<Vec<_>>().join(" "),
        )
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "looks vimeo.com's address up, so it needs a network"]
    async fn a_login_uses_vimeos_own_page_and_then_its_player() {
        const PAGE: &str = "https://vimeo.com/76979871";
        const PLAYER: &str = "https://player.vimeo.com/video/76979871";
        let (info, asked) = vimeo_look_up("player.", false).await;
        assert!(info.is_ok());
        assert_eq!(asked, PLAYER);
        // Saving a choice goes back to the page that listed it.
        let (info, asked) = vimeo_look_up("//vimeo.com/", true).await;
        assert_eq!(info.unwrap().formats[0].url, PAGE);
        assert_eq!(asked, PAGE);
        // The login is for another site: the player still gets its turn.
        let (info, asked) = vimeo_look_up("player.", true).await;
        assert_eq!(info.unwrap().formats[0].url, PLAYER);
        assert_eq!(asked, format!("{PAGE} {PLAYER}"));
        for login in [false, true] {
            let error = vimeo_look_up("nothing", login).await.0.unwrap_err();
            assert!(error.to_string().contains("signed-in account"), "{error}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_run_wakes_the_failure_signal() {
        let dir = tempfile::tempdir().unwrap();
        let engine = crate::Engine::new()
            .unwrap()
            .with_ytdlp(fake_ytdlp(dir.path(), "2026.11.23"))
            .await
            .unwrap();
        let failures = engine.ytdlp_failures();
        let backend = engine.ytdlp.get().unwrap();
        let error = backend.error_from(b"ERROR: [youtube] abc: Unable to extract nsig");
        assert_eq!(error.code(), "source_unavailable");
        timeout(Duration::from_secs(1), failures.notified())
            .await
            .expect("the failure signal fired");
    }

    fn live_backend() -> Option<PathBuf> {
        std::env::var_os("PAWKET_TEST_YTDLP").map(PathBuf::from)
    }

    #[tokio::test]
    #[ignore = "requires PAWKET_TEST_YTDLP, PAWKET_TEST_FFMPEG and direct HTTPS access"]
    async fn downloads_into_a_percent_directory_through_the_proxy() {
        let backend = check_executable(live_backend().unwrap()).await.unwrap();
        let ffmpeg = std::env::var_os("PAWKET_TEST_FFMPEG").map(PathBuf::from);
        let source = Url::parse("https://www.youtube.com/watch?v=jNQXAC9IVRw").unwrap();
        let abilities = Abilities {
            merge: ffmpeg.is_some(),
            opus: false,
        };
        let (info, _) = inspect(&backend, &source, abilities).await.unwrap();
        let format = info.formats.last().unwrap();
        let parent = tempfile::tempdir().unwrap();
        // A literal %(...)s in the folder name must not be expanded.
        let directory = parent.path().join("100%(id)s");
        let progress = Progress::default();
        let saved = download_with_options(
            &backend,
            ffmpeg.as_deref(),
            &info,
            format,
            &directory,
            &progress,
            false,
        )
        .await
        .unwrap();
        assert!(saved.bytes > 1000);
        assert!(saved.path.starts_with(directory.to_str().unwrap()));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires PAWKET_TEST_YTDLP, PAWKET_TEST_FFMPEG and direct HTTPS access"]
    async fn a_video_comes_with_its_captions_inside() {
        const ID: &str = "jNQXAC9IVRw";
        let backend = check_executable(live_backend().unwrap()).await.unwrap();
        let ffmpeg = PathBuf::from(std::env::var_os("PAWKET_TEST_FFMPEG").unwrap());
        let (info, mut format) = tests_support::a_choice(ID);
        for is_ahead in [false, true] {
            if is_ahead {
                backend.read_ahead(ID);
            }
            for (id, has_captions) in [("ytdlp-everywhere", true), ("ytdlp-240p-mute", false)] {
                format.id = id.into();
                let folder = tempfile::tempdir().unwrap();
                let saved = download_with_options(
                    &backend,
                    Some(&ffmpeg),
                    &info,
                    &format,
                    folder.path(),
                    &Progress::default(),
                    false,
                )
                .await
                .unwrap();
                assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
                let read = Command::new(&ffmpeg)
                    .args(["-v", "error", "-i", &saved.path])
                    .args(["-map", "0:s?", "-f", "srt", "-"])
                    .output()
                    .await
                    .unwrap();
                let text = String::from_utf8_lossy(&read.stdout);
                assert_eq!(text.contains("elephants"), has_captions, "{id}: {text}");
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests_support {
    use super::*;
    use crate::MediaKind;
    use std::os::unix::fs::PermissionsExt;

    /// The sound of a YouTube video, as a look-up lists it.
    pub(super) fn a_choice(id: &str) -> (MediaInfo, MediaFormat) {
        let url = format!("https://www.youtube.com/watch?v={id}");
        let info = MediaInfo {
            source_url: url.clone(),
            title: "Clip".into(),
            formats: Vec::new(),
            provider: PROVIDER.into(),
            unsupported: Vec::new(),
            thumbnail_url: None,
            captions: Vec::new(),
        };
        let format = MediaFormat {
            id: "ytdlp-audio-m4a".into(),
            url,
            extension: "m4a".into(),
            mime_type: "audio/mp4".into(),
            kind: MediaKind::Audio,
            size_bytes: None,
            label: None,
            width: None,
            height: None,
            bitrate: None,
            duration_ms: None,
            has_audio: None,
            item: None,
            conversion: None,
            audio_source_url: None,
            choice: None,
        };
        (info, format)
    }

    /// A stand-in for yt-dlp that writes down what each run was for: `read`
    /// a video's details, or save from those (`early`) or from the `link`.
    /// The kind of run named `broken` fails after leaving a part behind.
    pub(super) async fn scripted(dir: &Path, broken: &str) -> Backend {
        let path = dir.join("yt-dlp");
        let script = format!(
            r#"#!/bin/sh
kind=link
while [ $# -gt 0 ]; do
  case "$1" in
  --version) echo 2026.12.12; exit ;;
  -J) kind=read ;;
  --load-info-json) kind=early; grep -q Clip "$2" || exit 9 ;;
  -P) folder=$2 ;;
  esac
  shift
done
echo $kind >> '{0}/asked'
[ $kind = read ] || printf '\000\000\000\030ftypM4A 0000' > "$folder/Clip.m4a"
[ $kind = '{broken}' ] && echo 'ERROR: HTTP Error 403: Forbidden' >&2 && exit 1
[ $kind = read ] && echo '{{"title":"Clip"}}'
exit 0
"#,
            dir.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        check_executable(path).await.unwrap()
    }
}
