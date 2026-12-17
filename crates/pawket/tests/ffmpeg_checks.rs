//! One-off commands reuse an earlier FFmpeg check instead of starting
//! FFmpeg twice to list its protocols and encoders every time.
#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

struct Setup {
    _dir: tempfile::TempDir,
    ffmpeg: PathBuf,
    state: PathBuf,
    runs: PathBuf,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs");
    let ffmpeg = dir.path().join("ffmpeg");
    write_ffmpeg(&ffmpeg, &runs, true);
    Setup {
        state: dir.path().join("state"),
        ffmpeg,
        runs,
        _dir: dir,
    }
}

/// An FFmpeg that notes each run, then lists what Pawket checks for:
/// the `fd` protocol for input and output, and the encoders it needs.
fn write_ffmpeg(path: &Path, runs: &Path, opus: bool) {
    let opus = if opus { " A..... libopus  Opus\\n" } else { "" };
    let script = format!(
        "#!/bin/sh\necho run >> '{runs}'\ncase \"$2\" in\n\
         -protocols) printf 'Input:\\n  fd\\nOutput:\\n  fd\\n' ;;\n\
         -encoders) printf ' V..... libx264  H.264\\n A..... aac  AAC\\n A..... libmp3lame  MP3\\n \
         A..... flac  FLAC\\n A..... pcm_s16le  PCM\\n{opus}' ;;\n\
         *) exit 1 ;;\nesac\n",
        runs = runs.display()
    );
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `pawket capabilities` with this FFmpeg; its printed answer, if it ran.
fn capabilities(setup: &Setup) -> Option<serde_json::Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_pawket"))
        .args(["--no-detect", "--no-yt-dlp-update", "--yt-dlp-dir"])
        .arg(&setup.state)
        .arg("--ffmpeg")
        .arg(&setup.ffmpeg)
        .arg("capabilities")
        .env_remove("PAWKET_YTDLP")
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| serde_json::from_slice(&output.stdout).unwrap())
}

/// What the state folder remembers about the FFmpeg file.
fn remembered(setup: &Setup) -> Vec<String> {
    let text = std::fs::read_to_string(setup.state.join("checks.json")).unwrap_or_default();
    let record: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    record["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|check| check["version"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn runs(setup: &Setup) -> usize {
    std::fs::read_to_string(&setup.runs)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

#[test]
fn ffmpeg_is_checked_once_then_again_only_when_it_changes() {
    let setup = setup();
    let first = capabilities(&setup).expect("a working FFmpeg");
    assert_eq!(runs(&setup), 2, "protocols and encoders");
    assert_eq!(remembered(&setup), ["ffmpeg+opus"]);
    let second = capabilities(&setup).expect("the remembered check");
    assert_eq!(runs(&setup), 2, "the second command reused the check");
    assert_eq!(first, second);

    // A changed FFmpeg is checked again, and what it lacks is noticed.
    write_ffmpeg(&setup.ffmpeg, &setup.runs, false);
    assert!(capabilities(&setup).is_some());
    assert_eq!(runs(&setup), 4);
    assert_eq!(remembered(&setup), ["ffmpeg"]);
}

#[test]
fn an_ffmpeg_that_fails_its_check_leaves_no_check_behind() {
    let setup = setup();
    assert!(capabilities(&setup).is_some());
    std::fs::write(&setup.ffmpeg, "#!/bin/sh\nexit 1\n").unwrap();
    assert!(
        capabilities(&setup).is_none(),
        "an explicit FFmpeg must work"
    );
    write_ffmpeg(&setup.ffmpeg, &setup.runs, true);
    let before = runs(&setup);
    assert!(capabilities(&setup).is_some());
    assert_eq!(runs(&setup), before + 2, "checked afresh");
}
