# Pawket's own HLS engine: raw results, December 22, 2026

What Pawket does with HLS links and SoundCloud tracks now that it saves them itself, against the same tools and with the same output checks as [the baseline](../2026-12-18-engine-baseline/). Files are as `benchmarks/bench.py` wrote them, with local paths made relative.

`bin/pawket` is commit `c54e842`, built for release (10,917,344 bytes); `bin/pawket-fixtures` is the same source with the `bench-fixtures` feature, which lets it read the plain-HTTP local fixture server. `bin/pawket-before` is `main` without this work, where every HLS stream and SoundCloud track goes through yt-dlp.

## Runs

| Folder | Jobs |
| --- | --- |
| [streams](streams/results.md) ([json](streams/results.json), [csv](streams/results.csv)) | The 1080p HLS clip in four layouts and the look-up: every tool and Pawket before, 5 runs after a warm-up, interleaved |
| [streams-busy](streams-busy/results.md) ([json](streams-busy/results.json), [csv](streams-busy/results.csv)) | The same command and builds 25 minutes earlier, while the machine was busy (load average 8.4 at the start). The README uses `streams`. |
| [hard](hard/results.md) ([json](hard/results.json), [csv](hard/results.csv)) | Segments that fail once, the 1 GiB stream uncapped, and that stream stopped at half and run again |
| [capped](capped/results.md) ([json](capped/results.json), [csv](capped/results.csv)) | The 1 GiB stream at 50 Mbit/s per connection, 3 runs |
| [soundcloud](soundcloud/results.md) ([json](soundcloud/results.json), [csv](soundcloud/results.csv)) | Live: a public SoundCloud track to MP3, 5 runs after a warm-up, interleaved |

Programs: FFmpeg 9.0.2 and aria2c 1.37.0 from Homebrew, yt-dlp 2026.12.12 (standalone macOS build), vsd 0.5.0, N_m3u8DL-RE 0.6.0-beta, hyperfine 1.20.0. Machine: Mac15,13 (Apple M3, 8 cores, 16 GiB RAM), macOS 27.3, with other programs running; each `results.md` ends with the load average.

**One change to the test server.** Its queue for new connections went from Python's default of 5 to 128 before these runs. With 5, it reset connections from a tool that opened several at once, which cost that tool its own retry pause: N_m3u8DL-RE took 1.21 s on the main job that way. The change helps every tool that opens connections in parallel, so don't compare these times with the baseline's.

**Start-up**, measured by itself with 300 runs each: `--version` took 2.0 ms ± 0.1 ms, against 1.9 ms ± 0.0 ms before. The first start-up row in each `results.md` can include the machine settling, as the spread shows.

## The files

On the four layouts in `streams`, Pawket's file and yt-dlp's had the same length, tracks, resolution (1920×1080), packet counts (1800 video, 2814 audio) and start offset between picture and sound (0.0 ms). Both decoded fully with no complaint from FFmpeg, to the same MD5 for picture and sound.

Saves were also killed at half, with SIGKILL and with SIGINT, and run again. With the same media behind the link, the second run fetched 23 of the 30 pieces and every frame matched. With other media behind the same link, it started over and every frame matched the new media. Each folder ended with only the finished file in it.

## Which site to make native

Sites that Pawket sent to yt-dlp, need no login, and serve public HLS. Times are to look up one public link and save its best copy, with yt-dlp and with the engine given the same streams; medians, small samples, over the internet, on a busy machine. Visits are Similarweb's estimates for November 2026.

| Site | yt-dlp | Pawket's engine | Gain | Visits a month | Notes |
| --- | ---: | ---: | ---: | ---: | --- |
| **SoundCloud** (5 runs) | 2.11 s | 1.30 s | **1.6×** | 116.5 M | HLS is the only way it serves tracks. The page and one API request lead to the playlist. |
| Bluesky (3 runs) | 2.69 s | 2.07 s | 1.3× | 154.8 M | Its best copy is a plain file (1080×1620), not the HLS (720p at most). |
| Dailymotion (3 runs) | 5.29 s | 4.89 s | 1.1× | not found | HLS only; most of the time is the site's own answers. |

SoundCloud was chosen: the largest gain, on a site whose only format is HLS. Bluesky has more visits, but its best copy wouldn't use the engine.
