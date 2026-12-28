//! The few MP4 boxes the engine reads or changes: what an init section says
//! about its tracks, and each fragment's start time (`tfdt`) and length.

/// A box's type, and where its body starts and ends in the data searched.
struct Mp4Box {
    kind: [u8; 4],
    body: usize,
    end: usize,
}

/// A track as an init section describes it. Two init sections with equal
/// tracks describe streams that can follow each other in one file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Track {
    id: u32,
    pub timescale: u32,
    pub is_video: bool,
    /// Its `stsd`: codec, picture size, parameter sets.
    description: Vec<u8>,
    /// Its `trex`: defaults its fragments rely on.
    defaults: Vec<u8>,
}

impl Track {
    fn default_duration(&self) -> u32 {
        // version and flags, track ID, description index, duration
        u32_at(&self.defaults, 12).unwrap_or(0)
    }
}

/// When one fragment's samples of one track start, and how long they last,
/// in the track's timescale.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Fragment {
    pub track: usize,
    pub start: u64,
    pub ticks: u64,
    /// Where its `tfdt` keeps the start, and whether in 64 bits.
    place: (usize, bool),
}

/// Whether data starts like an MP4 file, init section or media segment.
pub(super) fn is_mp4(data: &[u8]) -> bool {
    data.get(4..8).is_some_and(|kind| {
        [
            b"ftyp", b"styp", b"moov", b"moof", b"sidx", b"emsg", b"prft", b"mdat", b"free",
        ]
        .iter()
        .any(|known| kind == *known)
    })
}

/// The boxes in `data[from..to]`, one level deep. None when they don't fit.
fn boxes(data: &[u8], from: usize, to: usize) -> Option<Vec<Mp4Box>> {
    let mut found = Vec::new();
    let mut at = from;
    while at + 8 <= to {
        let kind: [u8; 4] = data[at + 4..at + 8].try_into().ok()?;
        let (size, header) = match u32_at(data, at)? {
            0 => (to - at, 8),
            1 => (usize::try_from(u64_at(data, at + 8)?).ok()?, 16),
            size => (size as usize, 8),
        };
        let end = at.checked_add(size)?;
        if size < header || end > to {
            return None;
        }
        found.push(Mp4Box {
            kind,
            body: at + header,
            end,
        });
        at = end;
    }
    Some(found)
}

fn children(data: &[u8], parent: &Mp4Box, kind: &[u8; 4]) -> Option<Vec<Mp4Box>> {
    let mut found = boxes(data, parent.body, parent.end)?;
    found.retain(|b| &b.kind == kind);
    Some(found)
}

fn child(data: &[u8], parent: &Mp4Box, path: &[&[u8; 4]]) -> Option<Mp4Box> {
    let (kind, rest) = path.split_first()?;
    let found = children(data, parent, kind)?.into_iter().next()?;
    if rest.is_empty() {
        Some(found)
    } else {
        child(data, &found, rest)
    }
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(8)?)?;
    Some(u64::from_be_bytes(bytes.try_into().ok()?))
}

/// The tracks an init section describes.
pub(super) fn tracks(init: &[u8]) -> Option<Vec<Track>> {
    let whole = Mp4Box {
        kind: *b"file",
        body: 0,
        end: init.len(),
    };
    let moov = child(init, &whole, &[b"moov"])?;
    let mvex = child(init, &moov, &[b"mvex"])?;
    let defaults = children(init, &mvex, b"trex")?;
    children(init, &moov, b"trak")?
        .iter()
        .map(|trak| {
            // A version 1 box has 64-bit creation and modification times.
            let after_times = |b: &Mp4Box| {
                let wide = init.get(b.body).copied()? == 1;
                Some(b.body + if wide { 20 } else { 12 })
            };
            let id = u32_at(init, after_times(&child(init, trak, &[b"tkhd"])?)?)?;
            let timescale = u32_at(init, after_times(&child(init, trak, &[b"mdia", b"mdhd"])?)?)?;
            let handler = child(init, trak, &[b"mdia", b"hdlr"])?;
            let stsd = child(init, trak, &[b"mdia", b"minf", b"stbl", b"stsd"])?;
            let trex = defaults
                .iter()
                .find(|trex| u32_at(init, trex.body + 4) == Some(id))?;
            (timescale > 0).then_some(())?;
            Some(Track {
                id,
                timescale,
                is_video: init.get(handler.body + 8..handler.body + 12)? == b"vide",
                description: init.get(stsd.body..stsd.end)?.to_vec(),
                defaults: init.get(trex.body..trex.end)?.to_vec(),
            })
        })
        .collect()
}

/// Every fragment in a media segment, in file order.
pub(super) fn fragments(data: &[u8], tracks: &[Track]) -> Option<Vec<Fragment>> {
    let mut found = Vec::new();
    for moof in boxes(data, 0, data.len())? {
        if &moof.kind != b"moof" {
            continue;
        }
        for traf in children(data, &moof, b"traf")? {
            let tfhd = child(data, &traf, &[b"tfhd"])?;
            let flags = u32_at(data, tfhd.body)? & 0x00ff_ffff;
            let id = u32_at(data, tfhd.body + 4)?;
            let track = tracks.iter().position(|track| track.id == id)?;
            let duration_at = tfhd.body
                + 8
                + if flags & 0x1 != 0 { 8 } else { 0 }
                + if flags & 0x2 != 0 { 4 } else { 0 };
            let default_duration = if flags & 0x8 != 0 {
                u32_at(data, duration_at)?
            } else {
                tracks[track].default_duration()
            };
            let tfdt = child(data, &traf, &[b"tfdt"])?;
            let wide = *data.get(tfdt.body)? == 1;
            let start = if wide {
                u64_at(data, tfdt.body + 4)?
            } else {
                u64::from(u32_at(data, tfdt.body + 4)?)
            };
            let mut ticks = 0u64;
            for trun in children(data, &traf, b"trun")? {
                ticks = ticks.checked_add(run_length(data, &trun, default_duration)?)?;
            }
            start.checked_add(ticks)?;
            found.push(Fragment {
                track,
                start,
                ticks,
                place: (tfdt.body + 4, wide),
            });
        }
    }
    Some(found)
}

/// How long the samples of a `trun` last.
fn run_length(data: &[u8], trun: &Mp4Box, default_duration: u32) -> Option<u64> {
    let flags = u32_at(data, trun.body)? & 0x00ff_ffff;
    let count = u32_at(data, trun.body + 4)?;
    if flags & 0x100 == 0 {
        return Some(u64::from(count) * u64::from(default_duration));
    }
    let first =
        trun.body + 8 + if flags & 0x1 != 0 { 4 } else { 0 } + if flags & 0x4 != 0 { 4 } else { 0 };
    // Duration comes first of up to four 32-bit fields per sample.
    let stride = 4 * (flags >> 8 & 0xf).count_ones() as usize;
    if (count as usize).checked_mul(stride)? > trun.end.checked_sub(first)? {
        return None;
    }
    (0..count as usize)
        .map(|sample| u32_at(data, first + sample * stride).map(u64::from))
        .sum()
}

/// Move fragments later, each track by its own number of ticks. None, with
/// `data` as it was, when a start would not fit its field or come before zero.
pub(super) fn shift(data: &mut [u8], fragments: &[Fragment], ticks: &[i64]) -> Option<()> {
    let moved = fragments
        .iter()
        .map(|fragment| {
            let new = i128::from(fragment.start) + i128::from(*ticks.get(fragment.track)?);
            let limit = if fragment.place.1 {
                i128::from(u64::MAX)
            } else {
                i128::from(u32::MAX)
            };
            (0..=limit).contains(&new).then_some(new as u64)
        })
        .collect::<Option<Vec<u64>>>()?;
    for (fragment, new) in fragments.iter().zip(moved) {
        let (at, wide) = fragment.place;
        if wide {
            data[at..at + 8].copy_from_slice(&new.to_be_bytes());
        } else {
            data[at..at + 4].copy_from_slice(&(new as u32).to_be_bytes());
        }
    }
    Some(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_be_bytes()).collect()
    }

    /// An init section with one track per `(id, timescale, handler)`, each
    /// fragment sample lasting `duration` ticks unless it says otherwise.
    pub(in crate::hls) fn init(
        tracks: &[(u32, u32, &[u8; 4])],
        duration: u32,
        codec: &[u8],
    ) -> Vec<u8> {
        let mut moov = mp4_box(b"mvhd", &[0; 100]);
        let mut mvex = Vec::new();
        for (id, timescale, handler) in tracks {
            let tkhd = mp4_box(b"tkhd", &words(&[0, 0, 0, *id]));
            let mdhd = mp4_box(b"mdhd", &words(&[0, 0, 0, *timescale, 0]));
            let hdlr = mp4_box(b"hdlr", &[&words(&[0, 0])[..], &handler[..]].concat());
            let stbl = mp4_box(b"stbl", &mp4_box(b"stsd", codec));
            let mdia = [mdhd, hdlr, mp4_box(b"minf", &stbl)].concat();
            moov.extend(mp4_box(b"trak", &[tkhd, mp4_box(b"mdia", &mdia)].concat()));
            mvex.extend(mp4_box(b"trex", &words(&[0, *id, 1, duration, 0, 0])));
        }
        moov.extend(mp4_box(b"mvex", &mvex));
        [mp4_box(b"ftyp", b"iso6"), mp4_box(b"moov", &moov)].concat()
    }

    /// A media segment of one fragment: track, start, sample durations.
    pub(in crate::hls) fn segment(track: u32, start: u64, wide: bool, samples: &[u32]) -> Vec<u8> {
        let mut time = words(&[u32::from(wide) << 24]);
        if wide {
            time.extend(start.to_be_bytes());
        } else {
            time.extend((start as u32).to_be_bytes());
        }
        // Each sample states its duration and its size.
        let mut trun = words(&[0x301, samples.len() as u32, 0]);
        trun.extend(samples.iter().flat_map(|d| words(&[*d, 9])));
        let traf = [
            mp4_box(b"tfhd", &words(&[0x0002_0000, track])),
            mp4_box(b"tfdt", &time),
            mp4_box(b"trun", &trun),
        ]
        .concat();
        let moof = [mp4_box(b"mfhd", &[0; 8]), mp4_box(b"traf", &traf)].concat();
        [
            mp4_box(b"styp", b"msdh"),
            mp4_box(b"moof", &moof),
            mp4_box(b"mdat", b"media"),
        ]
        .concat()
    }

    #[test]
    fn init_sections_describe_tracks_and_equal_ones_can_follow_each_other() {
        let both = init(&[(1, 90_000, b"vide"), (2, 48_000, b"soun")], 1024, b"avc1");
        let found = tracks(&both).unwrap();
        let facts: Vec<_> = found
            .iter()
            .map(|t| (t.id, t.timescale, t.is_video, t.default_duration()))
            .collect();
        assert_eq!(facts, [(1, 90_000, true, 1024), (2, 48_000, false, 1024)]);
        let other = init(&[(1, 90_000, b"vide"), (2, 48_000, b"soun")], 1024, b"hvc1");
        assert_ne!(tracks(&other).unwrap(), found);
        assert_eq!(tracks(b"not an init section"), None);
    }

    #[test]
    fn fragments_know_their_length_and_move_by_their_own_track() {
        let tracks = tracks(&init(
            &[(1, 90_000, b"vide"), (2, 48_000, b"soun")],
            1024,
            b"",
        ))
        .unwrap();
        let mut data = [
            segment(1, 9_000, true, &[3_000, 3_000, 1_500]),
            segment(2, 4_800, false, &[1_024, 1_024]),
        ]
        .concat();
        let found = fragments(&data, &tracks).unwrap();
        let facts: Vec<_> = found.iter().map(|f| (f.track, f.start, f.ticks)).collect();
        assert_eq!(facts, [(0, 9_000, 7_500), (1, 4_800, 2_048)]);
        shift(&mut data, &found, &[90_000, 48_000]).unwrap();
        let moved: Vec<u64> = fragments(&data, &tracks)
            .unwrap()
            .iter()
            .map(|f| f.start)
            .collect();
        assert_eq!(moved, [99_000, 52_800]);
        // Never before zero, and never half done.
        let before = data.clone();
        let found = fragments(&data, &tracks).unwrap();
        assert_eq!(shift(&mut data, &found, &[1, -90_000]), None);
        assert_eq!(data, before);
    }

    #[test]
    fn broken_boxes_are_refused() {
        let tracks = tracks(&init(&[(1, 1_000, b"vide")], 10, b"")).unwrap();
        let whole = segment(1, 5, false, &[10, 10]);
        for length in 0..whole.len() {
            let _ = fragments(&whole[..length], &tracks);
        }
        let mut lying = segment(1, 5, false, &[10]);
        let count = lying.windows(4).position(|w| w == b"trun").unwrap() + 8;
        lying[count..count + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(fragments(&lying, &tracks), None);
    }
}
