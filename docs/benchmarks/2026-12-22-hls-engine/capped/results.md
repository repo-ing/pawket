**local** run, 2026-12-22. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 27.3. pawket 0.3.8, yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 5 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket | yt-dlp | pawket vs yt-dlp |
| --- | ---: | ---: | --- |
| Program on disk | 10.4 MiB | 129.8 MiB | **12.5× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 194.4 ms ± 0.9 ms | **98.9× faster** |
| Start: `--help` | 2.0 ms ± 0.0 ms | 199.4 ms ± 0.5 ms | **102.3× faster** |
| Peak memory: `--version` | 3.2 MiB | 60.4 MiB | **18.8× less** |
| 1000.6 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | 11.11 s (11.11 s–11.32 s) | 174.98 s (173.65 s–175.64 s) | **15.7× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| 1000.6 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | 92.7 MiB | 87.9 MiB | 4.50 s | 12.29 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1000.6 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | pawket | **11.11 s (11.11 s–11.32 s)** | 9.7 ms | 90.1 | 4.50 s | 92.7 MiB | 21 | 3/3 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | yt-dlp | 174.98 s (173.65 s–175.64 s) | 435.0 ms | 5.7 | 12.29 s | 87.9 MiB | 2 | 3/3 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | vsd | 36.38 s (36.33 s–36.41 s) | 33.3 ms | 27.5 | 6.56 s | 67.9 MiB | 5 | 3/3 |
| 1000.6 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | N_m3u8DL-RE | 22.76 s (22.75 s–22.76 s) | 45.0 ms | 44.0 | 15.90 s | 35.6 MiB | 8 | 3/3 |

Machine load (1-minute average) 1.26 at the start and 3.09 at the end; free disk 22.5 GiB and 22.4 GiB.
