# Start Pawket

Extract the entire ZIP, then open the Pawket folder.

- **macOS:** double-click **Start Pawket.command**.
- **Windows:** double-click **Start Pawket.cmd**.
- **Linux:** run **./start-pawket.sh** from a terminal.

Pawket opens in your browser at <http://127.0.0.1:3987/>. Paste a link,
then press **Save video** or **Save song**. When it's done, press **Play** or
**Show me**. Other sizes and formats are under **More choices**. To save
somewhere else, open **More** at the bottom and press **Change**. Keep the
terminal window open while you use it, and press Ctrl+C there to stop it.

## More sites and formats

On its own, Pawket saves X posts, direct file links and media on ordinary web
pages. Install FFmpeg to add HLS links, SoundCloud tracks, MP3, WAV, FLAC, Opus
and "plays everywhere" video, and yt-dlp as well to add YouTube, TikTok, Vimeo,
playlists and more.
Pawket finds them by itself. Start it again after you install them.

- **macOS:** `brew install ffmpeg yt-dlp deno`
- **Windows:** `winget install Gyan.FFmpeg yt-dlp.yt-dlp DenoLand.Deno`
- **Linux:** FFmpeg from your package manager, and `pipx install yt-dlp`

Deno lets yt-dlp handle YouTube's player checks. See `pawket serve --help` for
all options, including `--cookies-from-browser` for videos that need your login.

## Chrome extension

1. Start Pawket and open the local page.
2. In Chrome, open `chrome://extensions`, turn on Developer mode, then choose
   **Load unpacked** and select the bundled `extension` folder.
3. On the Pawket page, open **More** at the bottom, then **Chrome extension**.
   Press **Show pairing code**, then **Copy code**.
4. Open the extension's **Connection** panel, paste the code, and save it.
   Pair again when Pawket restarts.

These builds are not code-signed yet. macOS and Windows may ask you to approve
running the launcher or program the first time. Only run a build downloaded
from the official GitHub releases.
