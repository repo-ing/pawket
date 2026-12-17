<p align="center"><img src="assets/brand/pawket-logo-320.png" width="120" alt="Pawket cat"></p>

# Pawket

**put it in ur pawket.**

Paste a YouTube link and click **Save MP3**. You can save the video as MP4 too.

**3.35 seconds from link to finished MP3** was Pawket 0.3.6’s median across 11 YouTube videos and Shorts, three runs each, on a Mac mini. Starting yt-dlp fresh for each link took 8.36 seconds. The test compares Pawket already open with yt-dlp starting from scratch every time. [See every timing and the test setup](docs/BENCHMARK.md).

**[Download for Windows](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-Setup.exe)** · **[Download for Apple silicon Mac](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-for-Mac.zip)** · [Intel Mac and Linux](https://github.com/repo-ing/pawket/releases/latest)

[Get Pawket for iPhone](https://repo-ing.github.io/pawket/iphone/) to save supported video links on the phone using a-Shell mini and the SW-DLT share shortcut.

## Download Pawket

| Your computer | Download | Open it |
| --- | --- | --- |
| **Windows 10 or 11** (64-bit Intel or AMD) | **[Download for Windows](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-Setup.exe)** | Double-click **Pawket-Setup.exe** and choose **Finish**. Next time, open **Pawket** from Start. |
| **Mac with an M1 or newer chip** (macOS 14+) | **[Download for Mac](https://github.com/repo-ing/pawket/releases/latest/download/Pawket-for-Mac.zip)** | Unzip the download, move **Pawket.app** to **Applications**, then open it. |
| **Intel Mac or Linux** | [Other downloads](https://github.com/repo-ing/pawket/releases/latest) | Extract the ZIP and follow **START.md** inside. |

The Windows installer and Apple silicon Mac app include the media tools. Pawket opens in your web browser. On Windows, leave the Pawket window running while you download.

### Command-line install on macOS or Linux

```sh
curl -fsSL https://raw.githubusercontent.com/repo-ing/pawket/main/install.sh | sh
```

The installer prints a **Start it** command with the full installed path, so you can open Pawket immediately even if `~/.local/bin` is not on your PATH. These portable builds use separately installed media tools; see the [installation guide](docs/GUIDE.md#install).

Use `PAWKET_INSTALL_DIR` and `PAWKET_BIN_DIR` to choose other folders. The installer preserves unrelated files in an existing managed install and refuses to replace another program named `pawket`. `PAWKET_ZIP` accepts a trusted release ZIP you already downloaded; automatic release downloads are checked against `SHA256SUMS`.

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
