**local** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8, yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.7.1, lux 0.24.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.8 MiB | 129.8 MiB | – | **13.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 203.3 ms ± 1.1 ms | – | **101.1× faster** |
| Start: `--help` | 2.1 ms ± 0.1 ms | 208.2 ms ± 1.4 ms | – | **100.4× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.1 MiB | – | **19.9× less** |
| 1080p MP4 from DASH, two periods on one timeline | 808.3 ms (784.5 ms–880.5 ms) | 846.8 ms (768.8 ms–869.2 ms) | 895.1 ms (833.2 ms–960.7 ms) | tie (1.05×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| 1080p MP4 from DASH, two periods on one timeline | 92.6 MiB | 83.5 MiB | 860.0 ms | 730.0 ms |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 from DASH, two periods on one timeline | yt-dlp | 846.8 ms (768.8 ms–869.2 ms) | 433.7 ms | 69.6 | 730.0 ms | 83.5 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | yt-dlp+aria2c | 895.1 ms (833.2 ms–960.7 ms) | 459.5 ms | 65.8 | 790.0 ms | 83.5 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | vsd | 371.4 ms (359.5 ms–401.4 ms) | 9.5 ms | 159 | 430.0 ms | 60.0 MiB | 5 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | N_m3u8DL-RE | **357.8 ms (311.6 ms–375.1 ms)** | 19.4 ms | 165 | 610.0 ms | 29.0 MiB | 8 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | pawket | 808.3 ms (784.5 ms–880.5 ms) | 430.0 ms | 72.9 | 860.0 ms | 92.6 MiB | 4 | 5/5 |

Kill and resume, 1000.8 MiB from HLS (CMAF) at 500 Mbit/s per connection: each tool got SIGINT to the process group (Ctrl+C) once half of it had been sent, then ran again in the same folder, and what it saved was checked packet for packet against the source. *Sent in all* counts the body bytes the server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run started again from zero. Medians of 3 rounds:

| Tool | Stopped at | Sent in all | Second run | Packets matched |
| --- | ---: | ---: | ---: | --- |
| pawket | – | – | – | 0/3 (saved 7 files) |
| yt-dlp | 50% | 1.00× | 13.95 s | 2/3 (saved 2 files) |
| yt-dlp+aria2c | 50% | 1.00× | 13.67 s | 3/3 |
| vsd | 50% | 1.00× | 10.14 s | 3/3 |
| N_m3u8DL-RE | 50% | 1.01× | 7.92 s | 3/3 |

Machine load (1-minute average) 3.83 at the start and 2.75 at the end; free disk 5.2 GiB and 5.2 GiB.
