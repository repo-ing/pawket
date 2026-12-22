**local** run, 2026-12-22. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 27.3. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.14.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 10.0 MiB | 10.4 MiB | 129.8 MiB | – | **12.5× smaller** |
| Start: `--version` | 5.1 ms ± 2.8 ms | 6.2 ms ± 2.6 ms | 545.2 ms ± 130.6 ms | – | **88.3× faster** |
| Start: `--help` | 9.2 ms ± 4.3 ms | 8.8 ms ± 3.9 ms | 408.7 ms ± 61.3 ms | – | **46.4× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.2 MiB | 60.7 MiB | – | **19.2× less** |
| Look up a 1080p HLS stream | 499.6 ms (468.1 ms–531.0 ms) | 7.0 ms (6.8 ms–7.7 ms) | 503.2 ms (467.8 ms–527.1 ms) | – | **71.9× faster** |
| 1080p MP4 from HLS, video and audio joined | 887.4 ms (732.4 ms–1.15 s) | 118.2 ms (104.1 ms–438.1 ms) | 843.6 ms (745.1 ms–968.8 ms) | 935.4 ms (850.4 ms–1.08 s) | **7.1× faster** |
| 1080p MP4 from HLS, fMP4 segments | 809.7 ms (717.8 ms–1.08 s) | 112.9 ms (88.5 ms–162.4 ms) | 931.4 ms (728.3 ms–1.14 s) | 873.9 ms (834.5 ms–1.16 s) | **8.2× faster** |
| 1080p MP4 from HLS, AES-128 encrypted | 881.0 ms (862.7 ms–1.27 s) | 130.6 ms (108.0 ms–196.9 ms) | 932.6 ms (885.2 ms–1.76 s) | 1.07 s (1.01 s–1.70 s) | **7.1× faster** |
| 1080p MP4 from HLS, byte ranges of one file | 746.1 ms (732.1 ms–1.08 s) | 147.8 ms (107.1 ms–370.3 ms) | 755.9 ms (747.4 ms–1.29 s) | 973.0 ms (863.1 ms–1.04 s) | **5.1× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a 1080p HLS stream | 5.7 MiB | 78.6 MiB | under 10 ms | 480.0 ms |
| 1080p MP4 from HLS, video and audio joined | 64.8 MiB | 101.2 MiB | 150.0 ms | 730.0 ms |
| 1080p MP4 from HLS, fMP4 segments | 69.7 MiB | 100.6 MiB | 120.0 ms | 710.0 ms |
| 1080p MP4 from HLS, AES-128 encrypted | 64.7 MiB | 113.2 MiB | 170.0 ms | 870.0 ms |
| 1080p MP4 from HLS, byte ranges of one file | 71.8 MiB | 101.3 MiB | 150.0 ms | 730.0 ms |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 from HLS, video and audio joined | pawket-before | 887.4 ms (732.4 ms–1.15 s) | 431.1 ms | 66.4 | 820.0 ms | 112.8 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp | 843.6 ms (745.1 ms–968.8 ms) | 437.7 ms | 69.8 | 730.0 ms | 101.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp+aria2c | 935.4 ms (850.4 ms–1.08 s) | 484.3 ms | 63.0 | 830.0 ms | 101.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | vsd | 230.0 ms (201.3 ms–494.5 ms) | 10.6 ms | 256 | 280.0 ms | 69.2 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | N_m3u8DL-RE | 298.1 ms (233.9 ms–474.3 ms) | 21.4 ms | 198 | 360.0 ms | 25.5 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | pawket | **118.2 ms (104.1 ms–438.1 ms)** | 8.6 ms | 498 | 150.0 ms | 64.8 MiB | 14 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | pawket-before | 809.7 ms (717.8 ms–1.08 s) | 440.3 ms | 72.7 | 830.0 ms | 108.7 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | yt-dlp | 931.4 ms (728.3 ms–1.14 s) | 438.5 ms | 63.2 | 710.0 ms | 100.6 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | yt-dlp+aria2c | 873.9 ms (834.5 ms–1.16 s) | 489.8 ms | 67.4 | 800.0 ms | 100.6 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | vsd | 201.1 ms (189.6 ms–269.5 ms) | 10.2 ms | 293 | 260.0 ms | 64.2 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | N_m3u8DL-RE | 388.0 ms (201.2 ms–854.4 ms) | 21.3 ms | 152 | 320.0 ms | 26.0 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | pawket | **112.9 ms (88.5 ms–162.4 ms)** | 8.8 ms | 522 | 120.0 ms | 69.7 MiB | 14 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | pawket-before | 881.0 ms (862.7 ms–1.27 s) | 431.6 ms | 66.9 | 960.0 ms | 125.0 MiB | 6 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | yt-dlp | 932.6 ms (885.2 ms–1.76 s) | 440.5 ms | 63.2 | 870.0 ms | 113.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | yt-dlp+aria2c | 1.07 s (1.01 s–1.70 s) | 490.0 ms | 55.0 | 970.0 ms | 113.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | vsd | 237.3 ms (210.7 ms–316.9 ms) | 10.7 ms | 248 | 290.0 ms | 64.4 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | N_m3u8DL-RE | 353.6 ms (254.1 ms–847.5 ms) | 26.8 ms | 167 | 440.0 ms | 155.8 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | pawket | **130.6 ms (108.0 ms–196.9 ms)** | 8.6 ms | 451 | 170.0 ms | 64.7 MiB | 14 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | pawket-before | 746.1 ms (732.1 ms–1.08 s) | 434.9 ms | 78.9 | 810.0 ms | 111.0 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | yt-dlp | 755.9 ms (747.4 ms–1.29 s) | 431.4 ms | 77.9 | 730.0 ms | 101.3 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | yt-dlp+aria2c | 973.0 ms (863.1 ms–1.04 s) | 486.1 ms | 60.5 | 830.0 ms | 101.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | vsd | 296.7 ms (207.8 ms–326.7 ms) | 10.6 ms | 199 | 290.0 ms | 64.8 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | N_m3u8DL-RE | 233.6 ms (231.7 ms–396.3 ms) | 21.6 ms | 252 | 370.0 ms | 25.3 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | pawket | **147.8 ms (107.1 ms–370.3 ms)** | 9.0 ms | 398 | 150.0 ms | 71.8 MiB | 14 | 5/5 |

Machine load (1-minute average) 8.42 at the start and 6.03 at the end; free disk 25.2 GiB and 22.7 GiB.
