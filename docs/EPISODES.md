# Pawket Episode

Pawket can prepare a rights-cleared episode for a local editor. The Rust API is `pawket_core::episode::run(Request)`. The `pawket-episode` binary wraps that API in a single JSON exchange. It shares Pawket's connection pinning, address policy, HLS parser, storage locks, media writer and caption parser.

## Try it locally

Build from the repository root. Use FFmpeg and ffprobe on PATH with the seekable `fd` protocol. The offline demo also needs Python 3 and FFmpeg's libx264, libx265, libopus and libsvtav1 encoders. It generates its own footage, test tones and captions in a temporary directory.

```sh
cargo build --locked --release -p pawket-core --bin pawket-episode
target/release/pawket-episode --info
python3 benchmarks/episode.py
```

The production binary reports `{"format":"pawket.episode/1","fixture":false}`. Editors should check both fields before use. The demo needs no provider account.

For a file you are authorized to edit, replace the paths below. The parent directory of `out` must already exist. Pawket will create the final directory exclusively.

```sh
printf '%s\n' '{"action":"inspect","authorized":true,"source":"/absolute/path/episode.mkv"}' | target/release/pawket-episode
printf '%s\n' '{"action":"acquire","authorized":true,"source":"/absolute/path/episode.mkv","audio":"ja","subtitle":"en","out":"/absolute/path/edit-01","cache":"/absolute/path/episode-cache"}' | target/release/pawket-episode
```

Omit `audio` to choose the default or first available audio track. Omit `subtitle` to skip captions. A requested language must match. Common two- and three-letter language codes and regional variants are matched, preferring exact matches. `und` means unspecified. Text captions become a separate WebVTT. No OCR or burned-in subtitle replacement is performed.

## JSON contract

Send one UTF-8 object on stdin, at most 16 KiB. Unknown keys fail. Stdout contains one object. Success exits 0 and failure exits 1. Error objects contain `ok: false`, a stable `code` and a short `error`. Remote diagnostic text, URLs and request bodies are excluded.

| Request field | Meaning |
| --- | --- |
| `action` | `inspect` or `acquire` |
| `source` | Absolute local path or canonical public HTTPS media URL |
| `authorized` | Required affirmative permission from the caller. Applications must obtain this choice from their user. |
| `height` | Optional maximum source height in pixels. Selects a representation without scaling up. |
| `audio`, `subtitle` | Optional language choices |
| `revision` | Lowercase 64-character revision from inspection. Required for remote acquisition. Use it for local acquisitions too when a review step precedes saving. |
| `out` | New absolute destination directory, required for acquisition only |
| `cache` | Optional persistent private directory for resumable acquisition. Omit for per-job temporary storage. |
| `expectedSha256` | Optional trusted lowercase SHA-256 of the finished MP4. Compare this only with the same conversion settings and encoder. |

Both actions return `ok`, `provider` (`local`, `https`, `anime.nexus`), `kind` (`file`, `hls`, `dash`), `revision`, `tracks` and `deferred`. The track summary lists `audio`, `subtitles`, `heights` and `codecs`. A manifest can omit track information. A remote file inspection checks response headers, leaves the body unsaved and reports `deferred: true` until acquisition probes its streams.

Acquisition adds `movie`, `bytes`, `sha256`, optional `subtitles`, and `stats`. Paths are absolute. The editor can open `movie.mp4` and associate `subtitles.vtt` directly. The MP4 contains one H.264 4:2:0 video and AAC audio when present. Compatible streams copy through. When encoding video, macOS tries VideoToolbox and falls back to libx264 if unavailable. AAC-compatible input is preserved. Opus is converted to AAC. Full decode, reported video duration against the selected presentation where available, and the optional digest check run before publication.

`stats` reports `parts`, `cacheHits`, `cachedBytes`, `transferredBytes`, `resumed`, `peakParallel`, `transportMs`, `conversionMs`, `verifyMs`, `elapsedMs`, `videoMode`, `audioMode` and `fallback`. Bytes count accepted media objects, excluding protocol overhead and discarded attempts. Parallelism counts active part jobs, including local reads and cache checks. A fallback can be a compatible rendition, a single-stream retry after a range refusal, or a software encoder retry.

| Code | Caller action |
| --- | --- |
| `offer_required` | Ask for an explicit authorized media file or VOD manifest. |
| `permission`, `blocked`, `restricted`, `protected` | Stop. Do not substitute a different host or extraction method. |
| `changed` | Inspect again and review the new source revision. |
| `selection` | Pick an available track or resolution. |
| `network`, `timeout`, `busy` | Retry later with the same revision and cache. |
| `integrity`, `range_ignored` | Check the source and expected digest. No output was approved. |
| `exists`, `storage` | Choose a new destination or check disk space and permissions. |
| `invalid`, `live`, `unsupported`, `limit`, `codec` | Check the request, VOD profile and local codec tools. |

## Provider scope

The library adapter confines manifest resources to regular files under the selected manifest's canonical directory. HTTPS adapters accept explicit video or manifest paths on one origin. Public DNS addresses are validated and pinned. Redirects, proxy settings, cookies, credentials, queries, fragments, percent escapes in remote paths, private addresses and nested cross-origin requests are rejected. FFmpeg and ffprobe receive open file descriptors with explicit demuxers. They cannot follow manifest URLs.

The Anime Nexus adapter accepts explicit, authorized public media offers on `anime.nexus` through these same rules. A `/watch/` URL is a page. It returns `offer_required` before a request. No catalog API, logged-in session or provider-specific download endpoint is assumed. The test server exercises the adapter offline. Whether a particular site publishes a compatible offer remains unverified.

| Input | Supported profile |
| --- | --- |
| Direct | MP4, M4V, MOV, MKV, WebM and MPEG-TS. Remote files need a matching video MIME type and length. |
| HLS | Complete VOD playlists with ENDLIST, master and audio/subtitle groups, byte ranges, MPEG-TS, single-init fragmented MP4, AAC and WebVTT. A change of initialization, a discontinuity or a live playlist is rejected. |
| DASH | Static single-period MPD, nested BaseURL, SegmentList, SegmentTemplate, SegmentTimeline, Number/Time substitutions and bounded repeats. No SegmentBase index walk, dynamic presentation, external XML references or multi-period clock reset. |
| Protection | No license, key, extraction or decryption path. Reject protected manifests and recognized MP4, Matroska and MPEG-TS protection markers. A late protection finding rolls back parts written by the job. |

Use a separate cache directory owned by the editor. Source revisions bind the URL or path to the top-level manifest, local file digest, or remote file headers including total size and validators. A revision alone does not certify every referenced byte. Segments are hashed and saved with atomic cache records. A hit requires a fresh digest and a matching local file stamp or a revalidated strong ETag. Range downloads require a strong remote ETag and matching Content-Range. A large direct file can resume in 8 MiB parts when the server offers byte ranges. A server without validators requires a fresh body on subsequent requests. An interrupted job with a persistent cache resumes from verified completed parts. The digest of the completed MP4 is the final check available to an editor with an independent reference.

Each job is bounded to 4 GiB of accepted input, 4 GiB of output, 4 hours of footage, 16,384 total parts, 8 concurrent part jobs, 2 MiB per manifest and 8 MiB of text captions. Inspection times out after 120 seconds and acquisition after two hours. Allow disk space for cached data, assembled tracks and output. The caller manages retention across revisions.

## Reproduce transport tests

Build the test binary separately. It rewrites allowed HTTPS requests to the loopback fixture and refuses any remote transport without that fixture. The production executable has no loopback switch.

```sh
cargo test --locked -p pawket-core
cargo build --locked -p pawket-core --bin pawket-episode --features bench-fixtures
python3 benchmarks/episode.py --fixture-binary target/debug/pawket-episode --rounds 3 --hd
```

The harness verifies decoded frame count, duration, audio test frequencies, subtitle timing, output digests and cache repair. It simulates a failed segment, a lying range server, a corrupted range response, protected media, denied requests and foreign origins. It checks that a refused job does not publish a destination.

The following measurements used an 8-core Apple M3 with 16 GB, a release build with LTO disabled, and FFmpeg 9.0.2. Each timing column is a separate run. Each value is the median of three fresh-cache acquisitions of generated four-second 1920×1080 footage at 24 fps, including verification. The separate initial inspection request, fixture generation and Python assertions are excluded.

| Local input | First run | Repeat run |
| --- | ---: | ---: |
| H.264/AAC MP4, two audio and caption choices | 383 ms | 376 ms |
| HLS fMP4, separate audio and WebVTT | 467 ms | 632 ms |
| HLS, byte ranges | 354 ms | 332 ms |
| HLS, transport streams | 370 ms | 350 ms |
| DASH, separate audio and WebVTT | 445 ms | 503 ms |
| AV1/Opus WebM to H.264/AAC via VideoToolbox | 1,209 ms | 982 ms |
| HEVC/AAC to H.264/AAC via VideoToolbox | 1,259 ms | 963 ms |

The expanded test suite passed 106 requests. The loopback transport test observed six simultaneous responses and resumed with four of thirteen parts cached. These short generated samples do not measure Internet bandwidth, real episode quality, thermal behavior over a season or M4 performance.
