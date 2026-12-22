//! Whole saves against a scripted local server. Most run `testdata/join.sh`
//! in FFmpeg's place, which writes its inputs out as they came, so a test can
//! tell exactly which bytes were saved. The ones about timing run the real
//! FFmpeg, where there is one.

use super::*;
use crate::testserver::{Reply, TestServer};
use std::time::Duration;

const HURRIED: Waits = Waits {
    idle: Duration::from_millis(400),
    backoff: Duration::from_millis(2),
    slow: Duration::from_millis(200),
};

/// A complete playlist of `count` two-second segments, named by `link`.
fn playlist(count: usize, link: impl Fn(usize) -> String) -> Vec<u8> {
    let mut text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n".to_string();
    for n in 0..count {
        text.push_str(&format!("#EXTINF:2.0,\n{}\n", link(n)));
    }
    (text + "#EXT-X-ENDLIST\n").into_bytes()
}

async fn save_as(
    ffmpeg: &Path,
    url: Url,
    id: &str,
    directory: &Path,
) -> std::result::Result<Vec<u8>, Failure> {
    let progress = Progress::default();
    let connections = Connections::new(crate::network::TIMEOUTS, Duration::from_secs(60));
    let job = Job {
        connections: &connections,
        ffmpeg,
        directory,
        progress: &progress,
    };
    let origin = Origin::Playlist(url);
    let (path, bytes) = save_with(&job, &origin, id, "", HURRIED).await?;
    let data = std::fs::read(&path).unwrap();
    assert_eq!(data.len() as u64, bytes);
    assert_eq!((progress.written(), progress.total()), (bytes, Some(bytes)));
    Ok(data)
}

// The stand-in is a shell script.
#[cfg(unix)]
mod with_a_stand_in {
    use super::super::fetch::tests::encrypt;
    use super::super::ts::tests::packet;
    use super::*;
    use crate::testserver::Request;
    use std::collections::HashMap;

    /// Segment `n` of a stream, unlike any other's: `word` tells streams apart.
    fn piece(word: &str, n: usize) -> Vec<u8> {
        let body = format!("{word} {n:03}");
        (0..40 + n as i64 * 7)
            .flat_map(|at| {
                let time = n as i64 * 180_000 + at * 3_000;
                packet(256, 0xe0, time, None, body.as_bytes())
            })
            .collect()
    }

    fn pieces(word: &str, count: usize) -> Vec<u8> {
        (0..count).flat_map(|n| piece(word, n)).collect()
    }

    /// The number in `/s/<n>.ts`.
    fn number(request: &Request) -> Option<usize> {
        let path = request.path.split('?').next()?;
        path.strip_prefix("/s/")?.strip_suffix(".ts")?.parse().ok()
    }

    /// How many times each path was asked for, without queries.
    fn counts(server: &TestServer) -> HashMap<String, usize> {
        let mut seen = HashMap::new();
        for request in server.requests() {
            let path = request
                .path
                .split('?')
                .next()
                .unwrap_or_default()
                .to_owned();
            *seen.entry(path).or_default() += 1;
        }
        seen
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn stand_in() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hls/testdata/join.sh")
    }

    async fn save(url: Url, id: &str, directory: &Path) -> std::result::Result<Vec<u8>, Failure> {
        save_as(&stand_in(), url, id, directory).await
    }

    /// Serves `/v.m3u8` with `count` segments. `fault` may answer a segment
    /// in some other way, given how many times it was asked for before.
    async fn stream(
        count: usize,
        fault: impl Fn(usize, usize, Vec<u8>) -> Reply + Send + Sync + 'static,
    ) -> TestServer {
        let asked: Mutex<HashMap<usize, usize>> = Mutex::default();
        TestServer::start(move |request| match number(request) {
            Some(n) if n < count => {
                let before = {
                    let mut asked = asked.lock().unwrap();
                    let times = asked.entry(n).or_default();
                    *times += 1;
                    *times - 1
                };
                fault(n, before, piece("film", n))
            }
            _ if request.path.starts_with("/v.m3u8") => {
                Reply::ok(playlist(count, |n| format!("s/{n}.ts")))
            }
            _ => Reply::status(404),
        })
        .await
    }

    #[tokio::test]
    async fn pieces_come_out_in_order_through_failures_stalls_and_cuts() {
        let server = stream(14, |n, before, data| match (n, before) {
            (1, 0) => Reply::status(503),
            (2, 0) => Reply {
                cut_after: Some(data.len() / 2),
                ..Reply::ok(data)
            },
            (3, 0) => Reply {
                stall: Some((100, Duration::from_secs(5))),
                ..Reply::ok(data)
            },
            (4, 0) => Reply::status(429),
            (5, 0 | 1) => Reply::status(500),
            _ => Reply::ok(data),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let saved = save(server.url("/v.m3u8"), BEST, dir.path()).await.unwrap();
        assert_eq!(saved, pieces("film", 14));
        let counts = counts(&server);
        assert_eq!(counts["/s/5.ts"], 3);
        assert!((6..14).all(|n| counts[&format!("/s/{n}.ts")] == 1));
        assert_eq!(files(dir.path()), ["v.mp4"], "nothing else is left");
    }

    #[tokio::test]
    async fn a_crawling_piece_is_asked_for_again_beside_the_first() {
        let server = stream(10, |n, before, data| match (n, before) {
            // Never quiet for long, so only its rate gives it away.
            (6, 0) => Reply {
                chunk: Some((8, Duration::from_millis(100))),
                ..Reply::ok(data)
            },
            _ => Reply::ok(data),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let saved = save(server.url("/v.m3u8"), BEST, dir.path()).await.unwrap();
        assert_eq!(saved, pieces("film", 10));
        assert_eq!(counts(&server)["/s/6.ts"], 2);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_save_that_stopped_carries_on_with_the_rest() {
        let broken = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let fails = broken.clone();
        let server = stream(12, move |n, _, data| {
            if n == 6 && fails.load(std::sync::atomic::Ordering::SeqCst) {
                Reply::status(502)
            } else {
                Reply::ok(data)
            }
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let failure = save(server.url("/v.m3u8"), BEST, dir.path())
            .await
            .unwrap_err();
        assert!(matches!(failure.error, PawketError::Http(502)));
        assert!(failure.kept, "yt-dlp must not start over");
        assert_eq!(files(dir.path()).len(), 2, "{:?}", files(dir.path()));

        broken.store(false, std::sync::atomic::Ordering::SeqCst);
        let before = counts(&server);
        // Signed links differ from one visit to the next.
        let again = server.url("/v.m3u8?token=2");
        assert_eq!(
            save(again, BEST, dir.path()).await.unwrap(),
            pieces("film", 12)
        );
        let after = counts(&server);
        for n in 0..5 {
            let path = format!("/s/{n}.ts");
            assert_eq!(after[&path], before[&path], "{path} was kept");
        }
        assert_eq!(after["/s/5.ts"], before["/s/5.ts"] + 1, "checked once");
        assert_eq!(files(dir.path()), ["v.mp4"]);
    }

    #[tokio::test]
    async fn old_and_new_pieces_never_mix() {
        let version = Arc::new(Mutex::new(("old", true)));
        let current = version.clone();
        let server = TestServer::start(move |request| {
            let (word, broken) = *current.lock().unwrap();
            match number(request) {
                Some(8) if broken => Reply::status(500),
                Some(n) => Reply::ok(piece(word, n)),
                None => Reply::ok(playlist(12, |n| format!("s/{n}.ts"))),
            }
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let link = || server.url("/v.m3u8");
        assert!(save(link(), BEST, dir.path()).await.unwrap_err().kept);
        // The same playlist to the letter, with other media behind it.
        *version.lock().unwrap() = ("new", false);
        let saved = save(link(), BEST, dir.path()).await.unwrap();
        assert_eq!(saved, pieces("new", 12));
        assert_eq!(files(dir.path()), ["v.mp4"]);
    }

    /// Serves links that work for `uses` segments each time the playlist is
    /// read, up to `reads` times.
    async fn expiring(count: usize, uses: usize, reads: usize) -> TestServer {
        let state = Mutex::new((0usize, 0usize));
        TestServer::start(move |request| {
            let mut state = state.lock().unwrap();
            let (read, used) = &mut *state;
            let Some(n) = number(request) else {
                if *read == reads && !request.path.contains("fresh") {
                    return Reply::status(403);
                }
                (*read, *used) = (*read + 1, 0);
                let token = *read;
                return Reply::ok(playlist(count, |n| format!("s/{n}.ts?token={token}")));
            };
            let good = request.path.ends_with(&format!("token={read}")) && *used < uses;
            *used += usize::from(good);
            if good {
                Reply::ok(piece("film", n))
            } else {
                Reply::status(403)
            }
        })
        .await
    }

    #[tokio::test]
    async fn links_that_expire_half_way_are_renewed() {
        let server = expiring(24, 9, usize::MAX).await;
        let dir = tempfile::tempdir().unwrap();
        let saved = save(server.url("/v.m3u8"), BEST, dir.path()).await.unwrap();
        assert_eq!(saved, pieces("film", 24));
        // 9 segments a reading: 24 take three.
        assert_eq!(counts(&server)["/v.m3u8"], 3);
    }

    #[tokio::test]
    async fn when_the_pasted_link_expires_too_a_fresh_one_carries_on() {
        let server = expiring(24, 12, 1).await;
        let dir = tempfile::tempdir().unwrap();
        let failure = save(server.url("/v.m3u8"), BEST, dir.path())
            .await
            .unwrap_err();
        assert!(failure.error.to_string().contains("fresh link"));
        assert!(failure.kept);
        let before = server.requests().len();
        let mut saved = save(server.url("/v.m3u8?fresh=1"), BEST, dir.path()).await;
        if saved.is_err() {
            // This server's links run out again before the rest is done.
            saved = save(server.url("/v.m3u8?fresh=2"), BEST, dir.path()).await;
        }
        assert_eq!(saved.unwrap(), pieces("film", 24));
        assert!(server.requests().len() - before < 40);
    }

    #[tokio::test]
    async fn a_missing_piece_is_an_error_not_a_gap() {
        let server = stream(8, |n, _, data| match n {
            5 => Reply::status(404),
            _ => Reply::ok(data),
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let failure = save(server.url("/v.m3u8"), BEST, dir.path())
            .await
            .unwrap_err();
        assert!(failure.error.to_string().contains("missing"));
        assert!(!files(dir.path()).contains(&"v.mp4".to_string()));
    }

    #[tokio::test]
    async fn encrypted_ranges_and_separate_sound_are_read_as_listed() {
        let key = [7u8; 16];
        let film: Vec<Vec<u8>> = (0..6)
            .map(|n| encrypt(&key, &(n as u128).to_be_bytes(), &piece("film", n)))
            .collect();
        let mut video = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n".to_string();
        for (n, data) in film.iter().enumerate() {
            // Only the first says where it starts; the rest follow on.
            let offset = if n == 0 { "@0" } else { "" };
            let length = data.len();
            video.push_str(&format!(
                "#EXTINF:2,\n#EXT-X-BYTERANGE:{length}{offset}\nfilm.bin\n"
            ));
        }
        video.push_str("#EXT-X-ENDLIST\n");
        let master = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\",DEFAULT=YES,URI=\"sound.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=1920x1080,CODECS=\"avc1.64,mp4a.40.2\",AUDIO=\"a\"
video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=5,RESOLUTION=1280x720,CODECS=\"avc1.64,mp4a.40.2\",AUDIO=\"a\"
small.m3u8
";
        let whole = film.concat();
        let server = TestServer::start(move |request| match request.path.as_str() {
            "/master.m3u8" => Reply::ok(master.into()),
            "/video.m3u8" => Reply::ok(video.clone().into_bytes()),
            "/small.m3u8" => Reply::ok(playlist(6, |n| format!("small/{n}"))),
            "/sound.m3u8" => Reply::ok(playlist(3, |n| format!("sound/{n}"))),
            "/key" => Reply::ok(key.to_vec()),
            // Half the time the server ignores the range and sends it all.
            "/film.bin" if request.range(u64::MAX).is_some_and(|r| r.0 % 2 == 0) => {
                Reply::ok(whole.clone())
            }
            "/film.bin" => Reply::file(request, &whole, "tag"),
            path => match path.rsplit_once('/') {
                Some((word, n)) => Reply::ok(piece(&word[1..], n.parse().unwrap())),
                None => Reply::status(404),
            },
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let link = || server.url("/master.m3u8");
        let both = save(link(), "hls-1080p", dir.path()).await.unwrap();
        assert_eq!(both, [pieces("film", 6), pieces("sound", 3)].concat());
        assert_eq!(counts(&server)["/key"], 1, "the key is fetched once");
        // yt-dlp's name for a choice works too, and picks the same.
        let small = save(link(), "ytdlp-720p-mute", dir.path()).await.unwrap();
        assert_eq!(small, pieces("small", 6));
        assert_eq!(files(dir.path()), ["master-1.mp4", "master.mp4"]);
    }

    #[tokio::test]
    async fn sound_alone_is_saved_as_what_it_is() {
        let aac = [super::super::ts::tests::AAC_FRAME; 20].concat();
        let mp3 = [[0xff, 0xfb, 0x90, 0x00]; 20].concat();
        for (data, name) in [(aac, "v.m4a"), (mp3, "v.mp3")] {
            let body = data.clone();
            let server = TestServer::start(move |request| match number(request) {
                Some(_) => Reply::ok(body.clone()),
                None => Reply::ok(playlist(3, |n| format!("s/{n}.ts"))),
            })
            .await;
            let dir = tempfile::tempdir().unwrap();
            let saved = save(server.url("/v.m3u8"), BEST, dir.path()).await.unwrap();
            assert_eq!(saved, data.repeat(3));
            assert_eq!(files(dir.path()), [name]);
        }
    }

    #[tokio::test]
    async fn live_and_protected_streams_are_refused_before_any_media_is_fetched() {
        let live = b"#EXTM3U\n#EXTINF:2,\ns/0.ts\n".to_vec();
        let protected = b"#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://1\",\
KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:2,\ns/0.ts\n#EXT-X-ENDLIST\n"
            .to_vec();
        for (text, reason) in [(live, "live"), (protected, "DRM")] {
            let server = TestServer::start(move |_| Reply::ok(text.clone())).await;
            let dir = tempfile::tempdir().unwrap();
            let link = server.url("/v.m3u8");
            let failure = save(link.clone(), BEST, dir.path()).await.unwrap_err();
            assert!(failure.error.to_string().contains(reason));
            assert!(!falls_back(&failure.error), "yt-dlp doesn't get it either");
            let connections = Connections::shared();
            let origin = Origin::Playlist(link);
            let error = inspect(&origin, connections, Default::default())
                .await
                .unwrap_err();
            assert!(error.to_string().contains(reason));
            assert_eq!(counts(&server).len(), 1, "only the playlist was read");
            assert!(files(dir.path()).is_empty());
        }
    }

    #[tokio::test]
    async fn pieces_and_keys_elsewhere_keep_the_address_rules() {
        let inside = TestServer::forbidden().await;
        let port = inside.port;
        for text in [
            format!("#EXTM3U\n#EXTINF:2,\nhttp://127.0.0.1:{port}/0.ts\n#EXT-X-ENDLIST\n"),
            format!(
                "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"http://127.0.0.1:{port}/key\"\n\
                 #EXTINF:2,\n/s/0.ts\n#EXT-X-ENDLIST\n"
            ),
            "#EXTM3U\n#EXTINF:2,\n/moved.ts\n#EXT-X-ENDLIST\n".to_string(),
            "#EXTM3U\n#EXTINF:2,\nhttps://192.168.1.1/0.ts\n#EXT-X-ENDLIST\n".to_string(),
        ] {
            let server = TestServer::start(move |request| match request.path.as_str() {
                "/v.m3u8" => Reply::ok(text.clone().into_bytes()),
                "/moved.ts" => Reply::redirect(&format!("http://127.0.0.1:{port}/0.ts")),
                _ => Reply::ok(vec![0; 1600]),
            })
            .await;
            let dir = tempfile::tempdir().unwrap();
            let failure = save(server.url("/v.m3u8"), BEST, dir.path())
                .await
                .unwrap_err();
            assert!(!falls_back(&failure.error), "{:?}", failure.error);
            assert!(files(dir.path()).is_empty());
        }
        assert_eq!(inside.connections(), 0);
    }

    #[tokio::test]
    async fn a_soundcloud_track_is_saved_from_its_page_and_asks_again_when_links_expire() {
        use super::super::soundcloud::tests::{page, stream};
        let aac = [super::super::ts::tests::AAC_FRAME; 20].concat();
        let (body, port) = (aac.clone(), Arc::new(std::sync::atomic::AtomicU16::new(0)));
        let own_port = port.clone();
        // Each visit's links work for five pieces.
        let state = Mutex::new((0usize, 0usize));
        let server = TestServer::start(move |request| {
            let origin = format!(
                "http://127.0.0.1:{}",
                own_port.load(std::sync::atomic::Ordering::SeqCst)
            );
            let mut state = state.lock().unwrap();
            let (visit, used) = &mut *state;
            let path = request.path.as_str();
            if path == "/artist/track" {
                (*visit, *used) = (*visit + 1, 0);
                let mime = "audio/mp4; codecs=\"mp4a.40.2\"";
                let ask = format!("{origin}/ask/{visit}");
                let streams = serde_json::json!([stream("aac_160k", "hls", mime, &ask)]);
                Reply::ok(page(streams).into_bytes())
            } else if path == format!("/ask/{visit}?client_id=client&track_authorization=a.b-c") {
                let url = format!("{origin}/{visit}/playlist.m3u8");
                Reply::ok(serde_json::json!({ "url": url }).to_string().into_bytes())
            } else if path == format!("/{visit}/playlist.m3u8") {
                Reply::ok(playlist(12, |n| format!("{n}.aac")))
            } else if path.starts_with(&format!("/{visit}/")) && *used < 5 {
                *used += 1;
                Reply::ok(body.clone())
            } else {
                Reply::status(403)
            }
        })
        .await;
        port.store(server.port, std::sync::atomic::Ordering::SeqCst);
        let dir = tempfile::tempdir().unwrap();
        let origin = Origin::SoundCloud(server.url("/artist/track?si=shared"));
        let connections = Connections::new(crate::network::TIMEOUTS, Duration::from_secs(60));
        let progress = Progress::default();
        let ffmpeg = stand_in();
        let job = Job {
            connections: &connections,
            ffmpeg: &ffmpeg,
            directory: dir.path(),
            progress: &progress,
        };
        let abilities = ytdlp::Abilities {
            merge: true,
            opus: false,
        };
        let info = inspect(&origin, &connections, abilities).await.unwrap();
        assert_eq!(info.provider, "soundcloud");
        let ids: Vec<&str> = info.formats.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids[..2], ["hls-audio-m4a", "hls-mp3-320"]);
        assert_eq!(info.formats[0].duration_ms, Some(6000));

        let (path, _) = save_with(&job, &origin, BEST, "", HURRIED).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), aac.repeat(12));
        assert_eq!(path.extension().unwrap(), "m4a");
        assert!(path.to_string_lossy().contains("Flickermood"));
        assert_eq!(counts(&server)["/artist/track"], 1 + 3);
    }

    /// A yt-dlp that notes its arguments and saves a small file where told.
    fn write_ytdlp(directory: &Path) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (path, calls) = (directory.join("yt-dlp"), directory.join("calls"));
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\nwhile [ \"$#\" -gt 0 ]; do\n  \
             if [ \"$1\" = \"-P\" ]; then printf '\\000\\000\\000\\040ftypisom video' \
             > \"$2/v.mp4\"; fi\n  shift\ndone\n",
            calls.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (path, calls)
    }

    #[tokio::test]
    async fn what_the_engine_cannot_read_goes_to_yt_dlp_and_the_result_says_so() {
        let tools = tempfile::tempdir().unwrap();
        let (ytdlp, calls) = write_ytdlp(tools.path());
        let engine = crate::Engine::new()
            .unwrap()
            .with_ffmpeg_known(stand_in(), false)
            .await
            .unwrap()
            .with_ytdlp_known(ytdlp, "2026.12.12".into())
            .await
            .unwrap();
        let server = TestServer::start(|request| match request.path.as_str() {
            // Encryption the engine doesn't know, without a DRM system.
            "/odd.m3u8" => Reply::ok(
                b"#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"key\"\n#EXTINF:2,\ns/0.ts\n\
#EXT-X-ENDLIST\n"
                    .to_vec(),
            ),
            "/live.m3u8" => Reply::ok(b"#EXTM3U\n#EXTINF:2,\ns/0.ts\n".to_vec()),
            "/plain.m3u8" => Reply::ok(playlist(3, |n| format!("s/{n}.ts"))),
            _ => Reply::ok(piece("film", number(request).unwrap())),
        })
        .await;
        let out = tempfile::tempdir().unwrap();
        let link = |path: &str| server.url(path).to_string();

        let saved = engine
            .download(&link("/plain.m3u8"), out.path(), None)
            .await;
        assert_eq!(saved.unwrap().note, None);
        let live = engine.download(&link("/live.m3u8"), out.path(), None).await;
        assert!(live.unwrap_err().to_string().contains("live"));
        assert!(!calls.exists(), "neither needed yt-dlp");

        let saved = engine.download(&link("/odd.m3u8"), out.path(), None).await;
        let note = saved.unwrap().note.unwrap();
        assert!(note.starts_with("Saved with yt-dlp"), "{note}");
        let arguments = std::fs::read_to_string(&calls).unwrap();
        assert!(arguments.contains("--abort-on-unavailable-fragments\n"));
        assert_eq!(files(out.path()), ["plain.mp4", "v.mp4"]);
    }

    #[tokio::test]
    async fn a_cancelled_save_leaves_nothing() {
        let server = stream(12, |n, _, data| match n {
            0..=5 => Reply::ok(data),
            _ => Reply {
                silence: Some(Duration::from_secs(30)),
                ..Reply::ok(data)
            },
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let link = server.url("/v.m3u8");
        {
            let saving = save(link, BEST, dir.path());
            let cancelled = tokio::time::timeout(Duration::from_millis(250), saving).await;
            assert!(cancelled.is_err());
        }
        for _ in 0..100 {
            if files(dir.path()).is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("left behind: {:?}", files(dir.path()));
    }
}

#[tokio::test]
async fn a_master_playlist_lists_each_quality_and_the_sound() {
    let master = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\",DEFAULT=YES,URI=\"sound.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=1920x1080,CODECS=\"hvc1.2,mp4a.40.2\",AUDIO=\"a\"
video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=5,RESOLUTION=1280x720,CODECS=\"avc1.64,mp4a.40.2\",AUDIO=\"a\"
small.m3u8
";
    let server = TestServer::start(move |request| match request.path.as_str() {
        "/show/film.m3u8" => Reply::ok(master.into()),
        "/show/video.m3u8" => Reply::ok(playlist(30, |n| format!("{n}.ts"))),
        _ => Reply::status(404),
    })
    .await;
    let abilities = ytdlp::Abilities {
        merge: true,
        opus: false,
    };
    let origin = Origin::Playlist(server.url("/show/film.m3u8"));
    let info = inspect(&origin, Connections::shared(), abilities)
        .await
        .unwrap();
    assert_eq!(
        (info.title.as_str(), info.provider.as_str()),
        ("film", "hls")
    );
    let ids: Vec<&str> = info.formats.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "hls-1080p",
            "hls-1080p-mute",
            "hls-1080p-h264",
            "hls-720p",
            "hls-720p-mute",
            "hls-audio-m4a",
            "hls-mp3-320",
            "hls-mp3",
            "hls-mp3-128",
            "hls-wav",
            "hls-flac",
        ]
    );
    assert!(info
        .formats
        .iter()
        .all(|f| f.duration_ms == Some(60_000) && names_selection(&f.id)));
}

#[test]
fn an_id_says_which_tracks_and_what_to_make_of_them() {
    let wanted = |tracks, cap| Wanted { tracks, cap };
    for (id, expected) in [
        ("hls-best", (wanted(Tracks::Both, None), None)),
        ("hls-1080p", (wanted(Tracks::Both, Some(1080)), None)),
        ("ytdlp-720p", (wanted(Tracks::Both, Some(720)), None)),
        (
            "hls-720p-mute",
            (wanted(Tracks::VideoOnly, Some(720)), None),
        ),
        ("hls-best-mute", (wanted(Tracks::VideoOnly, None), None)),
        (
            "hls-2160p-h264",
            (
                wanted(Tracks::Both, Some(2160)),
                Some((Conversion::Mp4, None)),
            ),
        ),
        ("hls-audio-m4a", (wanted(Tracks::AudioOnly, None), None)),
        (
            "hls-mp3-320",
            (
                wanted(Tracks::AudioOnly, None),
                Some((Conversion::Mp3, Some(320))),
            ),
        ),
        (
            QUICK_MP3,
            (
                wanted(Tracks::AudioOnly, None),
                Some((Conversion::Mp3, Some(128))),
            ),
        ),
        (
            "hls-opus",
            (
                wanted(Tracks::AudioOnly, None),
                Some((Conversion::Opus, None)),
            ),
        ),
    ] {
        assert_eq!(plan(id), Some(expected), "{id}");
    }
    for other in ["original", "x-1-gif", "hls-", "ytdlp-item-2-best", "hls-0p"] {
        assert_eq!(plan(other), None, "{other}");
    }
}

/// Timing, checked on real media with the real FFmpeg.
mod with_ffmpeg {
    use super::*;
    use std::process::Command;

    fn tool(name: &str) -> Option<PathBuf> {
        ["/opt/homebrew/bin", "/usr/bin", "/usr/local/bin"]
            .into_iter()
            .map(|folder| Path::new(folder).join(name))
            .find(|path| path.is_file())
    }

    /// Cut a clip made by FFmpeg into HLS in `directory/name`: `extra` says
    /// which tracks and what segments. The clip's counter runs on from
    /// `starts_at`, as a broadcast's clock would.
    fn cut(directory: &Path, name: &str, seconds: u32, starts_at: u32, extra: &[&str]) {
        let folder = directory.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let picture = format!("testsrc2=size=320x180:rate=30:duration={seconds}");
        let tone = format!("sine=frequency=440:sample_rate=48000:duration={seconds}");
        let made = Command::new(tool("ffmpeg").unwrap())
            .current_dir(&folder)
            .args(["-v", "error", "-f", "lavfi", "-i", &picture])
            .args(["-f", "lavfi", "-i", &tone])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "60"])
            .args(["-pix_fmt", "yuv420p", "-c:a", "aac"])
            .args(["-output_ts_offset", &starts_at.to_string()])
            .args(extra)
            .args(["-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod"])
            .arg("index.m3u8")
            .status()
            .unwrap();
        assert!(made.success());
    }

    /// The segment and init lines of a playlist, with links from the folder
    /// above it.
    fn body(directory: &Path, name: &str) -> String {
        std::fs::read_to_string(directory.join(name).join("index.m3u8"))
            .unwrap()
            .lines()
            .filter(|line| {
                line.starts_with("#EXTINF")
                    || line.starts_with("#EXT-X-MAP")
                    || !line.starts_with('#')
            })
            .map(|line| {
                let line = line.replace("URI=\"", &format!("URI=\"{name}/"));
                if line.starts_with('#') {
                    line + "\n"
                } else {
                    format!("{name}/{line}\n")
                }
            })
            .collect()
    }

    async fn serve(directory: &Path) -> TestServer {
        let root = directory.to_owned();
        TestServer::start(
            move |request| match std::fs::read(root.join(&request.path[1..])) {
                Ok(data) => Reply::file(request, &data, "tag"),
                Err(_) => Reply::status(404),
            },
        )
        .await
    }

    /// Each stream's packet count, start and end, from ffprobe; and what
    /// FFmpeg complains about when it decodes the whole file.
    fn measure(file: &Path) -> (Vec<(usize, f64, f64)>, String) {
        let probe = Command::new(tool("ffprobe").unwrap())
            .args(["-v", "error", "-show_entries"])
            .args([
                "packet=stream_index,pts_time,duration_time",
                "-of",
                "csv=p=0",
            ])
            .arg(file)
            .output()
            .unwrap();
        let mut streams: Vec<(usize, f64, f64)> = Vec::new();
        for line in String::from_utf8(probe.stdout).unwrap().lines() {
            let mut fields = line.split(',');
            let index: usize = fields.next().unwrap().parse().unwrap();
            let start: f64 = fields.next().unwrap().parse().unwrap();
            let length: f64 = fields.next().unwrap().parse().unwrap();
            streams.resize(streams.len().max(index + 1), (0, f64::MAX, 0.0));
            let stream = &mut streams[index];
            stream.0 += 1;
            stream.1 = stream.1.min(start);
            stream.2 = stream.2.max(start + length);
        }
        let decoded = Command::new(tool("ffmpeg").unwrap())
            .args(["-v", "warning", "-i"])
            .arg(file)
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        (streams, String::from_utf8(decoded.stderr).unwrap())
    }

    /// Two seconds of programme, two of an ad on its own clock, then the
    /// programme's next two: 180 pictures over six seconds, without a gap.
    async fn check_spliced(ad: &[&str], programme: &[&str]) {
        if tool("ffmpeg").is_none() || tool("ffprobe").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        cut(dir.path(), "a", 2, 100, programme);
        cut(dir.path(), "ad", 2, 0, ad);
        cut(dir.path(), "b", 2, 102, programme);
        let text = format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n{}#EXT-X-DISCONTINUITY\n{}#EXT-X-DISCONTINUITY\n{}\
             #EXT-X-ENDLIST\n",
            body(dir.path(), "a"),
            body(dir.path(), "ad"),
            body(dir.path(), "b")
        );
        std::fs::write(dir.path().join("show.m3u8"), text).unwrap();
        let server = serve(dir.path()).await;
        let out = tempfile::tempdir().unwrap();
        let ffmpeg = tool("ffmpeg").unwrap();
        save_as(&ffmpeg, server.url("/show.m3u8"), BEST, out.path())
            .await
            .unwrap();
        let (streams, complaints) = measure(&out.path().join("show.mp4"));
        assert_eq!(complaints, "");
        let (pictures, start, end) = streams[0];
        assert_eq!(pictures, 180);
        assert!(start.abs() < 0.1 && (end - 6.0).abs() < 0.1, "{streams:?}");
        let (_, start, end) = streams[1];
        assert!(start.abs() < 0.1 && (end - 6.0).abs() < 0.15, "{streams:?}");
    }

    #[tokio::test]
    async fn an_ad_in_a_transport_stream_keeps_length_and_sync() {
        // Its streams are numbered differently too.
        check_spliced(&["-mpegts_start_pid", "0x200"], &[]).await;
    }

    #[tokio::test]
    async fn an_ad_in_an_fmp4_stream_keeps_length_and_sync() {
        let fmp4 = ["-hls_segment_type", "fmp4"];
        check_spliced(&fmp4, &fmp4).await;
    }

    #[tokio::test]
    async fn separate_sound_and_picture_stay_in_step() {
        if tool("ffmpeg").is_none() || tool("ffprobe").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for (name, tracks) in [("video", ["-map", "0"]), ("sound", ["-map", "1"])] {
            cut(dir.path(), name, 6, 10, &tracks);
        }
        std::fs::write(
            dir.path().join("show.m3u8"),
            "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\",DEFAULT=YES,URI=\"sound/index.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=320x180,CODECS=\"avc1.64,mp4a.40.2\",AUDIO=\"a\"
video/index.m3u8
",
        )
        .unwrap();
        let server = serve(dir.path()).await;
        let out = tempfile::tempdir().unwrap();
        let ffmpeg = tool("ffmpeg").unwrap();
        let link = || server.url("/show.m3u8");
        save_as(&ffmpeg, link(), "hls-180p", out.path())
            .await
            .unwrap();
        save_as(&ffmpeg, link(), "hls-mp3-128", out.path())
            .await
            .unwrap();
        save_as(&ffmpeg, link(), "hls-audio-m4a", out.path())
            .await
            .unwrap();
        let (streams, complaints) = measure(&out.path().join("show.mp4"));
        assert_eq!(
            (complaints.as_str(), streams.len(), streams[0].0),
            ("", 2, 180)
        );
        for (_, start, end) in streams {
            assert!(start.abs() < 0.1 && (end - 6.0).abs() < 0.1);
        }
        for name in ["show.mp3", "show.m4a"] {
            let (streams, complaints) = measure(&out.path().join(name));
            assert_eq!((complaints.as_str(), streams.len()), ("", 1), "{name}");
            assert!((streams[0].2 - 6.0).abs() < 0.15, "{name}: {streams:?}");
        }
    }
}
