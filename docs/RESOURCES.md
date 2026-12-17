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
- **Competitors.** yt-dlp is the engine most desktop downloaders wrap, so it is the like-for-like comparison. GUI apps (4K Video Downloader, Downie, Parabolic and others) were not installed on the test machine. Adding one means measuring its app process during the same jobs.

## Results, 17 December 2026

Pawket 0.3.6 and yt-dlp 2026.12.12 on Darwin arm64, home broadband, 2026-12-17. Median of 4 runs per job after one warm-up round, alternating which tool goes first. CPU covers every program a job starts. Peak memory is the largest single program in the job, such as yt-dlp or FFmpeg working for Pawket; programs running side by side add up to more.

| Job | Measure | Pawket | yt-dlp | Pawket uses |
| --- | --- | --- | --- | --- |
| Program | Size on disk | 9.0 MiB | 10.3 MiB | 1.1× less |
| startup | Time | under 10 ms | 185 ms | too little to measure |
| startup | CPU | under 10 ms | 170 ms | too little to measure |
| startup | Peak memory | 3.3 MiB | 62.2 MiB | 18.9× less |
| look-up:direct-mp3 | Time | 115 ms | 535 ms | 4.7× less |
| look-up:direct-mp3 | CPU | 35 ms | 420 ms | 12.0× less |
| look-up:direct-mp3 | Peak memory | 13.4 MiB | 81.9 MiB | 6.1× less |
| look-up:direct-mp3 | Answer printed | 3 KiB | 3 KiB | – |
| save:direct-mp3 | Time | 225 ms | 645 ms | 2.9× less |
| save:direct-mp3 | CPU | 40 ms | 430 ms | 10.8× less |
| save:direct-mp3 | Peak memory | 13.9 MiB | 82.0 MiB | 5.9× less |
| save:direct-mp3 | Saved | 28 KiB | 28 KiB | same size |
| look-up:x-video | Time | 430 ms | 690 ms | 1.6× less |
| look-up:x-video | CPU | 40 ms | 405 ms | 10.1× less |
| look-up:x-video | Peak memory | 14.4 MiB | 81.4 MiB | 5.7× less |
| look-up:x-video | Answer printed | 8 KiB | 17 KiB | – |
| save:x-video | Time | 620 ms | 1.06 s | 1.7× less |
| save:x-video | CPU | 40 ms | 510 ms | 12.8× less |
| save:x-video | Peak memory | 15.7 MiB | 82.3 MiB | 5.3× less |
| save:x-video | Saved | 3.0 MiB | 3.0 MiB | same size |
| look-up:youtube | Time | 700 ms | 2.61 s | 3.7× less |
| look-up:youtube | CPU | 40 ms | 1.33 s | 33.2× less |
| look-up:youtube | Peak memory | 18.1 MiB | 363.0 MiB | 20.1× less |
| look-up:youtube | Answer printed | 5 KiB | 93 KiB | – |
| save:youtube | Time | 3.52 s | 2.77 s | 1.3× more |
| save:youtube | CPU | 1.41 s | 1.42 s | 1.0× less |
| save:youtube | Peak memory | 369.1 MiB | 366.2 MiB | 1.0× more |
| save:youtube | Saved | 614 KiB | 463 KiB | different files |

Pawket with no yt-dlp configured, on links it handles itself:

| Job | Time | CPU | Peak memory |
| --- | --- | --- | --- |
| look-up:direct-mp3 | 120 ms | 30 ms | 13.2 MiB |
| save:direct-mp3 | 230 ms | 40 ms | 13.7 MiB |

Idle server, one run: ready to serve 261 ms after launch, 3.0 MiB resident, 0 ms of CPU over 30 s, energy impact 0.0. yt-dlp has no server to compare.

Pawket hands most sites to yt-dlp, so an install that covers them holds both programs: 19.3 MiB, against yt-dlp's 10.3 MiB on its own. Pawket handles direct files and X posts by itself.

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

## What to improve next

1. **YouTube saves take longer than yt-dlp's**, but the two tools save different files (614 KiB against 463 KiB here). Comparing them fairly means asking both for the same format first. Only then is it worth tuning.
2. **Idle cost is already near zero:** a few MiB resident, no CPU the 10 ms clock could see over 30 seconds, and an energy impact of 0.0.
