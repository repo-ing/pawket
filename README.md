<p align="center"><img src="assets/brand/pawket-logo-320.png" width="120" alt="Pawket cat"></p>

# Pawket

**put it in ur pawket.**

[![CI](https://github.com/repo-ing/pawket/actions/workflows/ci.yml/badge.svg)](https://github.com/repo-ing/pawket/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/repo-ing/pawket)](https://github.com/repo-ing/pawket/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/repo-ing/pawket/total)](https://github.com/repo-ing/pawket/releases)
[![License: MIT](https://img.shields.io/github/license/repo-ing/pawket)](LICENSE)

Paste a link, get the file. Pawket saves videos, songs and pictures from YouTube, TikTok, X, SoundCloud and most web pages to your own computer. It's free, there's no account, and it runs on your computer.

**Start here:** [Get the app](#download-pawket) · [Use it in a terminal](#install) · [Give it to an AI agent](#for-ai-agents)

**[Download for Windows](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-Setup.exe)** · **[Download for Apple silicon Mac](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-for-Mac.zip)** · [All downloads](https://github.com/repo-ing/pawket/releases/latest)

**Next, in 0.7.0:** a simpler page, folders, captions, a new way to save on your phone, and an Android app. The old iPhone shortcut has shut down. [What’s coming](#coming-in-070)

## Download Pawket

| Your computer | Download | Open it |
| --- | --- | --- |
| **Windows 10 or 11** (64-bit Intel or AMD) | **[Download for Windows](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-Setup.exe)** | Double-click **Pawket-Setup.exe** and choose **Finish**. Next time, open **Pawket** from Start. |
| **Mac with an M1 or newer chip** (macOS 15+) | **[Download for Mac](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-for-Mac.zip)** | Unzip the download, move **Pawket.app** to **Applications**, then open it. |
| **Intel Mac or Linux** | [Other downloads](https://github.com/repo-ing/pawket/releases/latest) | Extract the ZIP and follow **START.md** inside. |

The Windows installer and Apple silicon Mac app include the media tools. Pawket opens in your web browser. On Windows, leave the Pawket window running while you download.

The first time you open Pawket, your computer will probably warn you about it. [Here's how to open it anyway](#if-your-computer-warns-you).

On a Mac with an M1 or newer chip and macOS 15 or newer, you get the Pawket written in [Blood](blood/README.md), at about half the size. Everyone else gets the Rust one. They work the same way, apart from a few [limits](blood/README.md#known-limits): for one, nobody has audited the code Blood uses for secure connections yet.

## Save your first file

1. Copy a public video link and paste it into Pawket.
2. Click **Save MP3** for audio. For video, click **Find**, then **Save**.
3. Click **Open** to find your file.

To keep the source audio track in its existing format, click **Find**, then choose **Audio** and **Original**. [Installation guide](https://repo-ing.github.io/pawket/)

![Pawket finding a video and saving the selected format](docs/pawket-demo.gif)

## If your computer warns you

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

## Install

For the terminal, and for AI agents. If you just want the app, [download it](#download-pawket) instead.

**Homebrew** (Mac and Linux) is the quickest, because it also installs what YouTube and MP3 need:

```sh
brew install repo-ing/tap/pawket
```

On Windows, **Scoop** does the same:

```powershell
scoop install https://raw.githubusercontent.com/repo-ing/pawket/main/scoop/pawket.json
```

**Without Homebrew or Scoop,** it takes two steps.

1\. Install Pawket.

**macOS and Linux** (Apple silicon and Intel Macs, x64 and ARM64 Linux):

```sh
curl -fsSL https://raw.githubusercontent.com/repo-ing/pawket/main/install.sh | sh
```

**Windows** (PowerShell):

```powershell
irm https://raw.githubusercontent.com/repo-ing/pawket/main/install.ps1 | iex
```

2\. Install FFmpeg and yt-dlp. YouTube, TikTok, playlists and MP3 need them, and Pawket finds them by itself.

| | |
| --- | --- |
| macOS | `brew install ffmpeg yt-dlp deno` ([get Homebrew](https://brew.sh)) |
| Windows | `winget install Gyan.FFmpeg yt-dlp.yt-dlp DenoLand.Deno` |
| Linux | FFmpeg from your package manager, plus `pipx install yt-dlp` |

<details><summary>What the installers do, and their options</summary>

The two installers fetch the latest release for your system and check it against the release's `SHA256SUMS` before installing anything. `install.sh` installs into `~/.local/share/pawket` and links `pawket` into `~/.local/bin`. `install.ps1` installs into `%LOCALAPPDATA%\Programs\pawket-cli` and adds that folder to your PATH. If `~/.local/bin` isn't on your PATH, `install.sh` prints the line that adds it. Run either one again to update.

`PAWKET_INSTALL_DIR` chooses another install folder for either installer, and `PAWKET_BIN_DIR` another link folder for `install.sh`. `install.sh` keeps your files in an existing install and refuses to replace another program named `pawket`. `PAWKET_ZIP` installs a trusted release ZIP you already downloaded.

</details>

## Quick start

```sh
pawket get "https://www.youtube.com/watch?v=SkVqJ1SGeL0" --format mp3           # MP3
pawket get "https://www.youtube.com/watch?v=SkVqJ1SGeL0" --format ytdlp-1080p   # 1080p MP4
pawket serve --open                                                             # the web app
```

Files go to `./downloads` (`--output` changes it). `pawket inspect URL` lists every format a link offers. Pass an ID from that list to `--format`. See the [command-line guide](docs/GUIDE.md#cli). If your terminal can't find `pawket`, open a new window, or run the `PATH` line the installer printed.

## For AI agents

Pawket is an MCP server, so an agent can save files, read transcripts and look at videos for you. It runs on your computer and needs no API key.

1\. [Install Pawket](#install). Homebrew or Scoop is best here, because an agent also needs FFmpeg and yt-dlp.

2\. Connect it. For **Claude Code** or **Codex**, run one of these:

```sh
claude mcp add --scope user pawket -- pawket mcp --output ~/Downloads/Pawket
codex mcp add pawket -- pawket mcp --output ~/Downloads/Pawket
```

For **Claude Desktop, Cursor and other apps**, add this to the app's MCP settings. `which pawket` prints the first path. Write out both paths in full, because `~` doesn't work here:

```json
{
  "mcpServers": {
    "pawket": {
      "command": "/opt/homebrew/bin/pawket",
      "args": ["mcp", "--output", "/Users/you/Downloads/Pawket"],
      "env": { "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin" }
    }
  }
}
```

The `env` line is for Macs: apps opened from the Dock don't know where Homebrew keeps FFmpeg and yt-dlp. Leave it out on Windows.

3\. Ask for something:

> Save the audio from these three links.
>
> What does this video say and show? https://www.youtube.com/watch?v=SkVqJ1SGeL0

**Set limits** by adding them after `mcp`: `--read-only`, `--allow-site youtube.com`, `--max-saves 20`. The agent can't change them, and it can only save into the folder you chose. [All the tools and limits](docs/GUIDE.md#agent-mcp)

**An agent with a terminal but no MCP** can run `pawket` itself. `inspect`, `get` and `ingest` print JSON:

```sh
pawket ingest "https://www.youtube.com/watch?v=SkVqJ1SGeL0" --output notes
```

`ingest` turns one link into text and pictures an agent can use: the captions in timed chunks, up to 12 key pictures, and a JSON file that ties them together. For a video without captions, [whisper.cpp](https://github.com/ggml-org/whisper.cpp) writes down the speech, if you've [set it up](docs/GUIDE.md#set-up-speech). Over MCP, it's the `pawket_ingest` tool.

It can't tell speakers apart, read text in pictures or handle live streams, and transcripts can contain mistakes. [How it works and what it can't do](docs/GUIDE.md#ingest-one-link-in-text-and-pictures-out)

## Common questions

**Where did my file go?** In Pawket, click **Open**. Files go to **Downloads/Pawket** by default. Click the folder’s name to change it. Choose a folder your cloud drive already syncs to see your saves on your other devices.

**It says YouTube links don’t work yet.** That means yt-dlp is missing. The Windows and Mac apps include it. If you installed Pawket another way, run the line for your computer in step 2 of [Install](#install), then start Pawket again.

**Why did my computer show a security prompt?** These builds are unsigned on Windows and not notarized on Mac. Check that your download came from this repository’s [official releases](https://github.com/repo-ing/pawket/releases). On a Mac, see [Apple’s first-launch instructions](https://support.apple.com/en-us/102445).

**Which links work?** Pawket supports public videos, playlists, music and direct media links. Availability depends on the site and the post. Some posts require a login. DRM-protected videos and live streams are unsupported. [See supported sources and limits](docs/GUIDE.md#what-works).

## Update Pawket

Quit Pawket first. On Windows, run the latest **Pawket-Setup.exe**. On an Apple silicon Mac, unzip the latest **Pawket-for-Mac.zip**, drag **Pawket.app** into the same Applications folder as your current copy, and choose **Replace**. Open that copy to use the update. [Latest release and downloads](https://github.com/repo-ing/pawket/releases/latest)

If you used the command-line installer, quit Pawket and run it again with the same folder settings. It checks the new program before replacing the current copy and restores the previous install if the replacement fails. Your existing downloads, history and settings are preserved.

## Coming in 0.7.0

This is in `main` now, but not in the downloads above, which are 0.6.0. To try it, [build it from source](docs/GUIDE.md#build-from-source).

- **A simpler page.** Paste a link and press **Save video** or **Save song**. When it’s done, press **Play** or **Show me**. It follows your computer’s light or dark setting and works with the keyboard alone.
- **Folders.** Save into a folder by name, or write it out: “save this playlist example.com/mix to my gym folder”. On a Mac or Windows PC, **Add to Apple Music** adds a folder’s songs to your library. [How folders work](docs/GUIDE.md#everyday-shortcuts)
- **On your phone.** Scan a code on your computer’s Pawket page, and your phone saves through the computer over your Wi-Fi. An iPhone can also get Pawket in its Share menu. Turn on **Always ready for my phone** and you can just leave the computer on. The phone’s page takes one step at a time, follows the iPhone’s text size, and speaks Spanish and Portuguese too. [How to set it up](docs/GUIDE.md#on-your-phone)
- **An Android app,** for saving with no computer at all: **Share**, **Pawket**, **Save video** or **Save song**. It works on Android 10 and 14 emulators, and still has to be tried on a real phone. [About the app](android/README.md)
- **Captions.** They go inside saved videos when the site has them. [Which ones](docs/GUIDE.md#captions-inside-videos)

## Why Pawket?

Pawket is one 10 MiB program that starts in 2 ms: a local web app, a command line, a Chrome extension, an MCP server for AI agents and an HTTP API. It reads direct files, web pages, X posts, HLS links and SoundCloud tracks by itself, and runs [yt-dlp](https://github.com/yt-dlp/yt-dlp) for YouTube and the other sites yt-dlp supports. Every connection, yt-dlp's included, can reach only public HTTPS addresses.

| | Pawket | yt-dlp |
| --- | --- | --- |
| Program | One 10.4 MiB executable | 129.8 MiB standalone build (Python included), or a Python package |
| Start-up (`--version`) | 2.0 ms | 200 ms |
| Memory (`--version`) | 3.1 MiB | 61.1 MiB |
| YouTube catalogue look-up | 669 ms: lists the choices, resolves no stream URL | 2.70 s for `-J`, which resolves every stream URL |
| YouTube to MP3 | 3.03 s with `--format mp3` | 4.41 s |
| HLS, 1080p with separate audio (local server) | 110 ms | 747 ms |
| Large direct files | Up to 8 connections when one is slow; resumes where it stopped | One connection, resumes; or aria2c with `--downloader aria2c` |
| Ways to use it | Web app, command line, Chrome extension, MCP server, HTTP API | Command line, Python library |
| Sites | Direct files, web pages, X posts, HLS links and SoundCloud tracks natively; everything yt-dlp supports through yt-dlp | Its own extractors for its supported sites |
| Where it connects | Public HTTPS addresses only, DNS pinned per connection, yt-dlp's traffic included | Wherever a link or page points |
| Keeping current | Keeps the yt-dlp it found up to date, checked against yt-dlp's `SHA2-256SUMS` | `yt-dlp -U` |

Figures from the [benchmarks](#benchmarks) below, live unless marked local. Pawket uses yt-dlp for most sites, so it complements yt-dlp: it adds a fast native path for direct media, an app and extension for people who don't use a terminal, and a guarded way to let agents save media.

## Benchmarks

Each command is timed from a fresh start: a new process, as you'd type it, on the same media for each tool. Every saved file is checked with ffprobe, and a plain file saved as it is must match the original's SHA-256. These are medians of 5 runs after a warm-up, with the tools interleaved, measured on December 18, 2026 on a Mac15,13 (Apple M3, 8 cores, 16 GiB RAM) under macOS 26.5. Pawket is the Rust version, built at commit cc74f58: 0.3.8 plus [parallel downloads of direct files](docs/BENCHMARK.md#native-downloads-december-18-2026). The other tools are yt-dlp 2026.12.12 (the standalone macOS build), FFmpeg 9.0.2, aria2 1.37.0, curl 8.7.1, lux 0.24.1, vsd 0.5.0 and N_m3u8DL-RE 0.6.0. "Tie" means within 15%. [Raw results](docs/benchmarks/2026-12-17-native-download/)

Rows marked † were measured on December 22, 2026 with [Pawket's own HLS engine](docs/BENCHMARK.md#hls-engine-december-22-2026) (commit c54e842), under macOS 27.3. For those rows, "pawket 0.3.8" is the build just before the engine. [Raw results](docs/benchmarks/2026-12-22-hls-engine/)

**Live:** public CC BY media from the Blender Foundation: [Caminandes 3](https://www.youtube.com/watch?v=SkVqJ1SGeL0) on YouTube and the Sintel trailer from Blender's server.

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk † | 10.4 MiB | 129.8 MiB | – | **12.5× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 199.7 ms ± 1.6 ms | – | **99.0× faster** |
| Start: `--help` | 2.0 ms ± 0.1 ms | 205.9 ms ± 6.3 ms | – | **103.0× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.1 MiB | – | **19.8× less** |
| YouTube catalogue look-up (Pawket lists the choices and resolves no stream URL; `yt-dlp -J` resolves them all) | 668.6 ms | 2.70 s | – | **4.0× faster**, not the same work |
| YouTube: until a playable 1080p stream is resolved (its first bytes arrive), the same work for both | 2.84 s | 2.79 s | – | tie (0.98×) |
| Look up a 1080p MP4 file | 224.3 ms | 809.4 ms | – | **3.6× faster** |
| YouTube to MP3 128 kbps (2:30) | 4.39 s | 4.40 s | 14.52 s | tie (1.00×) |
| YouTube to MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 3.03 s | 4.41 s | 14.36 s | **1.46× faster** |
| YouTube to 1080p MP4 (2:30, ~38 MiB) | 4.66 s | 4.28 s | 15.74 s | tie (0.92×) |
| 1080p MP4 file (0:52, 14 MiB) | 1.11 s | 1.26 s | 1.57 s | tie (1.14×) |
| SoundCloud track to MP3 128 kbps (3:01) † | 2.45 s | 3.32 s | – | **1.36× faster** |

**Offline:** a local server with generated media. The 1 GiB file is sent at most 50 or 500 Mbit/s on each connection, like a server that limits each connection, or uncapped.

| Measurement | pawket | yt-dlp | yt-dlp + aria2c | pawket vs yt-dlp |
| --- | ---: | ---: | ---: | --- |
| Program on disk † | 10.4 MiB | 129.8 MiB | – | **12.5× smaller** |
| Start: `--version` | 2.0 ms ± 0.1 ms | 215.2 ms ± 13.2 ms | – | **105.9× faster** |
| Start: `--help` | 2.1 ms ± 0.1 ms | 212.8 ms ± 2.8 ms | – | **101.1× faster** |
| Peak memory: `--version` | 3.1 MiB | 61.3 MiB | – | **19.9× less** |
| Look up a 1080p MP4 file | 7.4 ms | 671.3 ms | – | **90.7× faster** |
| Look up a 1080p HLS stream † | 6.7 ms | 463.6 ms | – | **69.2× faster** |
| MP3 128 kbps from 5:00 of AAC | 1.39 s | 1.86 s | 1.90 s | **1.33× faster** |
| MP3 128 kbps, Pawket's quick MP3 (`--format mp3`) | 496.5 ms | 1.88 s | 1.92 s | **3.8× faster** |
| 1080p MP4 file (59 MiB) | 103.4 ms | 517.0 ms | 726.3 ms | **5.0× faster** |
| 1080p MP4 from HLS, video and audio joined † | 109.9 ms | 747.0 ms | 864.8 ms | **6.8× faster** |
| 1080p MP4 from HLS, AES-128 encrypted † | 111.3 ms | 886.8 ms | 989.8 ms | **8.0× faster** |
| 1 GiB MP4 file, 50 Mbit/s per connection (3 runs, no warm-up) | 21.81 s | 172.49 s | 13.87 s | **7.9× faster** |
| 1 GiB MP4 file, 500 Mbit/s per connection | 3.16 s | 17.88 s | 7.96 s | **5.7× faster** |
| 1 GiB MP4 file, uncapped | 2.32 s | 2.18 s | 5.66 s | tie (0.94×) |

**Against other downloaders**, offline, each with its own defaults plus the switch it documents for several connections:

| Job | pawket | Fastest other tool | pawket 0.3.8 |
| --- | ---: | ---: | ---: |
| 1080p MP4 file (59 MiB) | 103.4 ms | aria2c, 251.3 ms | **92.3 ms** |
| 1 GiB file, 50 Mbit/s per connection | 21.81 s | **aria2c, 11.92 s** | 171.84 s |
| 1 GiB file, 500 Mbit/s per connection | **3.16 s** | yt-dlp + aria2c, 7.96 s | 17.23 s |
| 1 GiB file, uncapped | 2.32 s | yt-dlp, 2.18 s | **1.63 s** |
| 1080p MP4 from HLS, video and audio joined † | **109.9 ms** | vsd, 212.6 ms; N_m3u8DL-RE, 234.8 ms | 737.2 ms |
| 1000.6 MiB from HLS, 50 Mbit/s per connection (3 runs) † | **11.11 s** | N_m3u8DL-RE, 22.76 s | – |
| 1000.6 MiB from HLS, uncapped † | **1.04 s** | N_m3u8DL-RE, 1.96 s | – |
| HLS whose segments each fail once (3 runs) † | **1.67 s** | yt-dlp, 40.84 s | – |
| Stopped at half of the 1000.6 MiB HLS stream, then run again: bytes sent in all † | 1.06× | **vsd, 1.00×** | – |
| Stopped at half of the 1 GiB file, then run again: bytes sent in all | 1.07× | **curl and lux, 1.00×** | failed in 3 of 3: left its partial file beside the new one |

**HLS over the internet**, on three public test streams and a line of about 400 Mbit/s, with every tool held to the same number of media requests at once (medians of 5 interleaved runs, December 22, 2026). The local lead of about 2× shrinks here, because the line is most of the time:

| Stream | Requests | pawket | vsd | N_m3u8DL-RE |
| --- | ---: | ---: | ---: | ---: |
| 720p (Mux, 169 MiB) | 8 | 3.12 s | 3.53 s | 4.13 s |
| 528p, AES-128 (JW Player, 31 MiB) | 8 | 0.92 s | 0.92 s | 1.52 s |
| 432p, separate audio (Apple, 91 MiB) | 8 | **2.91 s** | 4.29 s | 4.28 s |
| 720p (Mux, 169 MiB) | 16 | 3.43 s | 3.62 s | 4.37 s |

Pawket was 1.3–1.65× faster than N_m3u8DL-RE. Against vsd it won clearly on Apple's stream; the other three are ties. Pawket was pinned to these counts in a test build; as shipped it starts at 8 and adapts, up to 16. [Raw results and limits of this test](docs/benchmarks/2026-12-22-hls-internet/)

Pawket now fetches a large direct file in 8 MiB parts, up to 8 at once, when the first 100 ms show that one connection is slow. That made it the fastest tool here at 500 Mbit/s per connection. It isn't the fastest everywhere:

- At 50 Mbit/s per connection, aria2c, which opens 16 connections, took 11.92 s against Pawket's 21.81 s.
- Uncapped on loopback, fetching in parts was slower than one stream, so Pawket keeps one stream there. Even so, it took 2.32 s against 0.3.8's 1.63 s in this run, and 1.49 s against 1.35 s in [a separate before-and-after run](docs/benchmarks/2026-12-17-native-download/). The test disk was 96% full, and one tool's uncapped times varied by up to 2.2× between rounds of this run.
- Over the internet, curl (700.2 ms) and aria2c (801.6 ms) saved the 14 MiB Sintel trailer faster than Pawket (1.11 s).
- YouTube at a chosen quality and DASH streams still go through yt-dlp, so they take yt-dlp's time.
- An HLS save uses more memory and connections than the others: 68 MiB and 14 connections on the 1080p job, against 25 MiB and 8 for N_m3u8DL-RE and 66 MiB and 5 for vsd. On the 1000.6 MiB stream it was 121 MiB against N_m3u8DL-RE's 35 MiB.
- A stopped HLS save fetches a little again: 1.06× the stream in all, against 1.00× for vsd and yt-dlp and 1.01× for N_m3u8DL-RE. If the stream changed in between, Pawket starts over.
- Over the internet, vsd ties Pawket on two of the three HLS test streams.
- Pawket refuses live HLS streams; yt-dlp can record them.
- lux 0.24.1 couldn't read the YouTube test video, so it ran on plain files only.

When Pawket hands a whole job to yt-dlp (YouTube at a chosen quality, DASH streams), the two take the same time, because yt-dlp does the work either way. Pawket beats yt-dlp where it does the work itself: start-up, look-ups, its quick MP3, HLS streams, SoundCloud tracks, and direct files from the local server or over capped connections. Run the benchmarks yourself on macOS or Linux:

```sh
python3 benchmarks/bench.py --local --build   # offline, needs FFmpeg and yt-dlp; aria2c, curl, lux, vsd and N_m3u8DL-RE join when installed
python3 benchmarks/bench.py --live            # over the internet
```

[How the benchmarks work](benchmarks/README.md) · [Before-and-after results and raw data](docs/BENCHMARK.md). Pawket's web app has its own test, which starts timing with the app already open: [3.35 s from YouTube link to MP3 vs 8.36 s](docs/BENCHMARK.md#app-vs-yt-dlp-v036-result-december-17-2026) for yt-dlp, across 11 videos.

## More ways to use Pawket

[Chrome extension](docs/GUIDE.md#chrome-extension) · [Command line](docs/GUIDE.md#cli) · [MCP for agents](docs/GUIDE.md#agent-mcp) · [HTTP API](docs/API.md) · [Build from source](docs/GUIDE.md#build-from-source)
