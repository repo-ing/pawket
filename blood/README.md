# Pawket in Blood

An experiment: Pawket 0.5.0 (Rust) rewritten in [Blood](https://github.com/anomalyco/blood) 0.0.19.
It's the version for Macs with an M chip on macOS 15 or newer. Everyone else gets the Rust one.

## Blood next to Rust

Pawket 0.5.0 in both, on an M3 MacBook Air, 2026-12-23. Bold where the gap is clear.

| | Blood | Rust |
|---|---|---|
| Program size | **5.3 MB** | 11.4 MB |
| Start-up | **1.6 ms** | 2.1 ms |
| Look up a direct link | 0.06 s | 0.05 s |
| Look up an X post | 0.12 s | 0.12 s |
| Save a 10 MB MP4 | 0.39 s | 0.37 s |
| Save a 30 MB MP4 | 0.63 s | 0.60 s |
| Save an HLS stream (372 MB fetched) | **4.5 s** | 5.0 s |
| HLS stream with separate sound (598 MB) | **8.4 s** | 9.7 s |
| HLS stream to MP3 | **3.5 s** | 3.8 s |
| Memory, saving a 30 MB MP4 | **15 MB** | 19 MB |
| Memory, saving an HLS stream | 125 MB | 142 MB |
| Memory, web server when idle | 10 MB | **3 MB** |

Medians, with the two taking turns: 300 starts, 11 runs of each link, 16 of the first stream and 12 of the
other two in random order, 4 idle servers. Treat the rows without bold as ties. Idle memory is what macOS
calls the physical footprint, the rest are peaks. YouTube goes through yt-dlp in both, so it isn't listed.

How clear the stream rows are, in order: Blood was quicker in 12 of 16 rounds, 10 of 12 and 12 of 12, by
0.3 to 1.0 s, 0.5 to 1.7 s and 0.2 to 0.4 s on average (95% ranges). A second session of 9 rounds gave
4.2 s against 4.6 s for the first. Most of the first row's lead comes from starting with 16 connections
where Rust starts with 8 and works up, which Rust could do too. On a Linux cloud machine the same stream
took 6.2 s against 5.8 s, with single runs from 5 to 19 s, so nothing is claimed there.

What made the first Blood version slow (6.5 s) was how it was written, not the language:

- It waited for the whole download before starting FFmpeg. FFmpeg now runs beside the download.
- One task handed out pieces, wrote them down and flushed the disk, so each waited for the others. Those
  are now three tasks.
- It noted its progress with `Fs.write`, which is a safe write: it flushes the file and its folder. Each
  note cost three flushes, and now costs one.
- It checked FFmpeg's empty output each time the pipe to it was full, and copied every piece once more
  than needed.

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
| Tests | 451 of 451 | 451 of 451 |
| Pawket's security script | 34 of 34 | 34 of 34 |
| Pawket's MCP script | 31 of 31 | 31 of 31 |
| Pawket's live site script | 25 of 25 | 24 of 25 (TikTok; the Rust version fails there too) |

Linux ARM builds but hasn't been run. Intel Mac doesn't build: Blood's compiler makes code the Apple
assembler refuses. Windows compiles but needs Microsoft's libraries to link, and hasn't been run.

## Known limits

- HTTPS is Blood's own code. It hasn't been audited, and Blood says not to use it in production.
- TLS 1.3 and IPv4 only. With yt-dlp installed, sites that need TLS 1.2 (Streamable, some podcast hosts)
  open through it. Without it they don't open, and in the Rust version they do.
- macOS 15 or newer: Blood builds nothing for earlier versions.
- Two certificate authorities are left out: TUBITAK (limited to .tr names) and e-Szigno 2023 (P-521 key).
- Not tried: transcribing with a real Whisper model, signed-in sites, the Chrome extension, the folder
  picker, saving to exFAT disks, and a system proxy for streams.
