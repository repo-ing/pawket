//! One-off commands reuse an earlier yt-dlp check instead of starting
//! yt-dlp to ask its version every time.
#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

struct Setup {
    _dir: tempfile::TempDir,
    ytdlp: PathBuf,
    state: PathBuf,
    runs: PathBuf,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs");
    let ytdlp = dir.path().join("yt-dlp");
    write_ytdlp(&ytdlp, &runs, "2026.12.12");
    Setup {
        state: dir.path().join("state"),
        ytdlp,
        runs,
        _dir: dir,
    }
}

/// A yt-dlp that notes each run, then prints its version.
fn write_ytdlp(path: &Path, runs: &Path, version: &str) {
    let script = format!(
        "#!/bin/sh\necho run >> '{}'\necho {version}\n",
        runs.display()
    );
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn pawket(setup: &Setup, args: &[&str]) -> bool {
    Command::new(env!("CARGO_BIN_EXE_pawket"))
        .args(["--no-detect", "--no-yt-dlp-update", "--yt-dlp-dir"])
        .arg(&setup.state)
        .arg("--yt-dlp")
        .arg(&setup.ytdlp)
        .args(args)
        .env_remove("PAWKET_FFMPEG")
        .output()
        .unwrap()
        .status
        .success()
}

fn runs(setup: &Setup) -> usize {
    std::fs::read_to_string(&setup.runs)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

#[test]
fn yt_dlp_is_asked_once_then_again_only_when_needed() {
    let setup = setup();
    assert!(pawket(&setup, &["capabilities"]));
    assert!(pawket(&setup, &["capabilities"]));
    assert_eq!(runs(&setup), 1, "the second command reused the check");

    // A new yt-dlp file is asked again.
    write_ytdlp(&setup.ytdlp, &setup.runs, "2027.01.01 ");
    assert!(pawket(&setup, &["capabilities"]));
    assert_eq!(runs(&setup), 2);

    // A command that fails forgets the check, in case yt-dlp was to blame.
    assert!(!pawket(&setup, &["inspect", "https://127.0.0.1/a.mp3"]));
    assert!(pawket(&setup, &["capabilities"]));
    assert_eq!(runs(&setup), 3);
}

#[test]
fn a_yt_dlp_that_stops_running_leaves_no_check_behind() {
    let setup = setup();
    assert!(pawket(&setup, &["capabilities"]));
    assert_eq!(remembered(&setup), 1);
    std::fs::set_permissions(&setup.ytdlp, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        !pawket(&setup, &["capabilities"]),
        "an explicit yt-dlp must run"
    );
    assert_eq!(remembered(&setup), 0);
}

#[test]
fn without_a_named_folder_no_detect_remembers_nothing() {
    let setup = setup();
    let home = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let done = Command::new(env!("CARGO_BIN_EXE_pawket"))
            .args(["--no-detect", "--no-yt-dlp-update", "--yt-dlp"])
            .arg(&setup.ytdlp)
            .arg("capabilities")
            .env_remove("PAWKET_YTDLP_DIR")
            .env("HOME", home.path())
            .env("XDG_DATA_HOME", home.path())
            .output()
            .unwrap();
        assert!(done.status.success());
    }
    assert_eq!(runs(&setup), 2);
    let written: Vec<_> = std::fs::read_dir(home.path()).unwrap().collect();
    assert!(written.is_empty(), "wrote {written:?}");
}

/// How many checks the record holds.
fn remembered(setup: &Setup) -> usize {
    let Ok(text) = std::fs::read_to_string(setup.state.join("checks.json")) else {
        return 0;
    };
    let record: serde_json::Value = serde_json::from_str(&text).unwrap();
    record["checks"].as_array().map_or(0, Vec::len)
}
