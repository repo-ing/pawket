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

For a file you are authorized to edit, replace the paths below. The parent directory of `out` must already exist. Pawket locks the destination during transfer. On macOS, it publishes the verified movie and captions together with one exclusive directory rename.

```sh
printf '%s\n' '{"action":"inspect","authorized":true,"source":"/absolute/path/episode.mkv"}' | target/release/pawket-episode
printf '%s\n' '{"action":"acquire","authorized":true,"source":"/absolute/path/episode.mkv","audio":"ja","subtitle":"en","out":"/absolute/path/edit-01","cache":"/absolute/path/episode-cache"}' | target/release/pawket-episode
```

Omit `audio` to choose the default or first available audio track. Omit `subtitle` to skip captions. A requested language must match. Common two- and three-letter language codes and regional variants are matched, preferring exact matches. `und` means unspecified. Text captions become a separate WebVTT. No OCR or burned-in subtitle replacement is performed.

For a local movie, `tracks.embedded` lists each audio and subtitle stream in probe order with its absolute index, kind, language and codec. Pick `"subtitle":"stream-2"` to choose the subtitle with index 2, even when several tracks share a language or have no label. The same syntax works for audio. A stream number refers to the full file, including video. Check the kind before selecting it. Remote sources and manifests accept language selection only.

Some MP4 text tracks include entries with no display time. Pawket omits those entries from the derived WebVTT and reports the count in `stats.zeroLengthCues`. It preserves the source, all positive durations and overlapping cues. Reversed timestamps and tracks with no remaining cues fail verification.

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

Acquisition adds `movie`, `bytes`, `sha256`, optional `subtitles`, and `stats`. Paths are absolute. The editor can open `movie.mp4` and associate `subtitles.vtt` directly. The MP4 contains one H.264 4:2:0 video and AAC audio when present. The acquisition receipt includes `selectedAudio` for the selected track, including a default selection. The value `und` means the language is unspecified. A known three-letter language code also follows the MP4 track. A manifest declaration may label an untagged rendition. A conflicting embedded language causes selection to fail. Compatible streams copy through. When encoding video, macOS tries VideoToolbox and falls back to libx264 if unavailable. AAC-compatible input is preserved. Opus is converted to AAC. Pawket fully decodes the result and verifies the optional digest before publication. For VOD, it compares the picture and separately declared audio durations against their own manifest tracks. Their lengths may differ by up to 250 ms or 10% of the run time, whichever is smaller. Separate output tracks must start within 100 ms of each other.

`stats` reports `parts`, `cacheHits`, `cachedBytes`, `transferredBytes`, `resumed`, `peakParallel`, `transportMs`, `conversionMs`, `verifyMs`, `elapsedMs`, `videoMode`, `audioMode` and `fallback`. Bytes count accepted media objects, excluding protocol overhead and discarded attempts. Parallelism counts active part jobs, including local reads and cache checks. A fallback can be a compatible rendition, a single-stream retry after a range refusal, or a software encoder retry.

| Code | Caller action |
| --- | --- |
| `offer_required` | Ask for an explicit authorized media file or VOD manifest. |
| `permission`, `blocked`, `restricted`, `protected` | Stop. Do not substitute a different host or extraction method. |
| `changed` | Inspect again and review the new source revision. |
| `selection` | Pick an available track or resolution. |
| `network`, `timeout`, `busy`, `cancelled` | Retry later with the same destination, revision and cache. |
| `timing` | Choose continuous tracks on a common clock. An unsupported offset, a gap or a mismatched length prevents import. |
| `integrity`, `range_ignored` | Check the source and expected digest. No output was approved. |
| `exists`, `storage` | Choose a new destination or check disk space and permissions. |
| `invalid`, `live`, `unsupported`, `limit`, `codec` | Check the request, VOD profile and local codec tools. |

## Provider scope

The library adapter confines manifest resources to regular files under the selected manifest's canonical directory. HTTPS adapters accept explicit video or manifest paths on one origin. Public DNS addresses are validated and pinned. Redirects, proxy settings, cookies, credentials, queries, fragments, percent escapes in remote paths, private addresses and nested cross-origin requests are rejected. FFmpeg and ffprobe receive open file descriptors with explicit demuxers. They cannot follow manifest URLs.

The Anime Nexus adapter accepts explicit, authorized public media offers on `anime.nexus` through these same rules. A `/watch/` URL is a page. It returns `offer_required` before a request. An explicit public file link under `/download/` or `/downloads/` may omit a file extension. Pawket chooses a fixed demuxer from a single video Content-Type, checks the returned container and rejects HTML or ambiguous headers. No catalog API, logged-in session or provider-specific download endpoint is assumed. The test server exercises the adapter offline. Whether a particular site publishes a compatible offer remains unverified.

| Input | Supported profile |
| --- | --- |
| Direct | MP4, M4V, MOV, MKV, WebM and MPEG-TS. Remote files need a matching video MIME type and length. |
| HLS | Complete VOD playlists with ENDLIST, master and audio/subtitle groups, byte ranges, MPEG-TS, fragmented MP4, AAC and WebVTT. Compatible TS and fragmented MP4 clock resets use Pawket’s native timestamp repair. |
| DASH | Static single-period MPD, nested BaseURL, SegmentList, SegmentTemplate, SegmentTimeline, Number/Time substitutions and bounded repeats. No SegmentBase index walk, dynamic presentation, external XML references or multi-period clock reset. |
| Protection | No license, key, extraction or decryption path. Reject protected manifests and recognized MP4, Matroska and MPEG-TS protection markers. A late protection finding rolls back parts written by the job. |

For HLS discontinuities the video clock leads. Separate audio must declare the same runs. Each MPEG-TS packet identifier receives a constant continuity-counter offset for the run. A gap within that run remains visible to the decoder. A changed MP4 initialization must describe the same tracks. The repair path buffers a single segment of at most 16 MiB. Incompatible track changes, missing audio runs, more than 128 resets, and subtitle selection across a reset fail closed.

Use a separate cache directory owned by the editor. Source revisions bind the URL or path to the top-level manifest, local file digest, or remote file headers including total size and validators. A revision alone does not certify every referenced byte. Segments are hashed and saved with atomic cache records. A hit requires a fresh digest and a matching local file stamp or a revalidated strong ETag. Range downloads require a strong remote ETag and matching Content-Range. A large direct file can resume in 8 MiB parts when the server offers byte ranges. A server without validators requires a fresh body on subsequent requests. An interrupted job with a persistent cache resumes from verified completed parts. The digest of the completed MP4 is the final check available to an editor with an independent reference.

Without a persistent cache, Pawket copies completed media segments into the assembled track in source order, verifies each digest again during assembly and releases each temporary part. At most eight unassembled media parts are pending. Text has its own 8 MiB aggregate limit. Persistent mode keeps completed objects for retry. The output and assembled tracks still require disk space.

SIGINT, SIGTERM and SIGHUP cancel a Unix CLI job and close its staged files. A hard kill can leave a private workspace. Retrying the same destination checks its owner marker and takes the released OS lock before reclaiming that workspace. A live owner returns `busy`. Another process cannot publish over a directory that appeared while a job was running. A persistent cache has its own revision lock. Interrupted records are validated before reuse.

Each job is bounded to 4 GiB of accepted input, 4 GiB of output, 4 hours of footage, 16,384 total parts, 8 concurrent part jobs, 2 MiB per manifest and 8 MiB of text captions. Inspection times out after 120 seconds and acquisition after two hours. Allow disk space for cached data, assembled tracks and output. The caller manages retention across revisions.

## Reproduce transport tests

Build the test binary separately. It rewrites allowed HTTPS requests to the loopback fixture and refuses any remote transport without that fixture. The production executable has no loopback switch.

```sh
cargo test --locked -p pawket-core
cargo build --locked -p pawket-core --bin pawket-episode --features bench-fixtures
python3 benchmarks/episode.py --fixture-binary target/debug/pawket-episode --rounds 3 --hd
python3 benchmarks/episode_recovery.py
```

The harness verifies decoded frame count, duration, audio test frequencies, subtitle timing, output digests and cache repair. A complete video paired with a truncated audio rendition or a disjoint DASH clock must be refused. DASH timelines start at their declared presentation offset and must be contiguous. The single period starts at zero. Explicit starts that would require inserting silence or trimming a track are unsupported. It compares the decoded frame hashes of both halves of TS and fragmented MP4 presentations with a repeated two-second source after a clock reset. It checks a separate audio rendition against the video timeline and a single-file DASH SegmentList with byte ranges. It simulates a failed segment, a lying range server, a corrupted range response, protected media, denied requests and foreign origins. It checks that a refused job does not publish a destination.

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

These paired timing runs preceded the spool and discontinuity changes. The earlier three-round suite passed 106 requests. The final single-round 1080p verification passed 85 requests, including the additional reset and single-file DASH cases. Its loopback transport test observed six concurrent responses and resumed with four of thirteen parts cached.

### Cancellation and resource checks

The recovery harness generates a 24-minute, 160×90 HLS presentation at 24 fps. It suspends one acquisition, confirms competing writers cannot claim its destination or persistent cache, then requests cancellation. It force-kills a retry during assembly and checks that the next attempt reclaims only its own working area. Finally it checks all 34,560 frames, duration, and the SHA-256 against a second acquisition with no persistent cache.

Two runs processed 145 objects totaling about 19.2 MB each. The retries reused eight and seven completed parts, respectively. Both transient jobs showed a sampled peak of three completed parts awaiting assembly. The two transient acquisitions took 2.32 s and 4.91 s, with `wait4` reporting 21.20 MiB and 22.42 MiB maximum RSS for the observed job. The sampler checks pending parts every 5 ms and can miss short peaks. Process high-water marks do not establish aggregate simultaneous usage of all codec processes.

These generated samples do not measure Internet bandwidth, sustained 1080p episode performance, real episode quality, thermal behavior over a season or M4 performance.
