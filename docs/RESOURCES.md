# Resource use

What Pawket costs to run, measured next to yt-dlp doing the same jobs on the same machine. Rerun it at any time; nothing here is estimated.

```sh
cargo build --release --locked -p pawket
python3 scripts/resources/run.py --pawket target/release/pawket \
    --yt-dlp "$(command -v yt-dlp)" --network "describe the network" --output /tmp/pawket-resources
```

## Method

- **Jobs.** Each tool looks up, then saves, three public links. The links are a plain MP3, an X video and a YouTube video. It also starts once with `--version`. Each job runs three times, alternating which tool goes first, and the median is reported. Saved files are deleted straight away; only the figures are kept.
- **Same tools on both sides.** Both use the same yt-dlp and FFmpeg. Pawket runs with `--no-detect --no-yt-dlp-update`, so it never downloads a newer yt-dlp mid-run.
- **Time, CPU and peak memory** come from `/usr/bin/time` (`-l` on macOS, `-v` on Linux).
  - CPU includes every program the job starts, such as yt-dlp or FFmpeg working for Pawket.
  - Peak memory is the largest single process in the job.
  - The clock counts in 10 ms steps.
- **Energy.** CPU time is the steadiest stand-in for a short job. For the idle server, macOS also reports the energy impact score that Activity Monitor shows, read with `top -stats power`. Measuring watts needs `sudo powermetrics`, which the script avoids.
- **Idle.** `pawket serve` starts, waits 5 seconds, then is watched for 30 seconds. Memory and CPU come from `ps`. yt-dlp has no server mode to compare with.
- **Competitors.** yt-dlp is the engine most desktop downloaders wrap, so it is the like-for-like comparison. GUI apps (4K Video Downloader, Downie, Parabolic and others) were not installed on the test machine. Adding one means measuring its app process during the same jobs.

## Results, 17 December 2026

Pawket pawket 0.3.6 and yt-dlp 2026.12.12 on Darwin arm64, home broadband, Mac. Median of 3 interleaved runs. Peak memory is the largest single process in the job, which can be yt-dlp or FFmpeg working for Pawket.

| Job | Measure | Pawket | yt-dlp | Pawket uses |
| --- | --- | --- | --- | --- |
| Binary | Size | 8.9 MB | 10.3 MB | 1.2× less |
| startup | Time | under 10 ms | 160 ms | too little to measure |
| startup | CPU | under 10 ms | 150 ms | too little to measure |
| startup | Peak memory | 3.2 MB | 62.0 MB | 19.5× less |
| look-up:direct-mp3 | Time | 280 ms | 460 ms | 1.6× less |
| look-up:direct-mp3 | CPU | 190 ms | 390 ms | 2.1× less |
| look-up:direct-mp3 | Peak memory | 62.2 MB | 81.9 MB | 1.3× less |
| save:direct-mp3 | Time | 420 ms | 570 ms | 1.4× less |
| save:direct-mp3 | CPU | 190 ms | 400 ms | 2.1× less |
| save:direct-mp3 | Peak memory | 62.1 MB | 82.0 MB | 1.3× less |
| look-up:x-video | Time | 570 ms | 690 ms | 1.2× less |
| look-up:x-video | CPU | 190 ms | 420 ms | 2.2× less |
| look-up:x-video | Peak memory | 62.2 MB | 81.5 MB | 1.3× less |
| save:x-video | Time | 750 ms | 1.14 s | 1.5× less |
| save:x-video | CPU | 220 ms | 560 ms | 2.5× less |
| save:x-video | Peak memory | 62.3 MB | 83.7 MB | 1.3× less |
| look-up:youtube | Time | 890 ms | 2.67 s | 3.0× less |
| look-up:youtube | CPU | 210 ms | 1.32 s | 6.3× less |
| look-up:youtube | Peak memory | 62.2 MB | 379.6 MB | 6.1× less |
| save:youtube | Time | 3.66 s | 2.64 s | 1.4× more |
| save:youtube | CPU | 1.54 s | 1.38 s | 1.1× more |
| save:youtube | Peak memory | 373.9 MB | 371.6 MB | 1.0× more |

Idle server: ready in 215 ms, 5.0 MB resident, 0.03% CPU over 30 s, energy impact 0.0. yt-dlp has no server to compare.

## What changed

The release build now uses whole-program optimization in a single unit (`lto = "fat"`, `codegen-units = 1` in `Cargo.toml`).

- The program went from 14.0 MB to 8.9 MB, 37% smaller, and is now smaller than yt-dlp's.
- Run times and idle use stayed within run-to-run noise. A direct MP3 lookup used 200 ms of CPU before and 190 ms after.
- A clean release build takes about 75 seconds on an M-series Mac.
- Stripping symbols as well would save another 1.2 MB, but panic backtraces would lose their function names, so symbols are kept.

## What to improve next

1. **Most of a short job is yt-dlp's version check.** Every command starts yt-dlp once with `--version`, to confirm it runs and to pick the newer of two copies. That costs about 150 ms of CPU and is the 62 MB peak shown for direct links, which never use yt-dlp: Pawket's own process peaks at about 15 MB. Checking only when yt-dlp is first needed, or remembering the result for an unchanged file, would make direct lookups and saves several times cheaper. The server and the Mac app pay this once at start, so the gain is mostly for the CLI and agents.
2. **YouTube saves are slower than yt-dlp's own** (3.7 s against 2.6 s, slightly more CPU). The lookup is three times faster, so the time goes into the save route. Worth tracing before tuning anything.
3. **Idle cost is already near zero:** about 5 MB resident, no measurable CPU over 30 seconds, and an energy impact of 0.0.
