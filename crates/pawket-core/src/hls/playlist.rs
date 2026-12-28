//! HLS playlists (RFC 8216): a master playlist's variants and audio
//! renditions, and a media playlist's segments with their byte ranges, init
//! sections, AES-128 keys and discontinuities.
//!
//! What Pawket refuses is decided here, before any media is fetched: DRM
//! always, and features the engine doesn't have with `Unsupported`, which
//! hands the link to yt-dlp.

use super::{drm, Key, Part};
use crate::{PawketError, Result};
use url::Url;

/// A variant stream of a master playlist.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Variant {
    pub uri: String,
    pub bandwidth: u64,
    pub height: Option<u32>,
    pub frame_rate: f64,
    pub codecs: String,
    /// The GROUP-ID of its audio renditions.
    pub audio: Option<String>,
    pub subtitles: Option<String>,
}

/// An `EXT-X-MEDIA` audio rendition. Without a URI its sound is inside the
/// variants that name its group.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rendition {
    pub group: String,
    pub uri: Option<String>,
    pub language: Option<String>,
    pub default: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Master {
    pub variants: Vec<Variant>,
    pub audio: Vec<Rendition>,
    pub subtitles: Vec<Rendition>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Segment {
    pub part: Part,
    pub seconds: f64,
    /// Its init section, an index into `Media::inits`.
    pub init: Option<usize>,
    /// How many discontinuities come before it in the playlist.
    pub run: usize,
}

/// A media playlist.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Media {
    pub inits: Vec<Part>,
    pub segments: Vec<Segment>,
    /// It says it is complete. Otherwise the stream is live.
    pub ended: bool,
    pub sequence: u64,
}

pub(crate) fn is_playlist(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with("#EXTM3U")
}

pub(crate) fn is_master(text: &str) -> bool {
    lines(text).any(|line| line.starts_with("#EXT-X-STREAM-INF:"))
}

pub(crate) fn master(text: &str) -> Result<Master> {
    let mut master = Master::default();
    let mut pending: Option<Vec<(&str, &str)>> = None;
    for line in lines(text) {
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending = Some(attributes(rest));
        } else if let Some(rest) = line.strip_prefix("#EXT-X-SESSION-KEY:") {
            refuse_drm(&attributes(rest))?;
        } else if line.starts_with("#EXT-X-FAXS-CM:") {
            return Err(drm());
        } else if line.starts_with("#EXT-X-DEFINE:") {
            return Err(PawketError::Unsupported);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let found = attributes(rest);
            let renditions = match value(&found, "TYPE") {
                Some("AUDIO") => &mut master.audio,
                Some("SUBTITLES") => &mut master.subtitles,
                _ => continue,
            };
            renditions.push(Rendition {
                group: value(&found, "GROUP-ID").unwrap_or_default().into(),
                uri: value(&found, "URI").map(str::to_owned),
                language: value(&found, "LANGUAGE").map(str::to_owned),
                default: value(&found, "DEFAULT") == Some("YES"),
            });
        } else if !line.starts_with('#') {
            let Some(found) = pending.take() else {
                continue;
            };
            let number = |name: &str| value(&found, name).and_then(|v| v.parse::<f64>().ok());
            master.variants.push(Variant {
                uri: line.to_owned(),
                bandwidth: number("BANDWIDTH").unwrap_or(0.0) as u64,
                height: value(&found, "RESOLUTION")
                    .and_then(|size| size.split_once('x'))
                    .and_then(|(_, height)| height.parse().ok()),
                frame_rate: number("FRAME-RATE").unwrap_or(0.0),
                codecs: value(&found, "CODECS").unwrap_or_default().into(),
                audio: value(&found, "AUDIO").map(str::to_owned),
                subtitles: value(&found, "SUBTITLES").map(str::to_owned),
            });
        }
    }
    if master.variants.is_empty() {
        return Err(PawketError::Unsupported);
    }
    Ok(master)
}

impl Variant {
    /// Sound only: its codecs are stated and none of them is video.
    pub(crate) fn is_audio_only(&self) -> bool {
        !self.codecs.is_empty() && self.height.is_none() && !has_video_codec(&self.codecs)
    }
}

fn has_video_codec(codecs: &str) -> bool {
    codecs.split(',').any(|codec| {
        let codec = codec.trim();
        [
            "avc", "hvc", "hev", "dvh", "dva", "vp0", "vp8", "vp9", "av01", "mp4v",
        ]
        .iter()
        .any(|name| codec.starts_with(name))
    })
}

pub(crate) fn has_audio_codec(codecs: &str) -> bool {
    codecs.split(',').any(|codec| {
        let codec = codec.trim().to_ascii_lowercase();
        [
            "mp4a", "ac-3", "ec-3", "ac-4", "opus", "flac", "alac", "mp3",
        ]
        .iter()
        .any(|name| codec.starts_with(name))
    })
}

impl Master {
    /// The variant to save: the tallest no taller than `cap`, preferring
    /// H.264 with AAC sound, then frame rate, then bandwidth, as Pawket's
    /// yt-dlp choices sort them.
    pub(crate) fn choose(&self, cap: Option<u32>) -> Option<&Variant> {
        let any_height = self.variants.iter().any(|v| v.height.is_some());
        self.variants
            .iter()
            .filter(|v| !v.is_audio_only())
            .filter(|v| match (cap, v.height) {
                (Some(cap), Some(height)) => height <= cap,
                // A master that states no heights at all has one choice.
                (Some(_), None) => !any_height,
                (None, _) => true,
            })
            .max_by(|a, b| {
                rank(a)
                    .partial_cmp(&rank(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    /// The variant with only sound, for a stream that has nothing else.
    pub(crate) fn best_audio_variant(&self) -> Option<&Variant> {
        self.variants
            .iter()
            .filter(|v| v.is_audio_only())
            .max_by_key(|v| v.bandwidth)
    }

    /// The separate audio playlist for `variant`. None when its sound is
    /// inside it, which a default rendition without a URI also says.
    pub(crate) fn audio_for(&self, variant: &Variant) -> Option<&str> {
        let group = variant.audio.as_deref()?;
        let mut renditions = self.audio.iter().filter(|r| r.group == group);
        let first = renditions.next()?;
        let chosen = if first.default {
            first
        } else {
            renditions.find(|r| r.default).unwrap_or(first)
        };
        chosen.uri.as_deref()
    }
}

fn rank(variant: &Variant) -> (u32, bool, bool, f64, u64) {
    (
        variant.height.unwrap_or(0),
        variant.codecs.contains("avc1") || variant.codecs.contains("avc3"),
        variant.codecs.contains("mp4a"),
        variant.frame_rate,
        variant.bandwidth,
    )
}

pub(crate) fn media(text: &str, base: &Url) -> Result<Media> {
    let mut inits: Vec<Part> = Vec::new();
    let mut init: Option<usize> = None;
    let mut segments: Vec<Segment> = Vec::new();
    let mut key: Option<(Url, Option<[u8; 16]>)> = None;
    let mut first_sequence = 0;
    let mut sequence: u64 = 0;
    let mut seconds = 0.0;
    let mut range: Option<(u64, Option<u64>)> = None;
    // Where the next byte range of the same file starts when it gives no
    // offset: right after the previous one.
    let mut next_offset: Option<(Url, u64)> = None;
    let mut ended = false;
    let mut run = 0;
    for line in lines(text) {
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            seconds = rest
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|s| s.is_finite() && *s >= 0.0)
                .unwrap_or(0.0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            range = Some(byte_range(rest)?);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = rest.trim().parse().map_err(|_| PawketError::Unsupported)?;
            first_sequence = sequence;
        } else if line == "#EXT-X-DISCONTINUITY" {
            // One before the first segment separates nothing.
            run += usize::from(segments.last().is_some_and(|last| last.run == run));
        } else if line.starts_with("#EXT-X-ENDLIST") || line == "#EXT-X-PLAYLIST-TYPE:VOD" {
            ended = true;
        } else if line.starts_with("#EXT-X-FAXS-CM:") {
            return Err(drm());
        } else if ["#EXT-X-I-FRAMES-ONLY", "#EXT-X-GAP", "#EXT-X-DEFINE:"]
            .iter()
            .any(|tag| line.starts_with(tag))
        {
            return Err(PawketError::Unsupported);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            key = parse_key(&attributes(rest), base)?;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let found = attributes(rest);
            let range = match value(&found, "BYTERANGE").map(byte_range).transpose()? {
                None => None,
                Some((length, offset)) => {
                    Some(span(offset.unwrap_or(0), length).ok_or(PawketError::Unsupported)?)
                }
            };
            let part = Part {
                url: join(base, value(&found, "URI").ok_or(PawketError::Unsupported)?)?,
                range,
                key: key.as_ref().map(|key| key_for(key, sequence)),
            };
            let known = inits
                .iter()
                .position(|p| p.url == part.url && p.range == part.range);
            init = Some(known.unwrap_or_else(|| {
                inits.push(part);
                inits.len() - 1
            }));
        } else if !line.starts_with('#') {
            let url = join(base, line)?;
            let range = match range.take() {
                None => None,
                Some((length, offset)) => {
                    let start = match (offset, &next_offset) {
                        (Some(offset), _) => offset,
                        (None, Some((previous, end))) if *previous == url => *end,
                        (None, _) => return Err(PawketError::Unsupported),
                    };
                    let found = span(start, length).ok_or(PawketError::Unsupported)?;
                    next_offset = Some((
                        url.clone(),
                        found.1.checked_add(1).ok_or(PawketError::Unsupported)?,
                    ));
                    Some(found)
                }
            };
            segments.push(Segment {
                part: Part {
                    url,
                    range,
                    key: key.as_ref().map(|key| key_for(key, sequence)),
                },
                seconds: std::mem::take(&mut seconds),
                init,
                run,
            });
            sequence = sequence.checked_add(1).ok_or(PawketError::Unsupported)?;
        }
    }
    if segments.is_empty() && ended {
        return Err(PawketError::Unsupported);
    }
    Ok(Media {
        inits,
        segments,
        ended,
        sequence: first_sequence,
    })
}

/// The first and last byte of a range.
fn span(offset: u64, length: u64) -> Option<(u64, u64)> {
    Some((offset, offset.checked_add(length.checked_sub(1)?)?))
}

/// A segment's key. Without a stated IV it is the media sequence number.
fn key_for((url, iv): &(Url, Option<[u8; 16]>), sequence: u64) -> Key {
    Key {
        url: url.clone(),
        iv: iv.unwrap_or_else(|| u128::from(sequence).to_be_bytes()),
    }
}

fn parse_key(found: &[(&str, &str)], base: &Url) -> Result<Option<(Url, Option<[u8; 16]>)>> {
    refuse_drm(found)?;
    match value(found, "METHOD") {
        Some("NONE") => return Ok(None),
        Some("AES-128") => {}
        // SAMPLE-AES with a plain key: not DRM, but beyond this engine.
        _ => return Err(PawketError::Unsupported),
    }
    let url = join(base, value(found, "URI").ok_or(PawketError::Unsupported)?)?;
    let iv = match value(found, "IV") {
        Some(text) => Some(parse_iv(text).ok_or(PawketError::Unsupported)?),
        None => None,
    };
    Ok(Some((url, iv)))
}

/// Fail for a key only a DRM system can use: any key format but the plain
/// one (FairPlay, Widevine, PlayReady and the rest name their own), and
/// FairPlay's `skd:` addresses.
fn refuse_drm(found: &[(&str, &str)]) -> Result<()> {
    if value(found, "METHOD") == Some("NONE") {
        return Ok(());
    }
    let own_format = value(found, "KEYFORMAT").is_some_and(|format| format != "identity");
    let fairplay = value(found, "URI").is_some_and(|uri| uri.starts_with("skd:"));
    if own_format || fairplay {
        return Err(drm());
    }
    Ok(())
}

fn parse_iv(text: &str) -> Option<[u8; 16]> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if hex.is_empty() || hex.len() > 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(u128::from_str_radix(hex, 16).ok()?.to_be_bytes())
}

/// `n[@o]`: a length and maybe an offset.
fn byte_range(text: &str) -> Result<(u64, Option<u64>)> {
    let number = |text: &str| {
        text.trim()
            .parse::<u64>()
            .map_err(|_| PawketError::Unsupported)
    };
    match text.split_once('@') {
        Some((length, offset)) => Ok((number(length)?, Some(number(offset)?))),
        None => Ok((number(text)?, None)),
    }
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

pub(crate) fn join(base: &Url, reference: &str) -> Result<Url> {
    base.join(reference.trim())
        .map_err(|_| PawketError::InvalidUrl)
}

/// `KEY=VALUE,KEY="quoted, value"`.
fn attributes(text: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut rest = text.trim();
    while let Some((key, after)) = rest.split_once('=') {
        let (value, after) = match after.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => after
                .find(',')
                .map_or((after, ""), |comma| after.split_at(comma)),
        };
        found.push((key.trim(), value.trim()));
        rest = after.trim_start_matches([',', ' ']);
    }
    found
}

fn value<'a>(found: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    found
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| *value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example.com/show/master.m3u8").unwrap()
    }

    const MASTER: &str = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"French\",DEFAULT=NO,URI=\"audio/fr.m3u8\"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"audio/en.m3u8\"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",URI=\"subs/en.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\",AUDIO=\"aud\"
v720.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=9000000,RESOLUTION=1920x1080,CODECS=\"hvc1.1.6.L120,mp4a.40.2\",AUDIO=\"aud\"
v1080-hevc.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"aud\"
v1080.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=8500000,RESOLUTION=1920x1080,FRAME-RATE=59.940,CODECS=\"avc1.64002a,mp4a.40.2\",AUDIO=\"aud\"
v1080-60.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=20000000,RESOLUTION=3840x2160,CODECS=\"avc1.640033,mp4a.40.2\",AUDIO=\"aud\"
v2160.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.2\"
audio-only.m3u8
";

    #[test]
    fn the_tallest_within_the_cap_wins_then_codec_then_frame_rate() {
        let master = master(MASTER).unwrap();
        assert_eq!((master.variants.len(), master.audio.len()), (6, 2));
        let uri = |cap| master.choose(cap).map(|v| v.uri.as_str());
        assert_eq!(uri(Some(1080)), Some("v1080-60.m3u8"));
        assert_eq!(uri(None), Some("v2160.m3u8"));
        assert_eq!(uri(Some(1079)), Some("v720.m3u8"));
        // Nothing that small: never a taller one instead.
        assert_eq!(uri(Some(480)), None);
        let chosen = master.choose(Some(1080)).unwrap();
        assert_eq!(master.audio_for(chosen), Some("audio/en.m3u8"));
        assert_eq!(master.best_audio_variant().unwrap().uri, "audio-only.m3u8");
    }

    #[test]
    fn sound_inside_the_variant_needs_no_audio_playlist() {
        // The default sound is in the variant; the French one is separate.
        let text = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"main\",DEFAULT=YES
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"fr\",DEFAULT=NO,URI=\"fr.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"
v.m3u8
";
        let master = master(text).unwrap();
        assert_eq!(master.audio_for(&master.variants[0]), None);
        // No height is stated, so any cap takes the one there is.
        assert_eq!(master.choose(Some(360)).unwrap().uri, "v.m3u8");
    }

    #[test]
    fn segments_carry_ranges_keys_init_sections_and_runs() {
        let text = "#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-MEDIA-SEQUENCE:7
#EXT-X-DISCONTINUITY
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"
#EXT-X-KEY:METHOD=AES-128,URI=\"../key.bin\"
#EXTINF:4.0,
#EXT-X-BYTERANGE:1000@800
media.mp4
#EXTINF:3.5,
#EXT-X-BYTERANGE:500
media.mp4
#EXT-X-DISCONTINUITY
#EXT-X-MAP:URI=\"ad.mp4\"
#EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0x0000000000000000000000000000000a
#EXTINF:4,
seg.ts
#EXT-X-DISCONTINUITY
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"
#EXT-X-KEY:METHOD=NONE
#EXTINF:4,
plain.ts
#EXT-X-ENDLIST
";
        let media = media(text, &base()).unwrap();
        assert!(media.ended);
        assert_eq!((media.sequence, media.inits.len()), (7, 2));
        assert_eq!(media.inits[0].range, Some((0, 799)));
        let [first, second, third, last] = &media.segments[..] else {
            panic!("{media:?}");
        };
        assert_eq!((first.part.range, first.seconds), (Some((800, 1799)), 4.0));
        assert_eq!(second.part.range, Some((1800, 2299)));
        let key = first.part.key.as_ref().unwrap();
        assert_eq!(key.url.as_str(), "https://cdn.example.com/key.bin");
        // No IV: the media sequence number, big-endian.
        assert_eq!(key.iv, 7u128.to_be_bytes());
        assert_eq!(third.part.key.as_ref().unwrap().iv, 10u128.to_be_bytes());
        assert_eq!(last.part.key, None);
        let runs: Vec<_> = media.segments.iter().map(|s| (s.run, s.init)).collect();
        // The tag before the first segment starts nothing new, and the init
        // section that returns after the ad is the one already known.
        assert_eq!(
            runs,
            [(0, Some(0)), (0, Some(0)), (1, Some(1)), (2, Some(0))]
        );
    }

    #[test]
    fn a_playlist_without_an_end_is_live() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\na.ts\n";
        assert!(!media(text, &base()).unwrap().ended);
        let event = "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:EVENT\n#EXTINF:2,\na.ts\n";
        assert!(!media(event, &base()).unwrap().ended);
        let vod = "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:2,\na.ts\n";
        assert!(media(vod, &base()).unwrap().ended);
    }

    #[test]
    fn drm_is_refused_and_named() {
        for text in [
            "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://asset\"\n#EXTINF:4,\na.ts\n",
            "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"k\",KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"\n#EXTINF:4,\na.ts\n",
            "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:4,\na.ts\n",
        ] {
            let error = media(text, &base()).unwrap_err();
            assert!(error.to_string().contains("DRM"), "{text}: {error}");
        }
        let session = "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://a\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n";
        assert!(master(session).unwrap_err().to_string().contains("DRM"));
    }

    #[test]
    fn what_the_engine_lacks_is_refused_not_guessed() {
        for text in [
            "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXTINF:4,\na.ts\n",
            "#EXTM3U\n#EXT-X-I-FRAMES-ONLY\n",
            "#EXTM3U\n#EXTINF:4,\n#EXT-X-GAP\na.ts\n",
            "#EXTM3U\n#EXT-X-DEFINE:NAME=\"t\",VALUE=\"1\"\n",
            "#EXTM3U\n#EXTINF:4,\n#EXT-X-BYTERANGE:0@5\na.ts\n",
            "#EXTM3U\n#EXTINF:4,\n#EXT-X-BYTERANGE:100\na.ts\n",
            "#EXTM3U\n#EXTINF:4,\n#EXT-X-BYTERANGE:9@18446744073709551615\na.ts\n",
            "#EXTM3U\n#EXT-X-ENDLIST\n",
        ] {
            assert!(
                matches!(media(text, &base()), Err(PawketError::Unsupported)),
                "{text}"
            );
        }
        assert!(master("#EXTM3U\n").is_err());
    }

    #[test]
    fn quoted_attributes_may_hold_commas() {
        let found = attributes("CODECS=\"avc1.64001f,mp4a.40.2\",BANDWIDTH=5, NAME=\"a=b\"");
        assert_eq!(value(&found, "CODECS"), Some("avc1.64001f,mp4a.40.2"));
        assert_eq!(value(&found, "BANDWIDTH"), Some("5"));
        assert_eq!(value(&found, "NAME"), Some("a=b"));
        assert!(attributes("").is_empty() && attributes("x").is_empty());
    }
}
