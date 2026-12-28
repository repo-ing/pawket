//! The external codec tools get only seekable descriptors and explicit demuxers,
//! as in Pawket's conversion pipeline. No file, network or playlist protocols.

use super::transfer::Materialized;
use super::*;
use std::{fs::File, process::Stdio};
use tokio::{io::AsyncReadExt, process::Command};

const PIXELS: u64 = 33_554_432;
const MAX_PROBE: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
    format: Format,
}
#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
}
#[derive(Deserialize)]
struct Stream {
    index: u32,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    codec_tag_string: Option<String>,
    start_time: Option<String>,
    duration: Option<String>,
    pix_fmt: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    tags: Option<Tags>,
    #[serde(default)]
    disposition: Disposition,
}
#[derive(Deserialize, Default)]
struct Disposition {
    #[serde(default)]
    attached_pic: u8,
    #[serde(default)]
    default: u8,
}
#[derive(Deserialize)]
struct Tags {
    language: Option<String>,
}
impl Stream {
    fn lang(&self) -> String {
        language(self.tags.as_ref().and_then(|v| v.language.as_deref()))
    }
    fn editable(&self) -> bool {
        self.codec_name == "h264" && self.pix_fmt.as_deref() == Some("yuv420p")
    }
}
impl Probe {
    fn seconds(&self) -> Option<f64> {
        self.format
            .duration
            .as_ref()?
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.)
    }
    fn video(&self, max: Option<u32>) -> Result<&Stream> {
        self.streams
            .iter()
            .filter(|s| {
                s.codec_type == "video"
                    && s.disposition.attached_pic == 0
                    && supported_video(&s.codec_name)
                    && !s.codec_name.is_empty()
                    && s.height.is_some_and(|h| max.is_none_or(|cap| h <= cap))
            })
            .max_by_key(|s| (s.height, s.editable(), s.disposition.default))
            .ok_or(Error::Selection)
    }
    fn numbered_stream(&self, kind: &str, index: u32) -> Result<&Stream> {
        self.streams
            .iter()
            .find(|s| s.index == index)
            .filter(|s| s.codec_type == kind && s.disposition.attached_pic == 0)
            .ok_or(Error::Selection)
    }
    fn stream(
        &self,
        kind: &str,
        requested: Option<&str>,
        declared: Option<&str>,
    ) -> Result<Option<&Stream>> {
        if let Some(index) = stream_index(requested)? {
            if declared.is_some() {
                return Err(Error::Selection);
            }
            return self.numbered_stream(kind, index).map(Some);
        }
        let declared = declared.filter(|tag| *tag != "und");
        let wanted = requested.or(declared);
        let matches = |s: &Stream| {
            let actual = s.lang();
            // A rendition declaration may fill an untagged stream. It must
            // never relabel a different explicitly identified language.
            if actual == "und" {
                return wanted.is_none_or(|tag| same_language(tag, declared.unwrap_or("und")));
            }
            wanted.is_none_or(|tag| same_language(tag, &actual))
                && declared.is_none_or(|tag| same_language(tag, &actual))
        };
        let best = self
            .streams
            .iter()
            .filter(|s| s.codec_type == kind && s.disposition.attached_pic == 0 && matches(s))
            .max_by_key(|s| {
                (
                    wanted.is_some_and(|tag| tag.eq_ignore_ascii_case(&s.lang())),
                    wanted.is_some() && s.lang() != "und",
                    s.disposition.default,
                    std::cmp::Reverse(s.index),
                )
            });
        if wanted.is_some() && best.is_none() {
            return Err(Error::Selection);
        }
        Ok(best)
    }
}

fn demux(path: &Path) -> Result<&'static str> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Ok(match ext.as_str() {
        "mp4" | "m4v" | "mov" => "mov",
        "mkv" | "webm" => "matroska",
        "ts" => "mpegts",
        "aac" => "aac",
        "vtt" => "webvtt",
        "srt" => "srt",
        _ => return Err(Error::Unsupported),
    })
}

fn guard(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.len() == 0 {
        return Err(Error::Unsupported);
    }
    if m.len() > MAX_BYTES {
        return Err(Error::Limit);
    }
    match demux(path)? {
        "mov" => protection::check_atoms(&mut file, m.len())?,
        "matroska" => protection::check_matroska(&mut file, m.len())?,
        "mpegts" => protection::check_transport(&mut file, m.len())?,
        "webvtt" | "srt" if m.len() > crate::captions::MAX_CAPTION_BYTES => {
            return Err(Error::Limit)
        }
        _ => (),
    }
    Ok(())
}

fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    c.kill_on_drop(true)
        .env_remove("FFREPORT")
        .args([
            "-hide_banner",
            "-loglevel",
            "quiet",
            "-max_alloc",
            "268435456",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}
fn ffmpeg() -> Command {
    let mut c = command("ffmpeg");
    c.args([
        "-nostdin",
        "-xerror",
        "-abort_on",
        "empty_output+empty_output_stream",
        "-filter_threads",
        "2",
    ]);
    c
}

fn input(c: &mut Command, path: &Path, separate: bool) -> Result<()> {
    let format = demux(path)?;
    let whitelist = if format == "matroska" {
        "matroska,webm"
    } else {
        format
    };
    c.args([
        "-protocol_whitelist",
        "fd",
        "-format_whitelist",
        whitelist,
        "-f",
        format,
        "-threads",
        "2",
        "-max_pixels",
        "33554432",
        "-max_streams",
        "128",
    ]);
    if format == "mov" {
        c.args(["-enable_drefs", "0", "-use_absolute_path", "0"]);
    }
    let file = File::open(path)?;
    if separate {
        c.stderr(file);
    } else {
        c.stdin(file);
    }
    c.args(["-fd", if separate { "2" } else { "0" }, "-i", "fd:"]);
    Ok(())
}

async fn probe(path: &Path) -> Result<Probe> {
    let owned = path.to_owned();
    tokio::task::spawn_blocking(move || guard(&owned))
        .await
        .map_err(|_| Error::Storage)??;
    let mut c = command("ffprobe");
    c.args(["-show_entries","stream=index,codec_name,codec_type,codec_tag_string,start_time,duration,pix_fmt,width,height:stream_tags=language:stream_disposition=attached_pic,default:format=duration","-of","json"]);
    input(&mut c, path, false)?;
    let mut proc = c.stdout(Stdio::piped()).spawn().map_err(|_| Error::Codec)?;
    let mut bytes = Vec::new();
    proc.stdout
        .take()
        .ok_or(Error::Codec)?
        .take(MAX_PROBE + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() as u64 > MAX_PROBE {
        return Err(Error::Limit);
    }
    if !proc.wait().await?.success() {
        return Err(Error::Codec);
    }
    let probe: Probe = serde_json::from_slice(&bytes).map_err(|_| Error::Codec)?;
    if probe.streams.len() > 128 || probe.seconds().is_some_and(|n| n > MAX_SECONDS + 1.) {
        return Err(Error::Limit);
    }
    let mut seen = [false; 128];
    for stream in &probe.streams {
        let slot = seen.get_mut(stream.index as usize).ok_or(Error::Limit)?;
        if std::mem::replace(slot, true) {
            return Err(Error::Codec);
        }
        if matches!(
            stream.codec_tag_string.as_deref(),
            Some("encv" | "enca" | "drms" | "drmi")
        ) {
            return Err(Error::Protected);
        }
        let (w, h) = (stream.width.unwrap_or(0), stream.height.unwrap_or(0));
        if w > 8192 || h > 8192 || w as u64 * h as u64 > PIXELS {
            return Err(Error::Limit);
        }
    }
    Ok(probe)
}

pub(super) async fn inspect(path: &Path, local: Option<&Request>) -> Result<Tracks> {
    tracks(&probe(path).await?, local)
}

fn tracks(probe: &Probe, local: Option<&Request>) -> Result<Tracks> {
    probe.video(None)?;
    if let Some(q) = local {
        for (kind, wanted) in [("audio", &q.audio), ("subtitle", &q.subtitle)] {
            if let Some(index) = stream_index(wanted.as_deref())? {
                probe.numbered_stream(kind, index)?;
            }
        }
    }
    let mut tracks = Tracks::default();
    for s in &probe.streams {
        if s.disposition.attached_pic != 0 {
            continue;
        }
        let kind = match s.codec_type.as_str() {
            "video" => {
                tracks.heights.extend(s.height);
                tracks.codecs(&s.codec_name);
                continue;
            }
            "audio" => "audio",
            "subtitle" => "subtitle",
            _ => continue,
        };
        let language = s.lang();
        if kind == "audio" {
            tracks.audio.push(language.clone());
        } else {
            tracks.subtitles.push(language.clone());
        }
        tracks.codecs(&s.codec_name);
        if local.is_some() {
            tracks.embedded.push(EmbeddedTrack {
                index: s.index,
                kind,
                language,
                codec: if is_plain_language(&s.codec_name) {
                    s.codec_name.to_ascii_lowercase()
                } else {
                    "unknown".into()
                },
            });
        }
    }
    Ok(tracks)
}

async fn execute(mut command: Command) -> Result<()> {
    if command.status().await.map_err(|_| Error::Codec)?.success() {
        Ok(())
    } else {
        Err(Error::Codec)
    }
}

async fn output(mut command: Command, path: &Path, format: &str, limit: u64) -> Result<()> {
    let dst = File::create_new(path)?;
    command
        .args(["-fs", &limit.to_string(), "-f", format, "-fd", "1", "fd:"])
        .stdout(dst);
    let result = execute(command).await;
    let n = path.metadata()?.len();
    if n >= limit {
        return Err(Error::Limit);
    }
    result?;
    if n == 0 {
        return Err(Error::Integrity);
    }
    Ok(())
}

// Some MP4 muxers emit timed-text samples at an adjacent cue's exact
// boundary. WebVTT has no display interval for a zero-duration sample.
// Keep every positive interval and all original markup. Never invent a
// duration, trim overlaps or reinterpret an inverted interval.
fn checked_captions(text: &str, mov_text: bool) -> Result<Option<(String, usize)>> {
    let limit = (MAX_SECONDS * 1000.) as u64;
    let mut omitted = 0;
    let mut cleaned = String::new();
    if mov_text {
        let normalized = text.replace("\r\n", "\n");
        for block in normalized.split_inclusive("\n\n") {
            if let Some(line) = block.lines().find(|s| s.contains("-->")) {
                let (start, end) = crate::subtitle::timing(line).ok_or(Error::Integrity)?;
                if end < start || end > limit {
                    return Err(Error::Integrity);
                }
                if start == end {
                    omitted += 1;
                    continue;
                }
            }
            cleaned.push_str(block);
        }
    }
    let draft = if omitted > 0 { &cleaned } else { text };
    let cues = crate::subtitle::every_segment(&crate::CaptionTrack::default(), draft);
    if cues.is_empty()
        || cues
            .iter()
            .any(|c| c.end_ms <= c.start_ms || c.end_ms > limit)
    {
        return Err(Error::Integrity);
    }
    Ok((omitted > 0).then_some((cleaned, omitted)))
}

async fn captions(file: &Materialized, subtitle: &Stream, path: &Path) -> Result<usize> {
    if !matches!(
        subtitle.codec_name.as_str(),
        "mov_text" | "subrip" | "webvtt" | "ass" | "ssa" | "text"
    ) {
        return Err(Error::Unsupported);
    }
    let mut c = ffmpeg();
    input(&mut c, &file.file, false)?;
    c.args([
        "-map",
        &format!("0:{}", subtitle.index),
        "-map_metadata",
        "-1",
        "-c:s",
        "webvtt",
    ]);
    output(c, path, "webvtt", crate::captions::MAX_CAPTION_BYTES).await?;
    let text = tokio::fs::read_to_string(path).await?;
    if let Some((cleaned, count)) = checked_captions(&text, subtitle.codec_name == "mov_text")? {
        use tokio::io::AsyncWriteExt;
        // Both paths are private to the worker, before verification or publication.
        let temp = path.with_extension("checked.vtt");
        let mut f = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .await?;
        f.write_all(cleaned.as_bytes()).await?;
        f.flush().await?;
        drop(f);
        tokio::fs::rename(temp, path).await?;
        return Ok(count);
    }
    Ok(0)
}

pub(super) async fn normalize(
    files: &[Materialized],
    q: &Request,
    movie: &Path,
    side: &Path,
    stats: &mut Stats,
) -> Result<Option<String>> {
    let main = files.first().ok_or(Error::Unsupported)?;
    let picture = probe(&main.file).await?;
    let video = picture.video(q.height)?;
    let sound = files.iter().find(|f| f.role == Role::Audio);
    let separate = if let Some(s) = sound {
        Some(probe(&s.file).await?)
    } else {
        None
    };
    let audio = separate.as_ref().unwrap_or(&picture).stream(
        "audio",
        q.audio.as_deref(),
        sound.and_then(|s| s.language.as_deref()),
    )?;
    if sound.is_some() && audio.is_none() {
        return Err(Error::Codec);
    }
    let selected_audio = audio.map(|s| {
        sound
            .and_then(|track| track.language.as_deref())
            .filter(|tag| *tag != "und")
            .map(str::to_owned)
            .unwrap_or_else(|| s.lang())
    });
    if let Some(lang) = q.subtitle.as_deref() {
        let text = files.iter().find(|f| f.role == Role::Subtitle);
        let sub = if let Some(t) = text {
            Some(probe(&t.file).await?)
        } else {
            None
        };
        let selected = sub
            .as_ref()
            .unwrap_or(&picture)
            .stream(
                "subtitle",
                Some(lang),
                text.and_then(|s| s.language.as_deref()),
            )?
            .ok_or(Error::Selection)?;
        stats.zero_length_cues = captions(text.unwrap_or(main), selected, side).await?;
    }
    let mut modes = vec![];
    if video.editable() {
        modes.push("copy")
    }
    if cfg!(target_os = "macos") {
        modes.push("h264_videotoolbox")
    }
    modes.push("libx264");
    let audio_copy = audio.is_some_and(|s| s.codec_name == "aac");
    for (i, mode) in modes.into_iter().enumerate() {
        if i != 0 {
            tokio::fs::remove_file(movie).await?;
            stats.fallback = true;
        }
        let mut c = ffmpeg();
        input(&mut c, &main.file, false)?;
        if let Some(s) = sound {
            input(&mut c, &s.file, true)?
        }
        c.args(["-map", &format!("0:{}", video.index)]);
        if let Some(a) = audio {
            c.args([
                "-map",
                &format!("{}:{}", usize::from(sound.is_some()), a.index),
            ]);
            if audio_copy {
                c.args(["-c:a", "copy"]);
                stats.audio_mode = "copy".into()
            } else {
                c.args(["-c:a", "aac", "-b:a", "192k", "-threads:a", "2"]);
                stats.audio_mode = "aac".into()
            }
        } else {
            c.arg("-an");
            stats.audio_mode = "none".into()
        }
        c.args([
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-sn",
            "-dn",
            "-c:v",
            mode,
        ]);
        if let Some(language) = selected_audio.as_deref() {
            let label = code(language);
            if label.len() == 3 && label.bytes().all(|b| b.is_ascii_lowercase()) {
                c.args(["-metadata:s:a:0", &format!("language={label}")]);
            }
        }
        if mode != "copy" {
            c.args([
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-pix_fmt",
                "yuv420p",
                "-threads:v",
                "2",
            ]);
            if mode == "h264_videotoolbox" {
                c.args(["-allow_sw", "0", "-q:v", "75"]);
            } else {
                c.args(["-preset", "veryfast", "-crf", "18"]);
            }
        }
        match output(c, movie, "mp4", MAX_BYTES).await {
            Ok(()) => {
                stats.video_mode = mode.into();
                return Ok(selected_audio);
            }
            Err(Error::Codec) if mode != "libx264" => continue,
            Err(e) => return Err(e),
        }
    }
    Err(Error::Codec)
}

/// Force the complete result through a decoder. Hashing alone proves repeatability,
/// not whether a segment assembled into a valid movie.
pub(super) async fn verify(path: &Path, tracks: &[Track]) -> Result<u64> {
    let out = probe(path).await?;
    let video = out.video(None)?;
    for track in tracks {
        let stream = match track.role {
            Role::Video => video,
            Role::Audio => out.stream("audio", None, None)?.ok_or(Error::Integrity)?,
            Role::Subtitle => continue,
        };
        // Validate the actual stream, never the format duration. An intact
        // picture can conceal a missing tail in a separate audio rendition.
        let actual = stream
            .duration
            .as_ref()
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or(Error::Integrity)?;
        if !same_duration(actual, track.seconds()) {
            return Err(Error::Integrity);
        }
        if track.role == Role::Audio {
            let start = |s: &Stream| {
                s.start_time
                    .as_ref()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                    .ok_or(Error::Timing)
            };
            if (start(video)? - start(stream)?).abs() > 0.1 {
                return Err(Error::Timing);
            }
        }
    }
    if !video.editable()
        || out.seconds().is_none()
        || out
            .streams
            .iter()
            .any(|s| s.codec_type == "audio" && s.codec_name != "aac")
    {
        return Err(Error::Integrity);
    }
    let mut c = ffmpeg();
    input(&mut c, path, false)?;
    c.args([
        "-map", "0:v:0", "-map", "0:a:0?", "-threads", "2", "-f", "null", "-",
    ]);
    execute(c).await?;
    Ok(path.metadata()?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn zero_duration_mov_text_is_counted_and_only_that_cue_is_removed() {
        let first = "WEBVTT\n\n00:01.031 --> 00:03.031\n<i>One</i>\n\n";
        let zero = "00:03.031 --> 00:03.031\nBoundary\n\n";
        let last = "00:03.031 --> 00:04.188\nTwo\nlines\n";
        let raw = [first, zero, zero, last].concat().replace('\n', "\r\n");
        let (clean, removed) = checked_captions(&raw, true).unwrap().unwrap();
        assert_eq!(removed, 2);
        assert_eq!(clean, [first, last].concat());
        assert!(checked_captions(&clean, true).unwrap().is_none());
        assert!(checked_captions(&raw, false).is_err());
    }

    #[test]
    fn no_empty_track_and_no_bad_interval_repair() {
        let first = "WEBVTT\n\n00:01.000 --> 00:02.000\nStart\n\n";
        assert!(checked_captions("WEBVTT\n\n00:00.500 --> 00:00.500\nOnly\n", true).is_err());
        for bad in [
            "00:05.000 --> 00:04.900",
            "99:05:00.000 --> 99:05:00.000",
            "--> 00:02.000",
        ] {
            assert!(checked_captions(&format!("{first}{bad}\nBad\n"), true).is_err());
        }
    }

    fn request() -> Request {
        serde_json::from_value(json!({"action":"inspect","source":"fixture","authorized":true}))
            .unwrap()
    }

    fn fixture() -> Probe {
        let mut streams = vec![
            json!({"index":0,"codec_type":"video","codec_name":"h264","height":720}),
            json!({"index":1,"codec_type":"audio","codec_name":"aac","tags":{"language":"JPN","title":"ignored"}}),
        ];
        for index in 2..=18 {
            streams.push(
                json!({"index":index,"codec_type":"subtitle","codec_name":"mov_text",
                "tags":{"language":"und","handler_name":"ignored","title":"ignored"}}),
            );
        }
        streams.extend([
            json!({"index":19,"codec_type":"audio","codec_name":"opus","tags":{"language":"eng"},"disposition":{"default":1}}),
            json!({"index":20,"codec_type":"audio","codec_name":"aac","disposition":{"attached_pic":1}}),
            json!({"index":21,"codec_type":"video","height":4096,"codec_name":"h264","disposition":{"attached_pic":1}}),
            json!({"index":22,"codec_type":"data","codec_name":"bin_data"}),
        ]);
        serde_json::from_value(json!({"streams":streams,"format":{"duration":"1.0"}})).unwrap()
    }

    #[test]
    fn embedded_metadata_preserves_every_untagged_stream_and_only_the_declared_fields() {
        let mut p = fixture();
        // ffprobe order and the absolute stream index are independent.
        p.streams.swap(2, 18);
        let mut local = tracks(&p, Some(&request())).unwrap();
        local.tidy();
        assert_eq!(local.audio, ["eng", "jpn"]);
        assert_eq!(local.subtitles, ["und"]);
        assert_eq!(local.heights, [720]);
        assert_eq!(local.embedded.len(), 19);
        assert_eq!(
            serde_json::to_value(&local.embedded[0]).unwrap(),
            json!({"index":1,"kind":"audio","language":"jpn","codec":"aac"})
        );
        for (track, stream) in local.embedded[1..18].iter().zip(&p.streams[2..=18]) {
            assert_eq!(
                serde_json::to_value(track).unwrap(),
                json!({"index":stream.index,"kind":"subtitle","language":"und","codec":"mov_text"})
            );
        }
        let mut remote = tracks(&p, None).unwrap();
        remote.tidy();
        assert_eq!(remote.audio, local.audio);
        assert_eq!(remote.subtitles, local.subtitles);
        assert!(serde_json::to_value(remote)
            .unwrap()
            .get("embedded")
            .is_none());
    }

    #[test]
    fn exact_index_wins_over_defaults_and_retains_the_real_language() {
        let mut p = fixture();
        p.streams.swap(1, 19);
        let mut q = request();
        q.audio = Some("stream-1".into());
        q.subtitle = Some("stream-18".into());
        assert!(tracks(&p, Some(&q)).is_ok());
        let audio = |key| p.stream("audio", key, None).unwrap().unwrap();
        assert_eq!(audio(None).index, 19);
        assert_eq!(audio(Some("ja")).index, 1);
        let selected = audio(q.audio.as_deref());
        assert_eq!(selected.index, 1);
        assert_eq!(selected.lang(), "jpn");
        assert_eq!(
            p.stream("subtitle", q.subtitle.as_deref(), None)
                .unwrap()
                .unwrap()
                .index,
            18
        );
        assert!(matches!(
            p.stream("audio", q.audio.as_deref(), Some("eng")),
            Err(Error::Selection)
        ));
    }

    #[test]
    fn reject_missing_attached_or_wrong_kind_even_when_another_track_is_available() {
        let p = fixture();
        for (kind, index) in [
            ("subtitle", 0),
            ("subtitle", 1),
            ("audio", 2),
            ("audio", 20),
            ("audio", 21),
            ("audio", 22),
            ("subtitle", 127),
        ] {
            let select = format!("stream-{index}");
            let mut q = request();
            if kind == "audio" {
                q.audio = Some(select.clone());
            } else {
                q.subtitle = Some(select.clone());
            }
            assert!(matches!(tracks(&p, Some(&q)), Err(Error::Selection)));
            assert!(matches!(
                p.stream(kind, Some(&select), None),
                Err(Error::Selection)
            ));
        }
    }

    #[test]
    fn ids_are_canonical_bounded_and_never_treated_as_a_language() {
        assert_eq!(stream_index(Some("stream-0")), Ok(Some(0)));
        assert_eq!(stream_index(Some("stream-127")), Ok(Some(127)));
        assert_eq!(stream_index(Some("pt-BR")), Ok(None));
        assert_eq!(language(Some("stream-2")), "und");
        for malformed in [
            "stream",
            "stream2",
            "STREAM-2",
            "stream_2",
            "stream-",
            "stream--1",
            "stream-+2",
            "stream-02",
            "stream-128",
            "stream-2x",
            "stream-2:0",
            "stream-99999999999",
        ] {
            assert_eq!(
                stream_index(Some(malformed)),
                Err(Error::Invalid),
                "{malformed}"
            );
        }
    }

    #[tokio::test]
    async fn reject_stream_ids_before_fetching_https_or_expanding_any_playlist() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["empty.m3u8", "empty.mpd"] {
            let file = dir.path().join(name);
            std::fs::write(&file, b"").unwrap();
            let mut q = request();
            q.source = file.to_string_lossy().into_owned();
            q.audio = Some("stream-1".into());
            assert!(matches!(run(q).await, Err(Error::Selection)));
        }
        for name in ["movie.mp4", "master.m3u8", "show.mpd"] {
            let mut q = request();
            q.source = format!("https://example.org/{name}");
            q.subtitle = Some("stream-2".into());
            assert!(matches!(run(q).await, Err(Error::Selection)));
        }
    }
}
