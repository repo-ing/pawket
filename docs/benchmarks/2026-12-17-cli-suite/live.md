**live** run, 2026-12-17. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.6 (before: pawket 0.3.6), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0. Jobs: median of 3 runs after 1 warm-up round(s), tools interleaved; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.1 MiB | 129.8 MiB | – | **14.3× smaller** |
| Start: `--version` | 2.3 ms ± 1.2 ms | 2.0 ms ± 0.1 ms | 204.2 ms ± 1.5 ms | – | **103.4× faster** |
| Start: `--help` | 2.0 ms ± 0.1 ms | 2.1 ms ± 0.2 ms | 207.4 ms ± 2.5 ms | – | **100.4× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.1 MiB | 61.2 MiB | – | **19.9× less** |
| Look up a YouTube video | 733.4 ms | 759.2 ms | 2.86 s | – | **3.8× faster** |
| Look up a 1080p MP4 file | 319.9 ms | 222.1 ms | 743.0 ms | – | **3.3× faster** |
| YouTube to MP3 128 kbps (2:30) | 5.32 s | 4.45 s | 4.54 s | 14.53 s | tie (1.02×) |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | – | 2.98 s | 4.39 s | 14.56 s | **1.48× faster** |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 4.96 s | 4.31 s | 4.19 s | 15.84 s | tie (0.97×) |
| 1080p MP4 file (0:52, 14 MiB) | 818.3 ms | 821.2 ms | 1.35 s | 1.59 s | **1.64× faster** |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a YouTube video | 18.0 MiB | 383.2 MiB | under 10 ms | 1.60 s |
| Look up a 1080p MP4 file | 12.3 MiB | 81.0 MiB | under 10 ms | 510.0 ms |
| YouTube to MP3 128 kbps (2:30) | 381.2 MiB | 360.6 MiB | 3.48 s | 3.41 s |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 41.4 MiB | 380.2 MiB | 1.55 s | 3.48 s |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 376.1 MiB | 382.5 MiB | 1.82 s | 1.74 s |
| 1080p MP4 file (0:52, 14 MiB) | 14.9 MiB | 93.7 MiB | 30.0 ms | 530.0 ms |
