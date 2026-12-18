**local** run, 2026-12-18. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.8, yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0, curl 8.7.1, lux 0.24.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.8 MiB | 129.8 MiB | – | **13.3× smaller** |
| Start: `--version` | 2.1 ms ± 0.1 ms | 214.1 ms ± 16.8 ms | – | **103.2× faster** |
| Start: `--help` | 2.5 ms ± 0.3 ms | 211.7 ms ± 4.2 ms | – | **84.2× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.2 MiB | – | **19.9× less** |
| Look up a 1080p MP4 file | 25.3 ms (18.1 ms–28.8 ms) | 515.7 ms (485.9 ms–669.1 ms) | – | **20.4× faster** |
| Look up a 1080p HLS stream | 480.4 ms (477.8 ms–519.8 ms) | 483.8 ms (473.4 ms–501.2 ms) | – | tie (1.01×) |
| MP3 128 kbps from 5:00 of AAC | 1.41 s (1.37 s–1.43 s) | 1.92 s (1.84 s–2.06 s) | 1.93 s (1.91 s–1.98 s) | **1.36× faster** |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 518.7 ms (497.4 ms–613.6 ms) | 1.90 s (1.89 s–1.92 s) | 1.95 s (1.89 s–2.00 s) | **3.7× faster** |
| 1080p MP4 file (59 MiB) | 108.6 ms (86.8 ms–485.1 ms) | 528.2 ms (501.1 ms–592.6 ms) | 778.9 ms (720.3 ms–826.4 ms) | **4.9× faster** |
| 1080p MP4 from HLS, video and audio joined | 923.3 ms (879.5 ms–1.06 s) | 939.5 ms (881.9 ms–952.3 ms) | 1.00 s (986.3 ms–1.13 s) | tie (1.02×) |
| 1 GiB MP4 file, 50 Mbit/s per connection | 21.75 s (21.66 s–21.75 s) | 172.52 s (172.30 s–172.68 s) | 12.83 s (12.83 s–14.28 s) | **7.9× faster** |
| 1 GiB MP4 file, 500 Mbit/s per connection | 2.69 s (2.52 s–10.22 s) | 17.97 s (17.69 s–18.73 s) | 9.10 s (6.27 s–15.31 s) | **6.7× faster** |
| 1 GiB MP4 file, uncapped | 3.23 s (1.92 s–4.74 s) | 2.47 s (1.88 s–6.19 s) | 5.41 s (4.28 s–7.94 s) | 1.31× slower |
| Look up a 1080p DASH manifest | 511.6 ms (480.1 ms–674.6 ms) | 508.7 ms (472.3 ms–779.3 ms) | – | tie (0.99×) |
| 1080p MP4 from HLS, fMP4 segments | 925.0 ms (836.7 ms–1.66 s) | 965.5 ms (833.8 ms–1.79 s) | 1.03 s (941.2 ms–1.85 s) | tie (1.04×) |
| 1080p MP4 from HLS, AES-128 encrypted | 1.04 s (951.9 ms–2.03 s) | 1.07 s (976.1 ms–2.16 s) | 1.15 s (1.09 s–2.30 s) | tie (1.03×) |
| 1080p MP4 from HLS, byte ranges of one file | 1.18 s (844.7 ms–1.82 s) | 930.4 ms (844.0 ms–1.93 s) | 1.03 s (942.0 ms–2.09 s) | 1.27× slower |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | 60.69 s (60.69 s–61.09 s) | 40.83 s (40.82 s–40.94 s) | 40.96 s (40.93 s–41.00 s) | 1.49× slower |
| Live HLS, 30 s, recorded until it ends | failed (exit 1) | 27.60 s (27.34 s–27.75 s) | 27.76 s (27.33 s–27.80 s) | – |
| 1080p MP4 from DASH, SegmentTimeline | 1.02 s (842.8 ms–1.91 s) | 959.1 ms (807.8 ms–1.68 s) | 955.3 ms (852.3 ms–1.77 s) | tie (0.94×) |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | 775.4 ms (661.2 ms–1.22 s) | 805.0 ms (664.6 ms–1.35 s) | 995.8 ms (917.1 ms–1.88 s) | tie (1.04×) |
| 1080p MP4 from DASH, two periods on one timeline | 969.7 ms (852.8 ms–1.15 s) | 961.9 ms (850.8 ms–1.29 s) | 983.3 ms (941.5 ms–1.33 s) | tie (0.99×) |
| 1080p MP4 from DASH, two periods each starting at zero | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | – |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | 49.97 s (49.49 s–52.11 s) | 178.65 s (176.40 s–183.34 s) | 182.30 s (179.49 s–187.22 s) | **3.6× faster** |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | 20.10 s (12.19 s–32.88 s) | 19.42 s (12.04 s–63.62 s) | 16.00 s (15.00 s–57.01 s) | tie (0.97×) |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | 16.99 s (12.60 s–65.80 s) | 17.59 s (13.72 s–31.61 s) | 13.74 s (11.89 s–30.61 s) | tie (1.03×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a 1080p MP4 file | 5.5 MiB | 79.3 MiB | under 10 ms | 480.0 ms |
| Look up a 1080p HLS stream | 78.1 MiB | 79.4 MiB | 470.0 ms | 470.0 ms |
| MP3 128 kbps from 5:00 of AAC | 18.2 MiB | 81.9 MiB | 1.73 s | 2.17 s |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 44.2 MiB | 82.0 MiB | 2.16 s | 2.19 s |
| 1080p MP4 file (59 MiB) | 8.5 MiB | 92.8 MiB | 50.0 ms | 500.0 ms |
| 1080p MP4 from HLS, video and audio joined | 113.8 MiB | 102.1 MiB | 950.0 ms | 800.0 ms |
| 1 GiB MP4 file, 50 Mbit/s per connection | 17.0 MiB | 89.1 MiB | 3.36 s | 2.14 s |
| 1 GiB MP4 file, 500 Mbit/s per connection | 28.0 MiB | 89.8 MiB | 1.40 s | 2.08 s |
| 1 GiB MP4 file, uncapped | 8.6 MiB | 89.9 MiB | 1.16 s | 1.42 s |
| Look up a 1080p DASH manifest | 78.1 MiB | 79.4 MiB | 490.0 ms | 480.0 ms |
| 1080p MP4 from HLS, fMP4 segments | 112.9 MiB | 101.6 MiB | 940.0 ms | 790.0 ms |
| 1080p MP4 from HLS, AES-128 encrypted | 125.3 MiB | 113.9 MiB | 1.06 s | 980.0 ms |
| 1080p MP4 from HLS, byte ranges of one file | 119.3 MiB | 102.1 MiB | 1.05 s | 850.0 ms |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | 107.3 MiB | 102.5 MiB | 900.0 ms | 800.0 ms |
| Live HLS, 30 s, recorded until it ends | failed (exit 1) | 79.4 MiB | failed (exit 1) | 720.0 ms |
| 1080p MP4 from DASH, SegmentTimeline | 116.4 MiB | 101.5 MiB | 1.06 s | 750.0 ms |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | 91.3 MiB | 92.7 MiB | 660.0 ms | 660.0 ms |
| 1080p MP4 from DASH, two periods on one timeline | 91.7 MiB | 83.7 MiB | 1.05 s | 850.0 ms |
| 1080p MP4 from DASH, two periods each starting at zero | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | 98.5 MiB | 88.2 MiB | 10.84 s | 9.58 s |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | 103.9 MiB | 88.1 MiB | 10.73 s | 7.63 s |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | 105.3 MiB | 87.3 MiB | 10.48 s | 7.35 s |

Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); first byte is the median time until the local server sent the first media byte (live: until data first landed on disk); MiB/s is the saved file's size over the median wall time. Connections are those the local server accepted in a median run. **Bold** is the fastest median in each job:

| Job | Tool | Wall time | First byte | MiB/s | CPU | Peak memory | Connections | Runs ok |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 file (59 MiB) | yt-dlp | 528.2 ms (501.1 ms–592.6 ms) | 398.7 ms | 112 | 500.0 ms | 92.8 MiB | 2 | 5/5 |
| 1080p MP4 file (59 MiB) | yt-dlp+aria2c | 778.9 ms (720.3 ms–826.4 ms) | 396.3 ms | 75.6 | 650.0 ms | 79.5 MiB | 20 | 5/5 |
| 1080p MP4 file (59 MiB) | aria2c | 276.0 ms (243.9 ms–394.9 ms) | 10.0 ms | 213 | 150.0 ms | 21.4 MiB | 18 | 5/5 |
| 1080p MP4 file (59 MiB) | curl | 340.6 ms (158.4 ms–457.1 ms) | 15.7 ms | 173 | 180.0 ms | 4.9 MiB | 1 | 5/5 |
| 1080p MP4 file (59 MiB) | lux | 324.1 ms (161.6 ms–522.6 ms) | 76.3 ms | 182 | 180.0 ms | 25.7 MiB | 62 | 5/5 |
| 1080p MP4 file (59 MiB) | pawket | **108.6 ms (86.8 ms–485.1 ms)** | 5.8 ms | 542 | 50.0 ms | 8.5 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp | 939.5 ms (881.9 ms–952.3 ms) | 432.5 ms | 62.7 | 800.0 ms | 102.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | yt-dlp+aria2c | 1.00 s (986.3 ms–1.13 s) | 483.4 ms | 58.7 | 910.0 ms | 102.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | vsd | 645.3 ms (554.6 ms–718.8 ms) | 30.5 ms | 91.3 | 540.0 ms | 71.1 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | N_m3u8DL-RE | **570.6 ms (496.2 ms–602.8 ms)** | 65.7 ms | 103 | 760.0 ms | 28.8 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, video and audio joined | pawket | 923.3 ms (879.5 ms–1.06 s) | 435.0 ms | 63.8 | 950.0 ms | 113.8 MiB | 5 | 5/5 |
| 1 GiB MP4 file, 50 Mbit/s per connection | pawket | 21.75 s (21.66 s–21.75 s) | 31.9 ms | 47.1 | 3.36 s | 17.0 MiB | 10 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | yt-dlp | 172.52 s (172.30 s–172.68 s) | 571.7 ms | 5.9 | 2.14 s | 89.1 MiB | 2 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | yt-dlp+aria2c | 12.83 s (12.83 s–14.28 s) | 403.7 ms | 79.8 | 3.45 s | 79.4 MiB | 17 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | aria2c | **12.09 s (10.90 s–14.44 s)** | 14.8 ms | 84.7 | 2.88 s | 26.7 MiB | 16 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | curl | 171.81 s (171.81 s–171.81 s) | 9.8 ms | 6.0 | 5.10 s | 4.9 MiB | 1 | 3/3 |
| 1 GiB MP4 file, 50 Mbit/s per connection | lux | 24.11 s (21.94 s–28.41 s) | 72.4 ms | 42.5 | 4.50 s | 54.4 MiB | 1032 | 3/3 |
| 1 GiB MP4 file, 500 Mbit/s per connection | yt-dlp | 17.97 s (17.69 s–18.73 s) | 636.6 ms | 57.0 | 2.08 s | 89.8 MiB | 2 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | yt-dlp+aria2c | 9.10 s (6.27 s–15.31 s) | 415.8 ms | 113 | 2.90 s | 79.3 MiB | 18 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | aria2c | 7.50 s (5.55 s–9.36 s) | 12.3 ms | 136 | 2.50 s | 23.4 MiB | 18 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | curl | 17.19 s (17.18 s–17.20 s) | 9.9 ms | 59.6 | 2.76 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | lux | 11.83 s (10.12 s–22.21 s) | 69.4 ms | 86.5 | 6.79 s | 54.5 MiB | 1032 | 5/5 |
| 1 GiB MP4 file, 500 Mbit/s per connection | pawket | **2.69 s (2.52 s–10.22 s)** | 27.1 ms | 380 | 1.40 s | 28.0 MiB | 10 | 5/5 |
| 1 GiB MP4 file, uncapped | yt-dlp | **2.47 s (1.88 s–6.19 s)** | 599.6 ms | 415 | 1.42 s | 89.9 MiB | 2 | 5/5 |
| 1 GiB MP4 file, uncapped | yt-dlp+aria2c | 5.41 s (4.28 s–7.94 s) | 400.8 ms | 189 | 2.71 s | 79.4 MiB | 19 | 5/5 |
| 1 GiB MP4 file, uncapped | aria2c | 2.87 s (2.62 s–2.93 s) | 10.9 ms | 357 | 2.06 s | 23.6 MiB | 18 | 5/5 |
| 1 GiB MP4 file, uncapped | curl | 2.91 s (2.35 s–5.46 s) | 13.1 ms | 352 | 2.42 s | 4.9 MiB | 1 | 5/5 |
| 1 GiB MP4 file, uncapped | lux | 11.01 s (8.70 s–18.63 s) | 13.8 ms | 93.0 | 7.00 s | 55.2 MiB | 1032 | 5/5 |
| 1 GiB MP4 file, uncapped | pawket | 3.23 s (1.92 s–4.74 s) | 27.6 ms | 317 | 1.16 s | 8.6 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | yt-dlp | 965.5 ms (833.8 ms–1.79 s) | 461.5 ms | 61.0 | 790.0 ms | 101.6 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | yt-dlp+aria2c | 1.03 s (941.2 ms–1.85 s) | 491.4 ms | 57.3 | 900.0 ms | 101.5 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | vsd | 598.5 ms (505.9 ms–1.73 s) | 31.1 ms | 98.4 | 480.0 ms | 70.2 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | N_m3u8DL-RE | **549.2 ms (463.1 ms–1.01 s)** | 68.8 ms | 107 | 660.0 ms | 28.9 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, fMP4 segments | pawket | 925.0 ms (836.7 ms–1.66 s) | 434.8 ms | 63.7 | 940.0 ms | 112.9 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | yt-dlp | 1.07 s (976.1 ms–2.16 s) | 436.1 ms | 55.0 | 980.0 ms | 113.9 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | yt-dlp+aria2c | 1.15 s (1.09 s–2.30 s) | 484.1 ms | 51.0 | 1.06 s | 115.9 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | vsd | **531.4 ms (442.7 ms–964.4 ms)** | 12.2 ms | 111 | 540.0 ms | 70.2 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | N_m3u8DL-RE | 614.0 ms (496.2 ms–912.5 ms) | 28.0 ms | 95.9 | 990.0 ms | 188.4 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, AES-128 encrypted | pawket | 1.04 s (951.9 ms–2.03 s) | 433.1 ms | 56.4 | 1.06 s | 125.3 MiB | 6 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | yt-dlp | 930.4 ms (844.0 ms–1.93 s) | 441.2 ms | 63.3 | 850.0 ms | 102.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | yt-dlp+aria2c | 1.03 s (942.0 ms–2.09 s) | 487.8 ms | 57.4 | 900.0 ms | 102.1 MiB | 2 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | vsd | 600.4 ms (449.5 ms–947.5 ms) | 11.8 ms | 98.1 | 580.0 ms | 71.9 MiB | 5 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | N_m3u8DL-RE | **566.0 ms (446.4 ms–852.9 ms)** | 25.2 ms | 104 | 750.0 ms | 28.8 MiB | 8 | 5/5 |
| 1080p MP4 from HLS, byte ranges of one file | pawket | 1.18 s (844.7 ms–1.82 s) | 513.2 ms | 50.0 | 1.05 s | 119.3 MiB | 5 | 5/5 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | pawket | 60.69 s (60.69 s–61.09 s) | 447.3 ms | 1.0 | 900.0 ms | 107.3 MiB | 19 | 3/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | yt-dlp | **40.83 s (40.82 s–40.94 s)** | 436.0 ms | 1.4 | 800.0 ms | 102.5 MiB | 16 | 3/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | yt-dlp+aria2c | 40.96 s (40.93 s–41.00 s) | 485.0 ms | 1.4 | 910.0 ms | 102.6 MiB | 16 | 3/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | vsd | failed (exit 1) | – | – | failed (exit 1) | failed (exit 1) | – | 0/3 |
| 1080p MP4 from HLS whose segments fail once (503, cut off, a 60 s stall) | N_m3u8DL-RE | 47.65 s (47.61 s–48.37 s) | 1.03 s | 1.2 | 1.27 s | 35.8 MiB | 13 | 3/3 |
| Live HLS, 30 s, recorded until it ends | pawket | failed (exit 1) | – | – | failed (exit 1) | failed (exit 1) | – | 0/3 |
| Live HLS, 30 s, recorded until it ends | yt-dlp | **27.60 s (27.34 s–27.75 s)** | 455.0 ms | 1.1 | 720.0 ms | 79.4 MiB | 6 | 3/3 |
| Live HLS, 30 s, recorded until it ends | yt-dlp+aria2c | 27.76 s (27.33 s–27.80 s) | 471.1 ms | 1.1 | 760.0 ms | 79.3 MiB | 6 | 3/3 |
| Live HLS, 30 s, recorded until it ends | vsd | failed (lasts 6.02 s, expected 22.067–31.067 s) | – | – | failed (lasts 6.02 s, expected 22.067–31.067 s) | failed (lasts 6.02 s, expected 22.067–31.067 s) | – | 0/3 |
| Live HLS, 30 s, recorded until it ends | N_m3u8DL-RE | failed (saved 16 files) | – | – | failed (saved 16 files) | failed (saved 16 files) | – | 0/3 |
| 1080p MP4 from DASH, SegmentTimeline | yt-dlp | 959.1 ms (807.8 ms–1.68 s) | 434.4 ms | 61.4 | 750.0 ms | 101.5 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, SegmentTimeline | yt-dlp+aria2c | 955.3 ms (852.3 ms–1.77 s) | 463.0 ms | 61.7 | 770.0 ms | 101.4 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, SegmentTimeline | vsd | 607.8 ms (482.3 ms–896.4 ms) | 20.4 ms | 96.9 | 600.0 ms | 68.0 MiB | 5 | 5/5 |
| 1080p MP4 from DASH, SegmentTimeline | N_m3u8DL-RE | **584.2 ms (433.0 ms–775.8 ms)** | 23.9 ms | 101 | 680.0 ms | 28.8 MiB | 8 | 5/5 |
| 1080p MP4 from DASH, SegmentTimeline | pawket | 1.02 s (842.8 ms–1.91 s) | 650.5 ms | 57.7 | 1.06 s | 116.4 MiB | 4 | 5/5 |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | yt-dlp | 805.0 ms (664.6 ms–1.35 s) | 460.2 ms | 73.2 | 660.0 ms | 92.7 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | yt-dlp+aria2c | 995.8 ms (917.1 ms–1.88 s) | 479.1 ms | 59.1 | 860.0 ms | 79.4 MiB | 20 | 5/5 |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | vsd | 560.5 ms (531.0 ms–981.7 ms) | 11.3 ms | 105 | 540.0 ms | 73.6 MiB | 5 | 5/5 |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | N_m3u8DL-RE | **510.5 ms (436.4 ms–734.3 ms)** | 21.5 ms | 115 | 610.0 ms | 28.2 MiB | 5 | 5/5 |
| 1080p MP4 from DASH, on-demand profile (one file per rendition, sidx) | pawket | 775.4 ms (661.2 ms–1.22 s) | 438.4 ms | 76.0 | 660.0 ms | 91.3 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | yt-dlp | 961.9 ms (850.8 ms–1.29 s) | 472.7 ms | 61.2 | 850.0 ms | 83.7 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | yt-dlp+aria2c | 983.3 ms (941.5 ms–1.33 s) | 466.1 ms | 59.9 | 840.0 ms | 83.6 MiB | 1 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | vsd | 577.0 ms (484.7 ms–850.2 ms) | 10.9 ms | 102 | 560.0 ms | 56.7 MiB | 5 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | N_m3u8DL-RE | **555.0 ms (424.9 ms–656.3 ms)** | 21.9 ms | 106 | 750.0 ms | 29.4 MiB | 8 | 5/5 |
| 1080p MP4 from DASH, two periods on one timeline | pawket | 969.7 ms (852.8 ms–1.15 s) | 445.8 ms | 60.7 | 1.05 s | 91.7 MiB | 4 | 5/5 |
| 1080p MP4 from DASH, two periods each starting at zero | yt-dlp | failed (lasts 30.00 s, expected 60 s) | – | – | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | – | 0/5 |
| 1080p MP4 from DASH, two periods each starting at zero | yt-dlp+aria2c | failed (lasts 30.00 s, expected 60 s) | – | – | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | – | 0/5 |
| 1080p MP4 from DASH, two periods each starting at zero | vsd | failed (lasts 30.05 s, expected 60 s) | – | – | failed (lasts 30.05 s, expected 60 s) | failed (lasts 30.05 s, expected 60 s) | – | 0/5 |
| 1080p MP4 from DASH, two periods each starting at zero | N_m3u8DL-RE | failed (lasts 30.05 s, expected 60 s) | – | – | failed (lasts 30.05 s, expected 60 s) | failed (lasts 30.05 s, expected 60 s) | – | 0/5 |
| 1080p MP4 from DASH, two periods each starting at zero | pawket | failed (lasts 30.00 s, expected 60 s) | – | – | failed (lasts 30.00 s, expected 60 s) | failed (lasts 30.00 s, expected 60 s) | – | 0/5 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | pawket | 49.97 s (49.49 s–52.11 s) | 625.8 ms | 20.0 | 10.84 s | 98.5 MiB | 5 | 3/3 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | yt-dlp | 178.65 s (176.40 s–183.34 s) | 470.9 ms | 5.6 | 9.58 s | 88.2 MiB | 2 | 3/3 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | yt-dlp+aria2c | 182.30 s (179.49 s–187.22 s) | 507.1 ms | 5.5 | 10.25 s | 88.1 MiB | 2 | 3/3 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | vsd | 51.13 s (45.93 s–52.32 s) | 50.4 ms | 19.6 | 9.49 s | 64.1 MiB | 5 | 3/3 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), 50 Mbit/s per connection | N_m3u8DL-RE | **39.02 s (33.60 s–40.69 s)** | 84.5 ms | 25.7 | 10.76 s | 38.3 MiB | 8 | 3/3 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | yt-dlp | 19.42 s (12.04 s–63.62 s) | 459.4 ms | 51.6 | 7.63 s | 88.1 MiB | 2 | 5/5 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | yt-dlp+aria2c | **16.00 s (15.00 s–57.01 s)** | 573.5 ms | 62.6 | 7.55 s | 88.6 MiB | 2 | 5/5 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | vsd | 22.50 s (16.29 s–39.61 s) | 32.5 ms | 44.5 | 10.61 s | 74.2 MiB | 5 | 5/5 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | N_m3u8DL-RE | 24.26 s (19.39 s–35.86 s) | 83.3 ms | 41.3 | 12.55 s | 38.2 MiB | 8 | 5/5 |
| 1000.8 MiB from HLS (CMAF, 2 s segments), uncapped | pawket | 20.10 s (12.19 s–32.88 s) | 627.0 ms | 49.8 | 10.73 s | 103.9 MiB | 5 | 5/5 |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | yt-dlp | 17.59 s (13.72 s–31.61 s) | 459.8 ms | 56.9 | 7.35 s | 87.3 MiB | 1 | 5/5 |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | yt-dlp+aria2c | **13.74 s (11.89 s–30.61 s)** | 509.1 ms | 72.9 | 7.40 s | 88.4 MiB | 1 | 5/5 |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | vsd | 23.55 s (15.59 s–39.54 s) | 39.2 ms | 42.5 | 9.94 s | 72.4 MiB | 5 | 5/5 |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | N_m3u8DL-RE | 19.98 s (18.04 s–36.14 s) | 72.5 ms | 50.1 | 12.44 s | 37.1 MiB | 8 | 5/5 |
| 1000.8 MiB from DASH (CMAF, 2 s segments), uncapped | pawket | 16.99 s (12.60 s–65.80 s) | 643.1 ms | 58.9 | 10.48 s | 105.3 MiB | 4 | 5/5 |

Kill and resume, 1 GiB MP4 file, 500 Mbit/s per connection: each tool got SIGINT to the process group (Ctrl+C) once half of it had been sent, then ran again in the same folder, and what it saved was checked against the original's SHA-256. *Sent in all* counts the body bytes the server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run started again from zero. Medians of 3 rounds:

| Tool | Stopped at | Sent in all | Second run | SHA-256 matched |
| --- | ---: | ---: | ---: | --- |
| pawket | 50% | 1.06× | 4.86 s | 3/3 |
| yt-dlp | 50% | 1.01× | 9.17 s | 3/3 |
| yt-dlp+aria2c | 50% | 1.51× | 14.56 s | 3/3 |
| aria2c | 50% | 1.04× | 3.21 s | 3/3 |
| curl | 50% | 1.00× | 8.60 s | 3/3 |
| lux | 50% | 1.00× | 21.37 s | 3/3 |

Kill and resume, 1000.8 MiB from HLS (CMAF) at 500 Mbit/s per connection: each tool got SIGINT to the process group (Ctrl+C) once half of it had been sent, then ran again in the same folder, and what it saved was checked packet for packet against the source. *Sent in all* counts the body bytes the server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run started again from zero. Medians of 3 rounds:

| Tool | Stopped at | Sent in all | Second run | Packets matched |
| --- | ---: | ---: | ---: | --- |
| pawket | – | – | – | 0/3 (exit 1) |
| yt-dlp | – | – | – | 0/3 (exit 1) |
| yt-dlp+aria2c | – | – | – | 0/3 (exit 1, not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-yt-dlp+aria2c-resume1.log'), not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-yt-dlp+aria2c-resume2.log')) |
| vsd | – | – | – | 0/3 (not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-vsd-resume1.log'), not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-vsd-resume2.log'), not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-vsd-resume3.log')) |
| N_m3u8DL-RE | – | – | – | 0/3 (exit 1, not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-N_m3u8DL-RE-resume1.log'), not measured ([Errno 28] No space left on device: 'full1/logs/resume-hls-N_m3u8DL-RE-resume3.log')) |

Machine load (1-minute average) 4.61 at the start and 3.28 at the end; free disk 10.5 GiB and 1.5 GiB.
