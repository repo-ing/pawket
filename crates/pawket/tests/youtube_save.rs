//! Saving a YouTube video with no format chosen, or with a format ID that
//! names its own selection, goes straight to yt-dlp, which finds the video
//! and the format in one run, instead of Pawket looking the video up first
//! and yt-dlp then doing it again.
//! Needs DNS: Pawket checks that the link's host has public addresses.
#![cfg(unix)]

use std::{
    net::ToSocketAddrs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const LINK: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";

/// A yt-dlp that prints its version when asked, and otherwise notes its
/// arguments, one per line, and saves a small file where it was told to.
/// With FAKE_LIVE set, the video is a live stream: a run with a
/// `--match-filter` skips it, exiting cleanly with no file, as yt-dlp does.
fn write_ytdlp(path: &Path, calls: &Path) {
    let script = format!(
        r#"#!/bin/sh
if [ "$*" = "--ignore-config --no-plugin-dirs --version" ]; then echo 2026.12.12; exit 0; fi
printf '%s\n' "$@" >> '{calls}'
echo ---- >> '{calls}'
case " $* " in *" --match-filter "*) [ -n "$FAKE_LIVE" ] && exit 0 ;; esac
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-P" ]; then printf '\000\000\000\040ftypisom video' > "$2/Me at the zoo.mp4"; fi
  shift
done
"#,
        calls = calls.display()
    );
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A stand-in FFmpeg that passes Pawket's check; yt-dlp joins the tracks.
fn write_ffmpeg(path: &Path) {
    let script = r#"#!/bin/sh
case "$2" in
  -protocols) printf 'Input:\n  fd\nOutput:\n  fd\n' ;;
  -encoders) for name in libmp3lame libx264 aac flac pcm_s16le; do echo " A..... $name x"; done ;;
esac
"#;
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Setup {
    dir: tempfile::TempDir,
    calls: PathBuf,
    out: PathBuf,
}

/// None when this machine can't resolve the link's host: Pawket checks the
/// host's addresses before running yt-dlp, so the test can't run here.
fn setup() -> Option<Setup> {
    if ("www.youtube.com", 443).to_socket_addrs().is_err() {
        eprintln!("skipped: no DNS for www.youtube.com");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    write_ytdlp(&dir.path().join("yt-dlp"), &dir.path().join("calls"));
    write_ffmpeg(&dir.path().join("ffmpeg"));
    Some(Setup {
        calls: dir.path().join("calls"),
        out: dir.path().join("out"),
        dir,
    })
}

fn get(setup: &Setup, live: bool, format: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pawket"));
    command
        .args(["--no-detect", "--no-yt-dlp-update", "--yt-dlp"])
        .arg(setup.dir.path().join("yt-dlp"))
        .arg("--ffmpeg")
        .arg(setup.dir.path().join("ffmpeg"))
        .args(["get", LINK, "-o"])
        .arg(&setup.out);
    if let Some(format) = format {
        command.args(["--format", format]);
    }
    if live {
        command.env("FAKE_LIVE", "1");
    }
    command.output().unwrap()
}

/// Saves with `format`, then checks it was one yt-dlp run asking for
/// `selection`, told to skip a live stream, and named from yt-dlp's file.
fn saves_in_one_run(format: Option<&str>, selection: &str) {
    let Some(setup) = setup() else { return };
    let done = get(&setup, false, format);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let (calls, out) = (&setup.calls, &setup.out);

    let recorded = std::fs::read_to_string(calls).unwrap();
    let runs: Vec<Vec<&str>> = recorded
        .split("----\n")
        .filter(|run| !run.is_empty())
        .map(|run| run.lines().collect())
        .collect();
    assert_eq!(runs.len(), 1, "yt-dlp ran more than once: {recorded}");
    let args = &runs[0];
    let format = args.iter().position(|arg| *arg == "-f").unwrap();
    assert_eq!(args[format + 1], selection, "{recorded}");
    assert!(
        !args.contains(&"-J"),
        "looked the video up first: {recorded}"
    );
    // With no look-up to spot a live stream, yt-dlp is told to skip one.
    let filter = args.iter().position(|arg| *arg == "--match-filter");
    assert!(
        filter.is_some_and(|at| args[at + 1].contains("is_live")),
        "{recorded}"
    );
    assert_eq!(args.last(), Some(&LINK));
    let saved: Vec<_> = std::fs::read_dir(out)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "mp4"))
        .collect();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert!(std::fs::read(&saved[0])
        .unwrap()
        .ends_with(b"ftypisom video"));
    // Named from yt-dlp's file, as there was no look-up to give a title.
    let name = saved[0].file_name().unwrap().to_string_lossy();
    assert!(name.contains("zoo"), "{name}");
}

#[test]
fn a_plain_youtube_save_is_one_yt_dlp_run_for_the_best_format() {
    saves_in_one_run(None, "bv*+ba/b");
}

#[test]
fn a_named_format_is_one_yt_dlp_run_too() {
    saves_in_one_run(Some("ytdlp-1080p"), "bv*[height<=1080]+ba/b[height<=1080]");
}

#[test]
fn a_live_stream_is_refused_not_recorded() {
    for format in [None, Some("ytdlp-1080p")] {
        let Some(setup) = setup() else { return };
        let done = get(&setup, true, format);
        assert!(!done.status.success(), "{format:?}");
        let message = String::from_utf8_lossy(&done.stderr);
        assert!(
            message.contains("live or upcoming stream"),
            "{format:?}: {message}"
        );
    }
}
