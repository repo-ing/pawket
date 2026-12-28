//! Reuse Pawket's pinned transport and native writer. At this layer the unit
//! of parallelism is a hashed VOD segment or a validator-bound direct range.

use super::cache::{Cache, Record};
use super::*;
use crate::{
    captions::MAX_CAPTION_BYTES,
    hls::clock::{Clock, Shifts},
    network::{Connections, Fetched},
    storage,
    transfer::{self, Job, Plan, PLAN},
    Progress,
};
use futures_util::{stream, StreamExt, TryStreamExt};
use std::{
    collections::HashMap,
    fs,
    io::SeekFrom,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
        Arc,
    },
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub(super) struct Materialized {
    pub file: PathBuf,
    pub role: Role,
    pub language: Option<String>,
}
#[derive(Default)]
struct Meter {
    bytes: AtomicU64,
    active: AtomicUsize,
    peak: AtomicUsize,
    captions: AtomicU64,
}
impl Meter {
    fn reserve(&self, n: u64, text: bool) -> Result<()> {
        if n > MAX_BYTES || self.bytes.fetch_add(n, Relaxed) > MAX_BYTES - n {
            return Err(Error::Limit);
        }
        if text
            && (n > MAX_CAPTION_BYTES
                || self.captions.fetch_add(n, Relaxed) > MAX_CAPTION_BYTES - n)
        {
            return Err(Error::Limit);
        }
        Ok(())
    }
    fn enter(&self) -> Active<'_> {
        self.peak
            .fetch_max(1 + self.active.fetch_add(1, Relaxed), Relaxed);
        Active(self)
    }
}
struct Active<'a>(&'a Meter);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Relaxed);
    }
}

struct Item {
    path: PathBuf,
    record: Record,
    hit: bool,
}
fn stamp(m: &fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!(
            "{}:{}:{}:{}:{}:{}:{}",
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec()
        )
    }
    #[cfg(not(unix))]
    {
        format!("{}:{:?}", m.len(), m.modified())
    }
}

fn range_length(range: Option<(u64, u64)>) -> Result<Option<u64>> {
    match range {
        Some((first, last)) if first > last || last >= MAX_BYTES => Err(Error::Limit),
        Some((first, last)) => Ok(Some(last - first + 1)),
        None => Ok(None),
    }
}

struct Batch<'a> {
    src: &'a Source,
    cache: &'a Cache,
    meter: &'a Meter,
    role: Role,
    /// For direct range downloads, all responses must identify this revision.
    direct: Option<(&'a str, u64)>,
    /// A single-file response has a validated Content-Type. Keep the
    /// demuxer pinned to this offer even when range requests run in parallel.
    media_suffix: Option<&'static str>,
    shifts: Option<Arc<Shifts>>,
}

impl Batch<'_> {
    async fn part(
        &self,
        index: usize,
        piece: &Piece,
        initial: Option<Fetched>,
        single: Option<&'static str>,
    ) -> Result<Item> {
        let _active = self.meter.enter();
        let size = range_length(piece.range)?;
        let slot = self.cache.slot(piece, index, self.role, single);
        let cached = if self.cache.persistent {
            slot.load().await?
        } else {
            None
        };
        let text = self.role == Role::Subtitle;
        let (path, record) = if !self.src.remote() {
            let local = self.src.local(&piece.url)?;
            let mut file = tokio::fs::File::open(local).await?;
            let meta = file.metadata().await?;
            let bytes = size.unwrap_or(meta.len());
            if bytes == 0 || piece.range.is_some_and(|(_, b)| b >= meta.len()) {
                return Err(Error::Integrity);
            }
            self.meter.reserve(bytes, text)?;
            let id = stamp(&meta);
            if let Some(record) =
                cached.filter(|r| r.stamp.as_deref() == Some(&id) && r.bytes == bytes)
            {
                return Ok(Item {
                    path: slot.data,
                    record,
                    hit: true,
                });
            }
            if let Some((a, _)) = piece.range {
                file.seek(SeekFrom::Start(a)).await?;
            }
            let (mut dst, path) = storage::create_temporary(&self.cache.dir).await?;
            let mut limited = tokio::io::BufReader::with_capacity(256 * 1024, file.take(bytes));
            if tokio::io::copy_buf(&mut limited, &mut dst).await? != bytes {
                return Err(Error::Integrity);
            }
            if stamp(&limited.into_inner().into_inner().metadata().await?) != id {
                return Err(Error::Changed);
            }
            if self.cache.persistent {
                dst.sync_all().await?;
            } else {
                dst.flush().await?;
            }
            let sha256 = cache::hash_file(&path).await?;
            (
                path,
                Record {
                    bytes,
                    sha256,
                    etag: None,
                    stamp: Some(id),
                },
            )
        } else {
            let known = cached.as_ref().and_then(|r| r.etag.as_deref());
            let fetched = match initial {
                Some(got) => got,
                None => self.src.fetch(&piece.url, piece.range, known).await?,
            };
            let response = &fetched.response;
            let etag = provider::strong_tag(response).map(str::to_owned);
            if let Some((expected, _)) = self.direct {
                if etag.as_deref() != Some(expected) {
                    return Err(Error::Changed);
                }
            }
            let unchanged = response.status() == reqwest::StatusCode::NOT_MODIFIED;
            if let Some(record) = cached.filter(|r| {
                etag.is_some()
                    && r.etag == etag
                    && size.is_none_or(|n| n == r.bytes)
                    && (unchanged || response.content_length() == Some(r.bytes))
            }) {
                self.meter.reserve(record.bytes, text)?;
                return Ok(Item {
                    path: slot.data,
                    record,
                    hit: true,
                });
            }
            if unchanged {
                return Err(Error::Integrity);
            }
            if let Some((a, b)) = piece.range {
                let value = response
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .ok_or(Error::Integrity)?;
                let total = value
                    .strip_prefix(&format!("bytes {a}-{b}/"))
                    .and_then(|n| n.parse::<u64>().ok())
                    .ok_or(Error::Integrity)?;
                if total <= b || self.direct.is_some_and(|(_, expected)| expected != total) {
                    return Err(Error::Integrity);
                }
            }
            let (path, bytes) = if let Some(n) = response.content_length() {
                if n == 0 || size.is_some_and(|expected| n != expected) {
                    return Err(Error::Integrity);
                }
                self.meter.reserve(n, text)?;
                // Already parallel across pieces, never recurse into the range
                // scheduler or allow a redirect via a fallback GET.
                let plan = Plan {
                    part_size: MAX_BYTES,
                    ..PLAN
                };
                let job = Job {
                    connections: Connections::shared(),
                    allowed: |_| false,
                    directory: &self.cache.dir,
                    progress: &Progress::default(),
                    already: 0,
                    plan: &plan,
                };
                let (path, bytes) = transfer::save(&job, fetched).await?;
                if bytes != n {
                    return Err(Error::Integrity);
                }
                (path, bytes)
            } else {
                let (mut dst, path) = storage::create_temporary(&self.cache.dir).await?;
                let mut bytes = 0u64;
                let mut body = fetched.response.bytes_stream();
                while let Some(next) = body.next().await {
                    let chunk = next.map_err(|_| Error::Network)?;
                    self.meter.reserve(chunk.len() as u64, text)?;
                    bytes += chunk.len() as u64;
                    if size.is_some_and(|expected| bytes > expected) {
                        return Err(Error::Integrity);
                    }
                    dst.write_all(&chunk).await?;
                }
                if bytes == 0 || size.is_some_and(|expected| bytes != expected) {
                    return Err(Error::Integrity);
                }
                if self.cache.persistent {
                    dst.sync_all().await?;
                } else {
                    dst.flush().await?;
                }
                (path, bytes)
            };
            let sha256 = cache::hash_file(&path).await?;
            (
                path,
                Record {
                    bytes,
                    sha256,
                    etag,
                    stamp: None,
                },
            )
        };
        let path = self.cache.store(slot, path, &record)?;
        Ok(Item {
            path,
            record,
            hit: false,
        })
    }
}

fn suffix(extension: &str, role: Role) -> Result<&'static str> {
    match (role, extension) {
        (Role::Subtitle, "vtt" | "webvtt") => Ok("vtt"),
        (Role::Subtitle, "srt") => Ok("srt"),
        (Role::Audio, "aac") => Ok("aac"),
        (_, "mp4" | "m4v" | "m4a" | "m4s" | "mov" | "cmfv" | "cmfa" | "cmft") => Ok("mp4"),
        (_, "ts" | "m2ts") if role != Role::Subtitle => Ok("ts"),
        (_, "webm" | "mkv") => Ok("mkv"),
        _ => Err(Error::Unsupported),
    }
}

/// WebVTT's timeline is absolute unless a segment explicitly supplies a
/// LOCAL/MPEGTS timestamp map. Anchor that timeline to its first map.
fn map_base(text: &str) -> Result<Option<i64>> {
    let Some(line) = text
        .lines()
        .find_map(|line| line.strip_prefix("X-TIMESTAMP-MAP="))
    else {
        return Ok(None);
    };
    let field = |key: &str| {
        line.split(',')
            .find_map(|item| item.trim().strip_prefix(key))
            .ok_or(Error::Unsupported)
    };
    let ticks = field("MPEGTS:")?
        .parse::<u64>()
        .map_err(|_| Error::Unsupported)?;
    let parts = field("LOCAL:")?
        .split([':', '.'])
        .map(|s| s.parse::<u32>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| Error::Unsupported)?;
    let [h, m, s, ms] = parts.as_slice() else {
        return Err(Error::Unsupported);
    };
    if *h > 24 || *m >= 60 || *s >= 60 || *ms >= 1000 || ticks >= 1 << 33 {
        return Err(Error::Unsupported);
    }
    Ok(Some(
        (ticks / 90) as i64 - (((h * 60 + m) * 60 + s) * 1000 + ms) as i64,
    ))
}
async fn read_checked(item: &Item) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(item.record.bytes as usize + 1);
    tokio::fs::File::open(&item.path)
        .await?
        .take(item.record.bytes + 1)
        .read_to_end(&mut data)
        .await?;
    if data.len() as u64 != item.record.bytes || digest(&data) != item.record.sha256 {
        return Err(Error::Integrity);
    }
    Ok(data)
}
async fn join_text(items: &[Item], path: &Path) -> Result<()> {
    let mut cues = Vec::new();
    let mut origin = None;
    for item in items {
        let text = String::from_utf8(read_checked(item).await?).map_err(|_| Error::Unsupported)?;
        if !text.trim_start_matches('\u{feff}').starts_with("WEBVTT") {
            return Err(Error::Unsupported);
        }
        let delta = match map_base(&text)? {
            Some(base) => base - *origin.get_or_insert(base),
            None => 0,
        };
        for mut cue in crate::subtitle::every_segment(&crate::CaptionTrack::default(), &text) {
            cue.start_ms = cue
                .start_ms
                .checked_add_signed(delta)
                .ok_or(Error::Integrity)?;
            cue.end_ms = cue
                .end_ms
                .checked_add_signed(delta)
                .ok_or(Error::Integrity)?;
            if cue.end_ms > (MAX_SECONDS * 1000.) as u64 {
                return Err(Error::Limit);
            }
            cues.push(cue);
        }
    }
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    cues.dedup();
    if cues.is_empty() {
        return Err(Error::Selection);
    }
    let clock = |t: u64| {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            t / 3600000,
            t / 60000 % 60,
            t / 1000 % 60,
            t % 1000
        )
    };
    let mut data = String::from("WEBVTT\n\n");
    for c in cues {
        data.push_str(&format!(
            "{} --> {}\n{}\n\n",
            clock(c.start_ms),
            clock(c.end_ms),
            c.text
        ))
    }
    tokio::fs::write(path, data).await?;
    Ok(())
}

/// Recheck every object while copying it. A changed or growing cache file
/// cannot silently alter the result or inflate the assembly past its budget.
async fn append(dst: &mut tokio::fs::File, item: &Item, buffer: &mut [u8]) -> Result<()> {
    let mut input = tokio::fs::File::open(&item.path).await?;
    let mut hash = Sha256::new();
    let mut copied = 0;
    loop {
        let n = input.read(buffer).await?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        if copied > item.record.bytes {
            return Err(Error::Integrity);
        }
        hash.update(&buffer[..n]);
        dst.write_all(&buffer[..n]).await?;
    }
    if copied != item.record.bytes || hex_bytes(&hash.finalize()) != item.record.sha256 {
        return Err(Error::Integrity);
    }
    Ok(())
}

/// A timestamp reset can restart each MPEG-TS packet identifier's 4-bit
/// continuity counter. Rebase only the first counter of each declared run.
/// The same offset then applies throughout that run, so missing packets
/// still reach FFmpeg as a discontinuity rather than being silently fixed.
struct Counters {
    run: usize,
    previous: Vec<u8>,
    offsets: Vec<u8>,
}
impl Counters {
    fn new() -> Self {
        Self {
            run: 0,
            previous: vec![0xff; 8192],
            offsets: vec![0; 8192],
        }
    }
    fn place(&mut self, run: usize, data: &mut [u8]) -> Result<()> {
        if self.run != run {
            self.run = run;
            self.offsets.fill(0xff);
        }
        let (packets, rest) = data.as_chunks_mut::<188>();
        if !rest.is_empty() {
            return Err(Error::Unsupported);
        }
        for p in packets {
            if p[0] != 0x47 || p[1] & 0x80 != 0 {
                return Err(Error::Integrity);
            }
            if p[3] & 0xc0 != 0 {
                return Err(Error::Protected);
            }
            let id = usize::from(u16::from_be_bytes([p[1] & 0x1f, p[2]]));
            if id == 0x1fff {
                continue;
            }
            let raw = p[3] & 0xf;
            if self.offsets[id] == 0xff {
                let step = u8::from(p[3] & 0x10 != 0);
                self.offsets[id] = if self.previous[id] == 0xff {
                    0
                } else {
                    (self.previous[id] + step).wrapping_sub(raw) & 0xf
                };
            }
            self.previous[id] = (raw + self.offsets[id]) & 0xf;
            p[3] = (p[3] & 0xf0) | self.previous[id];
        }
        Ok(())
    }
}

/// Clock resets require a mutable view of one segment. Keep this path
/// separate from ordinary sequential copying and cap the workspace.
async fn append_timed(
    dst: &mut tokio::fs::File,
    item: &Item,
    piece: &Piece,
    clock: &mut Clock,
    counters: Option<&mut Counters>,
) -> Result<()> {
    if item.record.bytes > 16 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    let mut data = read_checked(item).await?;
    if piece.seconds == 0. {
        // A matching alternate initialization may be discarded by Clock.
        // Check it for protection markers before that decision.
        protection::check_atoms(&mut std::io::Cursor::new(&data), item.record.bytes)?;
        if !clock.init(&data)? {
            return Ok(());
        }
    } else {
        if let Some(c) = counters {
            c.place(piece.run, &mut data)?;
        }
        clock.place(piece.run, &mut data)?;
    }
    dst.write_all(&data).await?;
    Ok(())
}

async fn materialize_track(
    batch: &Batch<'_>,
    track: &Track,
    mut initial: Option<Fetched>,
    work: &Path,
    stats: &mut Stats,
) -> Result<Materialized> {
    let first = track.pieces.first().ok_or(Error::Unsupported)?;
    let suffix = if let Some(actual) = batch.media_suffix {
        actual
    } else {
        let kind = suffix(&provider::extension(&first.url), track.role)?;
        for piece in &track.pieces {
            if suffix(&provider::extension(&piece.url), track.role)? != kind {
                return Err(Error::Unsupported);
            }
        }
        kind
    };
    let single = (track.pieces.len() == 1).then_some(suffix);
    let mut path = work.join(format!("{:?}.{suffix}", track.role));
    let mut spool = if single.is_none() && suffix != "vtt" {
        Some(tokio::fs::File::create_new(&path).await?)
    } else {
        None
    };
    let mut clock = batch
        .shifts
        .as_ref()
        .map(|s| Clock::new(true, track.role == Role::Audio, s.clone()));
    let mut counters = (clock.is_some() && suffix == "ts").then(Counters::new);
    if clock.is_some() && !(suffix == "ts" || suffix == "mp4" && first.seconds == 0.) {
        return Err(Error::Unsupported);
    }
    let mut buffer = vec![0; 256 * 1024];
    let mut text = vec![];
    let mut tags = HashMap::new();
    // Futures are polled concurrently, then consumed in source order. In
    // ephemeral mode this keeps at most one window of unassembled objects.
    let mut items = stream::iter(
        track
            .pieces
            .iter()
            .enumerate()
            .map(|(i, p)| batch.part(i, p, initial.take(), single)),
    )
    .buffered(PLAN.parallel);
    for piece in &track.pieces {
        let item = items.try_next().await?.ok_or(Error::Integrity)?;
        if piece.range.is_some() && batch.src.remote() {
            let Some(tag) = item.record.etag.as_ref() else {
                return Err(Error::Integrity);
            };
            if tags
                .insert(&piece.url, tag.clone())
                .is_some_and(|prior| &prior != tag)
            {
                return Err(Error::Changed);
            }
        }
        stats.parts += 1;
        if item.hit {
            stats.cache_hits += 1;
            stats.cached_bytes += item.record.bytes;
            stats.resumed |= batch.cache.interrupted;
        } else {
            stats.transferred_bytes += item.record.bytes
        }
        if let Some(dst) = spool.as_mut() {
            if let Some(clock) = clock.as_mut() {
                append_timed(dst, &item, piece, clock, counters.as_mut()).await?;
            } else {
                append(dst, &item, &mut buffer).await?;
            }
            if !batch.cache.persistent {
                tokio::fs::remove_file(item.path).await?;
            }
        } else if single.is_some() {
            if batch.src.kind()? == "file"
                && !batch.src.remote()
                && version(&batch.src.url, item.record.sha256.as_bytes()) != batch.cache.revision
            {
                return Err(Error::Changed);
            }
            path = item.path;
        } else {
            // Text has a separate global 8 MiB budget, including all segments.
            text.push(item);
        }
    }
    if let Some(mut dst) = spool {
        dst.flush().await?;
    }
    if !text.is_empty() {
        join_text(&text, &path).await?;
    }
    Ok(Materialized {
        file: path,
        role: track.role,
        language: track.language.clone(),
    })
}

pub(super) async fn materialize(
    src: &Source,
    tracks: &[Track],
    mut initial: Option<Fetched>,
    cache: &Cache,
    work: &Path,
    stats: &mut Stats,
) -> Result<Vec<Materialized>> {
    let meter = Meter::default();
    let mut files = vec![];
    if tracks.is_empty() {
        let full = || Track {
            role: Role::Video,
            pieces: vec![Piece {
                url: src.url.clone(),
                range: None,
                seconds: 0.,
                run: 0,
            }],
            language: None,
        };
        let media_suffix = initial
            .as_ref()
            .map(|f| provider::video_type(&f.response).map(|(_, kind)| kind))
            .transpose()?;
        let parallel = initial.as_ref().and_then(|f| {
            let r = &f.response;
            let size = r.content_length()?;
            let tag = provider::strong_tag(r)?;
            let range = r
                .headers()
                .get("accept-ranges")?
                .to_str()
                .ok()?
                .eq_ignore_ascii_case("bytes");
            (range && size > PLAN.part_size).then_some((tag.to_owned(), size))
        });
        let mut track = full();
        if let Some((_, size)) = &parallel {
            track.pieces = (0..*size)
                .step_by(PLAN.part_size as usize)
                .map(|a| Piece {
                    url: src.url.clone(),
                    range: Some((a, (a + PLAN.part_size).min(*size) - 1)),
                    seconds: 0.,
                    run: 0,
                })
                .collect();
            initial = None;
        }
        let direct = parallel.as_ref().map(|(tag, n)| (tag.as_str(), *n));
        let batch = Batch {
            src,
            cache,
            meter: &meter,
            role: Role::Video,
            direct,
            media_suffix,
            shifts: None,
        };
        match materialize_track(&batch, &track, initial, work, stats).await {
            Ok(file) => files.push(file),
            // A server may advertise byte ranges but return a full body. Only
            // retry the exact offer after re-checking its revision.
            Err(Error::RangeIgnored) if parallel.is_some() => {
                let got = src.fetch(&src.url, None, None).await?;
                if provider::file_revision(&src.url, &got.response)? != cache.revision {
                    return Err(Error::Changed);
                }
                stats.fallback = true;
                files.push(
                    materialize_track(
                        &Batch {
                            direct: None,
                            ..batch
                        },
                        &full(),
                        Some(got),
                        work,
                        stats,
                    )
                    .await?,
                );
            }
            Err(e) => return Err(e),
        }
    } else {
        if tracks.iter().map(|t| t.pieces.len()).sum::<usize>() > MAX_SEGMENTS {
            return Err(Error::Limit);
        }
        let shifts = tracks[0]
            .pieces
            .last()
            .filter(|p| p.run != 0)
            .map(|_| Arc::new(Shifts::default()));
        for track in tracks {
            let batch = Batch {
                src,
                cache,
                meter: &meter,
                role: track.role,
                direct: None,
                media_suffix: None,
                shifts: shifts.clone(),
            };
            files.push(materialize_track(&batch, track, None, work, stats).await?);
            // Tracks are sequential here. Close before an audio follower
            // attempts to consume shifts so it can never wait for a missing run.
            if track.role == Role::Video {
                if let Some(s) = &shifts {
                    s.close();
                }
            }
        }
    }
    stats.peak_parallel = meter.peak.load(Relaxed);
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport_restarts_only_rebase_at_the_declared_boundary() {
        let mut c = Counters::new();
        let mut packet = [0u8; 188];
        packet[0] = 0x47;
        packet[3] = 0x19;
        c.place(0, &mut packet).unwrap();
        packet[3] = 0x10;
        c.place(1, &mut packet).unwrap();
        assert_eq!(packet[3], 0x1a);
        packet[3] = 0x12; // one packet was skipped after the run began
        c.place(1, &mut packet).unwrap();
        assert_eq!(packet[3], 0x1c);
    }

    #[tokio::test]
    async fn a_part_modified_during_assembly_fails_even_at_the_same_size() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("part");
        fs::write(&path, b"alternate").unwrap();
        let item = Item {
            path,
            hit: true,
            record: Record {
                bytes: 9,
                sha256: digest("unchanged"),
                etag: None,
                stamp: None,
            },
        };
        let mut out = tokio::fs::File::create_new(root.path().join("movie"))
            .await
            .unwrap();
        assert_eq!(
            append(&mut out, &item, &mut [0; 4]).await,
            Err(Error::Integrity)
        );
    }
}
