**live** run, 2026-12-22. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 27.3. pawket 0.3.8 (before: pawket 0.3.8), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2. Jobs: median (fastest–slowest) of 5 runs after 1 warm-up round(s), tools interleaved, unless the every-tool table shows fewer; startup: hyperfine, 5 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 10.0 MiB | 10.4 MiB | 129.8 MiB | **12.5× smaller** |
| Start: `--version` | 2.4 ms ± 0.1 ms | 2.4 ms ± 0.1 ms | 212.0 ms ± 21.7 ms | **88.3× faster** |
| Start: `--help` | 2.0 ms ± 0.0 ms | 2.1 ms ± 0.0 ms | 202.6 ms ± 1.8 ms | **96.8× faster** |
| Peak memory: `--version` | 3.2 MiB | 3.2 MiB | 60.5 MiB | **19.0× less** |
| SoundCloud track to MP3 128 kbps (3:01) | 2.78 s (2.72 s–3.27 s) | 2.45 s (2.41 s–2.46 s) | 3.32 s (3.08 s–3.53 s) | **1.36× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| SoundCloud track to MP3 128 kbps (3:01) | 18.6 MiB | 79.8 MiB | 1.45 s | 2.19 s |

Machine load (1-minute average) 5.56 at the start and 3.92 at the end; free disk 22.7 GiB and 22.7 GiB.
