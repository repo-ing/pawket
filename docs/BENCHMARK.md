# Benchmark results and reproduction

## HLS engine (December 22, 2026)

Pawket now saves HLS links and SoundCloud tracks with its own engine; until now it handed them to yt-dlp. "pawket before" is `main` with none of this work (0.3.8 plus parallel downloads of direct files); "pawket" is commit `c54e842`. Every saved file had to pass the same checks as the other tools' files: container, height, length, and the same video and audio packets as the source.

**What made it faster**:

- **No second program to start.** yt-dlp spends about 0.43 s starting up and reading the playlist before it asks for the first segment. Pawket asks for it about 8 ms after it starts.
- **Many segments at once.** 8 connections to a host for the picture and 4 for separate sound, more while that makes it faster (up to 16 and 8).
- **Joining while downloading.** FFmpeg reads the segments as they arrive, so the MP4, or the MP3, is nearly done when the last segment lands.

**Offline** (medians of 5 interleaved runs after a warm-up; 3 runs without one for the failing segments, the capped 1000.6 MiB stream and the stopped save):

| Job | pawket before | pawket | yt-dlp | vsd | N_m3u8DL-RE |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1080p MP4 from HLS, video and audio joined | 737.2 ms | **109.9 ms** | 747.0 ms | 212.6 ms | 234.8 ms |
| 1080p MP4 from HLS, fMP4 segments | 729.5 ms | **94.8 ms** | 726.2 ms | 203.6 ms | 200.1 ms |
| 1080p MP4 from HLS, AES-128 encrypted | 870.9 ms | **111.3 ms** | 886.8 ms | 208.0 ms | 272.5 ms |
| 1080p MP4 from HLS, byte ranges of one file | 732.9 ms | **119.5 ms** | 745.5 ms | 208.6 ms | 229.7 ms |
| Segments that each fail once (503, cut off, one 60 s stall) | – | **1.67 s** | 40.84 s | failed | 48.19 s |
| 1000.6 MiB, uncapped | – | **1.04 s** | 4.42 s | 2.58 s | 1.96 s |
| 1000.6 MiB, 50 Mbit/s per connection | – | **11.11 s** | 174.98 s | 36.38 s | 22.76 s |
| 1000.6 MiB stopped at half: the second run | – | **1.05 s** | 12.52 s (2 of 3 left a second file) | 4.10 s | 2.51 s |
| The same: bytes sent in all | – | 1.06× | **1.00×** | **1.00×** | 1.01× |
| Look up a 1080p HLS stream | 465.8 ms | **6.7 ms** | 463.6 ms | – | – |

**Live**: a SoundCloud track (3:01) to a 128 kbps MP3 took 2.45 s, against 3.32 s for yt-dlp and 2.78 s for Pawket before (medians of 5 interleaved runs).

**HLS over the internet, with equal requests.** The offline jobs measure the tools; over the internet the line is most of the time. Three public test streams, on a line of about 400 Mbit/s, with every tool held to the same number of media requests at once. Medians (fastest–slowest) of 5 interleaved runs:

| Stream | Requests | pawket | vsd | N_m3u8DL-RE |
| --- | ---: | ---: | ---: | ---: |
| 720p TS (Mux, 169 MiB) | 8 | 3.12 s (2.85–3.30) | 3.53 s (3.31–4.15) | 4.13 s (3.49–4.66) |
| 528p TS, AES-128 (JW Player, 31 MiB) | 8 | 0.92 s (0.75–1.51) | 0.92 s (0.86–2.65) | 1.52 s (1.28–1.85) |
| 432p fMP4, separate audio (Apple, 91 MiB) | 8 | **2.91 s** (2.69–3.34) | 4.29 s (3.65–4.49) | 4.28 s (3.57–5.65) |
| 720p TS (Mux, 169 MiB) | 16 | 3.43 s (3.13–4.09) | 3.62 s (3.48–3.71) | 4.37 s (3.55–4.60) |

Pawket was 1.3–1.65× faster than N_m3u8DL-RE. Against vsd it was 1.5× faster on Apple's stream, and the other three rows are ties (within 15%). Every tool saved the same video and audio packets in every run. The [raw results](benchmarks/2026-12-22-hls-internet/) say how the requests were made equal, and where they couldn't be.

**Where it still loses, or costs more**:

- **Memory and connections.** 68.0 MiB and 14 connections on the main job, against 25.3 MiB and 8 for N_m3u8DL-RE and 65.5 MiB and 5 for vsd; 121.3 MiB on the uncapped 1000.6 MiB stream, against 34.9 MiB for N_m3u8DL-RE. At 50 Mbit/s per connection it opened 21, which is why it was twice as fast there. A site that limits connections takes that advantage away.
- **Stopped saves** fetch up to a quarter second of finished segments again, plus the one it compares and those still arriving. When the media behind the link changed in between, it starts over: 1.32–1.35× the pieces of one clean save in our kill test.
- **Over the internet** vsd ties it on two of three streams, and it used 102 MiB on the Mux stream, against 34 MiB for N_m3u8DL-RE.
- **Live streams** are refused. yt-dlp can record them.
- **DASH streams, YouTube at a chosen quality and the other yt-dlp sites** still take yt-dlp's time.

**Read these with care.** The same jobs run earlier that day on a busier machine (load average 8.4 at the start, against 3.1 here) gave the same order on the main job: Pawket 118.2 ms, vsd 230.0 ms, N_m3u8DL-RE 298.1 ms, with one slow Pawket run of 438.1 ms. The local server's queue for new connections went from Python's default of 5 to 128 before these runs: with 5, it reset connections from a tool that opened several at once, N_m3u8DL-RE above all (1.21 s on the main job), so these times don't compare with the older ones below.

[Raw results, commands and the site comparison](benchmarks/2026-12-22-hls-engine/).

## Native downloads (December 18, 2026)

Pawket saves direct files, media found on web pages, X posts and the YouTube preview's files itself; YouTube at a chosen quality and, in this build, HLS streams go to yt-dlp. These changes speed up the first group only. "pawket before" in the tables below is Pawket 0.3.8 (`b7578be`); "pawket" is commit `cc74f58`, which adds:

- **Parallel parts** (`ebc45e8`, `cc74f58`). For a file over 8 MiB from a server that accepts byte ranges and gives its length, Pawket reads the first response alone for 100 ms after it arrives (or 32 MiB). At 100 MiB/s or more, about a gigabit link's line rate, that one stream carries the whole file. Slower, it carries on with its own part while the rest are fetched as 8 MiB parts, up to 8 at once, each written at its offset in one preallocated file. When a part gets 200 instead of 206, or a different length or file version, Pawket falls back to one stream. A part that ends short fails instead of leaving a hole. The YouTube preview fetches its video and audio files this way before joining them.
- **Retries and resume** (`b509d76`). A part that fails with a network error, 408, 429 or a 5xx status is retried up to 3 times, waiting 0.5, 1 and 2 s, from the byte where it stopped; the other parts carry on. When the server gives an ETag or Last-Modified, finished parts are recorded in a `.pawket-resume-…` file beside the download, after they're synced to disk, so a stopped save resumes with only the missing parts. A changed ETag or Last-Modified starts again from zero.
- **Idle-read timeout** (`5a254b2`). The 180 s limit on the whole transfer, which stopped any download that took longer than three minutes, is now a 15 s connect timeout plus 30 s without data.
- **One client per host** (`c3d77b3`). A job keeps one HTTP client per host, with HTTP/2, so the look-up and the download share connections and TLS sessions. Each client can connect only to the addresses checked for its host, and every redirect is still checked, including during a range request.

On uncapped loopback, fetching in parts was slower than one stream: 3.13 s against 0.3.8's 1.83 s for 1 GiB, slower in every round. So Pawket keeps one stream when it's already fast; [how that choice was made, with the raw results of each step](benchmarks/2026-12-17-native-download/). The program grew from 9.1 to 9.8 MiB.

**What the numbers say**:

- **Capped connections.** At 500 Mbit/s per connection, Pawket was the fastest tool measured: 3.16 s for 1 GiB, against 7.96 s for yt-dlp with aria2c, 8.74 s for lux, 8.92 s for aria2c alone and about 17 s for 0.3.8, yt-dlp and curl on one connection. At 50 Mbit/s per connection, aria2c was fastest: 11.92 s with 16 connections, against Pawket's 21.81 s with 8 parts.
- **Uncapped.** Pawket took 2.32 s against 0.3.8's 1.63 s, on one stream each. In the separate before-and-after runs it took 1.49 s against 1.35 s ([ab-3](benchmarks/2026-12-17-native-download/ab-3-probe-100ms/results.md)). An attempt to cut the cost of its resume checkpoints made uncapped faster but 500 Mbit/s slower ([ab-4](benchmarks/2026-12-17-native-download/ab-4-time-only-checkpoints/results.md)), so it wasn't kept.
- **Over the internet.** On the 14 MiB Sintel trailer, curl (700.2 ms) and aria2c (801.6 ms) were faster than Pawket (1.11 s) and 0.3.8 (988.7 ms).
- **HLS** still went through yt-dlp in this build: N_m3u8DL-RE (555.3 ms) and vsd (613.6 ms) joined the 1080p stream faster than Pawket (920.0 ms) or yt-dlp (914.9 ms).
- **Kill and resume.** Stopped at half the 1 GiB file and run again, Pawket fetched 1.07× the file in all, with every SHA-256 matching. curl and lux fetched 1.00×, yt-dlp 1.01×, aria2c 1.04×, and yt-dlp with aria2c 1.51×. 0.3.8 failed all 3 rounds: it left its stopped `.pawket-part-…` file beside the new one.
- **YouTube.** Pawket's catalogue look-up lists the choices without resolving a stream URL, which is less work than `yt-dlp -J`. The equal-work row, until a playable 1080p stream's first bytes arrive, is a tie: 2.84 s against 2.79 s. lux 0.24.1 couldn't read the YouTube test video ([its output](benchmarks/2026-12-17-native-download/lux-youtube.txt)).

The other tools ran with their own defaults, plus the switch each documents for using several connections: aria2c with the flags yt-dlp passes it (`-x16 -j16 -s16 --min-split-size 1M`), `lux -m`, `curl -sS --fail`, and vsd and N_m3u8DL-RE with their defaults; see [the benchmark guide](../benchmarks/README.md#the-other-downloaders). On a link where the total bandwidth is the limit, rather than each connection, more connections don't help.

**Offline** (`python3 benchmarks/bench.py --local --build`, with every downloader installed):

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

**Live**:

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

The raw results are in [`benchmarks/2026-12-17-native-download`](benchmarks/2026-12-17-native-download/).

## Command line vs yt-dlp, 0.3.6 (December 17, 2026)

[`benchmarks/bench.py`](../benchmarks/README.md) runs `pawket` and `yt-dlp` as fresh commands on the same media, checks every saved file with ffprobe, and reports medians. This differs from the app test below, where Pawket is already running. Here every Pawket command starts from scratch, as yt-dlp does. "pawket before" is `main` at 2e5f70c (0.3.6). "pawket" adds this change:

- **`get --format ytdlp-…` skips the look-up.** A yt-dlp format ID names its own selection, so the old look-up (a second full yt-dlp extraction) was wasted work. In the tables below, that took HLS to 1080p MP4 from 1.44 s to 878 ms (yt-dlp: 903 ms), and YouTube saves from 5.32 to 4.45 s (MP3) and 4.96 to 4.31 s (MP4).
- **The FFmpeg check runs once a day, not every command.** Checking FFmpeg's protocols and encoders started FFmpeg twice, 42 ms per command. Now both run at once, and one-off commands reuse the result the same way they reuse yt-dlp's version check.
- **`get --format mp3`** saves Pawket's quick 128 kbps MP3 from any link.

**Offline**, against a local server and generated media (`python3 benchmarks/bench.py --local --build`):

**local** run, 2026-12-17. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.6 (before: pawket 0.3.6), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0. Jobs: median of 5 runs after 1 warm-up round(s), tools interleaved; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.1 MiB | 129.8 MiB | – | **14.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 2.0 ms ± 0.1 ms | 202.5 ms ± 1.5 ms | – | **99.4× faster** |
| Start: `--help` | 2.0 ms ± 0.1 ms | 2.1 ms ± 0.2 ms | 206.2 ms ± 1.1 ms | – | **97.7× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.1 MiB | 61.2 MiB | – | **19.8× less** |
| Look up a 1080p MP4 file | 47.9 ms | 6.4 ms | 476.4 ms | – | **74.4× faster** |
| Look up a 1080p HLS stream | 520.6 ms | 477.0 ms | 477.6 ms | – | tie (1.00×) |
| MP3 128 kbps from 5:00 of AAC | 1.42 s | 1.39 s | 1.86 s | 1.91 s | **1.34× faster** |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | – | 513.1 ms | 1.89 s | 1.92 s | **3.7× faster** |
| 1080p MP4 file (59 MiB) | 155.4 ms | 83.8 ms | 543.4 ms | 784.8 ms | **6.5× faster** |
| 1080p MP4 from HLS, video and audio joined | 1.44 s | 878.4 ms | 903.4 ms | 1.06 s | tie (1.03×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a 1080p MP4 file | 5.3 MiB | 79.3 MiB | under 10 ms | 460.0 ms |
| Look up a 1080p HLS stream | 78.0 MiB | 79.3 MiB | 460.0 ms | 460.0 ms |
| MP3 128 kbps from 5:00 of AAC | 18.2 MiB | 81.7 MiB | 1.74 s | 2.16 s |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 44.4 MiB | 81.8 MiB | 2.18 s | 2.17 s |
| 1080p MP4 file (59 MiB) | 8.1 MiB | 92.5 MiB | 40.0 ms | 510.0 ms |
| 1080p MP4 from HLS, video and audio joined | 113.0 MiB | 102.0 MiB | 940.0 ms | 820.0 ms |

**Live**, on public CC BY media from the Blender Foundation (`python3 benchmarks/bench.py --live`):

**live** run, 2026-12-17. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.6 (before: pawket 0.3.6), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0. Jobs: median of 3 runs after 1 warm-up round(s), tools interleaved; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.1 MiB | 129.8 MiB | – | **14.3× smaller** |
| Start: `--version` | 2.3 ms ± 1.2 ms | 2.0 ms ± 0.1 ms | 204.2 ms ± 1.5 ms | – | **103.4× faster** |
| Start: `--help` | 2.0 ms ± 0.1 ms | 2.1 ms ± 0.2 ms | 207.4 ms ± 2.5 ms | – | **100.4× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.1 MiB | 61.2 MiB | – | **19.9× less** |
| Look up a YouTube video | 733.4 ms | 759.2 ms | 2.86 s | – | **3.8× faster** |
| Look up a 1080p MP4 file | 319.9 ms | 222.1 ms | 743.0 ms | – | **3.3× faster** |
| YouTube to MP3 128 kbps (2:30) | 5.32 s | 4.45 s | 4.54 s | 14.53 s | tie (1.02×) |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | – | 2.98 s | 4.39 s | 14.56 s | **1.48× faster** |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 4.96 s | 4.31 s | 4.19 s | 15.84 s | tie (0.97×) |
| 1080p MP4 file (0:52, 14 MiB) | 818.3 ms | 821.2 ms | 1.35 s | 1.59 s | **1.64× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a YouTube video | 18.0 MiB | 383.2 MiB | under 10 ms | 1.60 s |
| Look up a 1080p MP4 file | 12.3 MiB | 81.0 MiB | under 10 ms | 510.0 ms |
| YouTube to MP3 128 kbps (2:30) | 381.2 MiB | 360.6 MiB | 3.48 s | 3.41 s |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 41.4 MiB | 380.2 MiB | 1.55 s | 3.48 s |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 376.1 MiB | 382.5 MiB | 1.82 s | 1.74 s |
| 1080p MP4 file (0:52, 14 MiB) | 14.9 MiB | 93.7 MiB | 30.0 ms | 530.0 ms |

Where Pawket hands the whole job to yt-dlp (HLS streams, and YouTube at a chosen quality), it matches yt-dlp, because yt-dlp does the work in both columns. Pawket is faster where it does the work itself: its start-up, direct files, look-ups, and its quick MP3. The raw results are in [`benchmarks/2026-12-17-cli-suite`](benchmarks/2026-12-17-cli-suite/).

## App vs yt-dlp: v0.3.6 result (December 17, 2026)

On an Apple silicon Mac mini (M4, macOS 26.5.1), Pawket 0.3.6 turned a YouTube link into a finished 128 kbps MP3 in a median of **3.35 seconds**. A fresh yt-dlp command took **8.36 seconds** on the same links. Both medians cover all 33 measured runs: 11 videos and Shorts, three rounds each, after one warmup round.

**This compares an open Pawket app with a fresh start of yt-dlp.** Pawket's clock starts when the link is submitted to an app that is already running. yt-dlp's clock starts when its command is launched, so it includes yt-dlp starting up every time. Opening Pawket took 0.39 seconds until it answered requests. That time is not in its numbers.

Both tools saved all 33 links in every round, and every MP3 decoded fully. Pawket was faster on all 11 links. The median per-link speedup was **1.61×**, and the ratio of the two medians was 2.49×. On the four links that took 7 to 9 seconds with Pawket, the gap was 1 to 3 seconds.

| Public YouTube link | Audio length | Pawket (median of 3) | yt-dlp (median of 3) |
| --- | ---: | ---: | ---: |
| [xXpsMebk-Mk](https://www.youtube.com/watch?v=xXpsMebk-Mk) | 5:29 | 7.60 s | 10.15 s |
| [jNQXAC9IVRw](https://www.youtube.com/watch?v=jNQXAC9IVRw) | 0:19 | 1.66 s | 2.67 s |
| [aqz-KE-bpKQ](https://www.youtube.com/watch?v=aqz-KE-bpKQ) | 10:35 | 3.35 s | 8.36 s |
| [M7lc1UVf-VE](https://www.youtube.com/watch?v=M7lc1UVf-VE) | 22:24 | 4.23 s | 12.12 s |
| [xJy1bCLx_Kc](https://www.youtube.com/watch?v=xJy1bCLx_Kc) | 1:47 | 2.07 s | 3.52 s |
| [dQw4w9WgXcQ](https://www.youtube.com/watch?v=dQw4w9WgXcQ) | 3:33 | 7.39 s | 9.68 s |
| [LXb3EKWsInQ](https://www.youtube.com/watch?v=LXb3EKWsInQ) | 5:14 | 7.78 s | 10.36 s |
| [9bZkp7q19f0](https://www.youtube.com/watch?v=9bZkp7q19f0) | 4:12 | 8.48 s | 9.64 s |
| [18NGQq7p3LY](https://www.youtube.com/shorts/18NGQq7p3LY) | 0:03 | 1.59 s | 2.70 s |
| [BGQWPY4IigY](https://www.youtube.com/shorts/BGQWPY4IigY) | 0:14 | 1.55 s | 2.57 s |
| [TlIB_iKhEkk](https://www.youtube.com/shorts/TlIB_iKhEkk) | 0:13 | 1.62 s | 2.77 s |

Both tools used the same programs: yt-dlp 2026.12.12 (the `yt-dlp_macos.zip` folder build that Pawket 0.3.6 updates itself to on a Mac), the FFmpeg build Pawket ships, and Deno 2.9.8 first on the `PATH`. The run used the command under [Run a reproducible comparison](#run-a-reproducible-comparison) with `--repeats 3 --warmup-rounds 1 --seed 20261128 --full-decode`. The raw results, apart from the MP3s, are in [`benchmarks/2026-12-17-v0.3.6`](benchmarks/2026-12-17-v0.3.6/).

## Earlier v0.3.5 result

This section records the claim that the README made for v0.3.5. It has been replaced by the v0.3.6 result above.

On an Apple silicon Mac mini, Pawket v0.3.5 saved all 11 YouTube videos and Shorts in a median of **2.83 seconds**. The yt-dlp CLI took **8.65 seconds**. Both produced 128 kbps MP3s on all 11 links. These are the original reported timings; they were **not** measured with the runner below.

This compares Pawket's optimized audio workflow in an open app with a fresh yt-dlp CLI process. Pawket itself uses yt-dlp for extraction and FFmpeg for encoding. Its fast path uses different extractor and encoder settings, so the table does not establish equal source tracks, equal perceptual quality, or a universal speed advantage.

| Public YouTube link | Audio length | Pawket | yt-dlp |
| --- | ---: | ---: | ---: |
| [xXpsMebk-Mk](https://www.youtube.com/watch?v=xXpsMebk-Mk) | 5:29 | 2.83 s | 8.65 s |
| [jNQXAC9IVRw](https://www.youtube.com/watch?v=jNQXAC9IVRw) | 0:19 | 1.38 s | 2.56 s |
| [aqz-KE-bpKQ](https://www.youtube.com/watch?v=aqz-KE-bpKQ) | 10:35 | 3.22 s | 8.81 s |
| [M7lc1UVf-VE](https://www.youtube.com/watch?v=M7lc1UVf-VE) | 22:24 | 5.42 s | 13.72 s |
| [xJy1bCLx_Kc](https://www.youtube.com/watch?v=xJy1bCLx_Kc) | 1:47 | 1.77 s | 3.12 s |
| [dQw4w9WgXcQ](https://www.youtube.com/watch?v=dQw4w9WgXcQ) | 3:33 | 7.31 s | 10.09 s |
| [LXb3EKWsInQ](https://www.youtube.com/watch?v=LXb3EKWsInQ) | 5:14 | 7.25 s | 10.84 s |
| [9bZkp7q19f0](https://www.youtube.com/watch?v=9bZkp7q19f0) | 4:12 | 7.24 s | 9.24 s |
| [18NGQq7p3LY](https://www.youtube.com/shorts/18NGQq7p3LY) | 0:03 | 1.28 s | 2.44 s |
| [BGQWPY4IigY](https://www.youtube.com/shorts/BGQWPY4IigY) | 0:14 | 1.57 s | 3.85 s |
| [TlIB_iKhEkk](https://www.youtube.com/shorts/TlIB_iKhEkk) | 0:13 | 1.33 s | 2.50 s |

### How the historical sample was measured

The clock started at job submission in an open Pawket app or at CLI launch. It stopped when the MP3 was ready on disk. Each tool saved each link to a fresh output folder. We checked codec, bitrate and duration with ffprobe after timing. Pawket uses yt-dlp for YouTube extraction and FFmpeg for conversion.

We tested the same links in separate runs on macOS 26.5.1. Network conditions and site availability can change between runs. The CLI comparison used yt-dlp 2026.11.23 with the following options.

```sh
yt-dlp --ignore-config --no-playlist -f bestaudio/best -x --audio-format mp3 --audio-quality 128K -o "out.%(ext)s" "VIDEO_URL"
```

The ratio of the two medians is **3.06×**. The median of the eleven individual per-link speedup ratios is **1.88×**. These are different summaries of the same table; neither says every video is three times faster. This small sample used separate runs, rather than randomized interleaved repetitions. Raw logs and a runnable harness for the original measurement were not committed.

### Beyond YouTube

Both tools saved 18 of 20 links across YouTube, Instagram, Vimeo and direct files. On the Instagram Reel that both saved, yt-dlp took 1.97 seconds and Pawket took 3.56 seconds. Both failed on the other Reel and the Vimeo link. The table above uses the full Pawket rerun after a local storage error on one link in the first pass.

## Run a reproducible comparison

[`scripts/benchmark/run.py`](../scripts/benchmark/run.py) is a Python 3.10+ standard-library runner. Live comparisons currently support **Linux and macOS**: standalone CLI cleanup relies on POSIX process groups. Live runs on Windows are refused before starting tools; dry-run planning and offline accounting remain portable. Pawket's native Windows process-containment tests run separately in CI.

The runner launches its own isolated Pawket service, then runs both tools sequentially for every case, with seeded random ordering of cases and of the two tools within each pair. It records all warmups, failures and interrupted attempts. It never silently retries a failed measurement or overwrites an existing output directory.

Install/build Pawket, yt-dlp, FFmpeg and ffprobe first. Use the same yt-dlp and FFmpeg executable paths for both sides; the runner passes them explicitly and records their versions and SHA-256 hashes. The FFmpeg build must support Pawket's `fd` protocol and required encoders. Use public single-video links; this runner is not a playlist or authenticated-content comparison.

First inspect the schedule without starting any programs, contacting sites or writing files:

```sh
python3 scripts/benchmark/run.py \
  --cases scripts/benchmark/youtube.csv \
  --output /tmp/pawket-benchmark-01 \
  --dry-run
```

To measure, remove `--dry-run` and provide the installed executables:

```sh
python3 scripts/benchmark/run.py \
  --pawket target/release/pawket \
  --yt-dlp /absolute/path/to/yt-dlp \
  --ffmpeg /absolute/path/to/ffmpeg \
  --ffprobe /absolute/path/to/ffprobe \
  --cases scripts/benchmark/youtube.csv \
  --output /tmp/pawket-benchmark-01 \
  --repeats 3 --warmup-rounds 1 --seed 20261128 \
  --full-decode
```

The included CSV preserves the eleven URLs from the historical table, with their reported durations rounded to seconds. Links can change or become unavailable; failures remain part of the results. A custom CSV uses `id,url,duration_seconds`, with a unique plain ID and an optional expected duration. Record the chosen corpus when sharing results; the complete schedule and cases are included in `metadata.json`.

### What is being compared

| Setting | Pawket | yt-dlp CLI |
| --- | --- | --- |
| Workflow | `POST /v1/jobs`, `format_id=quick-mp3`, already-running service | New process for each link |
| Audio source | Public YouTube audio fast path, with ordinary extraction fallback | `-f bestaudio/best` with default extractor settings |
| Output | 128 kbps MP3 | 128 kbps MP3 |
| Encoder settings | Fast YouTube path requests LAME effort 7; parallel path disables the bit reservoir | Default LAME settings used by yt-dlp/FFmpeg |
| Configuration | Explicit executable paths, no inherited `PAWKET_*` settings | `--ignore-config`, explicit FFmpeg path, no cookies |
| Timer | Job submission through observed `done` | Process launch through exit |

These settings deliberately reproduce the two user workflows. They are **not an equivalent-source or equivalent-quality encoding comparison**. The fast path can fall back; the runner does not observe which internal extractor or source track was ultimately selected. Equal bitrate and duration do not establish equal audio quality. Comparing encoder efficiency or quality requires a separate experiment using an identical input track and matched encoder settings.

### Startup, warmup and timing boundaries

`api_ready_seconds` measures Pawket process launch through HTTP readiness and pairing-code acquisition. This is reported separately from downloads. HTTP readiness does not prove its background extractor has finished warming. Warmup attempts therefore remain in the raw results with `phase=warmup`; the default first round visits every case with both tools, and is excluded from speedup summaries. Set `--warmup-rounds 0` to retain first-use costs in the measured sample, and report that choice.

The script polls jobs every 50 ms by default. Pawket's completion observation therefore includes polling and local HTTP overhead. Its timer stops when the engine reports the file prepared on disk. Copying the attachment to the results directory and validating it happen afterward, with separate times. yt-dlp writes directly to a fresh per-attempt directory, and its timer includes process startup, download and conversion. Neither timing includes ffprobe or the optional full decode.

Each case runs alone, so the tools do not compete for bandwidth or CPU during timed work. Persistent app state, OS caches, upstream caches, network conditions and rate limits are not reset or controlled. Interleaving reduces order bias; it does not remove those effects. Results should be reported with machine, versions, corpus, warmup choice and failures.

### Outputs and validity checks

The output directory contains:

- **`metadata.json`**: host, executable versions/hashes, explicit presets, seed, full schedule, startup time and completion state. Pairing codes and ticketed file URLs are not recorded.
- **`runs.jsonl` and `runs.csv`**: every attempted run, including warmups and errors, with timing, status and artifact paths. JSONL is flushed after each attempt; reports are refreshed after each attempt.
- **`summary.json`**: successful medians for each tool, failure/cancellation/interruption counts, missing pairs, the median paired speedup, and the ratio of medians restricted to matched pairs.
- **Per-attempt directories**: saved MP3s and CLI/decode logs, plus `pawket.log` for the isolated service.

ffprobe must find an MP3 audio stream at 128 kbps with a finite positive duration. When a CSV duration is provided, the output must agree within the greater of 0.5 seconds or 0.1%. `--full-decode` additionally checks that FFmpeg decodes the entire saved output without errors. These are validity checks, not perceptual-quality tests.

Only pairs where both tools succeed and output durations agree enter paired speedup metrics. An error, truncated output, timeout, cancelled job or interrupted job is retained and counted. **Any Pawket timeout or lost submission/polling acknowledgement stops the benchmark** after a best-effort cancellation request when the job ID is known, followed by shutdown of its isolated service. A terminal job row or HTTP 200 cancellation response is not proof that every descendant exited, so the runner takes no further timings after that uncertainty. Failure, incomplete-pair and unstarted-pair counts remain in the report. Exit status is nonzero if any attempt fails or the benchmark stops early; inspect the raw results rather than discarding that run.

Run the offline accounting, scheduling, input-validation and terminal-job tests with:

```sh
python3 -m unittest discover -s scripts/benchmark -p 'test_*.py'
```

Routine CI does not run the live-site benchmark. New speed claims require a completed measurement and its raw results; adding this runner does not create new performance evidence by itself.
