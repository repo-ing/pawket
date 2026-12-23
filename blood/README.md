# Pawket in Blood

An experiment: Pawket 0.5.0 (Rust) rewritten in [Blood](https://github.com/anomalyco/blood) 0.0.19.
The Rust version is still the one people should download.

## Blood next to Rust

Pawket 0.5.0 in both, on an M3 MacBook Air, 2026-12-23. Bold where the gap is clear.

| | Blood | Rust |
|---|---|---|
| Program size | **5.2 MB** | 11.4 MB |
| Start-up | **1.7 ms** | 2.2 ms |
| Look up a direct link | 0.05 s | 0.06 s |
| Look up an X post | 0.13 s | 0.12 s |
| Save a 10 MB MP4 | 0.40 s | 0.35 s |
| Save a 30 MB MP4 | 0.70 s | 0.82 s |
| Save an HLS stream (372 MB fetched) | 5.1 s | **4.8 s** |
| HLS stream with separate sound (598 MB) | 11.2 s | 11.9 s |
| HLS stream to MP3 | 4.0 s | 3.9 s |
| Memory, saving a 30 MB MP4 | **15 MB** | 22 MB |
| Memory, saving an HLS stream | 118 MB | 114 MB |
| Memory, web server when idle | 10 MB | **3 MB** |

Medians, with the two taking turns: 300 starts, 36 X look-ups, 11 runs of the other links, 25 of the first
stream over three sessions (Rust ahead in each), 4 and 5 of the other two, 4 idle servers. Treat the rows
without bold as ties: their gaps are no bigger than the spread between rounds. Idle memory is what macOS
calls the physical footprint, the rest are peaks. YouTube goes through yt-dlp in both, so it isn't listed.

The first Blood version took 6.5 s for the HLS stream. It waited for the whole download before starting
FFmpeg, and gave new pieces to connections that weren't open yet. FFmpeg now runs beside the download, and
open connections get the next piece first.

## Build

```sh
export PATH="$HOME/.blood/bin:$PATH"
blood pkg fetch          # first time on a new machine
blood check
blood test
blood build --lto=full -o .blood/pawket
```

After changing `../web/`, run `python3 make_web_files.py`. `make_roots.py` rebuilds the list of trusted
certificate authorities from the `webpki-roots` crate.

## What works

Every command: `inspect`, `get`, `ingest`, `serve` (web page and API), `mcp` and `capabilities`.
Rust and Blood read the same stream resume files.

| Check (2026-12-23) | Mac, Apple chip | Linux x64 |
|---|---|---|
| Tests | 448 of 448 | 448 of 448 |
| Pawket's security script | 34 of 34 | 34 of 34 |
| Pawket's MCP script | 31 of 31 | 31 of 31 |
| Pawket's live site script | 25 of 25 | 24 of 25 (TikTok; the Rust version fails there too) |

The Linux live site run is from the build before streams were joined while downloading.

Linux ARM builds but hasn't been run. Intel Mac doesn't build: Blood's compiler makes code the Apple
assembler refuses. Windows compiles but needs Microsoft's libraries to link, and hasn't been run.

## Known limits

- HTTPS is Blood's own code. It hasn't been audited, and Blood says not to use it in production.
- TLS 1.3 and IPv4 only. Older sites that need TLS 1.2 don't open.
- Two certificate authorities are left out: TUBITAK (limited to .tr names) and e-Szigno 2023 (P-521 key).
- Not tried: transcribing with a real Whisper model, signed-in sites, the Chrome extension, the folder
  picker, saving to exFAT disks, and a system proxy for streams.
