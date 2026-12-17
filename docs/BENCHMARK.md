# Link to finished MP3: results and reproduction

## v0.3.6 result (December 17, 2026)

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
