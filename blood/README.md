# Pawket in Blood

An experiment: Pawket 0.5.0 (Rust) rewritten in [Blood](https://github.com/anomalyco/blood) 0.0.19.
The Rust version is still the one people should download.

## Blood next to Rust

Pawket 0.5.0 in both, on an M3 MacBook Air, 2026-12-23. Bold where the gap is clear.

| | Blood | Rust |
|---|---|---|
| Program size | **5.5 MB** | 11.4 MB |
| Start-up | **1.6 ms** | 2.0 ms |
| Look up a direct link | 0.05 s | 0.05 s |
| Look up an X post | 0.15 s | 0.11 s |
| Save a 10 MB MP4 | 0.38 s | 0.46 s |
| Save a 30 MB MP4 | 0.71 s | 1.04 s |
| Save an HLS stream (372 MB fetched) | 6.5 s | **5.7 s** |
| HLS stream to MP3 | 4.3 s | 4.1 s |
| Memory, saving a 30 MB MP4 | **16 MB** | 22 MB |
| Memory, saving an HLS stream | 136 MB | **118 MB** |
| Web server when idle | 5 MB, once 14 MB | 6 MB |

Medians, with the two taking turns: 300 starts, 11 to 15 runs of each link, 5 of each stream, 3 idle
servers. Count the MP4 saves as a tie: in two earlier rounds the 30 MB one was 0.75 and 0.81 s in Blood,
0.71 and 0.85 s in Rust. YouTube goes through yt-dlp in both, so it isn't listed.

## Build

```sh
export PATH="$HOME/.blood/bin:$PATH"
blood pkg fetch          # first time on a new machine
blood check
blood test
blood build -o .blood/pawket
```

After changing `../web/`, run `python3 make_web_files.py`. `make_roots.py` rebuilds the list of trusted
certificate authorities from the `webpki-roots` crate.

## What works

Every command: `inspect`, `get`, `ingest`, `serve` (web page and API), `mcp` and `capabilities`.
Rust and Blood read the same stream resume files.

| Check (2026-12-23) | Mac, Apple chip | Linux x64 |
|---|---|---|
| Tests | 446 of 446 | 446 of 446 |
| Pawket's security script | 34 of 34 | 34 of 34 |
| Pawket's MCP script | 31 of 31 | 31 of 31 |
| Pawket's live site script | 25 of 25 | 24 of 25 (TikTok; the Rust version fails there too) |

Linux ARM builds but hasn't been run. Intel Mac doesn't build: Blood's compiler makes code the Apple
assembler refuses. Windows compiles but needs Microsoft's libraries to link, and hasn't been run.

## Known limits

- HTTPS is Blood's own code. It hasn't been audited, and Blood says not to use it in production.
- TLS 1.3 and IPv4 only. Older sites that need TLS 1.2 don't open.
- Two certificate authorities are left out: TUBITAK (limited to .tr names) and e-Szigno 2023 (P-521 key).
- Not tried: transcribing with a real Whisper model, signed-in sites, the Chrome extension, the folder
  picker, saving to exFAT disks, and a system proxy for streams.
