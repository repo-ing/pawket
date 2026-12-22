**local** run, 2026-12-22. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 27.3. pawket 0.3.8, yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 5 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket | yt-dlp | pawket vs yt-dlp |
| --- | ---: | ---: | --- |
| Program on disk | 10.4 MiB | 129.8 MiB | **12.5× smaller** |
| Start: `--version` | 2.4 ms ± 0.2 ms | 213.6 ms ± 11.3 ms | **89.3× faster** |
| Start: `--help` | 2.1 ms ± 0.0 ms | 201.4 ms ± 0.5 ms | **95.1× faster** |
| Peak memory: `--version` | 3.2 MiB | 60.5 MiB | **19.0× less** |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | 1.67 s (1.65 s–1.88 s) | 40.84 s (40.81 s–40.84 s) | **24.5× faster** |
| 1000.6 MiB from HLS (CMAF, 2 s segments), uncapped | 1.04 s (1.04 s–2.95 s) | 4.42 s (4.32 s–4.46 s) | **4.2× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | 56.5 MiB | 102.0 MiB | 280.0 ms | 780.0 ms |
| 1000.6 MiB from HLS (CMAF, 2 s segments), uncapped | 121.3 MiB | 85.3 MiB | 1.63 s | 3.83 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | pawket | **1.67 s (1.65 s–1.88 s)** | 8.3 ms | 35.4 | 280.0 ms | 56.5 MiB | 14 | 3/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | yt-dlp | 40.84 s (40.81 s–40.84 s) | 435.3 ms | 1.4 | 780.0 ms | 102.0 MiB | 16 | 3/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | vsd | failed (exit 1) | – | – | failed (exit 1) | failed (exit 1) | – | 0/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | N_m3u8DL-RE | 48.19 s (47.67 s–48.43 s) | 1.03 s | 1.2 | 2.12 s | 33.3 MiB | 13 | 3/3 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), uncapped | yt-dlp | 4.42 s (4.32 s–4.46 s) | 429.5 ms | 227 | 3.83 s | 85.3 MiB | 2 | 5/5 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), uncapped | vsd | 2.58 s (2.46 s–3.80 s) | 10.8 ms | 389 | 3.68 s | 66.1 MiB | 5 | 5/5 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), uncapped | N_m3u8DL-RE | 1.96 s (1.91 s–4.77 s) | 27.8 ms | 512 | 4.37 s | 34.9 MiB | 8 | 5/5 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), uncapped | pawket | **1.04 s (1.04 s–2.95 s)** | 9.5 ms | 960 | 1.63 s | 121.3 MiB | 14 | 5/5 |

Kill and resume, 1000.6 MiB from HLS (CMAF) at 500 Mbit/s per connection: each tool got SIGINT to the process group (Ctrl+C) once half of it had been sent, then ran again in the same folder, and what it saved was checked packet for packet against the source. *Sent in all* counts the body bytes the server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run started again from zero. Medians of 3 rounds:

| Tool | Stopped at | Sent in all | Second run | Packets matched |
| --- | ---: | ---: | ---: | --- |
| pawket | 50% | 1.06× | 1.05 s | 3/3 |
| yt-dlp | 50% | 1.00× | 12.52 s | 1/3 (saved 2 files) |
| vsd | 50% | 1.00× | 4.10 s | 3/3 |
| N_m3u8DL-RE | 50% | 1.01× | 2.51 s | 3/3 |

Machine load (1-minute average) 3.92 at the start and 1.26 at the end; free disk 22.7 GiB and 22.5 GiB.
