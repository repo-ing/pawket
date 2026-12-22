# Pawket download benchmarks

One command measures Pawket's command line against yt-dlp, and against yt-dlp with aria2c when it's installed. Other downloaders join the jobs they can do when they are installed: aria2c alone, curl (one connection, the baseline) and lux for plain files; vsd and N_m3u8DL-RE for HLS and DASH. Every job runs as a fresh process, the way you'd type it, with the same media and the same output checks for every tool.

```sh
python3 benchmarks/bench.py --local --build    # offline: a local server, generated media
python3 benchmarks/bench.py --live             # public, Creative Commons media on the internet
```

Each run writes `results.json` (the machine, tool versions, every sample), `results.md` (the tables) and `results.csv` (every figure, one row per measurement and tool) to `benchmarks/out/<mode>-<time>/`. `--report results.json` prints the tables again; `--csv results.json` prints the CSV.

## What it measures

| Measurement | How |
| --- | --- |
| Program on disk | Pawket's executable; yt-dlp's whole standalone folder (it includes Python) |
| Start-up | `--version` and `--help` under [hyperfine](https://github.com/sharkdp/hyperfine), 3 warm-ups then 20 runs (a built-in timer when hyperfine is missing) |
| Peak memory | `/usr/bin/time` around each run: the largest process, Pawket's or a helper's |
| Look-up | `pawket inspect URL` against `yt-dlp -J URL`. Not equal work on YouTube: Pawket reads the public player for a catalogue of choices, while `yt-dlp -J` also resolves every stream URL |
| Playable YouTube stream (`--live`) | Equal work: each tool starts the same 1080p save, timed until the first media bytes land on disk, which means it has resolved a stream URL YouTube will serve. The run is then stopped, so there is no CPU or memory figure |
| MP3 | 128 kbps MP3 from an audio source, checked with ffprobe for codec, rate and length |
| MP4 | 1080p MP4 with sound, checked with ffprobe for container, height and length. A plain file saved as it is must match the original's SHA-256 |
| Downloads | Wall time, MiB/s (file size over the median), CPU, peak memory and, offline, how many connections the server accepted |
| First byte | From the start of the process to the first byte of media: offline, the first byte of a media file the server sends; live, the first data on disk |
| Streams (HLS, DASH) | 1080p MP4 with sound from each layout below. Besides ffprobe's checks, the video and audio packets must hash the same as the source's (FFmpeg's `streamhash` with the H.264 parameter sets left out, as a joiner may move them), so a tool that drops or repeats a segment fails; one that gets the timing wrong fails the length check |
| Faults | The HLS stream again, but each segment fails the first time it's asked for, in turn: a 503, a body cut off half-way, or (once) headers followed by 60 s of silence. The save must still hold every packet |
| Live HLS | A 30 s live stream with a five-segment window, recorded until it ends. A tool may start at the first segment listed or near the live edge, so the file must last between those two lengths |
| Kill and resume, HLS (`--local`) | As below, on the large file as HLS at 500 Mbit/s per connection, checked packet for packet |
| Kill and resume (`--local`) | Each tool is stopped with Ctrl+C (SIGINT to its process group) once the server has sent half of the 1 GiB file at 500 Mbit/s per connection, then run again in the same folder. The second run is timed and its file checked against the SHA-256; the bytes sent across both runs show how much was fetched twice |

Jobs run 1 warm-up round, then 5 measured ones (`--runs`, `--warmup`), with the tools interleaved and their order rotated every round; the tables show medians, with the fastest and slowest run beside each. The load average at the start and end and the free disk space are recorded with the results. The 1 GiB file at 50 Mbit/s (as a file and as HLS), the faults job and the live job run 3 times with no warm-up; the kill-and-resume tests run 3 rounds. A run whose file fails its check counts as a failure, not a time; the command exits with an error only when one of Pawket's runs fails, as another tool's failures are results. The one exception is `mp4-dash-2period-reset`, a DASH job that no tool here saves in full: Pawket's failure is in the tables but doesn't fail the run. Pawket and yt-dlp ask for the same thing: yt-dlp's 1080p selection is the one Pawket's `ytdlp-1080p` uses, and both convert MP3 with the same FFmpeg. "Tie" means within 15%.

## Offline (`--local`)

`benchmarks/fixtures.py` generates the media with FFmpeg's test sources, the same bytes every time for a given FFmpeg: a 60-second 1080p H.264/AAC MP4 (59 MiB), a 5-minute AAC song, the clip as HLS and DASH in the layouts below, and a 1 GiB MP4: 17 copies of the clip joined without re-encoding (17:00), padded to exactly 1 GiB with an MP4 `free` box. A Python server on 127.0.0.1 serves them with range support, ETag and Last-Modified (as nginx makes them) and If-Range. `--smoke` uses seconds-long media, a 32 MiB large file and one run, which is what CI runs.

| Layout | What it is |
| --- | --- |
| `hls/` | Separate 1080p video and AAC audio renditions, MPEG-TS segments |
| `hls-fmp4/` | The same in fragmented MP4 with an init section |
| `hls-aes/` | MPEG-TS segments encrypted with AES-128, the key served beside them |
| `hls-byterange/` | Each rendition one file, its segments byte ranges of it |
| `dash/` | SegmentTemplate with a SegmentTimeline, 4 s segments |
| `dash-ondemand/` | The on-demand profile: one file per rendition, segments listed in its `sidx` |
| `dash-2period/` | Two periods cut from one timeline, the second with its `presentationTimeOffset` |
| `dash-2period-reset/` | Two periods whose timestamps each start at zero, as ad-stitched streams do |
| `cmaf/` | The 1 GiB file as HLS and DASH over the same fMP4 segments (2 s) |
| `/live/<session>/` | A live HLS stream that grows a segment every 2 s, from the moment that session first asks |
| `/faults/<session>/` | Any layout, with each segment failing on its first request (see Faults above) |

The large file is a job three times: at 50 Mbit/s and at 500 Mbit/s per connection, and uncapped. A path under `/<n>mbit/` is the same file sent at most n megabits a second on each connection, like a CDN that limits each connection, so a tool that opens more connections gets more speed, as it would there. Uncapped on loopback, the disk and the tool's own overhead are the limits, not the network.

Pawket only fetches public HTTPS addresses, so `--local` runs a second build made with `--features bench-fixtures`. That build also allows the one `http://127.0.0.1:PORT` origin named in `PAWKET_BENCH_FIXTURE_ORIGIN`, and nothing else. Release builds don't have the feature: they reject that origin whatever the variable says. Start-up, size and memory are always measured on the release build.

## Live (`--live`)

[Caminandes 3: Llamigos](https://www.youtube.com/watch?v=SkVqJ1SGeL0) on YouTube, and the [Sintel trailer](https://download.blender.org/durian/trailer/) as a plain 1080p MP4 from Blender's server, both by the Blender Foundation under CC BY. Live timings include the network and YouTube's own pace, so run it a few times before reading much into small gaps. lux takes the plain file only: lux 0.24.1 stops on this YouTube video with "unable to find basejs URL in playerConfig".

Five more public posts, one on each of the other sites Pawket is most used for (`SITE_CASES` in `bench.py`): X, TikTok, Instagram and Twitch saved as the tallest video up to 1080p with sound (the TikTok and Instagram videos are portrait, so 1024p and 960p), and a SoundCloud track as MP3. Pawket and yt-dlp take these. Vimeo and Reddit links needed a login for yt-dlp 2026.12.12 when the posts were chosen, so neither is a job yet.

## HLS over the internet, with equal requests

`bench.py` runs each tool as it comes. [`internet_hls.py`](internet_hls.py) instead holds Pawket, vsd and N_m3u8DL-RE to the same number of media requests at once, on three public test streams, and compares the length, tracks and packets of every file. A round downloads about 0.9 GiB.

Pawket adapts its requests as it runs, so this needs a test build with [a patch that pins them](../docs/benchmarks/2026-12-22-hls-internet/pinned-requests.patch):

```sh
git worktree add ../pawket-pinned && cd ../pawket-pinned
git apply docs/benchmarks/2026-12-22-hls-internet/pinned-requests.patch
cargo build --release --locked -p pawket
python3 benchmarks/internet_hls.py --pawket target/release/pawket --requests 8 --output 8.json
```

## The other downloaders

They run with their own defaults, plus the switch each documents for fetching one file over several connections where that is off by default:

| Tool | Command |
| --- | --- |
| aria2c | the flags yt-dlp 2026.12.12 passes it: `-x16 -j16 -s16 --min-split-size 1M --file-allocation=none`, and the rest in `ARIA2C_FLAGS` |
| curl | `curl -sS --fail -o FILE URL`: one connection; `-C -` in the resume test |
| lux | `lux -m` (10 threads by default) |
| vsd | `vsd save URL -o FILE` (5 threads by default); joins with the FFmpeg on PATH |
| N_m3u8DL-RE | `--auto-select -M format=mp4` (8 threads by default) |

## Options

- `--pawket-before OLD --pawket-fixtures-before OLD_FIXTURES` measures an earlier build in the same rounds, for before-and-after tables.
- `--yt-dlp`, `--ffmpeg`, `--ffprobe`, `--aria2c`, `--curl`, `--lux`, `--vsd`, `--n-m3u8dl-re`, `--hyperfine` pick the programs; `--no-aria2c` leaves aria2c out, and `--leave-out lux,vsd` any of the other downloaders.
- `--only mp3,mp4-hls` runs some jobs (`resume` and `resume-hls` are the kill-and-resume tests); `--fixtures DIR` keeps generated media elsewhere.

Requires Python 3.10+, FFmpeg with ffprobe, yt-dlp, and `/usr/bin/time` (on Debian and Ubuntu: `apt install time`). macOS and Linux.
