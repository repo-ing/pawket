**live** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8, yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.7.1, lux 0.24.1. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.8 MiB | 129.8 MiB | – | **13.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 203.8 ms ± 1.8 ms | – | **102.4× faster** |
| Start: `--help` | 2.0 ms ± 0.1 ms | 212.8 ms ± 9.9 ms | – | **104.5× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.1 MiB | – | **19.7× less** |
| YouTube catalogue look-up (Pawket lists choices, resolves no stream URL) | 747.1 ms (724.6 ms–1.17 s) | 2.78 s (2.37 s–3.70 s) | – | **3.7× faster** |
| YouTube: until a playable 1080p stream is resolved (its first bytes arrive) | 3.09 s (2.77 s–3.13 s) | 2.92 s (2.75 s–3.01 s) | – | tie (0.94×) |
| Look up a 1080p MP4 file | 232.7 ms (224.5 ms–269.6 ms) | 757.8 ms (736.1 ms–788.9 ms) | – | **3.3× faster** |
| YouTube to MP3 128 kbps (2:30) | 4.69 s (4.40 s–4.93 s) | 4.51 s (4.42 s–4.64 s) | 14.63 s (14.46 s–14.72 s) | tie (0.96×) |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 3.01 s (2.88 s–3.46 s) | 4.38 s (4.32 s–4.52 s) | 14.58 s (14.55 s–15.50 s) | **1.45× faster** |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 4.68 s (4.19 s–6.55 s) | 4.61 s (4.59 s–5.20 s) | 15.75 s (15.61 s–15.87 s) | tie (0.98×) |
| 1080p MP4 file (0:52, 14 MiB) | 1.09 s (969.2 ms–1.31 s) | 1.45 s (1.32 s–1.66 s) | 1.73 s (1.56 s–1.83 s) | **1.33× faster** |
| X post to 1080p MP4 (1:07) | 1.94 s (1.79 s–2.11 s) | 3.45 s (2.76 s–3.55 s) | 3.01 s (2.67 s–3.82 s) | **1.78× faster** |
| TikTok video to MP4, tallest up to 1080p: 1024p portrait (2:01) | 2.63 s (2.26 s–3.51 s) | 3.70 s (2.86 s–3.88 s) | 3.14 s (3.11 s–3.42 s) | **1.41× faster** |
| Instagram reel to MP4, tallest up to 1080p: 960p portrait | 2.59 s (2.48 s–2.59 s) | 2.47 s (2.40 s–2.63 s) | 2.57 s (2.38 s–2.80 s) | tie (0.95×) |
| Twitch clip to MP4, 720p (0:48) | 1.77 s (1.63 s–2.04 s) | 1.68 s (1.60 s–2.32 s) | 2.11 s (2.09 s–2.20 s) | tie (0.95×) |
| SoundCloud track to MP3 128 kbps (3:01) | 3.23 s (3.02 s–3.75 s) | 3.10 s (3.09 s–3.30 s) | 3.38 s (3.28 s–3.44 s) | tie (0.96×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| YouTube catalogue look-up (Pawket lists choices, resolves no stream URL) | 17.4 MiB | 363.5 MiB | 10.0 ms | 1.54 s |
| Look up a 1080p MP4 file | 12.8 MiB | 81.0 MiB | under 10 ms | 490.0 ms |
| YouTube to MP3 128 kbps (2:30) | 374.7 MiB | 367.9 MiB | 3.44 s | 3.40 s |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 42.1 MiB | 378.0 MiB | 1.47 s | 3.40 s |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 378.5 MiB | 378.6 MiB | 1.82 s | 1.76 s |
| 1080p MP4 file (0:52, 14 MiB) | 17.1 MiB | 93.6 MiB | 80.0 ms | 520.0 ms |
| X post to 1080p MP4 (1:07) | 81.8 MiB | 81.6 MiB | 850.0 ms | 860.0 ms |
| TikTok video to MP4, tallest up to 1080p: 1024p portrait (2:01) | 87.1 MiB | 89.8 MiB | 620.0 ms | 610.0 ms |
| Instagram reel to MP4, tallest up to 1080p: 960p portrait | 83.6 MiB | 85.0 MiB | 490.0 ms | 480.0 ms |
| Twitch clip to MP4, 720p (0:48) | 92.0 MiB | 94.2 MiB | 510.0 ms | 480.0 ms |
| SoundCloud track to MP3 128 kbps (3:01) | 79.4 MiB | 80.5 MiB | 2.11 s | 2.06 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 file (0:52, 14 MiB) | yt-dlp | 1.45 s (1.32 s–1.66 s) | 942.9 ms | 9.6 | 520.0 ms | 93.6 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | yt-dlp+aria2c | 1.73 s (1.56 s–1.83 s) | 1.02 s | 8.1 | 620.0 ms | 81.1 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | aria2c | 950.0 ms (825.0 ms–969.5 ms) | 257.5 ms | 14.7 | 90.0 ms | 20.2 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | curl | **696.5 ms (564.8 ms–819.7 ms)** | 233.9 ms | 20.0 | 110.0 ms | 7.4 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | lux | 1.47 s (1.39 s–2.33 s) | 537.4 ms | 9.5 | 250.0 ms | 28.3 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | pawket | 1.09 s (969.2 ms–1.31 s) | 423.2 ms | 12.8 | 80.0 ms | 17.1 MiB | – | 5/5 |

Machine load (1-minute average) 2.49 at the start and 3.12 at the end; free disk 5.2 GiB and 5.2 GiB.
