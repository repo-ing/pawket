**local** run, 2026-12-22. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 27.3. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.14.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 10.0 MiB | 10.4 MiB | 129.8 MiB | – | **12.5× smaller** |
| Start: `--version` | 5.2 ms ± 2.7 ms | 1.9 ms ± 0.1 ms | 195.9 ms ± 3.1 ms | – | **102.0× faster** |
| Start: `--help` | 1.9 ms ± 0.1 ms | 1.9 ms ± 0.0 ms | 200.1 ms ± 0.9 ms | – | **103.3× faster** |
| Peak memory: `--version` | 3.2 MiB | 3.2 MiB | 60.4 MiB | – | **19.0× less** |
| Look up a 1080p HLS stream | 465.8 ms (463.5 ms–467.0 ms) | 6.7 ms (6.6 ms–7.0 ms) | 463.6 ms (462.3 ms–474.6 ms) | – | **69.2× faster** |
| 1080p MP4 from HLS, video and audio joined | 737.2 ms (729.5 ms–825.8 ms) | 109.9 ms (103.3 ms–117.3 ms) | 747.0 ms (735.9 ms–815.3 ms) | 864.8 ms (841.8 ms–927.6 ms) | **6.8× faster** |
| 1080p MP4 from HLS, fMP4 segments | 729.5 ms (717.8 ms–732.8 ms) | 94.8 ms (88.7 ms–103.3 ms) | 726.2 ms (723.5 ms–734.9 ms) | 848.3 ms (827.6 ms–863.6 ms) | **7.7× faster** |
| 1080p MP4 from HLS, AES-128 encrypted | 870.9 ms (857.0 ms–906.6 ms) | 111.3 ms (106.6 ms–113.3 ms) | 886.8 ms (884.5 ms–906.0 ms) | 989.8 ms (986.5 ms–999.5 ms) | **8.0× faster** |
| 1080p MP4 from HLS, byte ranges of one file | 732.9 ms (726.3 ms–788.1 ms) | 119.5 ms (104.7 ms–132.5 ms) | 745.5 ms (738.0 ms–750.2 ms) | 853.3 ms (837.4 ms–892.1 ms) | **6.2× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a 1080p HLS stream | 5.7 MiB | 78.5 MiB | under 10 ms | 440.0 ms |
| 1080p MP4 from HLS, video and audio joined | 68.0 MiB | 101.3 MiB | 150.0 ms | 710.0 ms |
| 1080p MP4 from HLS, fMP4 segments | 68.3 MiB | 100.5 MiB | 120.0 ms | 690.0 ms |
| 1080p MP4 from HLS, AES-128 encrypted | 64.5 MiB | 113.2 MiB | 170.0 ms | 860.0 ms |
| 1080p MP4 from HLS, byte ranges of one file | 70.3 MiB | 101.2 MiB | 150.0 ms | 710.0 ms |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 from HLS, video and audio joined | pawket-before | 737.2 ms (729.5 ms–825.8 ms) | 432.6 ms | 79.9 | 800.0 ms | 113.9 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp | 747.0 ms (735.9 ms–815.3 ms) | 429.1 ms | 78.8 | 710.0 ms | 101.3 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp+aria2c | 864.8 ms (841.8 ms–927.6 ms) | 481.0 ms | 68.1 | 810.0 ms | 101.4 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | vsd | 212.6 ms (199.7 ms–244.2 ms) | 10.4 ms | 277 | 280.0 ms | 65.5 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | N_m3u8DL-RE | 234.8 ms (227.2 ms–253.8 ms) | 20.7 ms | 251 | 360.0 ms | 25.3 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | pawket | **109.9 ms (103.3 ms–117.3 ms)** | 8.2 ms | 536 | 150.0 ms | 68.0 MiB | 14 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | pawket-before | 729.5 ms (717.8 ms–732.8 ms) | 430.9 ms | 80.7 | 780.0 ms | 108.6 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | yt-dlp | 726.2 ms (723.5 ms–734.9 ms) | 429.9 ms | 81.1 | 690.0 ms | 100.5 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | yt-dlp+aria2c | 848.3 ms (827.6 ms–863.6 ms) | 482.2 ms | 69.4 | 790.0 ms | 100.7 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | vsd | 203.6 ms (196.3 ms–209.4 ms) | 9.8 ms | 289 | 250.0 ms | 64.3 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | N_m3u8DL-RE | 200.1 ms (198.4 ms–222.1 ms) | 20.8 ms | 294 | 330.0 ms | 25.5 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | pawket | **94.8 ms (88.7 ms–103.3 ms)** | 8.4 ms | 621 | 120.0 ms | 68.3 MiB | 14 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | pawket-before | 870.9 ms (857.0 ms–906.6 ms) | 430.7 ms | 67.6 | 940.0 ms | 123.2 MiB | 6 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | yt-dlp | 886.8 ms (884.5 ms–906.0 ms) | 429.1 ms | 66.4 | 860.0 ms | 113.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | yt-dlp+aria2c | 989.8 ms (986.5 ms–999.5 ms) | 480.3 ms | 59.5 | 960.0 ms | 113.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | vsd | 208.0 ms (199.0 ms–216.3 ms) | 10.1 ms | 283 | 280.0 ms | 66.2 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | N_m3u8DL-RE | 272.5 ms (248.7 ms–279.7 ms) | 25.7 ms | 216 | 440.0 ms | 180.6 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | pawket | **111.3 ms (106.6 ms–113.3 ms)** | 8.2 ms | 529 | 170.0 ms | 64.5 MiB | 14 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | pawket-before | 732.9 ms (726.3 ms–788.1 ms) | 429.7 ms | 80.4 | 810.0 ms | 112.8 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | yt-dlp | 745.5 ms (738.0 ms–750.2 ms) | 428.5 ms | 79.0 | 710.0 ms | 101.2 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | yt-dlp+aria2c | 853.3 ms (837.4 ms–892.1 ms) | 479.7 ms | 69.0 | 810.0 ms | 101.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | vsd | 208.6 ms (206.5 ms–231.9 ms) | 10.1 ms | 282 | 280.0 ms | 68.9 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | N_m3u8DL-RE | 229.7 ms (226.8 ms–246.8 ms) | 20.8 ms | 256 | 370.0 ms | 25.3 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | pawket | **119.5 ms (104.7 ms–132.5 ms)** | 8.5 ms | 493 | 150.0 ms | 70.3 MiB | 14 | 5/5 |

Machine load (1-minute average) 3.09 at the start and 2.90 at the end; free disk 22.4 GiB and 22.4 GiB.
