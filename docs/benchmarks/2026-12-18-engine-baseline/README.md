# Baseline before Pawket's own HLS/DASH engine: raw results, December 18, 2026 (UTC)

STEP 1 of the speed and reliability work: the same jobs, on the same machine and network, with the same output checks, for every tool, measured before Pawket fetched HLS or DASH itself. Files are as `benchmarks/bench.py` wrote them, with local paths made relative: `.json` has every sample, tool versions and settings, `.md` the tables, `.csv` one row per figure. Times in the files are UTC.

The Pawket measured here is `main` at `2c7befe` (0.3.8 plus parallel downloads of direct files, PR #18, and package managers, PR #19), built for release; `bin/pawket-2c7befe-fixtures` is the same source with the `bench-fixtures` feature, which lets it read the plain-HTTP local fixture server. Neither build has any stream engine code in it (checked). Every HLS and DASH job in this build goes through yt-dlp.

## Runs

| Folder | Command | What it holds |
| --- | --- | --- |
| [local](local/results.md) ([json](local/results.json), [csv](local/results.csv)) | `python3 benchmarks/bench.py --local --build --yt-dlp yt-dlp_macos --hyperfine bin/hyperfine --lux bin/lux --vsd bin/vsd --n-m3u8dl-re bin/N_m3u8DL-RE` | Every local job, every tool: 5 runs after 1 warm-up, tools interleaved (3 runs, no warm-up, for the 50 Mbit/s 1 GiB jobs, the failing-segment job and the live job). |
| [local-rerun](local-rerun/results.md) ([json](local-rerun/results.json), [csv](local-rerun/results.csv)) | `python3 benchmarks/bench.py --local --pawket bin/pawket-2c7befe --pawket-fixtures bin/pawket-2c7befe-fixtures … --only mp4-dash-2period,resume-hls` | Two parts of `local` measured again with the same builds. Use these in place of the matching rows in `local`; see below. |
| [live](live/results.md) ([json](live/results.json), [csv](live/results.csv)) | `python3 benchmarks/bench.py --live --pawket bin/pawket-2c7befe --yt-dlp yt-dlp_macos --hyperfine bin/hyperfine --lux bin/lux` | Public links over the internet: YouTube, a plain file, and one public post on each of X, TikTok, Instagram, Twitch and SoundCloud. |

Why `local-rerun` exists:

- **The disk filled up during the last test of `local`.** Free space went from 10.5 GiB to 1.5 GiB during the run (about 3.5 GiB of it scratch files from work alongside the run, the rest from other programs), and the HLS kill-and-resume test, the last one, failed for every tool with `No space left on device`. Those failures say nothing about the tools, so the test was run again with 5.2 GiB free.
- **The two-period DASH fixture had a wrong offset.** The second period's audio gave the start of its first segment as `presentationTimeOffset` (1437696 at 48 kHz), not the period's start (1440000), so its audio was placed 48 ms late. `benchmarks/fixtures.py` now gives the period's start, and the fixture was made again before the rerun. All five tools passed on both versions.

Programs: FFmpeg 9.0.2 and aria2c 1.37.0 from Homebrew, macOS's curl 8.7.1, yt-dlp 2026.12.12 (standalone macOS build), and these release builds for macOS arm64, each checked against the SHA-256 its release publishes: lux 0.24.1, vsd 0.5.0, N_m3u8DL-RE 0.6.0-beta, hyperfine 1.20.0.

Machine: Mac15,13 (Apple M3, 8 cores, 16 GiB RAM), macOS 26.5. Other work was running: the 1-minute load average was 4.61 at the start of `local` and 3.28 at its end (3.83 and 2.75 for `local-rerun`). The disk was 95–100% full. Some jobs varied a lot from round to round: the same tool's slowest round took up to 5.6× its fastest (Pawket on the 59 MiB file, 86.8 ms to 485.1 ms; yt-dlp 5.3× and Pawket 5.2× on the uncapped 1000.8 MiB stream jobs), so read those medians as rough; tools are interleaved and take turns going first.

## What the baseline shows

Losses first. "Best" is the fastest tool that passed the job's output check.

| Job (local) | Pawket `2c7befe` | Best other tool |
| --- | ---: | ---: |
| 1080p MP4 from HLS, video and audio joined | 923.3 ms | N_m3u8DL-RE 570.6 ms |
| 1080p MP4 from HLS, fMP4 segments | 925.0 ms | N_m3u8DL-RE 549.2 ms |
| 1080p MP4 from HLS, AES-128 | 1.04 s | vsd 531.4 ms |
| 1080p MP4 from HLS, byte ranges of one file | 1.18 s | N_m3u8DL-RE 566.0 ms |
| 1080p MP4 from DASH, SegmentTimeline | 1.02 s | N_m3u8DL-RE 584.2 ms |
| 1080p MP4 from DASH, on-demand profile | 775.4 ms | N_m3u8DL-RE 510.5 ms |
| 1080p MP4 from DASH, two periods (`local-rerun`) | 808.3 ms | N_m3u8DL-RE 357.8 ms |
| 1000.8 MiB from HLS, 50 Mbit/s per connection | 49.97 s | N_m3u8DL-RE 39.02 s |
| 1000.8 MiB from HLS, uncapped | 20.10 s | yt-dlp + aria2c 16.00 s |
| 1000.8 MiB from DASH, uncapped | 16.99 s | yt-dlp + aria2c 13.74 s |
| HLS whose segments fail once (503, cut off, a 60 s stall) | 60.69 s | yt-dlp 40.83 s |
| Live HLS, recorded until it ends | failed: "This is a live or upcoming stream. Pawket can save it once it has ended." | yt-dlp 27.60 s |
| Kill and resume, 1000.8 MiB HLS (`local-rerun`) | failed 3/3: yt-dlp's fragments from the stopped run stay beside the finished file | N_m3u8DL-RE, second run 7.92 s |
| Look up a 1080p HLS stream / DASH manifest | 480.4 ms / 511.6 ms | yt-dlp 483.8 ms / 508.7 ms (a tie: it is yt-dlp) |
| 1 GiB MP4 file, 50 Mbit/s per connection | 21.75 s | aria2c 12.09 s |
| 1 GiB MP4 file, uncapped | 3.23 s | yt-dlp 2.47 s (ranges overlap) |
| Kill and resume, 1 GiB file | second run 4.86 s, 1.06× the file sent | aria2c 3.21 s, 1.04× |

Peak memory while saving a stream was 91–125 MiB for Pawket (the yt-dlp and FFmpeg it runs), 56–74 MiB for vsd and 28–38 MiB for N_m3u8DL-RE (188 MiB on the AES-128 job).

Where this build already wins:

| Job (local) | Pawket `2c7befe` | Next best |
| --- | ---: | ---: |
| Start: `--version` | 2.1 ms | yt-dlp 214.1 ms |
| Look up a 1080p MP4 file | 25.3 ms | yt-dlp 515.7 ms |
| 1080p MP4 file (59 MiB) | 108.6 ms | aria2c 276.0 ms |
| 1 GiB MP4 file, 500 Mbit/s per connection | 2.69 s | aria2c 7.50 s |
| MP3 128 kbps, Pawket's quick MP3 | 518.7 ms | yt-dlp 1.90 s |
| 1000.8 MiB from HLS, 50 Mbit/s per connection, against yt-dlp | 49.97 s | yt-dlp 178.65 s |

Every tool failed the DASH job whose two periods each start at zero: each saved 30 s of a 60 s presentation. vsd failed the failing-segment job (exit 1); vsd and N_m3u8DL-RE failed the live job (vsd saved 6 s of about 30; N_m3u8DL-RE saved 16 separate files).

## Live: public links over the internet

5 runs after 1 warm-up (3 runs for the five site posts), tools interleaved; load average 2.49 at the start and 3.12 at the end. Every run of every tool passed its check. Over the internet the network varies between runs, so differences inside each other's fastest–slowest range are noise.

| Job (live) | Pawket `2c7befe` | yt-dlp | Best other tool |
| --- | ---: | ---: | ---: |
| 1080p MP4 file (0:52, 14 MiB) | 1.09 s | 1.45 s | **curl 696.5 ms**, aria2c 950.0 ms |
| YouTube: until a playable 1080p stream is resolved | 3.09 s | **2.92 s** | – |
| YouTube to 1080p MP4 (2:30) | 4.68 s | 4.61 s | – |
| YouTube to MP3 128 kbps | 4.69 s | 4.51 s | – |
| Instagram reel to MP4, 960p portrait | 2.59 s | 2.47 s | – |
| Twitch clip to MP4, 720p (0:48) | 1.77 s | 1.68 s | – |
| SoundCloud track to MP3 128 kbps (3:01) | 3.23 s | 3.10 s | – |
| TikTok video to MP4, 1024p portrait (2:01) | 2.63 s (2.26–3.51 s) | 3.70 s (2.86–3.88 s) | yt-dlp + aria2c 3.14 s |
| X post to 1080p MP4 (1:07) | **1.94 s** | 3.45 s | yt-dlp + aria2c 3.01 s |
| YouTube to MP3, Pawket's quick MP3 | **3.01 s** | 4.38 s | – |
| Look up a 1080p MP4 file | **232.7 ms** | 757.8 ms | – |
| YouTube catalogue look-up (not equal work: Pawket resolves no stream URL) | 747.1 ms | 2.78 s | – |

Pawket reads X posts itself and hands YouTube streams and saves, Instagram, Twitch, SoundCloud and TikTok to yt-dlp, so on those it takes yt-dlp's time plus its own start, and it lost each of them by 1–6%. Its TikTok median was lower than yt-dlp's, but through the same yt-dlp and with overlapping ranges, so that is not a win. The plain file over the internet is a loss to curl and aria2c. Vimeo and Reddit are not in the suite: when the posts were chosen, yt-dlp 2026.12.12 needed a login for both.
