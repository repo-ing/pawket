**live** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.7.1, lux 0.24.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median of 5 runs after 1 warm-up round(s), tools interleaved, unless a row says otherwise; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.8 MiB | 129.8 MiB | – | **13.3× smaller** |
| Start: `--version` | 1.9 ms ± 0.1 ms | 2.0 ms ± 0.1 ms | 199.7 ms ± 1.6 ms | – | **99.0× faster** |
| Start: `--help` | 2.0 ms ± 0.2 ms | 2.0 ms ± 0.1 ms | 205.9 ms ± 6.3 ms | – | **103.0× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.1 MiB | 61.1 MiB | – | **19.8× less** |
| YouTube catalogue look-up (Pawket lists choices, resolves no stream URL) | 672.8 ms | 668.6 ms | 2.70 s | – | **4.0× faster** |
| YouTube: until a playable 1080p stream is resolved (its first bytes arrive) | 3.07 s | 2.84 s | 2.79 s | – | tie (0.98×) |
| Look up a 1080p MP4 file | 249.2 ms | 224.3 ms | 809.4 ms | – | **3.6× faster** |
| YouTube to MP3 128 kbps (2:30) | 4.46 s | 4.39 s | 4.40 s | 14.52 s | tie (1.00×) |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | – | 3.03 s | 4.41 s | 14.36 s | **1.46× faster** |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 4.54 s | 4.66 s | 4.28 s | 15.74 s | tie (0.92×) |
| 1080p MP4 file (0:52, 14 MiB) | 988.7 ms | 1.11 s | 1.26 s | 1.57 s | tie (1.14×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| YouTube catalogue look-up (Pawket lists choices, resolves no stream URL) | 17.4 MiB | 372.8 MiB | 10.0 ms | 1.54 s |
| Look up a 1080p MP4 file | 12.7 MiB | 81.0 MiB | under 10 ms | 480.0 ms |
| YouTube to MP3 128 kbps (2:30) | 362.0 MiB | 372.4 MiB | 3.36 s | 3.37 s |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 42.1 MiB | 376.1 MiB | 1.47 s | 3.37 s |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 367.9 MiB | 381.1 MiB | 1.79 s | 1.75 s |
| 1080p MP4 file (0:52, 14 MiB) | 15.1 MiB | 93.6 MiB | 80.0 ms | 510.0 ms |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); MiB/s is the saved file's size over that median. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 file (0:52, 14 MiB) | pawket-before | 988.7 ms (864.0 ms–1.13 s) | 14.1 | 40.0 ms | 14.6 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | yt-dlp | 1.26 s (1.26 s–1.43 s) | 11.1 | 510.0 ms | 93.6 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | yt-dlp+aria2c | 1.57 s (1.41 s–1.62 s) | 8.9 | 590.0 ms | 80.9 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | aria2c | 801.6 ms (622.9 ms–1.18 s) | 17.4 | 80.0 ms | 17.5 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | curl | **700.2 ms (619.0 ms–803.0 ms)** | 19.9 | 120.0 ms | 7.4 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | lux | 1.46 s (1.33 s–1.61 s) | 9.6 | 270.0 ms | 28.3 MiB | – | 5/5 |
| 1080p MP4 file (0:52, 14 MiB) | pawket | 1.11 s (1.02 s–1.48 s) | 12.6 | 80.0 ms | 15.1 MiB | – | 5/5 |
