//! MPEG transport stream timestamps: reading when a segment's pictures and
//! sound start and end, and moving every timestamp by the same amount.

pub(super) const PACKET: usize = 188;
const SYNC: u8 = 0x47;
/// Timestamps count at 90 kHz and wrap at 33 bits.
pub(super) const RATE: f64 = 90_000.0;
const WRAP: i64 = 1 << 33;
const AAC_SAMPLES: f64 = 1024.0;
const AAC_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// When one kind of stream starts and ends in a segment, in 90 kHz ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Spans {
    pub video: Option<Span>,
    pub audio: Option<Span>,
}

pub(super) fn is_ts(data: &[u8]) -> bool {
    data.len() >= PACKET && data[0] == SYNC && data.get(PACKET).is_none_or(|b| *b == SYNC)
}

/// Where a packet's payload starts, if it has one.
fn payload(packet: &[u8]) -> Option<usize> {
    let at = match packet[3] >> 4 & 0x3 {
        1 => 4,
        3 => 5 + usize::from(packet[4]),
        _ => return None,
    };
    (at < PACKET).then_some(at)
}

/// The stream ID and timestamp fields (PTS, then DTS when it differs) of a
/// packet that starts a PES packet, as offsets into it, and where its data starts.
fn pes_header(packet: &[u8]) -> Option<(u8, usize, Option<usize>, usize)> {
    if packet[0] != SYNC || packet[1] & 0x40 == 0 {
        return None;
    }
    let at = payload(packet)?;
    let pes = &packet[at..];
    if pes.len() < 9 || pes[..3] != [0, 0, 1] || pes[6] & 0xc0 != 0x80 {
        return None;
    }
    let stamps = usize::from(pes[7] >> 7) + usize::from(pes[7] >> 6 & 1);
    let data = 9 + usize::from(pes[8]);
    if stamps == 0 || pes.len() < 9 + 5 * stamps || data > pes.len() {
        return None;
    }
    let dts = (stamps == 2).then_some(at + 14);
    Some((pes[3], at + 9, dts, at + data))
}

fn read_stamp(b: &[u8]) -> i64 {
    i64::from(b[0] >> 1 & 0x7) << 30
        | i64::from(b[1]) << 22
        | i64::from(b[2] >> 1) << 15
        | i64::from(b[3]) << 7
        | i64::from(b[4] >> 1)
}

/// Replace a timestamp, keeping the marker bits around it.
fn write_stamp(b: &mut [u8], value: i64) {
    b[0] = b[0] & 0xf1 | (value >> 29 & 0x0e) as u8;
    b[1] = (value >> 22) as u8;
    b[2] = b[2] & 0x01 | (value >> 14 & 0xfe) as u8;
    b[3] = (value >> 7) as u8;
    b[4] = b[4] & 0x01 | (value << 1 & 0xfe) as u8;
}

/// `value`, moved by whole wraps to be as near `reference` as it can.
pub(super) fn unwrap_near(value: i64, reference: i64) -> i64 {
    value + ((reference - value) as f64 / WRAP as f64).round() as i64 * WRAP
}

/// Move every timestamp and clock reference in a segment by `ticks`.
pub(super) fn shift(data: &mut [u8], ticks: i64) {
    let moved = |b: &[u8]| (read_stamp(b) + ticks).rem_euclid(WRAP);
    for packet in data.as_chunks_mut::<PACKET>().0 {
        if packet[0] != SYNC {
            continue;
        }
        // The clock reference in the adaptation field.
        if packet[3] & 0x20 != 0 && packet[4] >= 7 && packet[5] & 0x10 != 0 {
            let base = i64::from(u32::from_be_bytes([
                packet[6], packet[7], packet[8], packet[9],
            ])) << 1
                | i64::from(packet[10] >> 7);
            let base = (base + ticks).rem_euclid(WRAP);
            packet[6..10].copy_from_slice(&((base >> 1) as u32).to_be_bytes());
            packet[10] = packet[10] & 0x7f | ((base & 1) as u8) << 7;
        }
        if let Some((_, pts, dts, _)) = pes_header(packet) {
            for at in std::iter::once(pts).chain(dts) {
                let value = moved(&packet[at..at + 5]);
                write_stamp(&mut packet[at..at + 5], value);
            }
        }
    }
}

/// When the pictures and the sound of a segment start and end. Pictures are
/// timed by when they decode, which never goes backwards.
pub(super) fn spans(data: &[u8]) -> Spans {
    let mut video: Vec<i64> = Vec::new();
    let mut audio: Vec<i64> = Vec::new();
    // The packet ID and data so far of the last stretch of sound.
    let mut sound: (u16, Vec<u8>) = Default::default();
    for packet in data.as_chunks::<PACKET>().0 {
        let id = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
        match pes_header(packet) {
            Some((0xe0..=0xef, pts, dts, _)) => {
                let at = dts.unwrap_or(pts);
                push(&mut video, read_stamp(&packet[at..at + 5]));
            }
            Some((0xc0..=0xdf, pts, _, body)) => {
                push(&mut audio, read_stamp(&packet[pts..pts + 5]));
                sound = (id, packet[body..].to_vec());
            }
            _ => {
                if id == sound.0 && !sound.1.is_empty() && packet[0] == SYNC {
                    if let Some(at) = payload(packet) {
                        sound.1.extend_from_slice(&packet[at..]);
                    }
                }
            }
        }
    }
    let audio_tail = aac_ticks(&sound.1);
    Spans {
        video: span(&video, None),
        audio: span(&audio, audio_tail),
    }
}

pub(super) fn has_video(data: &[u8]) -> bool {
    data.as_chunks::<PACKET>()
        .0
        .iter()
        .filter_map(|packet| pes_header(packet))
        .any(|(stream, ..)| matches!(stream, 0xe0..=0xef))
}

/// The start of the first stretch of sound.
pub(super) fn first_sound(data: &[u8]) -> Option<&[u8]> {
    data.as_chunks::<PACKET>()
        .0
        .iter()
        .find_map(|packet| match pes_header(packet)? {
            (0xc0..=0xdf, _, _, body) => packet.get(body..),
            _ => None,
        })
}

/// Add a timestamp, unwrapped against the one before.
fn push(stamps: &mut Vec<i64>, value: i64) {
    let value = stamps
        .last()
        .map_or(value, |last| unwrap_near(value, *last));
    stamps.push(value);
}

/// From the first timestamp to the last plus how long that one lasts:
/// `tail`, or the usual step between them.
fn span(stamps: &[i64], tail: Option<i64>) -> Option<Span> {
    let start = *stamps.iter().min()?;
    let last = *stamps.iter().max()?;
    let tail = tail.unwrap_or_else(|| {
        let mut steps: Vec<i64> = stamps.windows(2).map(|w| w[1] - w[0]).collect();
        steps.sort_unstable();
        steps.get(steps.len() / 2).copied().unwrap_or(0).max(0)
    });
    Some(Span {
        start,
        end: last + tail,
    })
}

/// How long the AAC frames in `data` last. None when it isn't ADTS.
fn aac_ticks(mut data: &[u8]) -> Option<i64> {
    let mut frames = 0;
    let mut rate = None;
    while data.len() >= 7 && data[0] == 0xff && data[1] & 0xf6 == 0xf0 {
        rate = AAC_RATES.get(usize::from(data[2] >> 2 & 0xf)).copied();
        let length = usize::from(data[3] & 0x3) << 11
            | usize::from(data[4]) << 3
            | usize::from(data[5] >> 5);
        frames += 1 + i64::from(data[6] & 0x3);
        data = data.get(length.max(7)..).unwrap_or_default();
    }
    let rate = f64::from(rate?);
    Some((frames as f64 * AAC_SAMPLES * RATE / rate).round() as i64)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn stamp(marker: u8, value: i64) -> [u8; 5] {
        let mut b = [marker << 4 | 1, 0, 1, 0, 1];
        write_stamp(&mut b, value);
        b
    }

    /// One packet that starts a PES packet, its clock reference equal to its
    /// first timestamp, filled up with `body`.
    pub(in crate::hls) fn packet(
        id: u16,
        stream: u8,
        pts: i64,
        dts: Option<i64>,
        body: &[u8],
    ) -> Vec<u8> {
        let mut pes = vec![0, 0, 1, stream, 0, 0, 0x80];
        match dts {
            Some(dts) => {
                pes.extend([0xc0, 10]);
                pes.extend(stamp(3, pts));
                pes.extend(stamp(1, dts));
            }
            None => {
                pes.extend([0x80, 5]);
                pes.extend(stamp(2, pts));
            }
        }
        pes.extend(body);
        let field = PACKET - 5 - pes.len();
        let clock = dts.unwrap_or(pts).rem_euclid(WRAP);
        let mut out = vec![
            SYNC,
            0x40 | (id >> 8) as u8,
            id as u8,
            0x30,
            field as u8,
            0x10,
        ];
        out.extend(((clock >> 1) as u32).to_be_bytes());
        out.extend([((clock & 1) as u8) << 7 | 0x7e, 0]);
        out.resize(5 + field, 0xff);
        out.extend(pes);
        assert_eq!(out.len(), PACKET);
        out
    }

    /// An ADTS frame of 9 bytes at 48 kHz.
    pub(in crate::hls) const AAC_FRAME: [u8; 9] = [0xff, 0xf1, 0x4c, 0x80, 0x01, 0x3f, 0xfc, 0, 0];

    #[test]
    fn stamps_survive_a_round_trip() {
        for value in [0, 1, 90_000, 0x1_2345_6789, WRAP - 1] {
            let b = stamp(2, value);
            assert_eq!(read_stamp(&b), value);
            // The marker bits stay set.
            assert_eq!((b[0] & 1, b[2] & 1, b[4] & 1, b[0] >> 4), (1, 1, 1, 2));
        }
    }

    #[test]
    fn spans_cover_the_last_picture_and_the_last_sound() {
        let two_frames = [AAC_FRAME, AAC_FRAME].concat();
        let data = [
            packet(256, 0xe0, 12_000, Some(6_000), b"picture"),
            packet(257, 0xc0, 9_000, None, &two_frames),
            packet(256, 0xe0, 9_000, None, b"picture"),
            packet(256, 0xe0, 15_000, Some(12_000), b"picture"),
            packet(257, 0xc0, 12_840, None, &AAC_FRAME),
        ]
        .concat();
        assert!(is_ts(&data));
        let found = spans(&data);
        assert_eq!(
            found.video,
            Some(Span {
                start: 6_000,
                end: 15_000
            })
        );
        // The last stretch of sound holds one frame: 1024 samples, 1920 ticks.
        assert_eq!(
            found.audio,
            Some(Span {
                start: 9_000,
                end: 14_760
            })
        );
    }

    #[test]
    fn every_stamp_and_clock_moves_together_and_wraps() {
        let mut data = packet(256, 0xe0, 9_000, Some(6_000), b"picture");
        let original = data.clone();
        shift(&mut data, -7_000);
        assert_eq!(
            data,
            packet(256, 0xe0, 2_000, Some(WRAP - 1_000), b"picture")
        );
        shift(&mut data, 7_000);
        assert_eq!(data, original);
        assert_eq!(unwrap_near(500, WRAP + 400), WRAP + 500);
        assert_eq!(unwrap_near(WRAP - 5, 10), -5);
    }

    #[test]
    fn other_data_is_left_alone() {
        // A program table packet and one that isn't a packet at all.
        let mut table = vec![0u8; PACKET];
        table[..8].copy_from_slice(&[SYNC, 0x40, 0, 0x10, 0, 0, 0xb0, 0x0d]);
        let mut data = [table, vec![0xff; PACKET]].concat();
        let before = data.clone();
        shift(&mut data, 90_000);
        assert_eq!(data, before);
        assert_eq!(spans(&data), Spans::default());
    }
}
