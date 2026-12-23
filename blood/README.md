# Pawket in Blood

An experiment: Pawket 0.5.0 (Rust) rewritten in [Blood](https://github.com/anomalyco/blood) 0.0.19.
The Rust version is still the one people should download.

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

## Next to Rust, on an M3 Air

| | Blood | Rust 0.5.0 |
|---|---|---|
| Program size | 5.5 MB | 11.4 MB |
| Start-up | 1.5 ms | 2.0 ms |
| Save a 30 MB MP4 | 0.81 s | 0.85 s |
| Save an HLS stream (372 MB fetched) | 7.2 s | 6.9 s |
| Memory while saving 30 MB | 15 MB | 18 MB |
| Web server when idle | 13.7 MB | 5.6 MB |

Downloads are a tie: the network decides.

## Known limits

- HTTPS is Blood's own code. It hasn't been audited, and Blood says not to use it in production.
- TLS 1.3 and IPv4 only. Older sites that need TLS 1.2 don't open.
- Two certificate authorities are left out: TUBITAK (limited to .tr names) and e-Szigno 2023 (P-521 key).
- Not tried: transcribing with a real Whisper model, signed-in sites, the Chrome extension, the folder
  picker, saving to exFAT disks, and a system proxy for streams.
