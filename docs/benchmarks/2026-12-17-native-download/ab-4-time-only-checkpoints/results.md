**local** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2. Jobs: median of 7 runs after 1 warm-up round(s), tools interleaved, unless a row says otherwise; startup: bench.py, 2 runs after 0 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.8 MiB | 9.8 MiB | 129.8 MiB | **13.3× smaller** |
| Start: `--version` | 5.5 ms ± 0.1 ms | 5.5 ms ± 0.1 ms | 227.7 ms ± 35.2 ms | **41.5× faster** |
| Start: `--help` | 5.6 ms ± 0.0 ms | 5.3 ms ± 0.0 ms | 256.8 ms ± 1.9 ms | **48.0× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.1 MiB | 61.0 MiB | **19.7× less** |
| 1 GiB MP4 file, 500 Mbit/s per connection | 2.37 s | 2.79 s | 17.69 s | **6.4× faster** |
| 1 GiB MP4 file, uncapped | 1.55 s | 1.36 s | 1.63 s | **1.20× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| 1 GiB MP4 file, 500 Mbit/s per connection | 28.7 MiB | 89.9 MiB | 1.42 s | 2.05 s |
| 1 GiB MP4 file, uncapped | 8.6 MiB | 89.8 MiB | 940.0 ms | 1.24 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); MiB/s is the saved file's size over that median. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket-before | **2.37 s (2.34 s–3.24 s)** | 432 | 1.34 s | 29.0 MiB | 10 | 7/7 |
| 1 GiB MP4 file, 500 Mbit/s per connection | yt-dlp | 17.69 s (17.66 s–17.73 s) | 57.9 | 2.05 s | 89.9 MiB | 2 | 7/7 |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket | 2.79 s (2.74 s–2.89 s) | 368 | 1.42 s | 28.7 MiB | 10 | 7/7 |
| 1 GiB MP4 file, uncapped | pawket-before | 1.55 s (1.39 s–1.74 s) | 661 | 980.0 ms | 8.6 MiB | 2 | 7/7 |
| 1 GiB MP4 file, uncapped | yt-dlp | 1.63 s (1.60 s–1.78 s) | 627 | 1.24 s | 89.8 MiB | 2 | 7/7 |
| 1 GiB MP4 file, uncapped | pawket | **1.36 s (1.26 s–1.97 s)** | 754 | 940.0 ms | 8.6 MiB | 2 | 7/7 |
