//! Keeps the yt-dlp that Pawket runs current.
//!
//! The installers ship a fixed yt-dlp, and sites like YouTube change often
//! enough that an old copy stops working. Pawket looks for a newer release
//! when it starts (at most once a day while it runs) and again soon after a
//! yt-dlp run fails; a one-off command looks only after such a failure, then
//! runs again on what it found. A newer copy is downloaded from yt-dlp's GitHub
//! releases, checked against the SHA2-256SUMS file published with that
//! release, test-run, and only then switched in. Each version lives in its
//! own folder under the tools directory and `state.json` names the current
//! one, so an interrupted update never leaves a half-written executable in
//! use, and the copy that shipped with Pawket stays untouched as the
//! fallback.

use futures_util::{FutureExt, StreamExt};
use pawket_core::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, TryLockError},
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::io::AsyncWriteExt;
use url::Url;

/// yt-dlp's official release downloads.
pub(crate) const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases/";
/// The checksum list yt-dlp publishes with every release.
const SUMS: &str = "SHA2-256SUMS";
/// Look at most this often while everything works.
pub(crate) const DAILY: Duration = Duration::from_secs(24 * 60 * 60);
/// Look this soon after a yt-dlp run fails.
pub(crate) const AFTER_FAILURE: Duration = Duration::from_secs(30 * 60);
/// Wait at least this long after a check that couldn't finish.
const RETRY: Duration = Duration::from_secs(15 * 60);
/// How often the background task wakes to see whether a check is due.
const TICK: Duration = Duration::from_secs(60 * 60);
const MAX_SUMS_BYTES: usize = 64 * 1024;
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// First runs of a fresh copy can be slow while the OS scans it.
const TRY_RUN_TIMEOUT: Duration = Duration::from_secs(90);
/// Staging folders older than this belong to an update that died.
const STALE_STAGING: Duration = Duration::from_secs(60 * 60);

/// Which yt-dlp release file runs on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Asset {
    /// The file name in the release, as listed in SHA2-256SUMS.
    pub name: &'static str,
    /// For archives, the executable inside; `None` for a single executable.
    pub entry: Option<&'static str>,
}

/// The release file for an OS and CPU (`std::env::consts` names).
pub(crate) fn asset_for(os: &str, arch: &str, musl: bool) -> Option<Asset> {
    let single = |name| Some(Asset { name, entry: None });
    match (os, arch) {
        ("linux", "x86_64") if musl => single("yt-dlp_musllinux"),
        ("linux", "aarch64") if musl => single("yt-dlp_musllinux_aarch64"),
        ("linux", "x86_64") => single("yt-dlp_linux"),
        ("linux", "aarch64") => single("yt-dlp_linux_aarch64"),
        // The folder build starts much faster than the one-file build, and
        // it is what the macOS app ships.
        ("macos", "x86_64" | "aarch64") => Some(Asset {
            name: "yt-dlp_macos.zip",
            entry: Some("yt-dlp_macos"),
        }),
        ("windows", "x86_64") => single("yt-dlp.exe"),
        ("windows", "aarch64") => single("yt-dlp_arm64.exe"),
        _ => None,
    }
}

/// The release file for this build.
pub(crate) fn this_asset() -> Option<Asset> {
    asset_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    )
}

/// The per-user folder Pawket keeps updated tools in.
pub(crate) fn default_dir() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|profile| PathBuf::from(profile).join("AppData").join("Local"))
            })?
            .join("Pawket")
    } else if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support/Pawket")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home().map(|home| home.join(".local/share")))?
            .join("pawket")
    };
    Some(base.join("yt-dlp"))
}

/// A yt-dlp the updater installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Installed {
    pub version: String,
    /// The executable, relative to the tools directory.
    path: PathBuf,
    sha256: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// Unix seconds of the last check that finished.
    #[serde(default)]
    checked_at: u64,
    /// Unix seconds of the last check that went wrong. One that was cut off,
    /// because Pawket closed, isn't noted and doesn't delay the next.
    #[serde(default)]
    failed_at: u64,
    #[serde(default)]
    current: Option<Installed>,
    #[serde(default)]
    previous: Option<Installed>,
    /// A release that failed to run here; skipped until a newer one.
    #[serde(default)]
    rejected: Option<String>,
}

/// What a check did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Checked too recently, or another Pawket is checking; nothing was
    /// fetched.
    NotDue,
    /// The newest release is no newer than the copy in use.
    UpToDate { latest: String },
    /// A newer copy is installed at this path, with this version.
    Installed { path: PathBuf, version: String },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum UpdateError {
    #[error("couldn't reach yt-dlp's releases ({0})")]
    Network(String),
    #[error("yt-dlp's releases answered {0}")]
    Http(u16),
    #[error("yt-dlp's latest release link didn't name a version")]
    NoVersion,
    #[error("yt-dlp's checksum list doesn't include {0}")]
    NotListed(&'static str),
    #[error("the download didn't match yt-dlp's published checksum")]
    ChecksumMismatch,
    #[error("the download is larger than expected")]
    TooLarge,
    #[error("the new yt-dlp didn't run here")]
    DidNotRun,
    #[error("couldn't install the new yt-dlp: {0}")]
    Storage(String),
}

impl From<std::io::Error> for UpdateError {
    fn from(error: std::io::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

impl From<reqwest::Error> for UpdateError {
    fn from(error: reqwest::Error) -> Self {
        Self::Network(error.without_url().to_string())
    }
}

type Result<T> = std::result::Result<T, UpdateError>;

/// The lock on the tools folder. Closing the file isn't enough: a program
/// started at that moment has a copy of it for an instant, and the lock
/// would last as long.
struct Claim(File);

impl Drop for Claim {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(crate) struct Updater {
    dir: PathBuf,
    asset: Asset,
    releases: Url,
    /// One check at a time per process.
    gate: tokio::sync::Mutex<()>,
    /// Held from before a check until the engine runs what it installed.
    switching: tokio::sync::Mutex<()>,
}

impl Updater {
    pub(crate) fn new(dir: PathBuf, asset: Asset) -> Self {
        Self {
            dir,
            asset,
            releases: Url::parse(RELEASES).expect("valid releases URL"),
            gate: Default::default(),
            switching: Default::default(),
        }
    }

    /// Use another releases address with the same layout as GitHub's (a
    /// mirror, or a local server in tests). It must end with a slash.
    pub(crate) fn with_releases(mut self, releases: Url) -> Self {
        self.releases = releases;
        self
    }

    /// The installed copy, if there is one and its executable is present.
    pub(crate) fn installed(&self) -> Option<(PathBuf, String)> {
        let current = self.load().current?;
        let path = self.dir.join(&current.path);
        path.is_file().then_some((path, current.version))
    }

    /// Whether a check with this gap would fetch anything now.
    pub(crate) fn due(&self, gap: Duration) -> bool {
        let state = self.load();
        let now = now();
        let since = |then: u64| Duration::from_secs(now.saturating_sub(then));
        // A clock set back makes `then` lie in the future: check anyway.
        let finished = state.checked_at > now || since(state.checked_at) >= gap;
        let retried = state.failed_at > now || since(state.failed_at) >= RETRY.min(gap);
        finished && retried
    }

    /// Look for a release newer than `in_use` (the version running now)
    /// and the installed copy, and install it. Does nothing if the last
    /// check finished less than `gap` ago.
    pub(crate) async fn check(&self, in_use: Option<&str>, gap: Duration) -> Result<Outcome> {
        let _one_at_a_time = self.gate.lock().await;
        if !self.due(gap) {
            return Ok(Outcome::NotDue);
        }
        tokio::fs::create_dir_all(&self.dir).await?;
        let Some(_claim) = self.claim()? else {
            return Ok(Outcome::NotDue);
        };
        // Another Pawket may have finished a check just before the claim.
        if !self.due(gap) {
            return Ok(Outcome::NotDue);
        }
        self.clean_staging();
        let outcome = self.look(in_use).await;
        if outcome.is_err() {
            let mut state = self.load();
            state.failed_at = now();
            self.save(&state)?;
        }
        outcome
    }

    /// Hold the tools folder for one check. Nothing when another Pawket has
    /// it. The system lets go if this one is closed part-way.
    fn claim(&self) -> Result<Option<Claim>> {
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("check.lock"))?;
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => Ok(None),
            // Some network folders can't lock: check without it.
            Ok(()) | Err(TryLockError::Error(_)) => Ok(Some(Claim(file))),
        }
    }

    async fn look(&self, in_use: Option<&str>) -> Result<Outcome> {
        let mut state = self.load();
        let latest = self.latest_version().await?;
        let newest_here = [in_use, state.current.as_ref().map(|c| c.version.as_str())]
            .into_iter()
            .flatten()
            .max_by(|a, b| compare_versions(a, b));
        let wanted = newest_here.is_none_or(|here| is_newer(&latest, here))
            && state.rejected.as_deref() != Some(latest.as_str());
        if !wanted {
            state.checked_at = now();
            self.save(&state)?;
            return Ok(Outcome::UpToDate { latest });
        }

        let expected = self.published_checksum(&latest).await?;
        let installed = self.install(&latest, &expected).await?;
        let path = self.dir.join(&installed.path);
        let mut state = self.load();
        state.previous = state.current.take();
        state.current = Some(installed);
        state.checked_at = now();
        self.save(&state)?;
        self.prune(&state);
        Ok(Outcome::Installed {
            path,
            version: latest,
        })
    }

    /// The installed `version` didn't work here: go back to the copy
    /// before it and skip this release until a newer one comes out.
    pub(crate) fn reject(&self, version: &str) -> Result<()> {
        let mut state = self.load();
        if state.current.as_ref().is_some_and(|c| c.version == version) {
            state.current = state.previous.take();
        }
        state.rejected = Some(version.to_string());
        self.save(&state)?;
        self.prune(&state);
        Ok(())
    }

    /// The installed `version` no longer runs (for example the file was
    /// damaged): drop it and check again soon, so a fresh copy replaces it.
    pub(crate) fn discard(&self, version: &str) -> Result<()> {
        let mut state = self.load();
        if state.current.as_ref().is_some_and(|c| c.version == version) {
            state.current = state.previous.take();
        }
        state.checked_at = 0;
        state.failed_at = 0;
        self.save(&state)?;
        self.prune(&state);
        Ok(())
    }

    /// The newest release's version, read from where GitHub's "latest"
    /// download link redirects, so no API rate limit applies.
    async fn latest_version(&self) -> Result<String> {
        let link = self.release_url(&["latest", "download", SUMS]);
        let client = client(reqwest::redirect::Policy::none())?;
        let response = client.get(link.clone()).send().await?;
        if !response.status().is_redirection() {
            return Err(UpdateError::Http(response.status().as_u16()));
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| link.join(value).ok())
            .ok_or(UpdateError::NoVersion)?;
        version_in(&location).ok_or(UpdateError::NoVersion)
    }

    async fn published_checksum(&self, version: &str) -> Result<String> {
        let link = self.release_url(&["download", version, SUMS]);
        let response = client(reqwest::redirect::Policy::limited(5))?
            .get(link)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(UpdateError::Http(response.status().as_u16()));
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk?);
            if body.len() > MAX_SUMS_BYTES {
                return Err(UpdateError::TooLarge);
            }
        }
        checksum_for(&String::from_utf8_lossy(&body), self.asset.name)
            .ok_or(UpdateError::NotListed(self.asset.name))
    }

    /// Download, verify, unpack and test-run `version` in a staging
    /// folder, then move the folder into place in one rename.
    async fn install(&self, version: &str, expected: &str) -> Result<Installed> {
        let staging = self
            .dir
            .join(format!("staging-{}", uuid::Uuid::new_v4().simple()));
        tokio::fs::create_dir_all(&staging).await?;
        let result = self.stage(version, expected, &staging).await;
        let entry = match result {
            Ok(entry) => entry,
            Err(error) => {
                let _ = tokio::fs::remove_dir_all(&staging).await;
                return Err(error);
            }
        };
        let versions = self.dir.join("versions");
        tokio::fs::create_dir_all(&versions).await?;
        let target = versions.join(version);
        if target.exists() {
            // Left by an update that stopped before recording it.
            let _ = tokio::fs::remove_dir_all(&target).await;
        }
        if let Err(error) = tokio::fs::rename(&staging, &target).await {
            let _ = tokio::fs::remove_dir_all(&staging).await;
            return Err(error.into());
        }
        Ok(Installed {
            version: version.to_string(),
            path: PathBuf::from("versions").join(version).join(entry),
            sha256: expected.to_string(),
        })
    }

    /// Returns the executable's path inside `staging`.
    async fn stage(&self, version: &str, expected: &str, staging: &Path) -> Result<PathBuf> {
        let link = self.release_url(&["download", version, self.asset.name]);
        let download = staging.join(self.asset.name);
        let actual = fetch_to(&link, &download).await?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(UpdateError::ChecksumMismatch);
        }
        let entry = match self.asset.entry {
            None => {
                let name = PathBuf::from(executable_name());
                tokio::fs::rename(&download, staging.join(&name)).await?;
                name
            }
            Some(entry) => {
                unpack(&download, staging).await?;
                tokio::fs::remove_file(&download).await?;
                PathBuf::from(entry)
            }
        };
        let executable = staging.join(&entry);
        make_executable(&executable)?;
        try_run(&executable).await?;
        Ok(entry)
    }

    fn release_url(&self, segments: &[&str]) -> Url {
        let mut url = self.releases.clone();
        url.path_segments_mut()
            .expect("releases URL has a path")
            .pop_if_empty()
            .extend(segments);
        url
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    fn load(&self) -> State {
        std::fs::read(self.state_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Write the state through a temporary file and a rename, so a reader
    /// sees the old state or the new one, never part of it.
    fn save(&self, state: &State) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer_pretty(&mut file, state)
            .map_err(|error| UpdateError::Storage(error.to_string()))?;
        file.as_file().sync_all()?;
        file.persist(self.state_path())
            .map_err(|error| UpdateError::Storage(error.error.to_string()))?;
        Ok(())
    }

    /// Keep the current and previous versions; remove older ones. A copy
    /// still running (Windows keeps it locked) is left for next time.
    fn prune(&self, state: &State) {
        let keep: Vec<&str> = [&state.current, &state.previous]
            .into_iter()
            .flatten()
            .map(|installed| installed.version.as_str())
            .collect();
        let Ok(entries) = std::fs::read_dir(self.dir.join("versions")) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !keep.iter().any(|keep| name == *keep) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    fn clean_staging(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age >= STALE_STAGING);
            if stale && entry.file_name().to_string_lossy().starts_with("staging-") {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Check now and then in the background, and right after yt-dlp fails,
/// switching the engine to each newer copy as it is installed.
pub(crate) fn spawn(engine: Engine, updater: Arc<Updater>) {
    tokio::spawn(async move {
        let failures = engine.ytdlp_failures();
        refresh(&engine, &updater, DAILY).await;
        loop {
            let gap = tokio::select! {
                _ = failures.notified() => AFTER_FAILURE,
                _ = tokio::time::sleep(TICK) => DAILY,
            };
            refresh(&engine, &updater, gap).await;
        }
    });
}

/// A run of the `used` yt-dlp failed: look for a newer copy, unless that was
/// done a moment ago. True when the engine runs another one now, so the run
/// is worth repeating.
pub(crate) async fn replaced(engine: &Engine, updater: &Arc<Updater>, used: Option<&str>) -> bool {
    let (theirs, updater) = (engine.clone(), updater.clone());
    // A task of its own: a call cancelled between installing a copy and
    // switching to it would leave this process on the old one.
    let update = tokio::spawn(async move { refresh(&theirs, &updater, AFTER_FAILURE).await });
    let _ = update.await;
    engine.ytdlp_version().as_deref() != used
}

/// One check; switches the engine over when a newer copy was installed.
pub(crate) async fn refresh(engine: &Engine, updater: &Updater, gap: Duration) -> Option<String> {
    let _until_switched = updater.switching.lock().await;
    let in_use = engine.ytdlp_version();
    match updater.check(in_use.as_deref(), gap).await {
        Ok(Outcome::Installed { path, version }) => match engine.replace_ytdlp(path).await {
            Ok(running) => {
                eprintln!("yt-dlp updated to {running}");
                Some(running)
            }
            Err(_) => {
                let _ = updater.reject(&version);
                eprintln!("yt-dlp {version} didn't run here; staying on the current one");
                None
            }
        },
        Ok(_) => None,
        Err(error) => {
            eprintln!("Couldn't update yt-dlp: {error}");
            None
        }
    }
}

/// Do a one-off command. If yt-dlp fails it, look for a newer yt-dlp and,
/// when there is one, do the command once more.
pub(crate) async fn with_newer_if_needed<T, F>(
    engine: &Engine,
    updater: Option<&Updater>,
    command: impl Fn() -> F,
) -> pawket_core::Result<T>
where
    F: Future<Output = pawket_core::Result<T>>,
{
    let failures = engine.ytdlp_failures();
    let result = command().await;
    let Some(updater) = updater.filter(|_| result.is_err()) else {
        return result;
    };
    // Set only when a yt-dlp run was what failed.
    let ytdlp_failed = failures.notified().now_or_never().is_some();
    if !ytdlp_failed || !updater.due(AFTER_FAILURE) {
        return result;
    }
    eprintln!("yt-dlp couldn't do that. Looking for a newer yt-dlp...");
    match refresh(engine, updater, AFTER_FAILURE).await {
        Some(_) => command().await,
        None => result,
    }
}

fn client(redirects: reqwest::redirect::Policy) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(redirects)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("pawket/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// Stream `link` into `path`, returning the SHA-256 of what was written.
async fn fetch_to(link: &Url, path: &Path) -> Result<String> {
    let response = client(reqwest::redirect::Policy::limited(5))?
        .get(link.clone())
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(UpdateError::Http(response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_ASSET_BYTES)
    {
        return Err(UpdateError::TooLarge);
    }
    let mut file = tokio::fs::File::create(path).await?;
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        written += chunk.len() as u64;
        if written > MAX_ASSET_BYTES {
            return Err(UpdateError::TooLarge);
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    file.sync_all().await?;
    Ok(hex(&hasher.finalize()))
}

/// Unpack a release archive. Only the macOS folder build is an archive;
/// `ditto` keeps the symlinks and modes its signed Python framework needs.
async fn unpack(archive: &Path, into: &Path) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err(UpdateError::Storage(
            "archives are only unpacked on macOS".into(),
        ));
    }
    let status = tokio::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(archive)
        .arg(into)
        .stdin(Stdio::null())
        .status()
        .await?;
    if !status.success() {
        return Err(UpdateError::Storage("couldn't unpack the download".into()));
    }
    Ok(())
}

/// Run `--version` the way Pawket's engine will, and expect a version.
async fn try_run(executable: &Path) -> Result<String> {
    let mut command = tokio::process::Command::new(executable);
    for variable in [
        "PYTHONPATH",
        "PYTHONHOME",
        "PYTHONSTARTUP",
        "PYTHONUSERBASE",
        "PYTHONINSPECT",
    ] {
        command.env_remove(variable);
    }
    command
        .args(["--ignore-config", "--no-plugin-dirs", "--version"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // A program Pawket started at the same moment can hold the new file open
    // for a blink, and Linux won't run a file that is open for writing.
    let mut tries = 0;
    let output = loop {
        let output = tokio::time::timeout(TRY_RUN_TIMEOUT, command.output())
            .await
            .map_err(|_| UpdateError::DidNotRun)?;
        match output {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            output => break output.map_err(|_| UpdateError::DidNotRun)?,
        }
    };
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || parse_version(&version).is_none() {
        return Err(UpdateError::DidNotRun);
    }
    Ok(version)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<()> {
    Ok(())
}

fn executable_name() -> &'static str {
    if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    }
}

/// The version in a release download link: `.../releases/download/<v>/...`.
fn version_in(url: &Url) -> Option<String> {
    let segments: Vec<&str> = url.path_segments()?.collect();
    let at = segments.iter().position(|segment| *segment == "download")?;
    let version = segments.get(at + 1)?;
    parse_version(version).map(|_| version.to_string())
}

/// The SHA-256 listed for `name` in a SHA2-256SUMS file.
fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        // `sha256sum` marks binary-mode entries with a leading `*`.
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

/// yt-dlp versions are dates with an optional build number:
/// `2026.11.23`, `2026.11.23.1`, or a nightly's `2026.11.23.203045`.
fn parse_version(version: &str) -> Option<Vec<u64>> {
    let parts: Vec<u64> = version
        .split('.')
        .map(|part| {
            (!part.is_empty() && part.len() <= 10 && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    (3..=4).contains(&parts.len()).then_some(parts)
}

fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    parse_version(a).cmp(&parse_version(b))
}

/// Whether `candidate` is a newer version than `than`. Anything readable
/// is newer than a version that isn't.
pub(crate) fn is_newer(candidate: &str, than: &str) -> bool {
    parse_version(candidate).is_some() && compare_versions(candidate, than).is_gt()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
