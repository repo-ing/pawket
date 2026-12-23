//! `pawket ingest` and `pawket_ingest`, from start to finish, offline: the
//! real program, a site on 127.0.0.1, and stand-ins for FFmpeg, yt-dlp and
//! whisper-cli.
#![cfg(unix)]

#[path = "ingest/setup.rs"]
mod setup;

use serde_json::{json, Value};
use setup::{is_listed, is_running, read_json, until, Page, Setup};
use std::path::{Path, PathBuf};

fn video() -> Page {
    let mut file = b"\0\0\0\x20ftypisom".to_vec();
    file.resize(200_000, 7);
    Page::Is("video/mp4", file)
}

fn page(media: &str) -> Page {
    let html = format!("<html><head><title>My talk</title></head><body>{media}</body></html>");
    Page::Is("text/html", html.into_bytes())
}

const VIDEO: &str = r#"<video src="/talk.mp4" width="1280" height="720"></video>"#;
const CAPTIONED: &str = r#"<video src="/talk.mp4" width="1280" height="720">
    <track kind="captions" src="/de.vtt" srclang="de"></video>"#;

/// Captions of one line every four seconds.
fn vtt(lines: usize, text: impl Fn(usize) -> String) -> Page {
    let time = |s: usize| format!("{:02}:{:02}:{:02}.000", s / 3600, s / 60 % 60, s % 60);
    let cues: String = (0..lines)
        .map(|n| format!("{} --> {}\n{}\n\n", time(n * 4), time(n * 4 + 4), text(n)))
        .collect();
    Page::Is("text/vtt", format!("WEBVTT\n\n{cues}").into_bytes())
}

fn talk() -> Setup {
    Setup::new(&[("/talk", page(VIDEO)), ("/talk.mp4", video())])
}

fn captioned() -> Setup {
    Setup::new(&[
        ("/talk", page(CAPTIONED)),
        ("/talk.mp4", video()),
        ("/de.vtt", vtt(30, |n| format!("Zeile {n}."))),
    ])
}

fn codes(result: &Value) -> Vec<&str> {
    let warnings = result["warnings"].as_array().unwrap();
    warnings
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect()
}

fn times(result: &Value) -> Vec<u64> {
    let frames = result["frames"].as_array().unwrap();
    frames
        .iter()
        .map(|f| f["at_ms"].as_u64().unwrap())
        .collect()
}

fn words(result: &Value) -> String {
    let chunks = result["chunks"].as_array().unwrap();
    let texts: Vec<_> = chunks.iter().map(|c| c["text"].as_str().unwrap()).collect();
    texts.join(" ")
}

#[test]
fn captions_without_pictures_download_no_media() {
    let site = captioned();
    let link = site.link("/talk");
    let result = site.ingest([link.as_str(), "--max-frames", "0"]);
    assert_eq!(site.asked(), ["/talk", "/de.vtt"]);
    assert_eq!(
        result["transcript"],
        json!({"origin": "captions", "lang": "de", "model": null})
    );
    let all: Vec<String> = (0..30).map(|n| format!("Zeile {n}.")).collect();
    assert_eq!(words(&result), all.join(" "));
    assert_eq!(result["source"]["title"], "My talk");
    assert_eq!(result["source"]["url"], link);
    assert_eq!(
        (result["media"].clone(), codes(&result).len()),
        (Value::Null, 0)
    );
    // The file holds exactly what came back, and is the only one there.
    assert_eq!(site.saved(), ["My-talk-ingest.json"]);
    assert_eq!(result["manifest"], "My-talk-ingest.json");
    let file = std::fs::read(site.out.join("My-talk-ingest.json")).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&file).unwrap(), result);
}

#[test]
fn a_language_that_is_not_there_gives_the_default_captions_and_a_warning() {
    let site = captioned();
    let link = site.link("/talk");
    let result = site.ingest([link.as_str(), "--max-frames", "0", "--lang", "ja"]);
    assert_eq!(result["transcript"]["lang"], "de");
    assert_eq!(codes(&result), ["lang_unavailable"]);
    assert_eq!(result["chunks"][0]["start_ms"], 0);
}

#[test]
fn pictures_come_with_the_chunk_they_belong_to() {
    let site = captioned();
    site.scenes(120, &[50, 51, 90]);
    let result = site.ingest([site.link("/talk").as_str(), "--max-frames", "4"]);
    // The opening, both changes at least 2 s apart, and the widest gap.
    assert_eq!(times(&result), [0, 25_000, 50_000, 90_000]);
    assert_eq!(result["frames"][2]["filename"], "My-talk-frame-50000ms.jpg");
    let chunks = result["chunks"].as_array().unwrap();
    let placed: Vec<_> = chunks
        .iter()
        .flat_map(|c| c["frames"].as_array().unwrap())
        .collect();
    assert_eq!(placed.len(), 4);
    for chunk in chunks {
        for frame in chunk["frames"].as_array().unwrap() {
            let at = result["frames"].as_array().unwrap();
            let at = at.iter().find(|f| f["filename"] == *frame).unwrap()["at_ms"].as_u64();
            assert!(at >= chunk["start_ms"].as_u64() && at < chunk["end_ms"].as_u64());
        }
    }
    // The video itself was temporary, and Whisper had nothing to do.
    assert_eq!(site.saved().len(), 5);
    assert_eq!(site.read("whisper.log"), "");
    assert_eq!(site.asked().iter().filter(|p| *p == "/talk.mp4").count(), 1);
}

#[test]
fn a_video_without_scene_changes_gets_evenly_spaced_pictures() {
    let site = captioned();
    let result = site.ingest([site.link("/talk").as_str(), "--max-frames", "5"]);
    assert_eq!(times(&result), [0, 24_000, 48_000, 72_000, 96_000]);
}

#[test]
fn a_link_without_captions_is_transcribed_on_this_computer() {
    let site = talk();
    let link = site.link("/talk");
    let mut args = vec![link, "--max-frames".into(), "0".into()];
    args.extend(site.whisper());
    let result = site.ingest(&args);
    assert_eq!(
        result["transcript"],
        json!({"origin": "speech", "lang": "en", "model": "ggml-tiny"})
    );
    assert_eq!(
        words(&result),
        "Pawket saves media on your own computer; it never sends anything to another service."
    );
    assert_eq!(result["chunks"][0]["end_ms"], 12_000);
    assert_eq!(site.saved(), ["My-talk-ingest.json"]);
    // Whisper is told to work out the language, and gets sound, not a path.
    let log = site.read("whisper.log");
    assert!(log.contains("-l auto") && log.contains("-f - <"), "{log}");
    assert!(log.trim().ends_with("< 320016"), "{log}");

    args.extend(["--lang".into(), "fr-CA".into()]);
    site.ingest(&args);
    assert!(site.read("whisper.log").contains("-l fr "));
}

#[test]
fn an_english_only_model_says_so_when_asked_for_another_language() {
    let site = talk();
    let mut args = vec![site.link("/talk"), "--lang".into(), "fr".into()];
    args.extend(site.whisper_with("ggml-tiny.en.bin"));
    let result = site.ingest(&args);
    assert_eq!(codes(&result), ["lang_unavailable"]);
    assert!(site.read("whisper.log").contains("-l en "));
}

#[test]
fn without_whisper_the_pictures_still_come_with_what_to_set_up() {
    let site = talk();
    let result = site.ingest([site.link("/talk").as_str(), "--max-frames", "2"]);
    assert_eq!(result["transcript"], Value::Null);
    assert_eq!(
        (
            times(&result).len(),
            result["chunks"].as_array().unwrap().len()
        ),
        (2, 0)
    );
    assert_eq!(codes(&result), ["speech_unavailable"]);
    let message = result["warnings"][0]["message"].as_str().unwrap();
    assert!(message.contains("--whisper-model"), "{message}");
}

#[test]
fn without_whisper_sound_alone_is_an_error_and_is_not_downloaded() {
    let mut sound = b"ID3\x04\0\0\0\0\0\0".to_vec();
    sound.resize(50_000, 1);
    let site = Setup::new(&[("/a.mp3", Page::Is("audio/mpeg", sound))]);
    let message = site.fails([site.link("/a.mp3")]);
    assert!(message.contains("--whisper-model"), "{message}");
    assert!(site.saved().is_empty());
    let mut mcp = site.mcp(&[]);
    // With it, the same link works.
    let result = mcp
        .call("pawket_ingest", json!({"url": site.link("/a.mp3")}))
        .unwrap();
    assert_eq!(result["transcript"]["origin"], "speech");
    assert_eq!(result["frames"], json!([]));
}

#[test]
fn nobody_speaking_is_a_warning_and_a_failing_whisper_too() {
    let site = talk();
    site.write(
        "heard.json",
        r#"{"result":{"language":"en"},"transcription":[{"offsets":{"from":0,"to":9},"text":" [BLANK_AUDIO]"}]}"#,
    );
    let mut args = vec![site.link("/talk"), "--max-frames".into(), "2".into()];
    args.extend(site.whisper());
    let result = site.ingest(&args);
    assert_eq!(
        (codes(&result), times(&result).len()),
        (vec!["no_speech"], 2)
    );
    assert_eq!(result["transcript"], Value::Null);

    site.write("heard.json", "not json");
    let result = site.ingest(&args);
    assert_eq!(
        (codes(&result), times(&result).len()),
        (vec!["speech_failed"], 2)
    );
    // With nothing else to give, it is an error.
    args[2] = "0".into();
    assert!(site.fails(&args).contains("couldn’t be read"));
}

#[test]
fn long_speech_is_cut_and_says_so() {
    let site = talk();
    let mut args = vec![
        site.link("/talk"),
        "--max-speech-minutes".into(),
        "1".into(),
    ];
    args.extend(site.whisper());
    assert_eq!(codes(&site.ingest(&args)), Vec::<&str>::new());
    assert!(site.read("ffmpeg.log").contains("-t 60000ms -i fd:"));
    // A full minute came out, so there may well be more.
    site.write("wav_bytes", &(60 * 32_000).to_string());
    let result = site.ingest(&args);
    assert_eq!(codes(&result), ["speech_truncated"]);
    assert_eq!(result["transcript"]["origin"], "speech");
}

#[test]
fn long_results_come_in_pages_and_the_file_has_all_of_it() {
    let line = |n: usize| format!("Line {n} {}.", "words ".repeat(20));
    let site = Setup::new(&[("/talk", page(CAPTIONED)), ("/de.vtt", vtt(1500, line))]);
    let mut mcp = site.mcp(&[]);
    let url = json!({"url": site.link("/talk"), "max_frames": 0});
    let first = mcp.call("pawket_ingest", url).unwrap();
    assert_eq!(first["truncated"], true);
    site.asked();
    let used = mcp.used();
    let (mut read, mut next) = (words(&first), first["next_from_ms"].as_u64());
    let mut pages = 1;
    while let Some(from_ms) = next {
        let more = json!({"manifest": first["manifest"], "from_ms": from_ms});
        let more = mcp.call("pawket_ingest", more).unwrap();
        assert!(more["chunks"].to_string().len() <= 61_000);
        read = format!("{read} {}", words(&more));
        next = more["next_from_ms"].as_u64();
        pages += 1;
    }
    let all: Vec<String> = (0..1500).map(line).collect();
    assert_eq!(read, all.join(" "));
    assert!(pages >= 4, "{pages}");
    // Reading on used no network and no saves.
    assert!(site.asked().is_empty());
    assert_eq!(mcp.used(), used);
    let file = std::fs::read(site.out.join("My-talk-ingest.json")).unwrap();
    let file: Value = serde_json::from_slice(&file).unwrap();
    assert_eq!(
        (words(&file), file["truncated"].clone()),
        (all.join(" "), json!(false))
    );
}

#[test]
fn a_photo_comes_back_as_media() {
    let mut photo = b"\xff\xd8\xff\xe0".to_vec();
    photo.resize(5_000, 3);
    let site = Setup::new(&[("/photo.jpg", Page::Is("image/jpeg", photo))]);
    let result = site.ingest([site.link("/photo.jpg")]);
    assert_eq!(result["media"]["kind"], "image");
    assert_eq!(
        (&result["chunks"], &result["frames"]),
        (&json!([]), &json!([]))
    );
    assert_eq!(result["transcript"], Value::Null);
    let name = result["media"]["filename"].as_str().unwrap();
    assert!(site.saved().contains(&name.to_string()));
    assert_eq!(site.saved().len(), 2);
}

/// What yt-dlp says about a video of two minutes, at three heights.
fn a_video(site: &Setup) -> String {
    let track = |height: u32| {
        json!({"format_id": height.to_string(), "ext": "mp4", "height": height,
               "vcodec": "avc1", "acodec": "mp4a", "url": site.link("/v"), "protocol": "https"})
    };
    let formats: Vec<_> = [360, 720, 1080].map(track).into();
    json!({"title": "Part 1", "duration": 120, "formats": formats}).to_string()
}

#[test]
fn a_playlist_gives_its_first_video_at_720p_or_less() {
    let site = Setup::new(&[
        ("/list", page("")),
        ("/watch/1", page("")),
        ("/watch/2", page("")),
    ]);
    let entry =
        |n: u32| json!({"url": site.link(&format!("/watch/{n}")), "title": format!("Part {n}")});
    site.write(
        "list.json",
        &json!({"_type": "playlist", "title": "All parts", "entries": [entry(1), entry(2)]})
            .to_string(),
    );
    site.write("video.json", &a_video(&site));
    let mut args = vec![site.link("/list"), "--max-frames".into(), "3".into()];
    args.extend(site.ytdlp());
    let result = site.ingest(&args);
    assert_eq!(result["source"]["title"], "Part 1");
    assert_eq!(result["source"]["url"], site.link("/watch/1"));
    assert_eq!(result["duration_ms"], 120_000);
    assert_eq!(codes(&result), ["first_item_only", "speech_unavailable"]);
    assert_eq!(times(&result).len(), 3);
    let log = site.read("ytdlp.log");
    let download = log.lines().find(|line| line.contains(" -f ")).unwrap();
    // Only the picture: there is no one to listen to the sound.
    assert!(download.contains("-f bv[height<=720]"), "{download}");
}

#[test]
fn a_video_that_cannot_be_downloaded_still_gives_its_captions() {
    let site = Setup::new(&[
        ("/talk", page(CAPTIONED)),
        ("/de.vtt", vtt(3, |n| format!("Zeile {n}."))),
        ("/bare", page(VIDEO)),
    ]);
    let result = site.ingest([site.link("/talk")]);
    assert_eq!(words(&result), "Zeile 0. Zeile 1. Zeile 2.");
    assert_eq!(
        (times(&result).len(), codes(&result)),
        (0, vec!["frames_unavailable"])
    );
    assert_eq!(site.saved(), ["My-talk-ingest.json"]);
    // Without captions there is nothing to give, with or without Whisper.
    let mut mcp = site.mcp(&[]);
    let refused = mcp.refused(json!({"url": site.link("/bare")}));
    let mut without = vec![site.link("/bare")];
    assert!(site.fails(&without).contains("No pictures"));
    without.extend(site.whisper());
    assert!(!site.fails(&without).is_empty());
    assert_ne!(refused, "speech_unavailable");
    assert_eq!(mcp.used()["saves"], 0);
}

#[test]
fn an_agent_stays_on_the_allowed_sites_and_saves_nothing_when_read_only() {
    let site = captioned();
    let link = site.link("/talk");
    let done = site.ingest([link.as_str(), "--max-frames", "0"]);
    site.asked();
    let mut elsewhere = site.mcp(&["--allow-site", "example.com"]);
    assert_eq!(elsewhere.refused(json!({"url": link})), "site_not_allowed");

    let mut reader = site.mcp(&["--read-only"]);
    assert_eq!(reader.refused(json!({"url": link})), "read_only");
    assert!(site.asked().is_empty(), "asked before refusing");
    assert_eq!(site.saved(), ["My-talk-ingest.json"]);
    // What is already there may be read.
    let again = reader
        .call("pawket_ingest", json!({"manifest": "My-talk-ingest.json"}))
        .unwrap();
    assert_eq!(again, done);
}

#[test]
fn only_an_earlier_ingest_can_be_read_and_only_one_input_is_given() {
    let site = captioned();
    std::fs::create_dir_all(&site.out).unwrap();
    std::fs::write(site.out.join("notes.json"), r#"{"manifest": "x"}"#).unwrap();
    site.write("secret.json", "{}");
    let mut mcp = site.mcp(&[]);
    for (code, arguments) in [
        ("invalid_manifest", json!({"manifest": "notes.json"})),
        ("file_not_found", json!({"manifest": "../secret.json"})),
        ("file_not_found", json!({"manifest": "nothing.json"})),
        (
            "invalid_request",
            json!({"manifest": "notes.json", "lang": "en"}),
        ),
        (
            "invalid_request",
            json!({"manifest": "notes.json", "max_frames": 1}),
        ),
        (
            "invalid_request",
            json!({"manifest": "notes.json", "url": "https://a.example/"}),
        ),
        (
            "invalid_request",
            json!({"url": site.link("/talk"), "max_frames": 51}),
        ),
        ("invalid_request", json!({})),
        ("invalid_url", json!({"url": "file:///etc/passwd"})),
    ] {
        assert_eq!(mcp.refused(arguments.clone()), code, "{arguments}");
    }
    assert!(site.asked().is_empty());
    assert_eq!(mcp.used(), json!({"saves": 0, "bytes": 0}));
}

#[test]
fn pictures_stop_when_the_saves_run_out() {
    let site = captioned();
    let link = site.link("/talk");
    let mut mcp = site.mcp(&["--max-saves", "4"]);
    let result = mcp.call("pawket_ingest", json!({"url": link})).unwrap();
    // One save is the manifest's. The other three cover the whole video.
    assert_eq!(times(&result), [0, 40_000, 80_000]);
    assert_eq!(codes(&result), ["budget_exhausted"]);
    assert_eq!(mcp.used()["saves"], 4);
    assert_eq!(site.saved().len(), 4);
    assert_eq!(mcp.refused(json!({"url": link})), "budget_exhausted");

    // With room for the manifest alone, the video isn't even downloaded.
    site.asked();
    let mut one = site.mcp(&["--max-saves", "1"]);
    let result = one.call("pawket_ingest", json!({"url": link})).unwrap();
    assert_eq!(
        (times(&result).len(), codes(&result)),
        (0, vec!["budget_exhausted"])
    );
    assert_eq!(result["transcript"]["origin"], "captions");
    assert!(!site.asked().contains(&"/talk.mp4".to_string()));
}

#[test]
fn a_temporary_download_counts_against_the_megabytes() {
    let mut big = b"\0\0\0\x20ftypisom".to_vec();
    big.resize(1_500_000, 7);
    let site = Setup::new(&[
        ("/talk", page(VIDEO)),
        ("/talk.mp4", Page::Is("video/mp4", big)),
    ]);
    let url = json!({"url": site.link("/talk"), "max_frames": 1});
    let mut roomy = site.mcp(&["--max-session-mb", "2"]);
    roomy.call("pawket_ingest", url.clone()).unwrap();
    let used = roomy.used();
    assert_eq!(used["saves"], 2);
    assert!(used["bytes"].as_u64().unwrap() > 1_500_000, "{used}");
    // Under half a megabyte is left, so the same again is refused, if not
    // for its stated size then once it has been downloaded.
    let _ = roomy.call("pawket_ingest", url.clone());
    assert_eq!(roomy.refused(url), "budget_exhausted");
}

#[test]
fn a_cancelled_call_stops_whisper_and_leaves_nothing() {
    let site = talk();
    site.write("hang", "");
    let mut mcp = site.mcp(&[]);
    let id = mcp.start("pawket_ingest", json!({"url": site.link("/talk")}));
    until("Whisper starts", || !site.read("whisper.pid").is_empty());
    let pid = site.read("whisper.pid").trim().to_string();
    assert!(is_running(&pid));
    mcp.notify(
        "notifications/cancelled",
        json!({"requestId": id, "reason": "enough"}),
    );
    until("Whisper stops", || !is_running(&pid));
    until("the folder is empty", || site.saved().is_empty());
    // The save is given back; what was downloaded is spent.
    let used = mcp.used();
    assert_eq!(used, json!({"saves": 0, "bytes": 200_000}));
    // Ended programs don't pile up while the server works on.
    until("nothing is left of Whisper", || {
        mcp.used();
        !is_listed(&pid)
    });
}

#[test]
fn a_call_cancelled_between_pictures_deletes_the_ones_it_took() {
    let site = captioned();
    site.write("stuck", "");
    let mut mcp = site.mcp(&[]);
    let id = mcp.start("pawket_ingest", json!({"url": site.link("/talk")}));
    let pictures = || {
        site.saved()
            .iter()
            .filter(|name| name.ends_with(".jpg"))
            .count()
    };
    until("two pictures are taken", || pictures() == 2);
    mcp.notify("notifications/cancelled", json!({"requestId": id}));
    until("the folder is empty", || site.saved().is_empty());
    assert_eq!(mcp.used()["saves"], 0);
}

#[test]
fn pictures_stop_when_the_megabytes_run_out() {
    let site = captioned();
    // Of 1 MiB, the video takes 200 kB, so two of these fit and a third doesn't.
    site.write("picture_bytes", "400000");
    let mut mcp = site.mcp(&["--max-session-mb", "1"]);
    let result = mcp
        .call("pawket_ingest", json!({"url": site.link("/talk")}))
        .unwrap();
    assert_eq!(times(&result).len(), 2);
    assert_eq!(codes(&result), ["budget_exhausted"]);
    // The third is gone, and everything listed is there.
    let frames = result["frames"].as_array().unwrap();
    let mut listed: Vec<_> = frames
        .iter()
        .map(|f| f["filename"].as_str().unwrap())
        .collect();
    listed.push("My-talk-ingest.json");
    listed.sort();
    assert_eq!(site.saved(), listed);
    assert_eq!(mcp.used()["saves"], 3);
}

#[test]
fn a_cancelled_download_still_costs_its_bytes() {
    let site = Setup::new(&[("/talk", page(VIDEO)), ("/talk.mp4", Page::Stalls(600_000))]);
    let mut mcp = site.mcp(&[]);
    let id = mcp.start("pawket_ingest", json!({"url": site.link("/talk")}));
    until("the download starts", || {
        site.asked().contains(&"/talk.mp4".to_string())
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    mcp.notify("notifications/cancelled", json!({"requestId": id}));
    until("the folder is empty", || site.saved().is_empty());
    let used = mcp.used();
    assert_eq!(used["saves"], 0);
    assert!(used["bytes"].as_u64().unwrap() > 100_000, "{used}");
}

/// Cancel a call once the site was asked for this.
fn cancel_after_asking(site: &Setup, mcp: &mut setup::Mcp, tool: &str, input: Value, path: &str) {
    let id = mcp.start(tool, input);
    until(&format!("{tool} asks for {path}"), || {
        site.asked().contains(&path.to_string())
    });
    // Time for what the site sends to arrive.
    std::thread::sleep(std::time::Duration::from_millis(500));
    mcp.notify("notifications/cancelled", json!({"requestId": id}));
}

#[test]
fn a_cancelled_download_stops_and_is_charged_what_it_fetched() {
    let half = Page::Stalls(600_000);
    let pages = [("/a.mp4", half.clone()), ("/b.mp4", half), ("/c", page(""))];
    let site = Setup::new(&pages);
    let mut mcp = site.mcp(&["--max-saves", "2"]);
    let (a, b) = (site.link("/a.mp4"), site.link("/b.mp4"));
    let mut spent = 0;
    for (tool, input, path, files) in [
        ("pawket_download", json!({"url": a}), "/a.mp4", 1),
        (
            "pawket_download_batch",
            json!({"items": [{"url": a}, {"url": b}]}),
            "/b.mp4",
            2,
        ),
    ] {
        cancel_after_asking(&site, &mut mcp, tool, input, path);
        until("the saves are given back", || mcp.used()["saves"] == 0);
        let used = mcp.used()["bytes"].as_u64().unwrap();
        let fetched = used - spent;
        assert!(
            (files * 100_000..=files * 600_000).contains(&fetched),
            "{tool}: {fetched}"
        );
        spent = used;
    }
    // Only what a later save carries on from is left, and it is hidden.
    assert!(site.saved().iter().all(|name| name.starts_with('.')));
}

#[test]
fn a_cancelled_call_of_any_tool_makes_room_for_the_next() {
    let site = Setup::new(&[("/quiet", Page::Silent), ("/talk", page(CAPTIONED))]);
    let mut mcp = site.mcp(&[]);
    let link = site.link("/quiet");
    let began = std::time::Instant::now();
    // More tools than there are places for calls.
    for (tool, input) in [
        ("pawket_inspect", json!({"url": link})),
        ("pawket_thumbnail", json!({"url": link})),
        ("pawket_transcript", json!({"url": link})),
        ("pawket_download", json!({"url": link})),
        ("pawket_ingest", json!({"url": link})),
    ] {
        cancel_after_asking(&site, &mut mcp, tool, input, "/quiet");
    }
    let next = mcp.call("pawket_inspect", json!({"url": site.link("/talk")}));
    assert_eq!(next.unwrap()["title"], "My talk");
    // Long before the site's silence would have ended the calls.
    assert!(began.elapsed() < std::time::Duration::from_secs(12));
    assert_eq!(mcp.used()["saves"], 0);
}

#[test]
fn a_cancelled_clip_or_picture_stops_ffmpeg_and_leaves_nothing() {
    let site = talk();
    std::fs::create_dir_all(&site.out).unwrap();
    std::fs::write(site.out.join("talk.mp4"), b"\0\0\0\x20ftypisom video").unwrap();
    // The next picture is the third, which never comes.
    site.write("stuck", "");
    site.write("pictures", ".\n.\n");
    let mut mcp = site.mcp(&["--max-saves", "1"]);
    for (tool, input) in [
        (
            "pawket_clip",
            json!({"file": "talk.mp4", "start_ms": 0, "end_ms": 1000}),
        ),
        ("pawket_frame", json!({"file": "talk.mp4", "at_ms": 0})),
    ] {
        site.write("ffmpeg.pid", "");
        let id = mcp.start(tool, input);
        until("FFmpeg starts", || !site.read("ffmpeg.pid").is_empty());
        let ffmpeg = site.read("ffmpeg.pid").trim().to_string();
        assert!(is_running(&ffmpeg));
        mcp.notify("notifications/cancelled", json!({"requestId": id}));
        until("FFmpeg stops", || !is_running(&ffmpeg));
        until("its file goes", || site.saved() == ["talk.mp4"]);
        assert_eq!(mcp.used(), json!({"saves": 0, "bytes": 0}), "{tool}");
    }
}

/// Sites change, and an old yt-dlp stops working. Whichever step it fails at,
/// the newest release gets a try before the ingest gives up.
#[test]
fn an_outdated_ytdlp_is_replaced_and_the_step_done_again() {
    for broken in ["-J", "-P"] {
        let site = Setup::new(&[("/watch", page(""))]);
        site.write("video.json", &a_video(&site));
        if !site.outdate_ytdlp(broken, setup::YTDLP_VERSION) {
            return;
        }
        let link = site.link("/watch");
        let args = [link.as_str(), "--max-frames", "3"];
        // The copy someone names is the one that is used.
        let old = site.dir.path().join("yt-dlp").display().to_string();
        let named = [&args[..], &["--yt-dlp", &old]].concat();
        let refused = site.run_finding_programs(&named);
        assert!(!refused.status.success(), "{broken}");
        assert!(!site.asked().iter().any(|path| path.contains("releases")));

        let done = site.run_finding_programs(&args);
        let result = read_json(&done);
        assert_eq!(times(&result).len(), 3, "{broken}");
        assert_eq!(codes(&result), ["speech_unavailable"]);
        let said = String::from_utf8(done.stderr).unwrap();
        assert!(said.contains(setup::YTDLP_VERSION), "{said}");
        let still = std::fs::read_to_string(&old).unwrap();
        assert!(still.contains("2026.01.01"), "the found copy was changed");
    }
}

#[test]
fn a_ytdlp_that_is_already_the_newest_fails_only_once() {
    let site = Setup::new(&[("/watch", page(""))]);
    site.write("video.json", &a_video(&site));
    if !site.outdate_ytdlp("-P", "2026.01.01") {
        return;
    }
    let link = site.link("/watch");
    let done = site.run_finding_programs(&[&link, "--max-frames", "3"]);
    let said = String::from_utf8(done.stderr).unwrap();
    assert!(!done.status.success() && said.contains("No pictures"));
    let log = site.read("ytdlp.log");
    let downloads = log.lines().filter(|line| line.contains(" -P ")).count();
    assert_eq!(downloads, 1, "{log}");
}

/// Whisper is in a process group of its own, so nothing else would end it.
#[test]
fn whisper_ends_with_the_server_and_with_the_command() {
    let stop = |pid: u32| {
        let pid = pid.to_string();
        let sent = std::process::Command::new("/bin/kill").arg(pid).status();
        assert!(sent.unwrap().success());
    };
    for how in ["signal", "closed", "command"] {
        let site = talk();
        site.write("hang", "");
        let link = site.link("/talk");
        let (mut mcp, mut command) = (None, None);
        if how == "command" {
            let mut ingest = site.pawket(&site.fake_ffmpeg());
            ingest
                .args(site.whisper())
                .args(["ingest", &link, "-o"])
                .arg(&site.out);
            command = Some(ingest.stderr(std::process::Stdio::null()).spawn().unwrap());
        } else {
            let client = mcp.insert(site.mcp(&[]));
            client.start("pawket_ingest", json!({"url": link}));
        }
        until("Whisper starts", || !site.read("whisper.pid").is_empty());
        let whisper = site.read("whisper.pid").trim().to_string();
        let ended = std::time::Instant::now();
        match (&mut mcp, &mut command) {
            (Some(mcp), _) if how == "closed" => mcp.close(),
            (Some(mcp), _) => stop(mcp.child.id()),
            (_, Some(command)) => stop(command.id()),
            _ => unreachable!(),
        }
        until("Whisper stops", || !is_running(&whisper));
        // The SDK alone would give the call five seconds after the client
        // has closed its side.
        assert!(ended.elapsed() < std::time::Duration::from_secs(4), "{how}");
        let child = mcp
            .as_mut()
            .map(|mcp| &mut mcp.child)
            .or(command.as_mut())
            .unwrap();
        until("Pawket ends", || child.try_wait().unwrap().is_some());
        assert_eq!(site.saved(), Vec::<String>::new(), "{how}");
    }
}

#[test]
fn capabilities_say_whether_speech_can_be_transcribed() {
    let site = talk();
    let mut mcp = site.mcp(&["--max-speech-minutes", "5"]);
    let report = mcp.call("pawket_capabilities", json!({})).unwrap();
    assert_eq!(
        report["speech"],
        json!({"available": true, "model": "ggml-tiny"})
    );
    assert_eq!(report["limits"]["max_speech_minutes"], 5);
    let done = site
        .pawket(&site.fake_ffmpeg())
        .arg("capabilities")
        .output();
    let report = read_json(&done.unwrap());
    assert_eq!(report["speech"], json!({"available": false, "model": null}));
    // A model that isn't there stops the start, not the first long call.
    let done = site
        .pawket(&site.fake_ffmpeg())
        .args(["--whisper-model", "/nowhere/ggml.bin", "capabilities"])
        .output()
        .unwrap();
    assert!(!done.status.success());
    assert!(String::from_utf8_lossy(&done.stderr).contains("/nowhere/ggml.bin"));
}

/// The same with a real FFmpeg, where there is one: a video of three scenes
/// and one of a single picture.
#[test]
fn a_real_ffmpeg_finds_the_scenes_and_makes_the_pictures() {
    let places = ["/opt/homebrew/bin", "/usr/bin", "/usr/local/bin"];
    let ffmpeg = places.iter().map(|dir| Path::new(dir).join("ffmpeg"));
    let Some(ffmpeg) = ffmpeg.into_iter().find(|path| path.is_file()) else {
        eprintln!("skipped: no FFmpeg");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let make = |name: &str, filter: &str| -> Page {
        let path: PathBuf = folder.path().join(name);
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", filter])
            .args(["-f", "lavfi", "-i", "sine=duration=12", "-shortest"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
            .arg(&path)
            .status();
        assert!(made.unwrap().success());
        Page::Is("video/mp4", std::fs::read(&path).unwrap())
    };
    let cuts = make(
        "cuts.mp4",
        "color=black:s=320x240:r=10:d=5[a];color=white:s=320x240:r=10:d=4[b];\
         color=black:s=320x240:r=10:d=3[c];[a][b][c]concat=n=3",
    );
    let still = make("still.mp4", "color=navy:s=320x240:r=10:d=12");
    let site = Setup::new(&[("/cuts.mp4", cuts), ("/still.mp4", still)]);
    let ingest = |link: String, frames: &str| {
        let done = site
            .pawket(&ffmpeg)
            .args(["ingest", &link, "--max-frames", frames, "-o"])
            .arg(&site.out)
            .output();
        read_json(&done.unwrap())
    };
    let result = ingest(site.link("/cuts.mp4"), "3");
    assert_eq!(times(&result), [0, 5_000, 9_000]);
    let result = ingest(site.link("/still.mp4"), "3");
    let at = times(&result);
    assert_eq!(at.len(), 3);
    assert!(
        (3_600..=4_000).contains(&at[1]) && (7_300..=8_000).contains(&at[2]),
        "{at:?}"
    );
    for frame in result["frames"].as_array().unwrap() {
        let file = std::fs::read(site.out.join(frame["filename"].as_str().unwrap())).unwrap();
        assert!(file.starts_with(b"\xff\xd8\xff") && file.len() > 500);
    }
}
