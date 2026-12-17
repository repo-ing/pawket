<p align="center"><img src="assets/brand/pawket-logo-320.png" width="120" alt="Pawket cat"></p>

# Pawket

**put it in ur pawket.**

[![CI](https://github.com/repo-ing/pawket/actions/workflows/ci.yml/badge.svg)](https://github.com/repo-ing/pawket/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/repo-ing/pawket)](https://github.com/repo-ing/pawket/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/repo-ing/pawket/total)](https://github.com/repo-ing/pawket/releases)
[![License: MIT](https://img.shields.io/github/license/repo-ing/pawket)](LICENSE)

Paste a link, get the file: MP3, MP4 up to 1080p and beyond, WAV or FLAC, saved on your own computer. Pawket is one 9 MiB program that starts in 2 ms. It's a local web app, a command line, a Chrome extension, an MCP server for AI agents and an HTTP API. It reads direct files, web pages and X posts by itself, and runs [yt-dlp](https://github.com/yt-dlp/yt-dlp) for YouTube and the other sites yt-dlp supports. Every connection, yt-dlp's included, can reach only public HTTPS addresses.

**[Download for Windows](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-Setup.exe)** · **[Download for Apple silicon Mac](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-for-Mac.zip)** · [All downloads](https://github.com/repo-ing/pawket/releases/latest)

[Get Pawket for iPhone](https://repo-ing.github.io/pawket/iphone/) to save supported video links on the phone using a-Shell mini and the SW-DLT share shortcut.

## Install

**macOS and Linux** (Apple silicon and Intel Macs, x64 and ARM64 Linux):

```sh
curl -fsSL https://raw.githubusercontent.com/repo-ing/pawket/main/install.sh | sh
```

**Windows** (PowerShell):

```powershell
irm https://raw.githubusercontent.com/repo-ing/pawket/main/install.ps1 | iex
```

**Homebrew** or **Scoop**, which also install FFmpeg and yt-dlp:

```sh
brew install repo-ing/tap/pawket
scoop install https://raw.githubusercontent.com/repo-ing/pawket/main/scoop/pawket.json
```

The two installers fetch the latest release for your system and check it against the release's `SHA256SUMS` before installing anything. `install.sh` installs into `~/.local/share/pawket` and links `pawket` into `~/.local/bin`. `install.ps1` installs into `%LOCALAPPDATA%\Programs\pawket-cli` and adds that folder to your PATH. If `~/.local/bin` isn't on your PATH, `install.sh` prints the line that adds it. Run either one again to update.

For YouTube, TikTok, SoundCloud, playlists and audio conversion, Pawket also needs FFmpeg and yt-dlp, and it finds them by itself. Homebrew and Scoop install them for you; otherwise:

| | |
| --- | --- |
| macOS | `brew install ffmpeg yt-dlp deno` |
| Windows | `winget install Gyan.FFmpeg yt-dlp.yt-dlp DenoLand.Deno` |
| Linux | FFmpeg from your package manager, plus `pipx install yt-dlp` |

`PAWKET_INSTALL_DIR` chooses another install folder for either installer, and `PAWKET_BIN_DIR` another link folder for `install.sh`. `install.sh` keeps your files in an existing install and refuses to replace another program named `pawket`. `PAWKET_ZIP` installs a trusted release ZIP you already downloaded.

## Quick start

```sh
pawket get "https://www.youtube.com/watch?v=SkVqJ1SGeL0" --format mp3           # MP3
pawket get "https://www.youtube.com/watch?v=SkVqJ1SGeL0" --format ytdlp-1080p   # 1080p MP4
pawket serve --open                                                             # the web app
```

Files go to `./downloads` (`--output` changes it). `pawket inspect URL` lists every format a link offers. Pass an ID from that list to `--format`. See the [command-line guide](docs/GUIDE.md#cli).

## Download Pawket

| Your computer | Download | Open it |
| --- | --- | --- |
| **Windows 10 or 11** (64-bit Intel or AMD) | **[Download for Windows](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-Setup.exe)** | Double-click **Pawket-Setup.exe** and choose **Finish**. Next time, open **Pawket** from Start. |
| **Mac with an M1 or newer chip** (macOS 14+) | **[Download for Mac](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-for-Mac.zip)** | Unzip the download, move **Pawket.app** to **Applications**, then open it. |
| **Intel Mac or Linux** | [Other downloads](https://github.com/repo-ing/pawket/releases/latest) | Extract the ZIP and follow **START.md** inside. |

The Windows installer and Apple silicon Mac app include the media tools. Pawket opens in your web browser. On Windows, leave the Pawket window running while you download.

The first time you open Pawket, your computer will probably warn you about it. [Here's how to open it anyway](#if-your-computer-warns-you).

### If your computer warns you

Pawket isn't signed by a registered developer yet, so macOS and Windows can't tell who made it, and they ask you before opening it. You only need to do this once for each download, including updates. Pawket is open source, and every release lists its files' checksums in `SHA256SUMS`.

**Mac.** macOS says **"Pawket.app" Not Opened** and offers only **Move to Trash** or **Done**.

1. Click **Done**.
2. Open **System Settings**, choose **Privacy & Security**, and scroll down to **Security**.
3. Next to **"Pawket.app" was blocked to protect your Mac**, click **Open Anyway**. This button stays for about an hour after you tried to open Pawket.
4. Click **Open Anyway** again, then enter your Mac password or use Touch ID.

On an Intel Mac, the same thing happens with **Start Pawket.command**, and then once more with **pawket** the first time it starts. Follow the same steps for each one. The [command-line install](#install) avoids these warnings.

**Windows.**

1. If your browser says **Pawket-Setup.exe isn't commonly downloaded**, choose **Keep**. In Edge, choose **⋯** → **Keep** → **Show more** → **Keep anyway**.
2. When **Windows protected your PC** appears, click **More info**, then **Run anyway**.

If Windows 11 says **Smart App Control** blocked Pawket, there is no option to run it anyway. Pawket won't run on that PC until it is signed.

## Benchmarks

Each command is timed from a fresh start: a new process, as you'd type it, on the same media for each tool. Every saved file is checked with ffprobe. These are medians, measured on December 17, 2026 on a Mac15,13 (Apple M3, 8 cores, 16 GiB RAM) under macOS 26.5. Tools: Pawket 0.3.6 with the changes in [docs/BENCHMARK.md](docs/BENCHMARK.md), yt-dlp 2026.12.12 (the standalone macOS build), FFmpeg 9.0.2 and aria2 1.37.0. "Tie" means within 15%.

**Live:** public CC BY media from the Blender Foundation: [Caminandes 3](https://www.youtube.com/watch?v=SkVqJ1SGeL0) on YouTube and the Sintel trailer from Blender's server. 3 runs after a warm-up.

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 129.8 MiB | – | **14.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 204.2 ms ± 1.5 ms | – | **103.4× faster** |
| Start: `--help` | 2.1 ms ± 0.2 ms | 207.4 ms ± 2.5 ms | – | **100.4× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.2 MiB | – | **19.9× less** |
| Look up a YouTube video | 759.2 ms | 2.86 s | – | **3.8× faster** |
| Look up a 1080p MP4 file | 222.1 ms | 743.0 ms | – | **3.3× faster** |
| YouTube to MP3 128 kbps (2:30) | 4.45 s | 4.54 s | 14.53 s | tie (1.02×) |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 2.98 s | 4.39 s | 14.56 s | **1.48× faster** |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 4.31 s | 4.19 s | 15.84 s | tie (0.97×) |
| 1080p MP4 file (0:52, 14 MiB) | 821.2 ms | 1.35 s | 1.59 s | **1.64× faster** |

**Offline:** a local server with generated media. 5 runs after a warm-up.

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk | 9.1 MiB | 129.8 MiB | – | **14.3× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 202.5 ms ± 1.5 ms | – | **99.4× faster** |
| Start: `--help` | 2.1 ms ± 0.2 ms | 206.2 ms ± 1.1 ms | – | **97.7× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.2 MiB | – | **19.8× less** |
| Look up a 1080p MP4 file | 6.4 ms | 476.4 ms | – | **74.4× faster** |
| Look up a 1080p HLS stream | 477.0 ms | 477.6 ms | – | tie (1.00×) |
| MP3 128 kbps from 5:00 of AAC | 1.39 s | 1.86 s | 1.91 s | **1.34× faster** |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 513.1 ms | 1.89 s | 1.92 s | **3.7× faster** |
| 1080p MP4 file (59 MiB) | 83.8 ms | 543.4 ms | 784.8 ms | **6.5× faster** |
| 1080p MP4 from HLS, video and audio joined | 878.4 ms | 903.4 ms | 1.06 s | tie (1.03×) |

When Pawket hands a whole job to yt-dlp (YouTube at a chosen quality, HLS streams), the two take the same time, because yt-dlp does the work either way. Pawket wins where it does the work itself: start-up, look-ups, direct files and its quick MP3. Run the benchmarks yourself on macOS or Linux:

```sh
python3 benchmarks/bench.py --local --build   # offline, needs FFmpeg and yt-dlp
python3 benchmarks/bench.py --live            # over the internet
```

[How the benchmarks work](benchmarks/README.md) · [Before-and-after results and raw data](docs/BENCHMARK.md). Pawket's web app has its own test, which starts timing with the app already open: [3.35 s from YouTube link to MP3 vs 8.36 s](docs/BENCHMARK.md#app-vs-yt-dlp-v036-result-december-17-2026) for yt-dlp, across 11 videos.

## Why Pawket?

| | Pawket | yt-dlp |
| --- | --- | --- |
| Program | One 9.1 MiB executable | 129.8 MiB standalone build (Python included), or a Python package |
| Start-up (`--version`) | 2.0 ms | 204 ms |
| Memory (`--version`) | 3.1 MiB | 61.2 MiB |
| Look up a YouTube video | 759 ms | 2.86 s |
| YouTube to MP3 | 2.98 s with `--format mp3` | 4.39 s |
| Ways to use it | Web app, command line, Chrome extension, MCP server, HTTP API | Command line, Python library |
| Sites | Direct files, web pages and X posts natively; everything yt-dlp supports through yt-dlp | Its own extractors for its supported sites |
| Where it connects | Public HTTPS addresses only, DNS pinned per connection, yt-dlp's traffic included | Wherever a link or page points |
| Keeping current | Keeps the yt-dlp it found up to date, checked against yt-dlp's `SHA2-256SUMS` | `yt-dlp -U` |

Figures from the live benchmark above. Pawket uses yt-dlp for most sites, so it complements yt-dlp: it adds a fast native path for direct media, an app and extension for people who don't use a terminal, and a guarded way to let agents save media.

## Update Pawket

Quit Pawket first. On Windows, run the latest **Pawket-Setup.exe**. On an Apple silicon Mac, unzip the latest **Pawket-for-Mac.zip**, drag **Pawket.app** into the same Applications folder as your current copy, and choose **Replace**. Open that copy to use the update. [Latest release and downloads](https://github.com/repo-ing/pawket/releases/latest)

If you used the command-line installer, quit Pawket and run it again with the same folder settings. It checks the new program before replacing the current copy and restores the previous install if the replacement fails. Your existing downloads, history and settings are preserved.

## Save your first file

1. Copy a public video link and paste it into Pawket.
2. Click **Save MP3** for audio. For video, click **Find media**, choose **Video**, then **Save**.
3. Click **Open folder** to find your file.

**Save original audio** keeps the source audio track in its existing format when available. [Installation guide](https://repo-ing.github.io/pawket/)

![Pawket finding a video and saving the selected format](docs/pawket-demo.gif)

## Common questions

**Where did my file go?** In Pawket, click **Open folder**. Files go to **Downloads/Pawket** by default. Click **Choose folder** once to change it. Choose a folder your cloud drive already syncs to see your saves on your other devices.

**Why did my computer show a security prompt?** These builds are unsigned on Windows and not notarized on Mac. Check that your download came from this repository’s [official releases](https://github.com/repo-ing/pawket/releases). On a Mac, see [Apple’s first-launch instructions](https://support.apple.com/en-us/102445).

**Which links work?** Pawket supports public videos, playlists, music and direct media links. Availability depends on the site and the post. Some posts require a login. DRM-protected videos and live streams are unsupported. [See supported sources and limits](docs/GUIDE.md#what-works).

## More ways to use Pawket

[Chrome extension](docs/GUIDE.md#chrome-extension) · [Command line](docs/GUIDE.md#cli) · [MCP for agents](docs/GUIDE.md#agent-mcp) · [HTTP API](docs/API.md) · [Build from source](docs/GUIDE.md#build-from-source)
