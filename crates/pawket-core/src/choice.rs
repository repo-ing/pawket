//! A structured description of each format, so interfaces can offer simple
//! pickers (video or audio, quality, sound, format) instead of long lists.

use crate::{Conversion, MediaFormat, MediaKind};
use serde::{Deserialize, Serialize};

/// The audio file a format produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    /// The source's own audio track, unconverted.
    Original,
    Mp3,
    Wav,
    Flac,
    Opus,
}

/// What a format is, in the terms a picker shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub mode: MediaKind,
    /// Video height in pixels, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Video only: the file includes sound.
    #[serde(default)]
    pub sound: bool,
    /// Video only: an H.264/AAC MP4 that plays in every common player.
    #[serde(default)]
    pub compatible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioFormat>,
    /// Target bitrate for encoded audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kbps: Option<u32>,
}

impl Choice {
    pub(crate) fn video(height: Option<u32>, sound: bool, compatible: bool) -> Self {
        Self {
            mode: MediaKind::Video,
            height,
            sound,
            compatible,
            ..Self::default()
        }
    }

    pub(crate) fn audio(audio: AudioFormat, kbps: Option<u32>) -> Self {
        Self {
            mode: MediaKind::Audio,
            sound: true,
            audio: Some(audio),
            kbps,
            ..Self::default()
        }
    }
}

impl Conversion {
    pub(crate) fn audio_format(self) -> Option<AudioFormat> {
        match self {
            Self::Mp3 => Some(AudioFormat::Mp3),
            Self::Wav => Some(AudioFormat::Wav),
            Self::Flac => Some(AudioFormat::Flac),
            Self::Opus => Some(AudioFormat::Opus),
            Self::Mp4 | Self::Mute => None,
        }
    }
}

/// Describe a format from the fields its provider already filled in.
pub(crate) fn infer(format: &MediaFormat, provider: &str) -> Choice {
    match format.kind {
        MediaKind::Image => Choice {
            mode: MediaKind::Image,
            ..Choice::default()
        },
        MediaKind::Audio => {
            let audio = format
                .conversion
                .and_then(Conversion::audio_format)
                .unwrap_or(AudioFormat::Original);
            let kbps = (audio == AudioFormat::Mp3)
                .then(|| format.bitrate.map(|bits| (bits / 1000) as u32))
                .flatten();
            Choice::audio(audio, kbps)
        }
        MediaKind::Video => {
            let sound =
                format.has_audio != Some(false) && format.conversion != Some(Conversion::Mute);
            // X serves H.264/AAC MP4s; an explicit MP4 conversion encodes to it.
            let compatible = format.conversion == Some(Conversion::Mp4)
                || (provider == "x" && format.extension == "mp4");
            Choice::video(format.height, sound, compatible)
        }
    }
}

/// Above this, making a video play everywhere means a long wait.
const EASY_HEIGHT: u32 = 1080;
/// Sharp enough that nobody should wait for more.
const GOOD_HEIGHT: u32 = 720;

/// The file for someone who only said "video" or "song", as an index into
/// `formats`: it plays on any device and doesn't take long. A link without
/// that kind of file gives its best other one. Of several files behind one
/// link it is the first. The page's own rule is in
/// `crates/pawket-browser/src/picker.rs`; keep the two the same.
pub fn easy_format(formats: &[MediaFormat], wanted: MediaKind) -> Option<usize> {
    let item = formats.first()?.item;
    let of = |mode: MediaKind| {
        formats
            .iter()
            .enumerate()
            .filter(move |(_, f)| f.item == item)
            .filter_map(|(index, f)| f.choice.as_ref().map(|choice| (index, f, choice)))
            .filter(move |(_, _, choice)| choice.mode == mode)
    };
    let video = || {
        let has_sound = of(MediaKind::Video).any(|(_, _, c)| c.sound);
        // The first of the tallest, because the engine lists its best first.
        let tallest = |slow: bool| {
            of(MediaKind::Video)
                .filter(|(_, f, c)| {
                    let is_slow = f.conversion == Some(Conversion::Mp4);
                    c.sound == has_sound && c.compatible && is_slow == slow
                })
                .filter(|(_, _, c)| !slow || c.height.is_none_or(|h| h <= EASY_HEIGHT))
                .map(|(index, _, c)| (index, c.height))
                .rev()
                .max_by_key(|(_, height)| *height)
        };
        let (ready, slow) = (tallest(false), tallest(true));
        ready
            .filter(|(_, height)| {
                height.is_none_or(|h| h >= GOOD_HEIGHT)
                    || slow.is_none_or(|(_, other)| other <= *height)
            })
            .or(slow)
            .map(|(index, _)| index)
            .or_else(|| {
                of(MediaKind::Video)
                    .find(|(_, _, c)| c.sound == has_sound)
                    .map(|(index, ..)| index)
            })
    };
    let song = || {
        let kbps = Some(crate::convert::DEFAULT_MP3_KBPS);
        of(MediaKind::Audio)
            .find(|(_, _, c)| c.audio == Some(AudioFormat::Mp3) && c.kbps == kbps)
            .or_else(|| of(MediaKind::Audio).find(|(_, _, c)| c.audio == Some(AudioFormat::Mp3)))
            .or_else(|| of(MediaKind::Audio).next())
            .map(|(index, ..)| index)
    };
    let photo = || of(MediaKind::Image).next().map(|(index, ..)| index);
    match wanted {
        MediaKind::Audio => song().or_else(video).or_else(photo),
        _ => video().or_else(photo).or_else(song),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(choice: Choice, conversion: Option<Conversion>) -> MediaFormat {
        MediaFormat {
            kind: choice.mode,
            conversion,
            choice: Some(choice),
            ..MediaFormat::default()
        }
    }

    #[test]
    fn someone_who_only_said_video_or_song_gets_one_that_plays_anywhere() {
        let video = |height, sound, compatible| Choice::video(Some(height), sound, compatible);
        let mp3 = |kbps| file(Choice::audio(AudioFormat::Mp3, Some(kbps)), None);
        let formats = vec![
            file(video(2160, true, false), None),
            file(video(2160, true, true), Some(Conversion::Mp4)),
            file(video(1080, false, true), None),
            file(video(1080, true, true), None),
            file(video(720, true, true), None),
            mp3(320),
            mp3(192),
        ];
        assert_eq!(easy_format(&formats, MediaKind::Video), Some(3));
        assert_eq!(easy_format(&formats, MediaKind::Audio), Some(6));

        // Only a blurry one is ready, so a better one is made. Never above 1080p.
        let old = vec![
            file(video(2160, true, true), Some(Conversion::Mp4)),
            file(video(1080, true, true), Some(Conversion::Mp4)),
            file(video(360, true, true), None),
        ];
        assert_eq!(easy_format(&old, MediaKind::Video), Some(1));
        // Nothing plays everywhere: the best there is.
        let odd = vec![file(video(480, true, false), None)];
        assert_eq!(easy_format(&odd, MediaKind::Video), Some(0));
    }

    #[test]
    fn a_link_without_the_kind_asked_for_still_gives_something() {
        let photo = file(
            Choice {
                mode: MediaKind::Image,
                ..Choice::default()
            },
            None,
        );
        assert_eq!(
            easy_format(std::slice::from_ref(&photo), MediaKind::Video),
            Some(0)
        );
        assert_eq!(
            easy_format(std::slice::from_ref(&photo), MediaKind::Audio),
            Some(0)
        );
        let song = file(Choice::audio(AudioFormat::Original, None), None);
        assert_eq!(easy_format(&[song], MediaKind::Video), Some(0));
        assert_eq!(easy_format(&[], MediaKind::Video), None);

        // Of several files behind one link, the first.
        let clip = file(Choice::video(Some(720), true, true), None);
        let (first, second) = (
            MediaFormat {
                item: Some(1),
                ..photo
            },
            MediaFormat {
                item: Some(2),
                ..clip
            },
        );
        assert_eq!(easy_format(&[first, second], MediaKind::Video), Some(0));
    }

    #[test]
    fn describes_videos_audio_and_photos() {
        let video = MediaFormat {
            extension: "mp4".into(),
            height: Some(720),
            ..MediaFormat::default()
        };
        assert_eq!(infer(&video, "x"), Choice::video(Some(720), true, true));
        assert_eq!(
            infer(&video, "html_media"),
            Choice::video(Some(720), true, false)
        );
        let muted = MediaFormat {
            conversion: Some(Conversion::Mute),
            ..video.clone()
        };
        assert!(!infer(&muted, "x").sound);
        let mp3 = MediaFormat {
            kind: MediaKind::Audio,
            conversion: Some(Conversion::Mp3),
            bitrate: Some(320_000),
            ..MediaFormat::default()
        };
        assert_eq!(infer(&mp3, "x"), Choice::audio(AudioFormat::Mp3, Some(320)));
        let original = MediaFormat {
            kind: MediaKind::Audio,
            ..MediaFormat::default()
        };
        assert_eq!(infer(&original, "x").audio, Some(AudioFormat::Original));
        let photo = MediaFormat {
            kind: MediaKind::Image,
            ..MediaFormat::default()
        };
        assert_eq!(infer(&photo, "x").mode, MediaKind::Image);
    }

    #[test]
    fn serializes_compactly_for_clients() {
        let json = serde_json::to_value(Choice::audio(AudioFormat::Flac, None)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"mode":"audio","sound":true,"compatible":false,"audio":"flac"})
        );
    }
}
