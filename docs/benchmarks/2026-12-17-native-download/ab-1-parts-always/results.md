**local** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, curl 8.7.1. Jobs: median of 5 runs after 1 warm-up round(s), tools interleaved, unless a row says otherwise; startup: bench.py, 2 runs after 0 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.7 MiB | 129.8 MiB | **13.3× smaller** |
| Start: `--version` | 5.8 ms ± 0.2 ms | 5.6 ms ± 0.0 ms | 230.7 ms ± 39.1 ms | **41.0× faster** |
| Start: `--help` | 5.8 ms ± 0.1 ms | 5.6 ms ± 0.1 ms | 251.6 ms ± 0.1 ms | **45.2× faster** |
| Peak memory: `--version` | 3.2 MiB | 3.1 MiB | 61.1 MiB | **19.6× less** |
| 1080p MP4 file (59 MiB) | 137.6 ms | 150.7 ms | 584.9 ms | **3.9× faster** |
| 1 GiB MP4 file, uncapped | 1.83 s | 3.13 s | 1.84 s | 1.70× slower |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| 1080p MP4 file (59 MiB) | 19.3 MiB | 92.6 MiB | 50.0 ms | 490.0 ms |
| 1 GiB MP4 file, uncapped | 28.5 MiB | 89.9 MiB | 970.0 ms | 1.05 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); MiB/s is the saved file's size over that median. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 file (59 MiB) | pawket-before | 137.6 ms (56.4 ms–173.9 ms) | 428 | 30.0 ms | 8.2 MiB | 2 | 5/5 |
| 1080p MP4 file (59 MiB) | yt-dlp | 584.9 ms (531.1 ms–743.7 ms) | 101 | 490.0 ms | 92.6 MiB | 2 | 5/5 |
| 1080p MP4 file (59 MiB) | curl | **60.1 ms (53.7 ms–80.9 ms)** | 980 | 40.0 ms | 4.9 MiB | 1 | 5/5 |
| 1080p MP4 file (59 MiB) | pawket | 150.7 ms (81.8 ms–248.7 ms) | 391 | 50.0 ms | 19.3 MiB | 9 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket-before | **1.83 s (616.3 ms–3.46 s)** | 559 | 640.0 ms | 8.7 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | yt-dlp | 1.84 s (1.12 s–2.82 s) | 558 | 1.05 s | 89.9 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | curl | 3.30 s (1.29 s–3.60 s) | 311 | 1.44 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket | 3.13 s (1.22 s–3.85 s) | 327 | 970.0 ms | 28.5 MiB | 10 | 5/5 |
