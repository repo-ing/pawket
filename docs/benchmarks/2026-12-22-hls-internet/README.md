# HLS over the internet, with equal requests: raw results, December 22, 2026

[The offline benchmark](../2026-12-22-hls-engine/) runs each tool with its own defaults against a local server, where Pawket opens more connections than the others. This test asks two fairer questions: does the lead hold over the internet, and does it hold when every tool may make only the same number of requests at once?

It mostly does, but it is much smaller: about 2× offline, and between a tie and 1.65× here.

## Results

Medians (fastest–slowest) of 5 runs, no warm-up, tools interleaved and taking turns to go first. All 70 timed runs worked, and on each stream every file had the same length, tracks, and video and audio packets.

| Stream | Requests at once | Pawket | vsd | N_m3u8DL-RE | Rounds Pawket won |
| --- | ---: | ---: | ---: | ---: | --- |
| Mux, 720p TS, 169 MiB | 8 | 3.12 s (2.85–3.30) | 3.53 s (3.31–4.15) | 4.13 s (3.49–4.66) | 5 of 5 against each |
| JW Player, 528p TS, AES-128, 31 MiB | 8 | 0.92 s (0.75–1.51) | 0.92 s (0.86–2.65) | 1.52 s (1.28–1.85) | 3 of 5 against vsd, 5 of 5 against N_m3u8DL-RE |
| Apple, 432p fMP4 in byte ranges, separate audio, 91 MiB | 8 | 2.91 s (2.69–3.34) | 4.29 s (3.65–4.49) | 4.28 s (3.57–5.65) | 5 of 5 against each |
| Mux, 720p TS, 169 MiB | 16 | 3.43 s (3.13–4.09) | 3.62 s (3.48–3.71) | 4.37 s (3.55–4.60) | 4 of 5 against each |

By this project's rule that anything within 15% is a tie, Pawket ties vsd on both Mux rows and on JW Player, and beats it on Apple. It beats N_m3u8DL-RE on all four.

N_m3u8DL-RE fetches the video first and the audio after it by default. With `-mt` it fetches both together, 4 requests each here. That suited Apple's stream better: 3.62 s (2.83–3.71), against 3.08 s (2.66–3.48) for Pawket in the same rounds, of which Pawket won 4 of 5.

Median memory on the Mux stream at 8 requests: Pawket 101.9 MiB, vsd 80.8 MiB, N_m3u8DL-RE 34.0 MiB.

## How equal it was

- **Pawket** adapts its requests as it runs, from 8 up to 16. It was pinned with [a patch](pinned-requests.patch) to commit `eab7a99` that caps every media request, second copies of slow pieces included. The Pawket people install isn't pinned.
- **vsd** ran with `-t`, **N_m3u8DL-RE** with `--thread-count`.
- **Requests were equal; connections weren't always.** Counted in one separate run at 8 requests ([connections.json](connections.json)): N_m3u8DL-RE opened 8 on each stream. Pawket had 9 open on Mux and JW Player and 10 on Apple, but the pin never lets more than 8 media requests run at once. vsd sent all its requests over 1 shared HTTP/2 connection on Mux and JW Player, and opened 8 on Apple.
- Every tool was told to take the same quality, so all fetched the same bytes.

## Limits

One Mac (Mac15,13, Apple M3, macOS 27.3), one home line of about 400 Mbit/s, three streams from large networks, one afternoon. The load average was between 1.6 and 2.7. Over the internet, differences within each other's ranges are noise. On a slower line the tools would likely be closer still, since the line would be more of the time.

Versions: vsd 0.5.0, N_m3u8DL-RE 0.6.0-beta, FFmpeg 9.0.2.

## Files

| File | What it holds |
| --- | --- |
| [requests-8.json](requests-8.json) | The three streams at 8 requests: 45 runs |
| [requests-16.json](requests-16.json) | Mux at 16 requests: 15 runs |
| [requests-8-parallel-tracks.json](requests-8-parallel-tracks.json) | Apple at 8 requests, Pawket and N_m3u8DL-RE with `-mt`: 10 runs |
| [connections.json](connections.json) | One run each, counting connections. Counting slows the tools, so its times don't count. |
| [pinned-requests.patch](pinned-requests.patch) | The test change that pins Pawket |

[`benchmarks/internet_hls.py`](../../../benchmarks/internet_hls.py) runs it again. These files were made by its first version, which ran the same commands.
