# Native download speed: raw results, December 17–18, 2026

Raw results for the parallel-range work on branch `native-download-speed`, as `benchmarks/bench.py` wrote them, with local paths made relative: `.json` has every sample, tool versions and settings, `.md` the tables, `.csv` one row per figure. Times in the files are UTC.

## The full suites

[`local.md`](local.md) ([json](local.json), [csv](local.csv)) and [`live.md`](live.md) ([json](live.json), [csv](live.csv)): every job and every tool, on commit `cc74f58`, with Pawket 0.3.8 (`b7578be`) as "pawket before". The README and `docs/BENCHMARK.md` quote these.

```sh
python3 benchmarks/bench.py --local --build --yt-dlp yt-dlp_macos --hyperfine bin/hyperfine \
  --lux bin/lux --vsd bin/vsd --n-m3u8dl-re bin/N_m3u8DL-RE \
  --pawket-before bin/pawket-0.3.8 --pawket-fixtures-before bin/pawket-0.3.8-fixtures
python3 benchmarks/bench.py --live --build   # the same programs
```

The local run exits 1 because Pawket 0.3.8 failed the kill-and-resume test in all 3 rounds: a stopped 0.3.8 leaves its `.pawket-part-*` file, and the next run saves a second file beside it. That is a result about 0.3.8, kept as it is.

Programs: aria2c 1.37.0 and FFmpeg 9.0.2 from Homebrew, macOS's curl 8.7.1, and these release builds for macOS arm64, each checked against the SHA-256 its release publishes: lux 0.24.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0-beta, hyperfine 1.20.0.

Machine: Mac15,13 (Apple M3, 8 cores, 16 GiB RAM), macOS 26.5. The disk was 95–96% full (8.7–11 GiB free) and other work was running (load average about 4.6). Uncapped downloads of the 1 GiB file therefore varied from round to round, for every tool: the same tool's slowest round took up to 5.6× its fastest (0.3.8 in ab-1), and up to 2.2× in the full suite. Read their medians as rough, and the rounds as the comparison: tools are interleaved and take turns going first.

## Why Pawket keeps one stream when it's already fast

The brief: if parallel ranges are not faster on the uncapped loopback test, say so and keep the single stream there. They were not, so Pawket now chooses per download. These runs show how the choice was made. The first three compare a build with Pawket 0.3.8 (`b7578be`, one stream) in the same rounds, 5 runs after 1 warm-up:

```sh
python3 benchmarks/bench.py --local --yt-dlp yt-dlp_macos --leave-out aria2c,lux,vsd,N_m3u8DL-RE \
  --pawket-before bin/pawket-0.3.8 --pawket-fixtures-before bin/pawket-0.3.8-fixtures \
  --only big-uncapped,big-500mbit,resume --runs 5 --warmup 1 --startup-runs 2 --startup-warmup 0
```

| Folder | Pawket build | What it showed |
| --- | --- | --- |
| [ab-1-parts-always](ab-1-parts-always/results.md) | `b509d76`: every file over 8 MiB in 8 MiB parts, 8 at a time (`--only mp4-file,big-uncapped`) | Uncapped, parts were slower than 0.3.8's one stream in every round: 1 GiB in 3.13 s against 1.83 s (median), and the 59 MiB clip in 150.7 ms against 137.6 ms. |
| [ab-2-probe-first-mib](ab-2-probe-first-mib/results.md) | Not committed: the opening stream reads 1 MiB alone and carries the whole file if that came at 100 MiB/s or more; finished parts synced (F_FULLFSYNC) and recorded every second, in line | Two flaws. At 500 Mbit/s per connection, 2 of 5 runs chose one stream and took 17.2 s, because the first MiB was mostly the server's opening burst and data already waiting in socket buffers. Uncapped, the in-line sync stalled the stream: 1.35 s against 1.07 s. Resume sent 1.06× the file. |
| [ab-3-probe-100ms](ab-3-probe-100ms/results.md) | `cc74f58`: the rate is measured over 100 ms from when the response arrived (or 32 MiB); checkpoints run in the background, every 8 finished parts or every second | 500 Mbit/s: 2.84 s against 17.23 s, in parts every run (10 connections). Uncapped: one stream (2 connections, as 0.3.8), 1.49 s against 1.35 s, a tie within the noise. Resume: 1.07× the file sent; 0.3.8 left its killed partial file beside the finished one in all 3 rounds. |
| [ab-4-time-only-checkpoints](ab-4-time-only-checkpoints/results.md) | "pawket before" here is `cc74f58`; "pawket" is `cc74f58` with checkpoints only once a second (the `pending.0.len() < self.batch` test removed), not committed. 7 runs, `--only big-uncapped,big-500mbit` | In the full suite `cc74f58` took 2.32 s uncapped against 0.3.8's 1.63 s, so this tested whether back-to-back checkpoint syncs cost time. Mixed: uncapped 1.36 s against 1.55 s (faster in 5 of 7 rounds), but 500 Mbit/s 2.79 s against 2.37 s (slower in 6 of 7). Not kept: picking between them would be tuning to this machine's noise. |

[lux-youtube.txt](lux-youtube.txt): lux 0.24.1 can't read the YouTube test video, so the suite runs lux on plain files only.
