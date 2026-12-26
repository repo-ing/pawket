# Pawket product direction

## Goal

Turn a media link into a usable file with as little friction as possible. Use the same Rust engine everywhere so provider fixes benefit the web UI, extension, command line, API, and agents together.

## Name and visual direction

**Pawket** is a working product name, not a claim of domain or trademark availability. The visual system is a near-black canvas, hairline borders, a tight system sans (Inter when installed), white primary buttons and one periwinkle accent, in the spirit of Linear. The paw mark is the only illustration. The default flow stays short: link → available formats → save.

## What makes it useful

- Website: paste a link and choose an actual available file.
- Chrome: start from the current tab without copying its address manually.
- CLI: script a repeatable operation and receive JSON.
- MCP: let an agent inspect and save, one link or a batch, within limits the operator sets, take thumbnails, frames and exact clips, read transcripts from the captions sites publish, turn one link into timed text and key pictures (transcribing speech on the user's own computer when there are no captions), and get back a typed, measured record of each file.
- API: use the same contract in a desktop interface, share sheet, or existing creative workflow.

There is no need for five extraction engines, a dashboard, an account system, or a token. New interfaces should call the shared engine.

## Locked first scope

The native Rust engine runs locally. The Chrome extension and local web page connect to it. The MCP client launches the same executable directly in stdio mode. The core saves original files by default. Locally configured FFmpeg adds explicit MP3 and MP4 encoding, while the Rust engine manages source inspection and downloads. Proxy-only environments are explicitly unsupported in this version.

Speech recognition stays an outside program, like FFmpeg and yt-dlp: linking Whisper would bloat the executable, and the user chooses the model. Pawket never downloads one, and never sends media or text to a service. Embeddings, text recognition in pictures, speaker labels and a hosted API are out of scope for ingestion.

Built-in adapters handle direct public HTTPS files, ordinary HTML media, X posts, and, with FFmpeg, HLS links and SoundCloud tracks. The configured yt-dlp backend adds other sites, playlists and DASH downloads. Support depends on the source and local media tools; keep the [supported-source table](GUIDE.md#what-works) and failure messages accurate.

Background jobs have progress, Cancel and manual Retry. Their local journal survives restarts: unfinished work returns as Interrupted and waits for the user. Retry resolves the original source again and checks the saved item and format before starting a fresh download. It never resumes partial bytes or starts automatically. Completed local saves remain complete while their files exist; session-only prepared browser files may need a fresh attempt. Users must reload or re-pair after the session code changes.

## Provider graduation criteria

Before labeling any platform supported, verify representative live inputs against the pinned adapter version: ordinary video with sound, audio-only if offered, multiple quality variants, missing/deleted/private content, rate limits, expired URLs, and redirects. Confirm actual containers and tracks, not only successful HTTP responses. Retain deterministic parser fixtures and test the failure states. Do not promise audio extraction, MP3 conversion, or silent video until the corresponding media operation exists.

## Next work

X support, yt-dlp stream handling, persistent job recovery, cancellation, manual retry and extension right-click actions are implemented. Desktop packages, the Windows installer and the Apple silicon Mac app are available. Routes adapt without changing results: answers are still taken in a fixed order of preference, and the engine learns per network, site and task when to start a later route early because the ones ahead of it usually fail there (see [How Pawket picks a route](GUIDE.md#how-pawket-picks-a-route)). Further work should follow actual usage:

1. Checks with the installed extension's real browser permissions. Completion notifications, drop, paste, share sheets, Services and the Mac shortcut are in place.
2. Broader live provider and signed-in-media verification. Public links are now checked weekly and the results are published in [Reliability](RELIABILITY.md); signed-in media is not covered yet.
3. Remote API and streamable HTTP MCP only after deployment/authentication and abuse controls are concrete.
4. Further native/mobile sharing integrations if daily use demonstrates the need; phones save through the computer over the phone link, and iPhones can add a shortcut to the Share menu.

Maintain the one-input web experience throughout. Keep advanced preferences in a small disclosure panel. Tool descriptions and schemas should match actual backend behavior.

## Current reference sources

- Cobalt source: https://github.com/imputnet/cobalt
- Official Rust MCP SDK: https://github.com/modelcontextprotocol/rust-sdk
- Chrome extension WASM/CSP: https://developer.chrome.com/docs/extensions/reference/manifest/content-security-policy
- Rust/WASM bindings: https://rustwasm.github.io/docs/wasm-bindgen/

These are architecture references. Pawket's current core is independently authored and does not invoke Cobalt or copy its extractor code.
