//! The external codec tools get only seekable descriptors and explicit demuxers,
//! as in Pawket's conversion pipeline. No file, network or playlist protocols.

use super::transfer::Materialized;
use super::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    process::Stdio,
};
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
    fn stream(
        &self,
        kind: &str,
        requested: Option<&str>,
        declared: Option<&str>,
    ) -> Result<Option<&Stream>> {
        let lang = |s: &Stream| declared.map(str::to_string).unwrap_or_else(|| s.lang());
        let best = self
            .streams
            .iter()
            .filter(|s| {
                s.codec_type == kind && requested.is_none_or(|l| same_language(l, &lang(s)))
            })
            .max_by_key(|s| {
                (
                    requested.is_some_and(|l| l.eq_ignore_ascii_case(&lang(s))),
                    s.disposition.default,
                    std::cmp::Reverse(s.index),
                )
            });
        if requested.is_some() && best.is_none() {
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

/// Reject CENC markers before decoding. Skip media payloads so a coincidental
/// byte pattern in compressed picture data is never a protection decision.
fn check_atoms(file: &mut File, size: u64) -> Result<()> {
    let mut offset = 0;
    let mut remaining = 64 * 1024 * 1024u64;
    let mut count = 0usize;
    while offset < size {
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header)
            .map_err(|_| Error::Unsupported)?;
        let kind = &header[4..];
        let (len, h) = match u32::from_be_bytes(header[..4].try_into().unwrap()) {
            0 => (size - offset, 8),
            1 => {
                let mut n = [0u8; 8];
                file.read_exact(&mut n).map_err(|_| Error::Unsupported)?;
                (u64::from_be_bytes(n), 16)
            }
            n => (n as u64, 8),
        };
        count += 1;
        if len < h || len > size - offset {
            return Err(Error::Unsupported);
        }
        if count > 65_536 {
            return Err(Error::Limit);
        }
        if matches!(kind, b"pssh" | b"senc" | b"encv" | b"enca" | b"tenc") {
            return Err(Error::Protected);
        }
        if matches!(kind, b"moov" | b"moof") {
            let bytes = len - h;
            remaining = remaining.checked_sub(bytes).ok_or(Error::Limit)?;
            let mut data = vec![0; bytes as usize];
            file.read_exact(&mut data)?;
            for (i, p) in data.windows(8).enumerate() {
                if matches!(
                    &p[4..],
                    b"pssh" | b"encv" | b"enca" | b"tenc" | b"senc" | b"drms" | b"drmi"
                ) {
                    let n = u32::from_be_bytes(p[..4].try_into().unwrap()) as usize;
                    if n == 0 || n == 1 || n >= 8 && n <= data.len() - i {
                        return Err(Error::Protected);
                    }
                }
            }
        }
        offset += len;
    }
    Ok(())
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
        "mov" => check_atoms(&mut file, m.len())?,
        "mpegts" => {
            let mut b = Vec::new();
            file.take(1024 * 1024).read_to_end(&mut b)?;
            if b.first() == Some(&0x47)
                && b.as_chunks::<188>()
                    .0
                    .iter()
                    .any(|packet| packet[0] == 0x47 && packet[3] & 0xc0 != 0)
            {
                return Err(Error::Protected);
            }
        }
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
    c.args(["-show_entries","stream=index,codec_name,codec_type,codec_tag_string,pix_fmt,width,height:stream_tags=language:stream_disposition=attached_pic,default:format=duration","-of","json"]);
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
    for stream in &probe.streams {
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

pub(super) async fn inspect(path: &Path) -> Result<Tracks> {
    let p = probe(path).await?;
    p.video(None)?;
    let mut tracks = Tracks::default();
    for s in p.streams {
        if s.disposition.attached_pic != 0 {
            continue;
        }
        match s.codec_type.as_str() {
            "video" => tracks.heights.extend(s.height),
            "audio" => tracks.audio.push(s.lang()),
            "subtitle" => tracks.subtitles.push(s.lang()),
            _ => continue,
        }
        tracks.codecs(&s.codec_name);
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

async fn captions(file: &Materialized, subtitle: &Stream, path: &Path) -> Result<()> {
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
    let cues = crate::subtitle::every_segment(&crate::CaptionTrack::default(), &text);
    if cues.is_empty()
        || cues
            .iter()
            .any(|c| c.end_ms <= c.start_ms || c.end_ms > (MAX_SECONDS * 1000.) as u64)
    {
        return Err(Error::Integrity);
    }
    Ok(())
}

pub(super) async fn normalize(
    files: &[Materialized],
    q: &Request,
    movie: &Path,
    side: &Path,
    stats: &mut Stats,
) -> Result<()> {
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
        captions(text.unwrap_or(main), selected, side).await?;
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
            if audio_copy && i == 0 {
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
                return Ok(());
            }
            Err(Error::Codec) if mode != "libx264" => continue,
            Err(e) => return Err(e),
        }
    }
    Err(Error::Codec)
}

/// Force the complete result through a decoder. Hashing alone proves repeatability,
/// not whether a segment assembled into a valid movie.
pub(super) async fn verify(path: &Path) -> Result<u64> {
    let out = probe(path).await?;
    if !out.video(None)?.editable()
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
