**local** run, 2026-12-17. Mac15,13, Apple M3, 8 cores, 16 GiB RAM, macOS 26.5. pawket 0.3.6 (before: pawket 0.3.6), yt-dlp 2026.12.12 (standalone build, Python included), ffmpeg version 9.0.2, aria2 version 1.37.0. Jobs: median of 5 runs after 1 warm-up round(s), tools interleaved; startup: hyperfine, 20 runs after 3 warm-ups (mean ± σ).

| Measurement | pawket before | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 9.1 MiB | 129.8 MiB | – | **14.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 2.0 ms ± 0.1 ms | 202.5 ms ± 1.5 ms | – | **99.4× faster** |
| Start: `--help` | 2.0 ms ± 0.1 ms | 2.1 ms ± 0.2 ms | 206.2 ms ± 1.1 ms | – | **97.7× faster** |
| Peak memory: `--version` | 3.1 MiB | 3.1 MiB | 61.2 MiB | – | **19.8× less** |
| Look up a 1080p MP4 file | 47.9 ms | 6.4 ms | 476.4 ms | – | **74.4× faster** |
| Look up a 1080p HLS stream | 520.6 ms | 477.0 ms | 477.6 ms | – | tie (1.00×) |
| MP3 128 kbps from 5:00 of AAC | 1.42 s | 1.39 s | 1.86 s | 1.91 s | **1.34× faster** |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | – | 513.1 ms | 1.89 s | 1.92 s | **3.7× faster** |
| 1080p MP4 file (59 MiB) | 155.4 ms | 83.8 ms | 543.4 ms | 784.8 ms | **6.5× faster** |
| 1080p MP4 from HLS, video and audio joined | 1.44 s | 878.4 ms | 903.4 ms | 1.06 s | tie (1.03×) |

Peak memory is the largest single process in each job (for Pawket, often the yt-dlp or FFmpeg it runs); CPU covers the whole process tree:

| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |
| --- | ---: | ---: | ---: | ---: |
| Look up a 1080p MP4 file | 5.3 MiB | 79.3 MiB | under 10 ms | 460.0 ms |
| Look up a 1080p HLS stream | 78.0 MiB | 79.3 MiB | 460.0 ms | 460.0 ms |
| MP3 128 kbps from 5:00 of AAC | 18.2 MiB | 81.7 MiB | 1.74 s | 2.16 s |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 44.4 MiB | 81.8 MiB | 2.18 s | 2.17 s |
| 1080p MP4 file (59 MiB) | 8.1 MiB | 92.5 MiB | 40.0 ms | 510.0 ms |
| 1080p MP4 from HLS, video and audio joined | 113.0 MiB | 102.0 MiB | 940.0 ms | 820.0 ms |
