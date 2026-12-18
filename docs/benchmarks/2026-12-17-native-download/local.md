**local** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.7.1, lux 0.24.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median of 5 runs after 1 warm-up round(s), tools interleaved, unless a row says otherwise; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.8 MiB | 129.8 MiB | – | **13.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 2.0 ms ± 0.1 ms | 215.2 ms ± 13.2 ms | – | **105.9× faster** |
| Start: `--help` | 2.1 ms ± 0.1 ms | 2.1 ms ± 0.1 ms | 212.8 ms ± 2.8 ms | – | **101.1× faster** |
| Peak memory: `--version` | 3.2 MiB | 3.1 MiB | 61.3 MiB | – | **19.9× less** |
| Look up a 1080p MP4 file | 36.0 ms | 7.4 ms | 671.3 ms | – | **90.7× faster** |
| Look up a 1080p HLS stream | 472.3 ms | 472.5 ms | 471.0 ms | – | tie (1.00×) |
| MP3 128 kbps from 5:00 of AAC | 1.41 s | 1.39 s | 1.86 s | 1.90 s | **1.33× faster** |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | – | 496.5 ms | 1.88 s | 1.92 s | **3.8× faster** |
| 1080p MP4 file (59 MiB) | 92.3 ms | 103.4 ms | 517.0 ms | 726.3 ms | **5.0× faster** |
| 1080p MP4 from HLS, video and audio joined | 891.6 ms | 920.0 ms | 914.9 ms | 998.4 ms | tie (0.99×) |
| 1 GiB MP4 file, 50 Mbit/s per connection | 171.84 s | 21.81 s | 172.49 s | 13.87 s | **7.9× faster** |
| 1 GiB MP4 file, 500 Mbit/s per connection | 17.23 s | 3.16 s | 17.88 s | 7.96 s | **5.7× faster** |
| 1 GiB MP4 file, uncapped | 1.63 s | 2.32 s | 2.18 s | 5.66 s | tie (0.94×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a 1080p MP4 file | 5.5 MiB | 79.2 MiB | under 10 ms | 470.0 ms |
| Look up a 1080p HLS stream | 78.0 MiB | 79.4 MiB | 460.0 ms | 450.0 ms |
| MP3 128 kbps from 5:00 of AAC | 18.2 MiB | 81.9 MiB | 1.72 s | 2.15 s |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 44.4 MiB | 81.9 MiB | 2.14 s | 2.17 s |
| 1080p MP4 file (59 MiB) | 8.5 MiB | 92.6 MiB | 40.0 ms | 480.0 ms |
| 1080p MP4 from HLS, video and audio joined | 115.0 MiB | 102.0 MiB | 940.0 ms | 820.0 ms |
| 1 GiB MP4 file, 50 Mbit/s per connection | 15.7 MiB | 89.2 MiB | 3.99 s | 2.77 s |
| 1 GiB MP4 file, 500 Mbit/s per connection | 29.0 MiB | 89.8 MiB | 1.31 s | 2.04 s |
| 1 GiB MP4 file, uncapped | 8.7 MiB | 89.8 MiB | 1.00 s | 1.27 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); MiB/s is the saved file's size over that median. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 file (59 MiB) | pawket-before | **92.3 ms (61.5 ms–156.8 ms)** | 638 | 40.0 ms | 8.3 MiB | 2 | 5/5 |
| 1080p MP4 file (59 MiB) | yt-dlp | 517.0 ms (504.1 ms–585.3 ms) | 114 | 480.0 ms | 92.6 MiB | 2 | 5/5 |
| 1080p MP4 file (59 MiB) | yt-dlp+aria2c | 726.3 ms (677.9 ms–792.1 ms) | 81.1 | 620.0 ms | 79.4 MiB | 20 | 5/5 |
| 1080p MP4 file (59 MiB) | aria2c | 251.3 ms (212.9 ms–294.9 ms) | 234 | 150.0 ms | 20.9 MiB | 19 | 5/5 |
| 1080p MP4 file (59 MiB) | curl | 294.3 ms (176.0 ms–319.6 ms) | 200 | 170.0 ms | 4.9 MiB | 1 | 5/5 |
| 1080p MP4 file (59 MiB) | lux | 252.6 ms (187.9 ms–777.2 ms) | 233 | 190.0 ms | 25.6 MiB | 62 | 5/5 |
| 1080p MP4 file (59 MiB) | pawket | 103.4 ms (87.9 ms–129.4 ms) | 570 | 40.0 ms | 8.5 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | pawket-before | 891.6 ms (821.4 ms–967.6 ms) | 66.1 | 930.0 ms | 114.2 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp | 914.9 ms (847.2 ms–1.30 s) | 64.4 | 820.0 ms | 102.0 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp+aria2c | 998.4 ms (941.3 ms–1.25 s) | 59.0 | 910.0 ms | 102.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | vsd | 613.6 ms (463.4 ms–852.6 ms) | 96.0 | 530.0 ms | 77.4 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | N_m3u8DL-RE | **555.3 ms (487.7 ms–594.9 ms)** | 106 | 700.0 ms | 28.7 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | pawket | 920.0 ms (850.1 ms–933.1 ms) | 64.0 | 940.0 ms | 115.0 MiB | 5 | 5/5 |
| 1 GiB MP4 file, 50 Mbit/s per connection | pawket | 21.81 s (21.69 s–21.83 s) | 47.0 | 3.99 s | 15.7 MiB | 10 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | pawket-before | 171.84 s (171.82 s–171.86 s) | 6.0 | 4.31 s | 6.5 MiB | 2 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | yt-dlp | 172.49 s (172.30 s–172.52 s) | 5.9 | 2.77 s | 89.2 MiB | 2 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | yt-dlp+aria2c | 13.87 s (12.92 s–14.52 s) | 73.8 | 3.49 s | 79.4 MiB | 17 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | aria2c | **11.92 s (11.87 s–12.55 s)** | 85.9 | 2.92 s | 27.2 MiB | 16 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | curl | 171.81 s (171.81 s–171.81 s) | 6.0 | 7.67 s | 4.9 MiB | 1 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | lux | 23.71 s (22.37 s–24.10 s) | 43.2 | 5.45 s | 53.5 MiB | 1032 | 3/3 |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket-before | 17.23 s (17.22 s–17.24 s) | 59.4 | 2.12 s | 8.6 MiB | 2 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | yt-dlp | 17.88 s (17.87 s–17.92 s) | 57.3 | 2.04 s | 89.8 MiB | 2 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | yt-dlp+aria2c | 7.96 s (6.98 s–10.59 s) | 129 | 3.11 s | 79.3 MiB | 21 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | aria2c | 8.92 s (7.10 s–10.08 s) | 115 | 2.64 s | 22.9 MiB | 18 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | curl | 17.19 s (17.19 s–17.20 s) | 59.6 | 4.01 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | lux | 8.74 s (7.72 s–8.96 s) | 117 | 4.73 s | 54.9 MiB | 1032 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket | **3.16 s (2.46 s–4.92 s)** | 324 | 1.31 s | 29.0 MiB | 10 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket-before | **1.63 s (1.40 s–3.08 s)** | 627 | 900.0 ms | 8.1 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | yt-dlp | 2.18 s (1.79 s–2.65 s) | 470 | 1.27 s | 89.8 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | yt-dlp+aria2c | 5.66 s (5.21 s–8.92 s) | 181 | 2.93 s | 79.4 MiB | 21 | 5/5 |
| 1 GiB MP4 file, uncapped | aria2c | 3.01 s (2.94 s–3.08 s) | 341 | 2.36 s | 23.8 MiB | 18 | 5/5 |
| 1 GiB MP4 file, uncapped | curl | 3.54 s (2.49 s–3.69 s) | 289 | 2.97 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, uncapped | lux | 7.96 s (7.05 s–8.46 s) | 129 | 5.11 s | 53.6 MiB | 1032 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket | 2.32 s (1.73 s–3.15 s) | 441 | 1.00 s | 8.7 MiB | 2 | 5/5 |

Kill and resume, 1 GiB file at 500mbit: each tool got SIGINT to the process group (Ctrl+C) once half the file had been sent, then ran again in the same folder, and the file it saved was checked against the original's SHA-256. *Sent in all* counts the body bytes the server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run started again from zero. Medians of 3 rounds:

| Tool | Stopped at | Sent in all | Second run | SHA-256 matched |
| --- | ---: | ---: | ---: | --- |
| pawket | 50% | 1.07× | 1.58 s | 3/3 |
| pawket-before | – | – | – | 0/3 (saved 2 files) |
| yt-dlp | 50% | 1.01× | 9.14 s | 3/3 |
| yt-dlp+aria2c | 50% | 1.51× | 12.43 s | 3/3 |
| aria2c | 50% | 1.04× | 3.39 s | 3/3 |
| curl | 50% | 1.00× | 8.60 s | 3/3 |
| lux | 50% | 1.00× | 7.05 s | 3/3 |
