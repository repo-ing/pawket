# Resource use

What Pawket costs to run, measured next to yt-dlp on the same machine. Every figure below comes from the results files in [docs/resources](resources), except where a line says it was a one-off observation. Rerun it at any time:

```sh
cargo build --release --locked -p pawket
python3 scripts/resources/run.py --pawket target/release/pawket \
    --yt-dlp "$(command -v yt-dlp)" --network "describe the network" --output /tmp/pawket-resources
```

## Method

- **Jobs.** Each tool starts once with `--version`. It then looks up, then saves, three public links: a 28 KiB MP3 file, an X video and a YouTube video.
  - The look-up is `pawket inspect` against `yt-dlp -J`.
  - The save is `pawket get` against a yt-dlp download. For YouTube, yt-dlp is asked for the format Pawket saves by default (H.264 and AAC in MP4, at the highest resolution), so both save the same file. The other links have only one file to save.
- **What each job produced** is shown next to the figures: the size of the answer a look-up printed, and the size of the file a save wrote. This shows where the two tools did different work.
  - Pawket answers a YouTube look-up from its own route, with a short list of choices. `yt-dlp -J` extracts everything about the video.
  - Where the sizes differ, the comparison is between what each tool does by default, not identical work. Every save gives files of the same size.
- **Runs.**
  - One warm-up round is thrown away, then four measured rounds follow. The order of the tools reverses every round, so each goes first equally.
  - The median of the four is reported, each figure on its own.
  - A run counts only if it exits cleanly and produces something. Failures are listed and left out of the medians.
  - Each run gets its own process group, and anything left in it is stopped afterwards.
  - Saved files are deleted straight away.
- **Same helpers on both sides.** Both use the same yt-dlp (the standalone build) and FFmpeg. Pawket runs with `--no-detect --no-yt-dlp-update` and a state folder of its own, as an install has, so one-off commands remember the yt-dlp check from the warm-up round onward. On the MP3, Pawket is also measured with no yt-dlp configured at all.
- **Time, CPU and peak memory** come from `/usr/bin/time -l` on macOS (`-v` on Linux).
  - CPU includes every program a job starts, such as yt-dlp or FFmpeg working for Pawket.
  - Peak memory is the largest single program in the job. Programs running side by side add up to more, which matters for saves, where Pawket, yt-dlp and FFmpeg can run together.
  - The clock counts in 10 ms steps.
- **Energy.** For short jobs, CPU time is the steadiest stand-in. For the idle server, macOS also gives the energy impact score that Activity Monitor shows, from the second of two `top -stats power` samples. Watts would need `sudo powermetrics`, which the script avoids.
- **Idle.** `pawket serve` starts as the desktop app runs it, with yt-dlp configured. It gets 5 seconds to settle and is then watched for 30 seconds.
  - "Ready to serve" is the time from launch until the server prints its address.
  - This is a single run. CPU comes from `ps`, in 10 ms steps on macOS. On Linux, `ps` counts whole seconds, so only the macOS idle figure means much.
  - yt-dlp has no server mode to compare with.
- **Competitors.** yt-dlp is the engine most desktop downloaders wrap, so it is the like-for-like comparison for jobs. Desktop apps are compared at idle, with `scripts/resources/apps.py`: see [Next to desktop apps](#next-to-desktop-apps).

## Results, 17 December 2026

Pawket 0.3.6 and yt-dlp 2026.12.12 on Darwin arm64, home broadband, 2026-12-17. Median of 4 runs per job after one warm-up round, alternating which tool goes first. CPU covers every program a job starts. Peak memory is the largest single program in the job, such as yt-dlp or FFmpeg working for Pawket; programs running side by side add up to more.

| Job | Measure | Pawket | yt-dlp | Pawket uses |
| --- | --- | --- | --- | --- |
| Program | Size on disk | 9.0 MiB | 10.3 MiB | 1.1× less |
| startup | Time | under 10 ms | 170 ms | too little to measure |
| startup | CPU | under 10 ms | 160 ms | too little to measure |
| startup | Peak memory | 3.2 MiB | 62.2 MiB | 19.1× less |
| look-up:direct-mp3 | Time | 105 ms | 525 ms | 5.0× less |
| look-up:direct-mp3 | CPU | 20 ms | 415 ms | 20.8× less |
| look-up:direct-mp3 | Peak memory | 13.6 MiB | 82.0 MiB | 6.0× less |
| look-up:direct-mp3 | Answer printed | 3 KiB | 3 KiB | – |
| save:direct-mp3 | Time | 230 ms | 615 ms | 2.7× less |
| save:direct-mp3 | CPU | 40 ms | 430 ms | 10.8× less |
| save:direct-mp3 | Peak memory | 14.1 MiB | 82.1 MiB | 5.8× less |
| save:direct-mp3 | Saved | 28 KiB | 28 KiB | same size |
| look-up:x-video | Time | 415 ms | 795 ms | 1.9× less |
| look-up:x-video | CPU | 40 ms | 425 ms | 10.6× less |
| look-up:x-video | Peak memory | 14.6 MiB | 81.5 MiB | 5.6× less |
| look-up:x-video | Answer printed | 8 KiB | 17 KiB | – |
| save:x-video | Time | 755 ms | 1.47 s | 1.9× less |
| save:x-video | CPU | 50 ms | 585 ms | 11.7× less |
| save:x-video | Peak memory | 15.7 MiB | 83.4 MiB | 5.3× less |
| save:x-video | Saved | 3.0 MiB | 3.0 MiB | same size |
| look-up:youtube | Time | 820 ms | 2.62 s | 3.2× less |
| look-up:youtube | CPU | 40 ms | 1.36 s | 34.0× less |
| look-up:youtube | Peak memory | 19.1 MiB | 366.9 MiB | 19.2× less |
| look-up:youtube | Answer printed | 5 KiB | 93 KiB | – |
| save:youtube | Time | 2.90 s | 2.67 s | 1.1× more |
| save:youtube | CPU | 1.40 s | 1.34 s | 1.0× more |
| save:youtube | Peak memory | 365.4 MiB | 359.7 MiB | 1.0× more |
| save:youtube | Saved | 614 KiB | 614 KiB | same size |

Pawket with no yt-dlp configured, on links it handles itself:

| Job | Time | CPU | Peak memory |
| --- | --- | --- | --- |
| look-up:direct-mp3 | 110 ms | 20 ms | 13.3 MiB |
| save:direct-mp3 | 180 ms | 40 ms | 13.7 MiB |

Idle server, one run: ready to serve 236 ms after launch, 0 ms of CPU over 30 s, energy impact 0.0. This run counted only the server process (5.2 MiB) and missed the warm yt-dlp it keeps running; the [desktop app comparison](#next-to-desktop-apps) counts both: 78.0 MiB. yt-dlp has no server to compare.

Pawket hands most sites to yt-dlp, so an install that covers them holds both programs: 19.3 MiB, against yt-dlp's 10.3 MiB on its own. Pawket handles direct files and X posts by itself.

## Next to desktop apps

Four popular Mac download apps, installed from Homebrew and compared at idle: open, settled, and left alone. Pawket's row is its engine as the Mac app runs it, with the warm yt-dlp it keeps ready for quick audio saves, and the size of the 0.3.6 Mac app. From `2026-12-17-apps.json`:

Measured 2026-12-17 on macOS 26.5.1. Each app opened in the background, settled for 20 s, then was watched for 30 s. Memory is resident memory added up across every process the app kept running.

| App | Size on disk | Idle memory, processes | Largest process | CPU while idle | Energy impact |
| --- | --- | --- | --- | --- | --- |
| Pawket 0.3.6 | 236.7 MiB | 78.0 MiB in 2 | 73.1 MiB | 0 ms | 0.0 |
| Downie 4 4.13.9 | 168.4 MiB | 111.7 MiB in 1 | 111.7 MiB | 0 ms | 0.0 |
| 4K Video Downloader 4.33 | 355.8 MiB | 156.0 MiB in 2 | 150.3 MiB | 950 ms | 3.1 |
| Open Video Downloader 3.2.1 | 14.5 MiB | 254.6 MiB in 5 | 103.7 MiB | 220 ms | 1.2 |
| MediaHuman YouTube Downloader 3.9.24 | 455.9 MiB | 316.5 MiB in 2 | 224.3 MiB | 230 ms | 0.8 |

- **What counts as the app.** Every process running a program from inside the app, and everything those started. Some apps draw their window with the system's web view, which macOS runs in its own processes. Those count as the app's when they started after it opened and ended when it quit: four for Open Video Downloader. One of MediaHuman's outlived it and was left out.
- **Pawket's window is a browser tab**, which this leaves out: its cost depends on the browser. The engine alone holds about 5 MiB. The other 73 MiB is the warm yt-dlp.
- **Size on disk** is the app as installed. Pawket's includes yt-dlp, FFmpeg and Deno. Open Video Downloader's 14.5 MiB leaves out what it fetches on first use.
- **Not compared:** downloads and start-up time. These apps are driven by clicks, and the script never clicks. One run each, on one Mac; the apps were uninstalled afterwards.

## What changed

### Smaller program

The release build now uses whole-program optimization in a single unit (`lto = "fat"`, `codegen-units = 1` in `Cargo.toml`).

- The program went from 14.0 MiB to 8.9 MiB, 37% smaller (`2026-12-17-thin-lto.json` against `2026-12-17.json`).
- Every job's median CPU is the same in both files, to within 10 ms.
- One-off observations, not in the results files:
  - A clean release build took about 75 seconds on this Mac.
  - Stripping symbols as well would have saved another 1.2 MiB, but panic backtraces would lose their function names, so symbols are kept.

### No version check for one-off commands

Before using a yt-dlp, Pawket asks it for its version, to confirm it runs and to choose between the copy it found and the one it keeps updated. One-off commands (`inspect`, `get`, `capabilities`) now remember the answer for a day, for that exact file (path, size and modification time; on Unix also its inode and status-change time), in `checks.json` in Pawket's yt-dlp folder.

- A changed or replaced yt-dlp is asked again.
- After a command or a check fails, that yt-dlp is asked again.
- The server and the agent tool still ask at start, and keep recovering from yt-dlp failures by updating.

`2026-12-17.json` against `2026-12-17-ytdlp-checks.json`:

| Pawket job | Before | After |
| --- | --- | --- |
| Direct MP3 look-up, time | 270 ms | 115 ms |
| Direct MP3 look-up, CPU | 190 ms | 35 ms |
| Direct MP3 look-up, peak memory | 62 MiB | 13 MiB |
| YouTube look-up, CPU | 210 ms | 40 ms |

The direct MP3 figures now match Pawket running with no yt-dlp configured. Jobs that do use yt-dlp, such as YouTube saves, still pay for yt-dlp itself.

### YouTube saves in one yt-dlp run

Asked for the same format, the two tools saved the same file, and Pawket was still about a second slower. Timing each step showed why. With no format chosen, Pawket looked the video up first (about 0.7 s), then had yt-dlp fetch the same page again to save it. Pawket's extra yt-dlp options and its connection checks cost nothing measurable.

`pawket get` with no format now goes straight to yt-dlp for YouTube links, asking for the format the look-up would have picked first, so yt-dlp finds the video and saves it in one run. Choosing a format, the web page and the agent tool still look the video up first, because they show or return its details.

`2026-12-17-ytdlp-checks.json` against `2026-12-17-youtube-one-run.json`, YouTube save:

| | Pawket | yt-dlp |
| --- | --- | --- |
| Before, each tool's default | 3.52 s, 614 KiB | 2.77 s, 463 KiB |
| After, the same format | 2.90 s, 614 KiB | 2.67 s, 614 KiB |

## What to improve next

1. **The warm yt-dlp is most of Pawket's idle memory**: 73 of 78 MiB. Starting it only when the page is open, or stopping it after a quiet spell, would bring an idle Pawket down to about 5 MiB, at the cost of a slower first audio save. CPU and energy at idle are already zero.
