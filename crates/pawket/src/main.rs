mod acquire;
mod artifact;
mod folder;
mod history;
mod ingest;
mod jobs;
mod mcp;
mod music;
mod policy;
mod server;
mod tools;
mod transcript;
mod ytdlp_checks;
mod ytdlp_update;

use clap::{Parser, Subcommand};
use pawket_core::{CookieSource, Engine};
use std::{net::IpAddr, path::PathBuf, sync::Arc};
use url::Url;
use ytdlp_checks::{Checks, Fingerprint};
use ytdlp_update::Updater;

#[derive(Parser)]
#[command(
    name = "pawket",
    version,
    about = "One Rust media engine. Web, browser, terminal, and agents."
)]
struct Cli {
    /// Enable conversion of supported media using this local FFmpeg executable.
    /// Found on PATH automatically when not given.
    #[arg(long, global = true, env = "PAWKET_FFMPEG")]
    ffmpeg: Option<PathBuf>,
    /// Try YouTube videos that expose direct files in their public player.
    #[arg(long, global = true, env = "PAWKET_YOUTUBE_PREVIEW")]
    youtube_preview: bool,
    /// Use this local yt-dlp executable for other sites, DASH streams and playlists.
    /// Found on PATH automatically when not given.
    #[arg(long = "yt-dlp", global = true, env = "PAWKET_YTDLP")]
    ytdlp: Option<PathBuf>,
    /// Use your logins from this browser (chrome, firefox, safari, brave, edge,
    /// chromium, opera, vivaldi, whale; add :PROFILE for a specific profile).
    #[arg(
        long,
        global = true,
        env = "PAWKET_COOKIES_FROM_BROWSER",
        conflicts_with = "cookies"
    )]
    cookies_from_browser: Option<String>,
    /// Use logins from this Netscape-format cookies file. yt-dlp refreshes it in place.
    #[arg(long, global = true, env = "PAWKET_COOKIES")]
    cookies: Option<PathBuf>,
    /// Write down speech for `ingest` with this whisper.cpp executable.
    /// `whisper-cli` is found on PATH automatically when not given.
    #[arg(long, global = true, env = "PAWKET_WHISPER")]
    whisper: Option<PathBuf>,
    /// The whisper.cpp model file for that, such as ggml-base.bin. Pawket
    /// doesn't download models.
    #[arg(long, global = true, env = "PAWKET_WHISPER_MODEL")]
    whisper_model: Option<PathBuf>,
    /// Don't look for FFmpeg, yt-dlp and whisper-cli on PATH; use only the paths given.
    #[arg(long, global = true, env = "PAWKET_NO_DETECT")]
    no_detect: bool,
    /// Don't update yt-dlp. Otherwise, when Pawket finds yt-dlp, it keeps a
    /// current copy in its own folder (checked at most daily, and soon after a
    /// yt-dlp run fails) and falls back to the found copy if that one fails.
    #[arg(
        long = "no-yt-dlp-update",
        global = true,
        env = "PAWKET_NO_YTDLP_UPDATE"
    )]
    no_ytdlp_update: bool,
    /// Where Pawket keeps the yt-dlp it updates.
    #[arg(
        long = "yt-dlp-dir",
        global = true,
        env = "PAWKET_YTDLP_DIR",
        hide = true
    )]
    ytdlp_dir: Option<PathBuf>,
    /// Fetch yt-dlp updates from this mirror of its GitHub releases.
    #[arg(
        long = "yt-dlp-releases",
        global = true,
        env = "PAWKET_YTDLP_RELEASES",
        hide = true,
        value_parser = releases_url
    )]
    ytdlp_releases: Option<Url>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Inspect the real downloadable formats available at a public HTTPS URL.
    Inspect { url: String },
    /// Save an original file or explicitly select an offered conversion.
    Get {
        url: String,
        #[arg(short, long, default_value = "downloads")]
        output: PathBuf,
        /// Save into this folder inside Downloads/Pawket instead, such as
        /// "ipod music". Made when it's missing.
        #[arg(long, value_name = "NAME", conflicts_with = "output")]
        folder: Option<String>,
        /// A format ID from `inspect` (such as ytdlp-1080p), or `mp3` for a
        /// quick 128 kbps MP3. Without it, the first format inspect lists.
        #[arg(long)]
        format: Option<String>,
    },
    /// Turn a link into text and key pictures an AI agent can use, saved as
    /// a JSON file with the pictures beside it. Uses the site's captions, or
    /// Whisper on this computer when there are none.
    Ingest {
        #[arg(required_unless_present = "manifest", conflicts_with = "manifest")]
        url: Option<String>,
        #[arg(short, long, default_value = "downloads")]
        output: PathBuf,
        /// Read an earlier ingest in the output folder instead of a link.
        #[arg(long, value_name = "FILE", conflicts_with_all = ["lang", "max_frames"])]
        manifest: Option<String>,
        /// The language to read, such as en or pt-BR.
        #[arg(long)]
        lang: Option<String>,
        /// The most key pictures to save (default 12, 0 for none, at most 50).
        #[arg(long, value_name = "N")]
        max_frames: Option<u32>,
        /// Print the text from this time on. The saved file always has all of it.
        #[arg(long, value_name = "MS")]
        from_ms: Option<u64>,
        /// The most minutes of speech to write down.
        #[arg(long, value_name = "N", default_value_t = policy::DEFAULT_MAX_SPEECH_MINUTES)]
        max_speech_minutes: u32,
    },
    /// Start the local website and authenticated HTTP API.
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: IpAddr,
        #[arg(long, default_value_t = 3987)]
        port: u16,
        #[arg(long, default_value = ".local/transfers")]
        output: PathBuf,
        /// Serve a web asset directory instead of the embedded interface.
        #[arg(long)]
        assets: Option<PathBuf>,
        /// Open the local Pawket page in the default browser.
        #[arg(long)]
        open: bool,
    },
    /// Run an MCP server over stdio. Stdout contains protocol messages only.
    Mcp {
        #[arg(short, long, default_value = "downloads")]
        output: PathBuf,
        /// Only allow links on this site and its subdomains. Repeat for more
        /// sites; leave out to allow any public site.
        #[arg(long = "allow-site", value_name = "SITE")]
        allow_sites: Vec<String>,
        /// Let the agent inspect links but never save.
        #[arg(long)]
        read_only: bool,
        /// The most files this session may save.
        #[arg(long, value_name = "N")]
        max_saves: Option<u32>,
        /// The most megabytes this session may save in all.
        #[arg(long, value_name = "MB")]
        max_session_mb: Option<u64>,
        /// The most links one batch may hold (default 10, at most 50).
        #[arg(long, value_name = "N")]
        max_batch: Option<usize>,
        /// The most minutes of one link's speech pawket_ingest writes down.
        #[arg(long, value_name = "N", default_value_t = policy::DEFAULT_MAX_SPEECH_MINUTES)]
        max_speech_minutes: u32,
    },
    /// Report supported inputs and the boundaries of this release.
    Capabilities,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if !cli.no_detect {
        tools::widen_path();
    }
    start(cli)
}

#[tokio::main]
async fn start(cli: Cli) -> anyhow::Result<()> {
    let engine = Engine::new()?.with_youtube_preview(cli.youtube_preview);
    let detect = |name: &str| (!cli.no_detect).then(|| tools::find(name)).flatten();
    let mut setup = Vec::new();
    // Pawket's own folder remembers FFmpeg and yt-dlp checks, unless
    // --no-detect asks it to use only what it's given and no folder is named.
    let checks = cli
        .ytdlp_dir
        .clone()
        .or_else(|| (!cli.no_detect).then(ytdlp_update::default_dir).flatten())
        .map(Checks::new);
    let one_shot = cli.command.is_one_shot();
    let check_use = CheckUse {
        store: checks.as_ref(),
        reuse: one_shot,
    };
    // An explicit path must work. A program found on PATH is used only if
    // it passes the same checks; otherwise Pawket carries on without it.
    let engine = match (cli.ffmpeg.clone(), detect("ffmpeg")) {
        (Some(executable), _) => use_ffmpeg(engine, executable, check_use).await?,
        (None, Some(found)) => match use_ffmpeg(engine.clone(), found.clone(), check_use).await {
            Ok(engine) => {
                setup.push(format!("FFmpeg: {}", found.display()));
                engine
            }
            Err(_) => {
                setup.push(format!(
                    "FFmpeg at {} lacks needed encoders; conversions are off",
                    found.display()
                ));
                engine
            }
        },
        (None, None) => engine,
    };
    // An explicit --yt-dlp is used as given and never replaced.
    let updater = (cli.ytdlp.is_none() && !cli.no_detect && !cli.no_ytdlp_update)
        .then(|| {
            let dir = cli.ytdlp_dir.clone().or_else(ytdlp_update::default_dir)?;
            let updater = Updater::new(dir, ytdlp_update::this_asset()?);
            Some(match cli.ytdlp_releases.clone() {
                Some(mirror) => updater.with_releases(mirror),
                None => updater,
            })
        })
        .flatten();
    let found = detect("yt-dlp");
    let updated = updater.as_ref().and_then(Updater::installed);
    // Only keep yt-dlp current where the computer has one to begin with.
    let updater = updater.filter(|_| found.is_some() || updated.is_some());
    let sources = YtdlpSources {
        explicit: cli.ytdlp.clone(),
        found,
        updated,
    };
    let engine =
        engine_with_ytdlp(engine, sources, check_use, updater.as_ref(), &mut setup).await?;
    let engine = match (cli.cookies_from_browser, cli.cookies) {
        (Some(browser), _) => engine.with_cookies(CookieSource::browser(&browser)?)?,
        (None, Some(file)) => engine.with_cookies(CookieSource::file(file).await?)?,
        (None, None) => engine,
    };
    let whisper = cli.whisper.or_else(|| detect("whisper-cli"));
    let engine = engine.with_whisper(whisper, cli.whisper_model)?;
    let outcome = run(cli.command, engine.clone(), setup, updater).await;
    if outcome.is_err() && one_shot {
        // The failure may be yt-dlp's or FFmpeg's: ask them again next time.
        if let Some(checks) = &checks {
            for path in [engine.ytdlp_executable(), engine.ffmpeg_executable()]
                .into_iter()
                .flatten()
            {
                checks.forget(&path);
            }
        }
    }
    outcome
}

async fn run(
    command: Command,
    engine: Engine,
    setup: Vec<String>,
    updater: Option<Updater>,
) -> anyhow::Result<()> {
    match command {
        Command::Inspect { url } => println!(
            "{}",
            serde_json::to_string_pretty(
                &ytdlp_update::with_newer_if_needed(&engine, updater.as_ref(), || {
                    engine.inspect(&url)
                })
                .await?
            )?
        ),
        Command::Get {
            url,
            output,
            folder,
            format,
        } => {
            let output = match folder {
                Some(name) => folder::named_in(&folder::usual()?, &name)?,
                None => output,
            };
            let result = ytdlp_update::with_newer_if_needed(&engine, updater.as_ref(), || {
                engine.download(&url, &output, format.as_deref())
            })
            .await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Ingest {
            url,
            output,
            manifest,
            lang,
            max_frames,
            from_ms,
            max_speech_minutes,
        } => {
            if url.is_some() {
                tokio::fs::create_dir_all(&output).await?;
            }
            let output = tokio::fs::canonicalize(&output).await?;
            let policy = policy::Policy::default().with_max_speech_minutes(max_speech_minutes);
            let agent =
                acquire::Agent::new(engine, output, policy).with_updater(updater.map(Arc::new));
            let request = ingest::IngestRequest {
                url,
                manifest,
                lang,
                max_frames,
                from_ms,
            };
            // Whisper runs in a process group of its own, so Ctrl+C doesn't
            // reach it. Dropping the work stops it and cleans up.
            let done = tokio::select! {
                done = agent.ingest(&request) => done,
                () = server::shutdown_signal() => anyhow::bail!("Stopped."),
            };
            let done = done.map_err(|error| anyhow::Error::msg(error.message))?;
            println!("{}", serde_json::to_string_pretty(&done)?);
        }
        Command::Serve {
            host,
            port,
            output,
            assets,
            open,
        } => {
            for line in &setup {
                eprintln!("{line}");
            }
            if let Some(updater) = updater {
                ytdlp_update::spawn(engine.clone(), Arc::new(updater));
            }
            server::run(engine, host, port, output, assets, open).await?
        }
        Command::Mcp {
            output,
            allow_sites,
            read_only,
            max_saves,
            max_session_mb,
            max_batch,
            max_speech_minutes,
        } => {
            let updater = updater.map(Arc::new);
            if let Some(updater) = &updater {
                ytdlp_update::spawn(engine.clone(), updater.clone());
            }
            let policy = policy::Policy::new(
                &allow_sites,
                read_only,
                max_saves,
                max_session_mb,
                max_batch,
            )
            .map_err(anyhow::Error::msg)?
            .with_max_speech_minutes(max_speech_minutes);
            mcp::run(engine, output, policy, updater).await?
        }
        Command::Capabilities => println!(
            "{}",
            serde_json::to_string_pretty(&server::capabilities(&engine))?
        ),
    }
    Ok(())
}

impl Command {
    /// Commands that do one thing and exit, where starting yt-dlp just to
    /// ask its version is a large share of the time. The server and the
    /// agent tool check at start, then recover from failures by updating.
    fn is_one_shot(&self) -> bool {
        matches!(
            self,
            Command::Inspect { .. }
                | Command::Get { .. }
                | Command::Ingest { .. }
                | Command::Capabilities
        )
    }
}

/// Where yt-dlp checks are remembered, and whether this run may reuse one.
#[derive(Clone, Copy)]
struct CheckUse<'a> {
    store: Option<&'a Checks>,
    reuse: bool,
}

/// The yt-dlp copies on offer: one named on the command line, or the one
/// found on PATH and the one the updater installed.
struct YtdlpSources {
    explicit: Option<PathBuf>,
    found: Option<PathBuf>,
    updated: Option<(PathBuf, String)>,
}

/// An explicit --yt-dlp must work and is never replaced; otherwise the
/// newer of the found and updated copies that runs is used.
async fn engine_with_ytdlp(
    engine: Engine,
    sources: YtdlpSources,
    check_use: CheckUse<'_>,
    updater: Option<&Updater>,
    setup: &mut Vec<String>,
) -> pawket_core::Result<Engine> {
    if let Some(executable) = sources.explicit {
        return use_ytdlp(engine, executable, check_use).await;
    }
    let (engine, broken) =
        choose_ytdlp(engine, sources.found, sources.updated, check_use, setup).await;
    if let (Some(version), Some(updater)) = (broken, updater) {
        let _ = updater.discard(&version);
    }
    Ok(engine)
}

/// Set up yt-dlp. A one-off command reuses an earlier check of the same,
/// unchanged file; otherwise yt-dlp is asked its version, and the answer is
/// remembered for next time. A failed check forgets any earlier one.
async fn use_ytdlp(
    engine: Engine,
    executable: PathBuf,
    check_use: CheckUse<'_>,
) -> pawket_core::Result<Engine> {
    // Identify the file before asking it, so a file replaced meanwhile is
    // never paired with the old answer, and run the file identified.
    let file = check_use.store.and_then(|_| Fingerprint::of(&executable));
    let target = file
        .as_ref()
        .map_or_else(|| executable.clone(), |file| file.path().to_path_buf());
    let known = check_use
        .store
        .filter(|_| check_use.reuse)
        .zip(file.as_ref())
        .and_then(|(store, file)| store.known(file));
    if let Some(version) = known {
        if let Ok(engine) = engine
            .clone()
            .with_ytdlp_known(target.clone(), version)
            .await
        {
            return Ok(engine);
        }
    }
    match engine.with_ytdlp(target.clone()).await {
        Ok(engine) => {
            if let (Some(store), Some(file), Some(version)) =
                (check_use.store, file, engine.ytdlp_version())
            {
                store.remember(file, &version);
            }
            Ok(engine)
        }
        Err(error) => {
            if let Some(store) = check_use.store {
                store.forget(&target);
            }
            Err(error)
        }
    }
}

/// What a passed FFmpeg check is remembered as: it has what Pawket needs,
/// and whether it also has libopus. Stored beside yt-dlp's checks.
const FFMPEG_CHECKED: &str = "ffmpeg";
const FFMPEG_CHECKED_OPUS: &str = "ffmpeg+opus";

/// Set up FFmpeg. Checking it starts it twice, about 40 ms in all, so a
/// one-off command reuses an earlier check of the same, unchanged file, as
/// for yt-dlp; otherwise it's checked and the answer remembered. A failed
/// check forgets any earlier one.
async fn use_ffmpeg(
    engine: Engine,
    executable: PathBuf,
    check_use: CheckUse<'_>,
) -> pawket_core::Result<Engine> {
    let file = check_use.store.and_then(|_| Fingerprint::of(&executable));
    let target = file
        .as_ref()
        .map_or_else(|| executable.clone(), |file| file.path().to_path_buf());
    let known = check_use
        .store
        .filter(|_| check_use.reuse)
        .zip(file.as_ref())
        .and_then(|(store, file)| store.known(file));
    let opus = match known.as_deref() {
        Some(FFMPEG_CHECKED) => Some(false),
        Some(FFMPEG_CHECKED_OPUS) => Some(true),
        _ => None,
    };
    if let Some(opus) = opus {
        if let Ok(engine) = engine.clone().with_ffmpeg_known(target.clone(), opus).await {
            return Ok(engine);
        }
    }
    match engine.with_ffmpeg(target.clone()).await {
        Ok(engine) => {
            if let (Some(store), Some(file)) = (check_use.store, file) {
                let opus = engine.optional_encoders().contains(&"opus");
                store.remember(
                    file,
                    if opus {
                        FFMPEG_CHECKED_OPUS
                    } else {
                        FFMPEG_CHECKED
                    },
                );
            }
            Ok(engine)
        }
        Err(error) => {
            if let Some(store) = check_use.store {
                store.forget(&target);
            }
            Err(error)
        }
    }
}

/// Use the newer of the yt-dlp found on PATH (often the one that shipped
/// with Pawket) and the copy the updater installed. Either one that fails
/// to run is skipped in favour of the other. Also returns the version of
/// an updated copy that didn't run.
async fn choose_ytdlp(
    engine: Engine,
    found: Option<PathBuf>,
    updated: Option<(PathBuf, String)>,
    check_use: CheckUse<'_>,
    setup: &mut Vec<String>,
) -> (Engine, Option<String>) {
    let try_path = |path: Option<PathBuf>| {
        let engine = engine.clone();
        async move {
            match path {
                Some(path) => Some(use_ytdlp(engine, path, check_use).await),
                None => None,
            }
        }
    };
    let (shipped, newer) = tokio::join!(
        try_path(found.clone()),
        try_path(updated.as_ref().map(|(path, _)| path.clone()))
    );
    let version = |engine: &Engine| engine.ytdlp_version().unwrap_or_default();
    let broken = match &newer {
        Some(Err(_)) => updated.as_ref().map(|(_, version)| version.clone()),
        _ => None,
    };
    let engine = match (shipped, newer) {
        (shipped, Some(Ok(newer)))
            if shipped.as_ref().is_none_or(|shipped| match shipped {
                Ok(shipped) => ytdlp_update::is_newer(&version(&newer), &version(shipped)),
                Err(_) => true,
            }) =>
        {
            if let Some((path, _)) = &updated {
                setup.push(format!("yt-dlp: {} (updated)", path.display()));
            }
            newer
        }
        (Some(Ok(shipped)), newer) => {
            if let (Some(Err(_)), Some((path, _))) = (&newer, &updated) {
                setup.push(format!(
                    "The updated yt-dlp at {} didn't run; using the one Pawket found",
                    path.display()
                ));
            }
            if let Some(path) = &found {
                setup.push(format!("yt-dlp: {}", path.display()));
            }
            shipped
        }
        _ => {
            if let Some(path) = &found {
                setup.push(format!(
                    "yt-dlp at {} didn't run; more sites are off until an update installs",
                    path.display()
                ));
            }
            engine
        }
    };
    (engine, broken)
}

/// A releases mirror must use HTTPS, except on this computer.
fn releases_url(value: &str) -> Result<Url, String> {
    let mut url = Url::parse(value).map_err(|error| error.to_string())?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("use an https:// address".into());
    }
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    Ok(url)
}
