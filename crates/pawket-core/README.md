# pawket-core

The engine behind [Pawket](https://github.com/repo-ing/pawket): it looks up a link's media and saves the chosen format, with every connection held to public HTTPS addresses (DNS resolved and pinned per connection, redirects checked, sizes bounded). Direct files, web pages and X posts are read natively; with [yt-dlp](https://github.com/yt-dlp/yt-dlp) configured, every other site yt-dlp supports, with its traffic sent through the same checks. With FFmpeg it converts to MP3, WAV, FLAC, Opus or MP4.

The `pawket` program wraps it as a local web app, a command line, an MCP server and an HTTP API. See the [guide](https://github.com/repo-ing/pawket/blob/main/docs/GUIDE.md).

[Pawket Episode](../../docs/EPISODES.md) prepares authorized local video and public VOD for editing. Its Rust API and single-request CLI produce verified H.264/AAC MP4 files and optional WebVTT captions.

MIT licensed.
