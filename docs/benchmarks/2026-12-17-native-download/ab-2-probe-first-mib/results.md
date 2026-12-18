**local** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, curl 8.7.1. Jobs: median of 5 runs after 1 warm-up round(s), tools interleaved, unless a row says otherwise; startup: bench.py, 2 runs after 0 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.8 MiB | 129.8 MiB | **13.3× smaller** |
| Start: `--version` | 4.7 ms ± 0.1 ms | 4.5 ms ± 0.2 ms | 237.8 ms ± 1.3 ms | **52.3× faster** |
| Start: `--help` | 4.8 ms ± 0.0 ms | 4.8 ms ± 0.2 ms | 235.1 ms ± 7.5 ms | **49.0× faster** |
| Peak memory: `--version` | 3.2 MiB | 3.2 MiB | 61.1 MiB | **19.3× less** |
| 1 GiB MP4 file, 500 Mbit/s per connection | 17.20 s | 2.95 s | 17.82 s | **6.0× faster** |
| 1 GiB MP4 file, uncapped | 1.07 s | 1.35 s | 1.99 s | **1.47× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| 1 GiB MP4 file, 500 Mbit/s per connection | 25.2 MiB | 89.7 MiB | 1.26 s | 1.74 s |
| 1 GiB MP4 file, uncapped | 8.5 MiB | 89.9 MiB | 790.0 ms | 1.22 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); MiB/s is the saved file's size over that median. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket-before | 17.20 s (17.19 s–17.23 s) | 59.5 | 1.71 s | 8.6 MiB | 2 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | yt-dlp | 17.82 s (17.67 s–17.87 s) | 57.5 | 1.74 s | 89.7 MiB | 2 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | curl | 17.19 s (17.19 s–17.19 s) | 59.6 | 3.50 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket | **2.95 s (2.64 s–17.24 s)** | 347 | 1.26 s | 25.2 MiB | 10 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket-before | **1.07 s (988.9 ms–1.54 s)** | 956 | 750.0 ms | 8.1 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | yt-dlp | 1.99 s (1.73 s–3.40 s) | 514 | 1.22 s | 89.9 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | curl | 2.63 s (2.57 s–3.41 s) | 390 | 2.28 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket | 1.35 s (1.22 s–2.07 s) | 759 | 790.0 ms | 8.5 MiB | 2 | 5/5 |

Kill and resume, 1 GiB file at 500mbit: each tool got SIGINT to the process group (Ctrl+C) once half the file had been sent, then ran again in the same folder, and the file it saved was checked against the original's SHA-256. *Sent in all* counts the body bytes the server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run started again from zero. Medians of 3 rounds:

| Tool | Stopped at | Sent in all | Second run | SHA-256 matched |
| --- | ---: | ---: | ---: | --- |
| pawket | 50% | 1.06× | 1.55 s | 3/3 |
| pawket-before | – | – | – | 0/3 (saved 2 files) |
| yt-dlp | 50% | 1.01× | 9.15 s | 3/3 |
| curl | 50% | 1.00× | 8.60 s | 3/3 |
