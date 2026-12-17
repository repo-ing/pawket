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
  - The save is `pawket get` against yt-dlp's default download.
- **What each job produced** is shown next to the figures: the size of the answer a look-up printed, and the size of the file a save wrote. This shows where the two tools did different work.
  - Pawket answers a YouTube look-up from its own route, with a short list of choices. `yt-dlp -J` extracts everything about the video.
  - The two tools also pick different YouTube files to save.
  - Where the sizes differ, the comparison is between what each tool does by default, not identical work. The X video and the MP3 give files of the same size.
- **Runs.**
  - One warm-up round is thrown away, then four measured rounds follow. The order of the tools reverses every round, so each goes first equally.
  - The median of the four is reported, each figure on its own.
  - A run counts only if it exits cleanly and produces something. Failures are listed and left out of the medians.
  - Each run gets its own process group, and anything left in it is stopped afterwards.
  - Saved files are deleted straight away.
- **Same helpers on both sides.** Both use the same yt-dlp (the standalone build) and FFmpeg. Pawket runs with `--no-detect --no-yt-dlp-update`. On the MP3, Pawket is also measured with no yt-dlp configured at all.
- **Time, CPU and peak memory** come from `/usr/bin/time -l` on macOS (`-v` on Linux).
  - CPU includes every program a job starts, such as yt-dlp or FFmpeg working for Pawket.
  - Peak memory is the largest single program in the job. Programs running side by side add up to more, which matters for saves, where Pawket, yt-dlp and FFmpeg can run together.
  - The clock counts in 10 ms steps.
- **Energy.** For short jobs, CPU time is the steadiest stand-in. For the idle server, macOS also gives the energy impact score that Activity Monitor shows, from the second of two `top -stats power` samples. Watts would need `sudo powermetrics`, which the script avoids.
- **Idle.** `pawket serve` starts as the desktop app runs it, with yt-dlp configured. It gets 5 seconds to settle and is then watched for 30 seconds.
  - "Ready to serve" is the time from launch until the server prints its address.
  - This is a single run. CPU comes from `ps`, in 10 ms steps on macOS. On Linux, `ps` counts whole seconds, so only the macOS idle figure means much.
  - yt-dlp has no server mode to compare with.
- **Competitors.** yt-dlp is the engine most desktop downloaders wrap, so it is the like-for-like comparison. GUI apps (4K Video Downloader, Downie, Parabolic and others) were not installed on the test machine. Adding one means measuring its app process during the same jobs.

## Results, 17 December 2026

Pawket 0.3.6 and yt-dlp 2026.12.12 on Darwin arm64, home broadband, 2026-12-17. Median of 4 runs per job after one warm-up round, alternating which tool goes first. CPU covers every program a job starts. Peak memory is the largest single program in the job, such as yt-dlp or FFmpeg working for Pawket; programs running side by side add up to more.

| Job | Measure | Pawket | yt-dlp | Pawket uses |
| --- | --- | --- | --- | --- |
| Program | Size on disk | 8.9 MiB | 10.3 MiB | 1.2× less |
| startup | Time | under 10 ms | 160 ms | too little to measure |
| startup | CPU | under 10 ms | 150 ms | too little to measure |
| startup | Peak memory | 3.2 MiB | 62.2 MiB | 19.3× less |
| look-up:direct-mp3 | Time | 270 ms | 480 ms | 1.8× less |
| look-up:direct-mp3 | CPU | 190 ms | 390 ms | 2.1× less |
| look-up:direct-mp3 | Peak memory | 62.0 MiB | 81.9 MiB | 1.3× less |
| look-up:direct-mp3 | Answer printed | 3 KiB | 3 KiB | – |
| save:direct-mp3 | Time | 420 ms | 590 ms | 1.4× less |
| save:direct-mp3 | CPU | 190 ms | 415 ms | 2.2× less |
| save:direct-mp3 | Peak memory | 62.1 MiB | 82.1 MiB | 1.3× less |
| save:direct-mp3 | Saved | 28 KiB | 28 KiB | same size |
| look-up:x-video | Time | 520 ms | 665 ms | 1.3× less |
| look-up:x-video | CPU | 200 ms | 410 ms | 2.0× less |
| look-up:x-video | Peak memory | 62.2 MiB | 81.4 MiB | 1.3× less |
| look-up:x-video | Answer printed | 8 KiB | 17 KiB | – |
| save:x-video | Time | 740 ms | 1.14 s | 1.5× less |
| save:x-video | CPU | 220 ms | 575 ms | 2.6× less |
| save:x-video | Peak memory | 62.1 MiB | 83.4 MiB | 1.3× less |
| save:x-video | Saved | 3.0 MiB | 3.0 MiB | same size |
| look-up:youtube | Time | 1.00 s | 2.50 s | 2.5× less |
| look-up:youtube | CPU | 210 ms | 1.31 s | 6.2× less |
| look-up:youtube | Peak memory | 62.2 MiB | 367.3 MiB | 5.9× less |
| look-up:youtube | Answer printed | 5 KiB | 94 KiB | – |
| save:youtube | Time | 3.73 s | 2.68 s | 1.4× more |
| save:youtube | CPU | 1.55 s | 1.35 s | 1.1× more |
| save:youtube | Peak memory | 376.0 MiB | 358.9 MiB | 1.0× more |
| save:youtube | Saved | 614 KiB | 463 KiB | different files |

Pawket with no yt-dlp configured, on links it handles itself:

| Job | Time | CPU | Peak memory |
| --- | --- | --- | --- |
| look-up:direct-mp3 | 115 ms | 20 ms | 13.2 MiB |
| save:direct-mp3 | 225 ms | 40 ms | 13.7 MiB |

Idle server, one run: ready to serve 220 ms after launch, 4.9 MiB resident, 0 ms of CPU over 30 s, energy impact 0.0. yt-dlp has no server to compare.

Pawket hands most sites to yt-dlp, so an install that covers them holds both programs: 19.1 MiB, against yt-dlp's 10.3 MiB on its own. Pawket handles direct files and X posts by itself.

## What changed

The release build now uses whole-program optimization in a single unit (`lto = "fat"`, `codegen-units = 1` in `Cargo.toml`).

- The program went from 14.0 MiB to 8.9 MiB, 37% smaller (`2026-12-17-thin-lto.json` against `2026-12-17.json`).
- Every job's median CPU is the same in both files, to within 10 ms.
- One-off observations, not in the results files:
  - A clean release build took about 75 seconds on this Mac.
  - Stripping symbols as well would have saved another 1.2 MiB, but panic backtraces would lose their function names, so symbols are kept.

## What to improve next

1. **For a short job, most of the cost is yt-dlp's version check.** Every Pawket command with yt-dlp configured starts it once with `--version`, to confirm it runs and to choose between the copy it found and the one it keeps updated.
   - A direct MP3 look-up uses 190 ms of CPU with yt-dlp configured and 20 ms without it. Its peak memory falls from about 62 MiB to 13 MiB, and that look-up never uses yt-dlp.
   - Checking only when yt-dlp is first needed, or remembering the result for an unchanged file, would bring every direct job down to those figures.
   - The server and the Mac app pay this once at start, so the gain is mostly for the CLI and agents.
2. **YouTube saves take longer than yt-dlp's**, but the two tools save different files (614 KiB against 463 KiB here). Comparing them fairly means asking both for the same format first. Only then is it worth tuning.
3. **Idle cost is already near zero:** about 5 MiB resident, no CPU the 10 ms clock could see over 30 seconds, and an energy impact of 0.0.
