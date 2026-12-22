//! What a segment holds, told from its first bytes, so an error page sent
//! as media is caught and the saved file gets the right name.

use super::{mp4, ts};
use crate::{PawketError, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Container {
    Ts,
    Mp4,
    /// Bare AAC, MP3 or AC-3 frames, maybe after an ID3 tag.
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Contents {
    pub container: Container,
    pub video: bool,
    /// The sound is MP3, which belongs in an `.mp3` rather than an MP4.
    pub mp3: bool,
}

pub(super) fn container(data: &[u8]) -> Option<Container> {
    if ts::is_ts(data) {
        Some(Container::Ts)
    } else if mp4::is_mp4(data) {
        Some(Container::Mp4)
    } else if data.starts_with(b"ID3") || is_audio_frame(data) {
        Some(Container::Audio)
    } else {
        None
    }
}

/// An AAC (ADTS), MP3 or AC-3 frame.
fn is_audio_frame(data: &[u8]) -> bool {
    let mpeg = data.len() > 1 && data[0] == 0xff && data[1] & 0xe0 == 0xe0;
    mpeg || data.starts_with(&[0x0b, 0x77])
}

/// MPEG audio layer III; ADTS has the same sync bits but says layer 0.
fn is_mp3_frame(data: &[u8]) -> bool {
    is_audio_frame(data) && data[0] == 0xff && data[1] & 0x06 == 0x02
}

/// The data after an ID3 tag.
fn after_tag(data: &[u8]) -> &[u8] {
    let Some(size) = data.get(6..10).filter(|_| data.starts_with(b"ID3")) else {
        return data;
    };
    let size = size.iter().fold(0, |n, b| n << 7 | usize::from(b & 0x7f));
    data.get(10 + size..).unwrap_or_default()
}

impl Contents {
    /// Look at a segment, and at the init section for the first one.
    pub(super) fn of(data: &[u8], init: Option<&[u8]>) -> Result<Self> {
        let container = container(data).ok_or(PawketError::NotMedia)?;
        let (video, mp3) = match container {
            Container::Ts => {
                let sound = ts::first_sound(data);
                (ts::has_video(data), sound.is_some_and(is_mp3_frame))
            }
            // Without an init section to say, assume the usual.
            Container::Mp4 => (
                init.and_then(mp4::tracks)
                    .is_none_or(|tracks| tracks.iter().any(|t| t.is_video)),
                false,
            ),
            Container::Audio => (false, is_mp3_frame(after_tag(data))),
        };
        Ok(Self {
            container,
            video,
            mp3: mp3 && !video,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::ts::tests::{packet, AAC_FRAME};
    use super::*;

    const MP3_FRAME: [u8; 4] = [0xff, 0xfb, 0x90, 0x00];

    #[test]
    fn tells_media_from_pages_and_video_from_sound() {
        let of = |data: &[u8]| Contents::of(data, None).unwrap();
        let both = [
            packet(256, 0xe0, 0, None, b"picture"),
            packet(257, 0xc0, 0, None, &AAC_FRAME),
        ]
        .concat();
        let ts = |video, mp3| Contents {
            container: Container::Ts,
            video,
            mp3,
        };
        assert_eq!(of(&both), ts(true, false));
        assert_eq!(
            of(&packet(257, 0xc0, 0, None, &AAC_FRAME)),
            ts(false, false)
        );
        assert_eq!(of(&packet(257, 0xc0, 0, None, &MP3_FRAME)), ts(false, true));
        let tagged = [b"ID3\x04\x00\x00\x00\x00\x00\x02xx", &MP3_FRAME[..]].concat();
        assert!(of(&tagged).mp3 && !of(&AAC_FRAME).mp3);
        for page in [&b"<html>"[..], b"{\"error\":1}", b"", b"#EXTM3U\n"] {
            assert!(matches!(
                Contents::of(page, None),
                Err(PawketError::NotMedia)
            ));
        }
    }

    #[test]
    fn an_init_section_says_whether_there_is_a_picture() {
        use super::super::mp4::tests::{init, segment};
        let sound = init(&[(1, 48_000, b"soun")], 1024, b"mp4a");
        let data = segment(1, 0, true, &[1024]);
        assert!(!Contents::of(&data, Some(&sound)).unwrap().video);
        assert!(Contents::of(&data, None).unwrap().video);
    }
}
