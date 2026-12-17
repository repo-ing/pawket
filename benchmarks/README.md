# Pawket vs yt-dlp benchmarks

One command measures Pawket's command line against yt-dlp, and against yt-dlp with aria2c when it's installed. Every job runs as a fresh process, the way you'd type it, with the same media and the same output checks for every tool.

```sh
python3 benchmarks/bench.py --local --build    # offline: a local server, generated media
python3 benchmarks/bench.py --live             # public, Creative Commons media on the internet
```

Each run writes `results.json` (the machine, tool versions, every sample) and `results.md` (the tables) to `benchmarks/out/<mode>-<time>/`. `--report results.json` prints the tables again.

## What it measures

| Measurement | How |
| --- | --- |
| Program on disk | Pawket's executable; yt-dlp's whole standalone folder (it includes Python) |
| Start-up | `--version` and `--help` under [hyperfine](https://github.com/sharkdp/hyperfine), 3 warm-ups then 20 runs (a built-in timer when hyperfine is missing) |
| Peak memory | `/usr/bin/time` around each run: the largest process, Pawket's or a helper's |
| Look-up | `pawket inspect URL` against `yt-dlp -J URL` |
| MP3 | 128 kbps MP3 from an audio source, checked with ffprobe for codec, rate and length |
| MP4 | 1080p MP4 with sound, checked with ffprobe for container, height and length |

Jobs run 1 warm-up round, then 5 measured ones (`--runs`, `--warmup`), with the tools interleaved and their order rotated every round; the tables show medians. A run whose file fails its check counts as a failure, not a time. Pawket and yt-dlp ask for the same thing: yt-dlp's 1080p selection is the one Pawket's `ytdlp-1080p` uses, and both convert MP3 with the same FFmpeg. "Tie" means within 15%.

## Offline (`--local`)

`benchmarks/fixtures.py` generates the media with FFmpeg's test sources, the same bytes every time for a given FFmpeg: a 60-second 1080p H.264/AAC MP4 (59 MiB), a 5-minute AAC song, and an HLS stream with separate video and audio renditions. A Python server on 127.0.0.1 serves them with range support. `--smoke` uses seconds-long media and one run, which is what CI runs.

Pawket only fetches public HTTPS addresses, so `--local` runs a second build made with `--features bench-fixtures`. That build also allows the one `http://127.0.0.1:PORT` origin named in `PAWKET_BENCH_FIXTURE_ORIGIN`, and nothing else. Release builds don't have the feature: they reject that origin whatever the variable says. Start-up, size and memory are always measured on the release build.

## Live (`--live`)

[Caminandes 3: Llamigos](https://www.youtube.com/watch?v=SkVqJ1SGeL0) on YouTube, and the [Sintel trailer](https://download.blender.org/durian/trailer/) as a plain 1080p MP4 from Blender's server, both by the Blender Foundation under CC BY. Live timings include the network and YouTube's own pace, so run it a few times before reading much into small gaps.

## Options

- `--pawket-before OLD --pawket-fixtures-before OLD_FIXTURES` measures an earlier build in the same rounds, for before-and-after tables.
- `--yt-dlp`, `--ffmpeg`, `--ffprobe`, `--aria2c`, `--hyperfine` pick the programs; `--no-aria2c` leaves aria2c out.
- `--only mp3,mp4-hls` runs some jobs; `--fixtures DIR` keeps generated media elsewhere.

Requires Python 3.10+, FFmpeg with ffprobe, yt-dlp, and `/usr/bin/time` (on Debian and Ubuntu: `apt install time`). macOS and Linux.
