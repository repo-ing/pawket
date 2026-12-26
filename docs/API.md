# Local HTTP API

This describes the code in `main`. Folders, `play` and `show`, and the phone link come with 0.7.0; the downloads are still 0.6.0.

Base URL: `http://127.0.0.1:3987` by default. The server refuses a non-loopback bind address. A phone reaches it only through the [phone link](#the-phone-link), which is off until you turn it on.

## Authentication and transport

`POST` operations require `Content-Type: application/json` and `X-Pawket-Token: <session pairing code>`. Copy the code through the local website's Connection panel. Codes change after server restarts. Do not hard-code a code into source or put it in a public link.

Same-origin pages and valid Chrome-extension origins are allowed through the CORS gate. A permitted Origin alone is not authentication. The Host header must match the loopback listener and port. Maximum JSON body size is 8 KiB.

## GET /health

Returns engine status and currently declared providers. This is not a live test of every provider.

```json
{"status":"ok","version":"0.2.0","providers":["direct_https","html_media","x"]}
```

## GET /v1/capabilities

Returns supported inputs, interfaces, limits, and preview providers enabled for this engine. `transcoding` and `conversion_outputs` reflect the local FFmpeg configuration. `speech` says whether a Whisper model is configured, for `pawket ingest` and the MCP server; the HTTP API itself doesn't transcribe.

## POST /v1/inspect

Input:

```json
{"url":"https://x.com/elonmusk/status/1585341984679469056"}
```

Response shape:

```json
{
  "source_url":"https://example.org/media/video.mp4",
  "title":"video",
  "formats":[
    {
      "id":"opaque-inspection-format-id",
      "url":"https://example.org/media/video.mp4",
      "extension":"mp4",
      "mime_type":"video/mp4",
      "kind":"video",
      "size_bytes":12345
    }
  ]
}
```

Optional format fields appear only when the source states them: `label` (e.g. `"1280×720"`, or `"Video 2 · 1280×720"` when a post has several items), `width`, `height`, `bitrate` (bits per second as reported by the source), `duration_ms`, and `has_audio`. `has_audio: false` means the file has no sound; its label then ends in `no sound`. A missing `has_audio` means the source does not say. `item` is the 1-based number of the photo or video a format belongs to in a multi-item post; formats sharing an `item` are alternative qualities of the same media, so "save all" means the first format of each `item`. `provider` is `direct_https`, `html_media`, `x`, or `youtube` when the preview is enabled. `unsupported` lists streams the source offers that this version cannot save, such as `{"kind":"hls","reason":"…"}`. Show those reasons; do not hide them. `thumbnail_url`, when present, is the picture the site shows for the media: a video's still, a post's image, or a page's `og:image` or video poster. It is always a public HTTPS address and is untrusted like the title. `captions`, when present, lists the caption tracks the site publishes: `{"lang": "en", "label": "English", "automatic": false}`. `automatic: true` marks captions made by the site's speech recognition. The local API lists them; the agent tool `pawket_transcript` reads them. A track without a usable language is listed as `und`.

A format with `conversion: "mp3"` or `conversion: "mp4"` requests conversion after the source file is downloaded. Its `url` is the input file URL. If a YouTube MP4 choice also has `audio_source_url`, the engine joins the two tracks into an MP4 without re-encoding. Output size is unknown until encoding finishes. Originals remain the first choices and the default.

Examples are schema illustrations, not a real source. Format IDs come from the engine; never synthesize or assume them. `size_bytes` can be null. `kind` is `video`, `audio`, or `image`. The title and URLs are untrusted source text; render text safely, not as raw HTML.

## POST /v1/download

```json
{"url":"https://example.org/media/video.mp4","format_id":"opaque-inspection-format-id"}
```

Response shape:

```json
{
  "id":"opaque-transfer-id",
  "filename":"video.mp4",
  "bytes":12345,
  "url":"/v1/files/opaque-transfer-id?ticket=opaque-download-ticket",
  "source_url":"https://example.org/media/video.mp4"
}
```

A `note` is added when there is something to know about how the file was saved, for example that yt-dlp saved an HLS stream Pawket's own engine couldn't read. Finished jobs and the CLI's and MCP tools' results carry the same field.

This means the local engine prepared the file. It does not mean the user's browser has completed saving its own copy. The web UI offers the returned attachment link; the Chrome popup hands it to the downloads API. Never label an accepted browser download as completed without observing completion.

HTTP format IDs are bound to a retained inspection plan for the exact source and selected media. Plans expire after 10 minutes; up to 64 are retained. A media URL can also expire between inspection and download. Handle an expired plan or unavailable media as an actionable failure and inspect again; do not silently substitute a format. Omit format_id for a one-shot operation that inspects and chooses the first format immediately.

For an audio track in its original format, use `"format_id":"quick-original"`. This requires an audio-only source track. For a one-step 128 kbps audio save, pass `"format_id":"quick-mp3"`. Pawket resolves the audio at download time for individual YouTube videos. For other supported links it inspects the source and chooses the first available 128 kbps MP3 conversion. The desktop shortcut uses a faster LAME encoding preset for individual YouTube videos. Selecting MP3 through the format picker uses the standard preset.

## POST /v1/jobs

Starts a download that keeps running after the request returns. Same body as `/v1/download`, plus an optional `client` tag (letters, digits and `-`, up to 24 characters; default `api`) that groups jobs by the surface that started them:

```json
{"url":"https://example.org/media/video.mp4","format_id":"opaque-inspection-format-id","client":"web"}
```

A bad link or unknown format is rejected here, before anything is queued. Otherwise the response is `{"id":"…","jobs":[…]}`. At most three transfers run at once; further jobs are `queued`. 250 queued or running jobs fill the queue, and further submissions return `busy`. Admission and saving the job intention happen atomically. One-shot requests that need an inspection also use a work slot and may return `busy` while all three slots are occupied; an existing inspection plan can still be queued.

Set `"save_to_folder":true` to save to the locally configured Pawket folder without requiring a browser download. This does not accept a filesystem path. The final copy never overwrites an existing file.

Add `"folder":"ipod music"` to save into a folder of that name inside the Pawket folder; it is made when needed and implies `save_to_folder`. It is a name, never a path: slashes and other characters a folder can't have are dropped, and a name without letters or numbers is refused. The job then carries `folder`, and a retry saves into the same one.

## GET /v1/jobs

Requires `X-Pawket-Token`. Returns jobs newest first:

```json
{"jobs":[{"id":"…","title":"Clip","source_url":"https://example.org/media/video.mp4","label":"1280×720","client":"web","status":"running","bytes_done":4063223,"bytes_total":14601970,"delivered":false,"openable":false,"cancellable":true,"retryable":false}]}
```

`status` is `queued`, `running`, `done`, `failed`, `cancelled` or `interrupted`. `bytes_total` is `null` when the source states no size or the attempt is no longer active. A `done` job adds `filename`; a prepared browser download also has a ticketed `url`, while a completed local-folder save has `delivered:true` and needs no URL. `openable` is true for a `done` job whose file is in a folder on this computer, so `play` and `show` work on it. Errors contain `code` and `message`. Use the returned `cancellable` and `retryable` booleans to enable actions instead of guessing from status alone. Poll about twice a second while anything is active. A failed, cancelled or interrupted row can temporarily have `retryable:false` while its previous attempt finishes cleanup; keep polling that row until its actions settle. An older engine that omits the flag does not announce that cleanup state.

Job metadata survives restarts in `jobs.json` in the engine's state directory. The list retains at most 300 jobs and evicts the oldest finished entries first; it never drops active work to make room. The journal is replaced atomically, synced, bounded to 1 MiB, and protected by an exclusive operating-system lock. A second engine using the same state directory refuses to start rather than overwriting another engine's queue. A malformed journal is left unchanged and reported as a startup error.

On startup, queued/running work becomes `interrupted`; nothing automatically downloads. Completed local files remain `done` if their recorded path still exists. Temporary prepared files and their tickets are never restored: these jobs become `interrupted` with `prepared_file_expired`. A job interrupted during final publication is marked `save_unconfirmed`; ask the user to check their folder before retrying because a file may already have been written. Session files still expire after 30 minutes or earlier retention eviction, independently of retained job metadata.

The journal stores the original pasted source link (including its query string), title, selected-format identity and final local path when applicable. URL fragments are removed. It does not store extracted/signed CDN URLs, browser cookies, pairing tokens, inspection-plan IDs, or download tickets. Source-media identities are stored as SHA-256 fingerprints. A directly pasted signed media link is still an original source link and is retained locally; expired links require the user to supply a fresh link.

## POST /v1/jobs/{id}/cancel

Requires `X-Pawket-Token`; no request body is needed. Requests cancellation of queued or running work and returns `{"id":"…","jobs":[…]}` after the attempt's cancellation and cleanup handling finishes. Inspect the returned job's `status` and `error`: HTTP 200 alone does not prove that every child process exited or every partial file was removed. Cancellation drops active network/encoding futures. On Linux and macOS, cancellation stops yt-dlp's process group, including FFmpeg children.

On Windows, yt-dlp inspection, download and reusable audio-worker processes are spawned suspended and must be assigned to a kill-on-close Windows Job Object before they are resumed. Containment setup failures reject the launch; Pawket does not fall back to an uncontained media process. Each invocation owns its own job, and waits include contained descendants even after the main process exits. Cancellation or timeout requests whole-job termination and waits up to 500 ms for confirmation. If that wait times out or encounters an error, closing the owning job still requests termination, but process exit is not confirmed. The startup `--version` availability probe is outside this containment path.

Pawket also retries removal of an attempt's private staging files for a bounded period. If an unfinished current attempt's partials still cannot be removed, its row becomes `interrupted` with `error.code:"cleanup_failed"`, preserving earlier failure context when present. Cancellation can return HTTP 200 with that row; clients must show its error instead of reporting a clean cancellation. A successfully published local save stays `done` even if subsequent internal cleanup reports a problem.

Local copying checks cancellation between chunks and is awaited before acknowledging cancellation. Final publication and cancellation are serialized, so a cancelled attempt cannot later report success or publish a local copy. If completion has already won that race, this returns `409 job_not_actionable` and the job stays `done`.

## POST /v1/jobs/{id}/retry

Requires `X-Pawket-Token`; no request body is needed. A failed, cancelled or interrupted job can be manually retried when `retryable:true`; retry stays unavailable while the previous attempt's cleanup handling runs. The same job ID is queued with fresh progress and a new internal attempt number. The response is `{"id":"…","jobs":[…]}`. This is a fresh download, not byte-range resume, and there is no automatic retry loop.

When its slot opens, the retry reinspects the original source and matches the saved provider, media identity and format choices. Changed, unavailable or ambiguous selections fail with `format_unavailable` and require the user to Find again. Playlist entry identity is checked independently of its old index. Quick MP3/original-audio intentions are retained; for playlists and ordinary pages, quick retries still identify the originally chosen item. Single-YouTube-video fast shortcuts resolve their audio again at download time. An expired inspection-plan ID is never replayed and no saved CDN URL is fetched directly. Local-folder retries use the currently configured Pawket folder.

Cancel and retry return `404 job_not_found` for a missing row, `409 job_not_actionable` for an incompatible state, `409 job_stopping` while cleanup or engine shutdown is in progress, `429 busy` when the queue is full, and `500 storage_error` if the required state transition could not be saved. A failed persistence operation is not acknowledged as accepted or cancelled.

## POST /v1/jobs/{id}/play and /show

Require `X-Pawket-Token`; no request body is needed. `play` opens a saved file in the computer's usual app for it, and `show` opens the folder it is in with the file selected (on Linux, just the folder). Only a file this job saved can be opened: the request names a job, never a path. `play` opens video, sound and pictures; anything else is shown in its folder instead. Both return `{"opened":true}` once the system has been asked.

They return `404 job_not_found` for a missing row, `409 job_not_actionable` when the job has no saved file here, `404 file_moved` when the file is no longer where it was saved, and `500 open_failed` when the system can't open it.

## POST /v1/jobs/{id}/delivered

Claims a finished file for one browser and returns `{"claimed":true}` to the first caller and `{"claimed":false}` afterwards. Claim first, then download, so two open windows don't both save the file. Unknown IDs return `job_not_found`.

## POST /v1/jobs/clear

Durably forgets done, failed, cancelled and interrupted jobs. Queued/running jobs are kept. This does not delete files the user has already saved.

## GET /v1/history

Requires `X-Pawket-Token`. Returns the newest 50 downloads the engine prepared, newest first:

```json
{"entries":[{"title":"Clip","source_url":"https://example.org/media/video.mp4","filename":"video.mp4","bytes":12345,"saved_at":1794300000,"provider":"direct_https"}]}
```

`saved_at` is seconds since the Unix epoch. The list is stored in `history.json` in the engine's transfer folder. It records titles and source links, not file contents or where the browser saved them.

## GET /v1/folders

Requires `X-Pawket-Token`. Lists the folders inside the Pawket folder and whether this computer has Apple Music:

```json
{"path":"/Users/me/Downloads/Pawket","folders":[{"name":"ipod music","files":48,"bytes":251658240}],"apple_music":true}
```

## POST /v1/folders/{open|music}

Requires `X-Pawket-Token` and `{"name":"ipod music"}`, a name from the list. `open` shows the folder on this computer. `music` adds its songs to Apple Music: on a Mac to a playlist with the folder's name, on Windows through the folder Apple Music or iTunes takes new songs from. Songs added before are left out, so it can be called again after new saves. Anything that isn't a folder inside the Pawket folder returns `folder_error`.

## POST /v1/history/clear

Requires `X-Pawket-Token`. Empties the history and returns `{"entries":[]}`.

## GET /v1/routes

Requires `X-Pawket-Token`, because it names sites you have used. Returns what the engine has learned about how often each route works on this network:

```json
{"network":"2ec409dd","entries":[{"key":"2ec409dd|commons.wikimedia.org|inspect","routes":[
  {"route":"direct_native","success_rate":0.24,"mean_seconds":0.61,"successes":0.0,"failures":4.0},
  {"route":"ytdlp","success_rate":0.97,"mean_seconds":0.8,"successes":4.0,"failures":0.0}]}]}
```

`network` is a short local hash of this computer's network (see [How Pawket picks a route](GUIDE.md#how-pawket-picks-a-route)). Each entry covers one network, site and task (`inspect` or `save_audio`). `success_rate` starts from Pawket's built-in expectation and moves with each attempt. Counts fade over time, so they are not whole numbers. When the routes ahead of a route are at least 50% likely to all fail, that route starts alongside them. Learning never changes which answer is used. Routes are `x_native`, `youtube_catalog`, `direct_native`, `page_native`, `ytdlp`, `direct_audio` and `full_audio`. The data is kept in `routes.json` in the engine's state folder, capped at 256 entries.

## GET /v1/phone, POST /v1/phone/{on|off|forget}

Requires `X-Pawket-Token`. The first says whether the phone link is on; the others turn it on or off, or replace its key, so that every phone has to scan again:

```json
{"on":true,"link":"http://192.168.1.20:3988/#k=0123…","lasting":"http://my-mac.local:3988/#k=0123…"}
```

`link` is what the code on the page holds. `lasting` uses the computer's name, which stays the same when its address changes. `problem` says why there is no link, for example without a home network. The setting, the key and the port are kept in `phone.json` in the transfer folder, readable only by you.

## GET /v1/always, POST /v1/always/{on|off}

Requires `X-Pawket-Token`. Whether Pawket opens by itself when this person logs in, and whether it can on this computer:

```json
{"can":true,"on":false}
```

It can in the Mac app, and on Windows when `pawket-quiet.exe` is beside `pawket.exe`. `on` adds a login item, `~/Library/LaunchAgents/app.repoing.pawket.start.plist` or the value `Pawket` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, and `off` removes it. Nothing else remembers it. While this and the phone link are both on, a computer that is plugged in doesn't go to sleep by itself. Turning the phone link off turns this off too. An app that macOS runs from a disk image or a passing place returns `cannot_start`.

## The phone link

While it is on, a second listener answers on the computer's home network address, on the first free port from 3988 to 3997, and keeps that port. It never listens on a public address. Send the key (what follows `#k=`) as `X-Pawket-Token`. It is not the pairing code, and the pairing code doesn't work here. `Host` and `Origin` are checked as above.

A phone can use only `/health`, `/v1/inspect`, `/v1/jobs` (its own jobs, with `cancel`, `retry` and `delivered`), `/v1/files`, and:

- `GET /v1/phone`: its own address, as above.
- `POST /v1/share` with `{"url":"…","want":"video"}` or `"song"`: starts the save that **Save video** or **Save song** would. `url` may have other words around the link. Returns `{"id":"…","title":"…"}`.
- `GET /v1/share/{id}`: `{"state":"working|done|failed","title":"…","bytes_done":5,"bytes_total":10,"url":"/v1/files/…","filename":"clip.mp4","kind":"video","message":null}`. While it is working, the answer waits up to five seconds for it to finish. When it is done, `url` is the file, with its real media type.

Everything else is refused, and nothing a phone saves goes into the computer's Pawket folder. The home network carries it as plain HTTP.

## GET /v1/files/{id}?ticket=...

Retrieves a prepared file as `application/octet-stream` with an attachment filename. The ticket is a bearer capability. Keep it local and do not include it in analytics or shared logs. Links are session-scoped and expire after 30 minutes or when transfer copies are pruned or the process exits. Retention is capped at 20 files. Graceful shutdown removes only the server’s own temporary session directory.

## Errors

```json
{"error":{"code":"unsupported_source","message":"Actionable explanation"}}
```

Clients should show the message and use the code for branching. Codes include `pairing_required`, `invalid_url`, `blocked_address`, `unsupported_source`, `unsupported_provider` (unsupported providers and link types), `source_unavailable` (protected, deleted or media-less X posts), `rate_limited` (source returned HTTP 429), `format_unavailable`, `inspection_required`, `inspection_expired`, `too_large`, `not_media`, `converter_unavailable`, `conversion_failed`, and `proxy_unsupported`. Expected cases include pairing required, invalid/blocked URLs, unsupported inputs, unsupported proxy transport, unavailable formats, oversized files, storage failures, and a busy engine. The UI does not fake success or download progress percentages.

Automatic retries, byte-range resume, background notifications, remote authentication, streamable HTTP MCP, and cloud storage are outside this release. Restart recovery retains intentions and offers manual retry.
