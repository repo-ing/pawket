use super::*;

#[test]
fn picks_the_release_file_for_each_platform() {
    let name = |os, arch, musl| asset_for(os, arch, musl).map(|asset| asset.name);
    assert_eq!(name("linux", "x86_64", false), Some("yt-dlp_linux"));
    assert_eq!(
        name("linux", "aarch64", false),
        Some("yt-dlp_linux_aarch64")
    );
    assert_eq!(name("linux", "x86_64", true), Some("yt-dlp_musllinux"));
    assert_eq!(name("windows", "x86_64", false), Some("yt-dlp.exe"));
    assert_eq!(name("windows", "aarch64", false), Some("yt-dlp_arm64.exe"));
    assert_eq!(name("linux", "riscv64", false), None);
    for arch in ["x86_64", "aarch64"] {
        assert_eq!(
            asset_for("macos", arch, false),
            Some(Asset {
                name: "yt-dlp_macos.zip",
                entry: Some("yt-dlp_macos")
            })
        );
    }
    assert!(this_asset().is_some(), "CI platforms need a release file");
}

#[test]
fn orders_yt_dlp_versions() {
    assert!(is_newer("2026.12.12", "2026.11.23"));
    assert!(is_newer("2026.11.23.1", "2026.11.23"));
    assert!(is_newer("2027.01.02", "2026.12.31"));
    assert!(!is_newer("2026.11.23", "2026.11.23"));
    assert!(!is_newer("2026.11.09", "2026.11.23"));
    // Numeric, not text, comparison.
    assert!(is_newer("2026.11.100", "2026.11.99"));
    assert!(is_newer("2026.11.23", "garbage"));
    assert!(!is_newer("garbage", "2026.11.23"));
    for bad in [
        "",
        "2026",
        "2026.11",
        "2026..23",
        "../2026.11.23",
        "v2026.11.23",
    ] {
        assert_eq!(parse_version(bad), None, "{bad}");
    }
}

#[test]
fn reads_the_published_checksum_for_one_file() {
    let a = "a".repeat(64);
    let b = "B".repeat(64);
    let sums = format!("{a}  yt-dlp\n{b} *yt-dlp_linux\nnot-a-hash  yt-dlp.exe\n");
    assert_eq!(checksum_for(&sums, "yt-dlp"), Some(a));
    assert_eq!(checksum_for(&sums, "yt-dlp_linux"), Some("b".repeat(64)));
    assert_eq!(checksum_for(&sums, "yt-dlp.exe"), None);
    assert_eq!(checksum_for(&sums, "yt-dlp_linux_aarch64"), None);
    // The name must match exactly, not as a prefix.
    assert_eq!(checksum_for(&sums, "yt-dlp_lin"), None);
}

#[test]
fn reads_the_version_from_the_latest_redirect() {
    let url = |s| Url::parse(s).unwrap();
    assert_eq!(
        version_in(&url(
            "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/SHA2-256SUMS"
        )),
        Some("2026.12.12".into())
    );
    assert_eq!(
        version_in(&url("https://github.com/yt-dlp/yt-dlp/releases/latest")),
        None
    );
    assert_eq!(
        version_in(&url("https://example.com/download/..%2Fetc/SHA2-256SUMS")),
        None
    );
}

#[test]
fn builds_release_links_under_the_releases_address() {
    let updater = Updater::new(
        PathBuf::from("unused"),
        asset_for("linux", "x86_64", false).unwrap(),
    );
    assert_eq!(
        updater.release_url(&["latest", "download", SUMS]).as_str(),
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS"
    );
}

#[test]
fn a_missing_or_corrupt_state_means_nothing_installed_and_a_check_is_due() {
    let dir = tempfile::tempdir().unwrap();
    let updater = Updater::new(
        dir.path().into(),
        Asset {
            name: "yt-dlp_linux",
            entry: None,
        },
    );
    assert_eq!(updater.installed(), None);
    assert!(updater.due(DAILY));
    std::fs::write(dir.path().join("state.json"), b"{not json").unwrap();
    assert_eq!(updater.installed(), None);
    assert!(updater.due(DAILY));
}

/// A local stand-in for yt-dlp's GitHub releases.
#[cfg(unix)]
mod releases {
    use super::*;
    use axum::{
        extract::State as Shared,
        http::{header, StatusCode, Uri},
        response::{IntoResponse, Response},
        Router,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    pub const ASSET: Asset = Asset {
        name: "yt-dlp_linux",
        entry: None,
    };

    #[derive(Default)]
    pub struct Release {
        pub version: String,
        pub body: Vec<u8>,
        /// Publish this checksum instead of the body's real one.
        pub wrong_checksum: bool,
    }

    #[derive(Default)]
    pub struct Server {
        pub release: Mutex<Release>,
        pub downloads: AtomicUsize,
    }

    /// A shell script that answers `--version` like yt-dlp.
    pub fn script(version: &str) -> Vec<u8> {
        format!("#!/bin/sh\necho {version}\n").into_bytes()
    }

    impl Server {
        pub fn publish(&self, version: &str, body: Vec<u8>) {
            *self.release.lock().unwrap() = Release {
                version: version.into(),
                body,
                wrong_checksum: false,
            };
        }
    }

    async fn serve(Shared(server): Shared<Arc<Server>>, uri: Uri) -> Response {
        let release = server.release.lock().unwrap();
        let path = uri.path();
        if path == "/releases/latest/download/SHA2-256SUMS" {
            let to = format!("/releases/download/{}/SHA2-256SUMS", release.version);
            return (StatusCode::FOUND, [(header::LOCATION, to)]).into_response();
        }
        let prefix = format!("/releases/download/{}/", release.version);
        match path.strip_prefix(&prefix) {
            Some("SHA2-256SUMS") => {
                let hash = if release.wrong_checksum {
                    "0".repeat(64)
                } else {
                    hex(&Sha256::digest(&release.body))
                };
                format!("{}  yt-dlp.exe\n{hash}  {}\n", "1".repeat(64), ASSET.name).into_response()
            }
            Some(name) if name == ASSET.name => {
                server.downloads.fetch_add(1, Ordering::SeqCst);
                release.body.clone().into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    pub async fn start() -> (Arc<Server>, Url) {
        let server = Arc::new(Server::default());
        let app = Router::new().fallback(serve).with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let url = Url::parse(&format!("http://{address}/releases/")).unwrap();
        (server, url)
    }
}

#[cfg(unix)]
mod end_to_end {
    use super::releases::{script, start, ASSET};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn updater(dir: &Path, url: Url) -> Updater {
        Updater::new(dir.to_path_buf(), ASSET).with_releases(url)
    }

    fn version_dirs(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.join("versions"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("staging-") || name.ends_with(".tmp"))
            .collect()
    }

    #[tokio::test]
    async fn installs_a_newer_release_once_and_then_waits() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let updater = updater(dir.path(), url);

        let outcome = updater.check(Some("2026.11.23"), DAILY).await.unwrap();
        let Outcome::Installed { path, version } = outcome else {
            panic!("expected an install, got {outcome:?}");
        };
        assert_eq!(version, "2026.12.12");
        assert_eq!(try_run(&path).await.unwrap(), "2026.12.12");
        assert_eq!(updater.installed(), Some((path, version)));
        assert!(leftovers(dir.path()).is_empty());

        // Within the day nothing is fetched.
        assert_eq!(
            updater.check(Some("2026.12.12"), DAILY).await.unwrap(),
            Outcome::NotDue
        );
        // When due again, the same release isn't downloaded twice.
        assert_eq!(
            updater
                .check(Some("2026.12.12"), Duration::ZERO)
                .await
                .unwrap(),
            Outcome::UpToDate {
                latest: "2026.12.12".into()
            }
        );
        assert_eq!(server.downloads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn does_nothing_when_the_copy_in_use_is_current_or_newer() {
        let (server, url) = start().await;
        server.publish("2026.11.23", script("2026.11.23"));
        let dir = tempfile::tempdir().unwrap();
        let updater = updater(dir.path(), url);
        for in_use in ["2026.11.23", "2026.12.01"] {
            let outcome = updater.check(Some(in_use), Duration::ZERO).await.unwrap();
            assert!(matches!(outcome, Outcome::UpToDate { .. }), "{outcome:?}");
        }
        assert_eq!(server.downloads.load(Ordering::SeqCst), 0);
        assert_eq!(updater.installed(), None);
    }

    #[tokio::test]
    async fn rejects_a_download_that_doesnt_match_the_published_checksum() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        server.release.lock().unwrap().wrong_checksum = true;
        let dir = tempfile::tempdir().unwrap();
        let updater = updater(dir.path(), url);
        let error = updater.check(Some("2026.11.23"), DAILY).await.unwrap_err();
        assert!(matches!(error, UpdateError::ChecksumMismatch), "{error}");
        assert_eq!(updater.installed(), None);
        assert!(version_dirs(dir.path()).is_empty());
        assert!(leftovers(dir.path()).is_empty());
        // A failed check is retried after a short wait, not a whole day.
        assert!(!updater.due(DAILY));
        let mut state = updater.load();
        state.failed_at -= RETRY.as_secs();
        updater.save(&state).unwrap();
        assert!(updater.due(DAILY));
    }

    /// Pawket closed, or a command ended, part-way through a check.
    #[tokio::test]
    async fn an_interrupted_check_doesnt_hold_up_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        // Accepts connections and never answers.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = silent.local_addr().unwrap();
        let url = Url::parse(&format!("http://{address}/releases/")).unwrap();
        let stopped = updater(dir.path(), url);
        let check = stopped.check(Some("2026.11.23"), DAILY);
        assert!(tokio::time::timeout(Duration::from_millis(200), check)
            .await
            .is_err());

        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let next = updater(dir.path(), url);
        assert!(next.due(DAILY));
        let outcome = next.check(Some("2026.11.23"), DAILY).await.unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }), "{outcome:?}");
    }

    /// Pawket 0.4.0 and older noted only when a check started, so one that
    /// was cut off looks like this.
    #[tokio::test]
    async fn a_check_an_older_pawket_didnt_finish_is_due() {
        let dir = tempfile::tempdir().unwrap();
        let state = format!(
            r#"{{"checked_at":0,"attempted_at":{},"current":null}}"#,
            now()
        );
        std::fs::write(dir.path().join("state.json"), state).unwrap();
        let (_server, url) = start().await;
        assert!(updater(dir.path(), url).due(DAILY));
    }

    /// Linux refuses to run a file while anything has it open for writing.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn waits_for_a_new_copy_that_is_still_held_open() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("yt-dlp");
        std::fs::write(&copy, script("2026.12.12")).unwrap();
        make_executable(&copy).unwrap();
        let held = std::fs::OpenOptions::new().write(true).open(&copy).unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            drop(held);
        });
        assert_eq!(try_run(&copy).await.unwrap(), "2026.12.12");
        release.await.unwrap();
    }

    #[tokio::test]
    async fn one_pawket_checks_at_a_time() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (updater(dir.path(), url.clone()), updater(dir.path(), url));
        let checking = first.claim().unwrap();
        assert!(checking.is_some());
        let outcome = second.check(Some("2026.11.23"), DAILY).await.unwrap();
        assert_eq!(outcome, Outcome::NotDue);
        assert_eq!(server.downloads.load(Ordering::SeqCst), 0);
        drop(checking);
        let outcome = second.check(Some("2026.11.23"), DAILY).await.unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }), "{outcome:?}");
    }

    /// An engine on an old yt-dlp, and the updater beside it.
    async fn on_an_old_copy(dir: &Path, url: Url) -> (Engine, Updater) {
        let bundled = dir.join("bundled-yt-dlp");
        std::fs::write(&bundled, script("2026.11.23")).unwrap();
        make_executable(&bundled).unwrap();
        let engine = Engine::new().unwrap().with_ytdlp(bundled).await.unwrap();
        (engine, updater(&dir.join("tools"), url))
    }

    /// Fails the way an outdated yt-dlp does until `works` is in use, and
    /// counts how often it ran.
    async fn save(engine: &Engine, works: &str, runs: &AtomicUsize) -> pawket_core::Result<String> {
        runs.fetch_add(1, Ordering::SeqCst);
        let version = engine.ytdlp_version().unwrap();
        if version == works {
            return Ok(version);
        }
        engine.ytdlp_failures().notify_one();
        Err(pawket_core::PawketError::Unsupported)
    }

    #[tokio::test]
    async fn a_command_yt_dlp_fails_runs_again_on_a_newer_copy() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let (engine, updater) = on_an_old_copy(dir.path(), url).await;
        let runs = AtomicUsize::new(0);
        let saved = with_newer_if_needed(&engine, Some(&updater), || {
            save(&engine, "2026.12.12", &runs)
        })
        .await;
        assert_eq!(saved.unwrap(), "2026.12.12");
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_command_isnt_run_again_without_a_newer_copy() {
        let (server, url) = start().await;
        server.publish("2026.11.23", script("2026.11.23"));
        let dir = tempfile::tempdir().unwrap();
        let (engine, updater) = on_an_old_copy(dir.path(), url).await;
        let runs = AtomicUsize::new(0);
        let never = || save(&engine, "none", &runs);
        assert!(with_newer_if_needed(&engine, Some(&updater), never)
            .await
            .is_err());
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        // Updates turned off.
        assert!(with_newer_if_needed(&engine, None, never).await.is_err());
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_failure_that_isnt_yt_dlps_doesnt_look_for_a_newer_one() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let (engine, updater) = on_an_old_copy(dir.path(), url).await;
        let failed: pawket_core::Result<()> =
            with_newer_if_needed(&engine, Some(&updater), || async {
                Err(pawket_core::PawketError::Unsupported)
            })
            .await;
        assert!(failed.is_err());
        assert_eq!(server.downloads.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn keeps_the_current_copy_when_the_new_one_wont_run() {
        let (server, url) = start().await;
        server.publish("2026.12.01", script("2026.12.01"));
        let dir = tempfile::tempdir().unwrap();
        let updater = updater(dir.path(), url);
        updater.check(Some("2026.11.23"), DAILY).await.unwrap();
        let before = updater.installed().unwrap();

        server.publish("2026.12.12", b"#!/bin/sh\nexit 3\n".to_vec());
        let error = updater
            .check(Some("2026.12.01"), Duration::ZERO)
            .await
            .unwrap_err();
        assert!(matches!(error, UpdateError::DidNotRun), "{error}");
        assert_eq!(updater.installed(), Some(before));
        assert_eq!(version_dirs(dir.path()), ["2026.12.01"]);
        assert!(leftovers(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn keeps_the_previous_version_and_prunes_older_ones() {
        let (server, url) = start().await;
        let dir = tempfile::tempdir().unwrap();
        let updater = updater(dir.path(), url);
        for version in ["2026.12.01", "2026.12.05", "2026.12.12"] {
            server.publish(version, script(version));
            let outcome = updater.check(None, Duration::ZERO).await.unwrap();
            assert!(matches!(outcome, Outcome::Installed { .. }), "{outcome:?}");
        }
        assert_eq!(version_dirs(dir.path()), ["2026.12.05", "2026.12.12"]);

        // A rejected release goes back to the one before it and is skipped.
        updater.reject("2026.12.12").unwrap();
        assert_eq!(updater.installed().unwrap().1, "2026.12.05");
        assert_eq!(version_dirs(dir.path()), ["2026.12.05"]);
        let outcome = updater
            .check(Some("2026.12.05"), Duration::ZERO)
            .await
            .unwrap();
        assert!(matches!(outcome, Outcome::UpToDate { .. }), "{outcome:?}");
    }

    #[tokio::test]
    async fn a_damaged_install_is_dropped_and_fetched_again() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let updater = updater(dir.path(), url);
        updater.check(Some("2026.11.23"), DAILY).await.unwrap();
        updater.discard("2026.12.12").unwrap();
        assert_eq!(updater.installed(), None);
        assert!(version_dirs(dir.path()).is_empty());
        // Due again at once, and the same release is installed afresh.
        let outcome = updater.check(Some("2026.11.23"), DAILY).await.unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }), "{outcome:?}");
        assert_eq!(server.downloads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn switches_a_running_engine_to_the_new_copy() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("bundled-yt-dlp");
        std::fs::write(&bundled, script("2026.11.23")).unwrap();
        make_executable(&bundled).unwrap();
        let engine = Engine::new().unwrap().with_ytdlp(bundled).await.unwrap();
        // The server holds a clone; the switch must reach it too.
        let serving = engine.clone();
        let updater = updater(&dir.path().join("tools"), url);

        let running = refresh(&engine, &updater, DAILY).await;
        assert_eq!(running.as_deref(), Some("2026.12.12"));
        assert_eq!(serving.ytdlp_version().as_deref(), Some("2026.12.12"));
        assert_eq!(
            serving.ytdlp_executable(),
            Some(std::fs::canonicalize(updater.installed().unwrap().0).unwrap())
        );
        // Nothing more to do until tomorrow.
        assert_eq!(refresh(&engine, &updater, DAILY).await, None);
    }

    /// The server's own check and a failed call look at the same time. One of
    /// them installs the copy; both must see that the engine runs it.
    #[tokio::test]
    async fn a_call_waits_for_a_switch_that_is_under_way() {
        let (server, url) = start().await;
        server.publish("2026.12.12", script("2026.12.12"));
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old-yt-dlp");
        std::fs::write(&old, script("2026.11.23")).unwrap();
        make_executable(&old).unwrap();
        let engine = Engine::new().unwrap().with_ytdlp(old).await.unwrap();
        let updater = Arc::new(updater(&dir.path().join("tools"), url));
        let used = engine.ytdlp_version();
        let (_, first, second) = tokio::join!(
            refresh(&engine, &updater, DAILY),
            replaced(&engine, &updater, used.as_deref()),
            replaced(&engine, &updater, used.as_deref()),
        );
        assert!(first && second);
        assert_eq!(server.downloads.load(Ordering::SeqCst), 1);
        // The new copy fails too, and it was looked up a moment ago.
        let used = engine.ytdlp_version();
        assert!(!replaced(&engine, &updater, used.as_deref()).await);
    }

    #[tokio::test]
    async fn a_failed_yt_dlp_run_brings_the_check_forward() {
        let (server, url) = start().await;
        server.publish("2026.11.23", script("2026.11.23"));
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("bundled-yt-dlp");
        std::fs::write(&bundled, script("2026.11.23")).unwrap();
        make_executable(&bundled).unwrap();
        let engine = Engine::new().unwrap().with_ytdlp(bundled).await.unwrap();
        let updater = Arc::new(updater(&dir.path().join("tools"), url));

        // The startup check finds nothing newer.
        assert_eq!(refresh(&engine, &updater, DAILY).await, None);
        // A fix ships, but the daily check isn't due for hours.
        server.publish("2026.11.24", script("2026.11.24"));
        assert!(!updater.due(DAILY));
        let mut state = updater.load();
        state.checked_at -= AFTER_FAILURE.as_secs();
        updater.save(&state).unwrap();

        spawn(engine.clone(), updater.clone());
        // The spawned task's own startup check is not due yet.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(engine.ytdlp_version().as_deref(), Some("2026.11.23"));
        engine.ytdlp_failures().notify_one();
        for _ in 0..100 {
            if engine.ytdlp_version().as_deref() == Some("2026.11.24") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the engine stayed on {:?}", engine.ytdlp_version());
    }
}
