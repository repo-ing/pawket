# Native download speed: raw results, December 17, 2026

Raw results for the parallel-range work on branch `native-download-speed`. Each folder holds a `results.json` (every sample, tool versions, settings), the `results.md` tables and a `results.csv`, as `benchmarks/bench.py` wrote them, with local paths made relative.

Machine: Mac15,13 (Apple M3, 8 cores, 16 GiB RAM), macOS 26.5. The disk was 95% full (11 GiB free) and other work was running (load average about 4.6). Uncapped downloads of the 1 GiB file therefore varied from run to run by up to 3×, for every tool alike. Read their medians as rough, and the rounds as the comparison: tools are interleaved and take turns going first.

## Why Pawket keeps one stream when it's already fast

The brief: if parallel ranges are not faster on the uncapped loopback test, say so and keep the single stream there. They were not, so Pawket now chooses per download. These three runs show how the choice was made. Each compares a build with Pawket 0.3.8 (`b7578be`, one stream) in the same rounds, 5 runs after 1 warm-up:

```sh
python3 benchmarks/bench.py --local --yt-dlp yt-dlp_macos --leave-out aria2c,lux,vsd,N_m3u8DL-RE \
  --pawket-before bin/pawket-0.3.8 --pawket-fixtures-before bin/pawket-0.3.8-fixtures \
  --only big-uncapped,big-500mbit,resume --runs 5 --warmup 1 --startup-runs 2 --startup-warmup 0
```

| Folder | Pawket build | What it showed |
| --- | --- | --- |
| [ab-1-parts-always](ab-1-parts-always/results.md) | `b509d76`: every file over 8 MiB in 8 MiB parts, 8 at a time (`--only mp4-file,big-uncapped`) | Uncapped, parts were slower than 0.3.8's one stream in every round: 1 GiB in 3.13 s against 1.83 s (median), and the 59 MiB clip in 150.7 ms against 137.6 ms. |
| [ab-2-probe-first-mib](ab-2-probe-first-mib/results.md) | Not committed: the opening stream reads 1 MiB alone and carries the whole file if that came at 100 MiB/s or more; finished parts synced (F_FULLFSYNC) and recorded every second, in line | Two flaws. At 500 Mbit/s per connection, 2 of 5 runs chose one stream and took 17.2 s, because the first MiB was mostly the server's opening burst and data already waiting in socket buffers. Uncapped, the in-line sync stalled the stream: 1.35 s against 1.07 s. Resume sent 1.06× the file. |
| [ab-3-probe-100ms](ab-3-probe-100ms/results.md) | The commit after these results: the rate is measured over 100 ms from when the response arrived (or 32 MiB); checkpoints run in the background, every 8 finished parts or every second | 500 Mbit/s: 2.84 s against 17.23 s, in parts every run (10 connections). Uncapped: one stream (2 connections, as 0.3.8), 1.49 s against 1.35 s, a tie within the noise. Resume: 1.07× the file sent; 0.3.8 left its killed partial file beside the finished one in all 3 rounds. |

[lux-youtube.txt](lux-youtube.txt): lux 0.24.1 can't read the YouTube test video, so the suite runs lux on plain files only.
