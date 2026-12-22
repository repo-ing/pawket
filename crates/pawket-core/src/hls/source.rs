//! From a link to the segments to save: which playlists to read, and how to
//! get fresh links when the ones in them stop working part-way.

use super::playlist::{self, Media, Variant};
use super::{Origin, Part, Tracks, Wanted};
use crate::network::{read_limited, Connections};
use crate::{ytdlp::LIVE, PawketError, Result};
use std::sync::RwLock;
use url::Url;

/// Playlists are text; even a day in two-second segments with long signed
/// links stays well under this.
const PLAYLIST_LIMIT: u64 = 16 * 1024 * 1024;

/// One thing to fetch: an init section or a segment.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Piece {
    pub is_init: bool,
    pub run: usize,
    pub seconds: f64,
}

/// One playlist to save, as the pieces to fetch in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Track {
    pub pieces: Vec<Piece>,
    /// Where each piece is. Unlike the pieces, these may be renewed.
    pub parts: Vec<Part>,
    /// Several runs or init sections: its timestamps need looking at.
    pub uneven: bool,
    pub runs: usize,
    pub seconds: f64,
    /// Tells this rendition's files from the others of the same link.
    pub name: String,
}

/// Everything a save needs to know about a link.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Source {
    /// What to call it when nobody chose a name.
    pub title: String,
    pub tracks: Vec<Track>,
    /// The second track is the sound for the first.
    pub separate_sound: bool,
    /// The playlist says there is a picture.
    pub expects_video: bool,
}

impl Track {
    pub(super) fn new(media: Media, name: String) -> Result<Self> {
        if !media.ended {
            return Err(PawketError::SourceUnavailable(LIVE.into()));
        }
        let (mut pieces, mut parts) = (Vec::new(), Vec::new());
        let mut init = None;
        for segment in &media.segments {
            if segment.init != init {
                if let Some(at) = segment.init {
                    pieces.push(Piece {
                        is_init: true,
                        run: segment.run,
                        seconds: 0.0,
                    });
                    parts.push(media.inits[at].clone());
                }
                init = segment.init;
            }
            pieces.push(Piece {
                is_init: false,
                run: segment.run,
                seconds: segment.seconds,
            });
            parts.push(segment.part.clone());
        }
        let runs = media.segments.last().map_or(0, |last| last.run + 1);
        Ok(Self {
            uneven: runs > 1 || media.inits.len() > 1,
            runs,
            seconds: media.segments.iter().map(|s| s.seconds).sum(),
            pieces,
            parts,
            name,
        })
    }

    /// Whether a playlist read again lists the same media: everything but
    /// the links, which may carry new tokens.
    fn same_shape(&self, other: &Self) -> bool {
        self.pieces == other.pieces
            && self
                .parts
                .iter()
                .zip(&other.parts)
                .all(|(a, b)| a.range == b.range && a.key.is_some() == b.key.is_some())
    }

    /// Sums up what the playlist lists, for a resume record: lengths, byte
    /// ranges, runs and file names, without the parts of links that change
    /// each time a site signs them.
    pub(super) fn fingerprint(&self) -> String {
        let mut hash = super::Fnv::default();
        for (piece, part) in self.pieces.iter().zip(&self.parts) {
            hash.feed(&piece.seconds.to_bits().to_be_bytes());
            hash.feed(&(piece.run as u64).to_be_bytes());
            let (first, last) = part.range.unwrap_or_default();
            hash.feed(&first.to_be_bytes());
            hash.feed(&last.to_be_bytes());
            let file = part.url.path().rsplit('/').next().unwrap_or_default();
            hash.feed(file.as_bytes());
            hash.feed(&[u8::from(piece.is_init), u8::from(part.key.is_some())]);
        }
        hash.hex()
    }
}

/// A playlist's text and where it came from. Fails with `NotMedia` when the
/// link leads to something else.
pub(super) async fn read(connections: &Connections, url: &Url) -> Result<(Url, String)> {
    let fetched = connections.fetch(url.clone(), |_| true).await?;
    let mut response = fetched.response;
    // Look at the start alone first: the link may lead to anything.
    let mut bytes = Vec::new();
    while bytes.len() < 16 {
        match response.chunk().await? {
            Some(chunk) => bytes.extend_from_slice(&chunk),
            None => break,
        }
    }
    if !playlist::is_playlist(&String::from_utf8_lossy(&bytes[..bytes.len().min(64)])) {
        return Err(PawketError::NotMedia);
    }
    bytes.extend(read_limited(response, PLAYLIST_LIMIT).await?);
    let text = String::from_utf8(bytes).map_err(|_| PawketError::Unsupported)?;
    Ok((fetched.url, text))
}

/// Read the playlists `wanted` needs from `origin`.
pub(super) async fn load(
    connections: &Connections,
    origin: &Origin,
    wanted: &Wanted,
) -> Result<Source> {
    let (url, title) = origin.playlist(connections).await?;
    let (url, text) = read(connections, &url).await?;
    let title = title.unwrap_or_else(|| super::title(&url));
    if !playlist::is_master(&text) {
        let track = Track::new(playlist::media(&text, &url)?, "main".into())?;
        return Ok(Source {
            title,
            tracks: vec![track],
            separate_sound: false,
            expects_video: false,
        });
    }
    let master = playlist::master(&text)?;
    let variant = match master.choose(wanted.cap) {
        Some(variant) => variant,
        // Nothing but sound, or nothing that small.
        None => master
            .best_audio_variant()
            .filter(|_| wanted.tracks != Tracks::VideoOnly && master.choose(None).is_none())
            .ok_or(PawketError::FormatUnavailable)?,
    };
    let sound = master.audio_for(variant);
    let named =
        |variant: &Variant| format!("{}p-{}", variant.height.unwrap_or(0), variant.bandwidth);
    let media = |uri: &str, name: String| {
        let place = playlist::join(&url, uri);
        async move {
            let (found, text) = read(connections, &place?).await?;
            Track::new(playlist::media(&text, &found)?, name)
        }
    };
    let expects_video = variant.height.is_some();
    let (tracks, separate_sound) = match (wanted.tracks, sound) {
        (Tracks::Both, Some(sound)) => {
            let (video, sound) = tokio::try_join!(
                media(&variant.uri, named(variant)),
                media(sound, format!("{}-sound", named(variant)))
            )?;
            // Sound follows the pictures run by run, so both need the same.
            if video.runs != sound.runs && (video.uneven || sound.uneven) {
                return Err(PawketError::Unsupported);
            }
            (vec![video, sound], true)
        }
        (Tracks::AudioOnly, Some(sound)) => {
            let name = format!("{}-sound", named(variant));
            (vec![media(sound, name).await?], false)
        }
        // A variant with only sound saves fetching pictures to throw away.
        (Tracks::AudioOnly, None) => {
            let variant = master.best_audio_variant().unwrap_or(variant);
            (vec![media(&variant.uri, named(variant)).await?], false)
        }
        _ => (vec![media(&variant.uri, named(variant)).await?], false),
    };
    Ok(Source {
        title,
        tracks,
        separate_sound,
        expects_video: expects_video && wanted.tracks != Tracks::AudioOnly,
    })
}

/// Where each piece is now. Sites often sign their links for minutes, so a
/// long save can outlive them; the pasted link is then read again.
pub(super) struct Links<'a> {
    connections: &'a Connections,
    origin: &'a Origin,
    wanted: &'a Wanted,
    current: RwLock<Current>,
    /// Held while the playlists are read again, so that happens once however
    /// many pieces were refused.
    renewing: tokio::sync::Mutex<()>,
}

struct Current {
    tracks: Vec<Track>,
    /// Counts renewals.
    age: u32,
}

/// What came of reading the playlists again.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Renewed {
    /// There are new links.
    Fresh,
    /// The links are the same as before.
    Same,
}

impl<'a> Links<'a> {
    pub(super) fn new(
        connections: &'a Connections,
        origin: &'a Origin,
        wanted: &'a Wanted,
        tracks: Vec<Track>,
    ) -> Self {
        Self {
            connections,
            origin,
            wanted,
            current: RwLock::new(Current { tracks, age: 0 }),
            renewing: tokio::sync::Mutex::default(),
        }
    }

    fn current(&self) -> std::sync::RwLockReadGuard<'_, Current> {
        self.current
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Where a piece is, and the age of that link.
    pub(super) fn part(&self, track: usize, piece: usize) -> (Part, u32) {
        let current = self.current();
        (current.tracks[track].parts[piece].clone(), current.age)
    }

    /// Get new links, unless there are some since `age`.
    pub(super) async fn renew(&self, age: u32) -> Result<Renewed> {
        let _alone = self.renewing.lock().await;
        if self.current().age != age {
            return Ok(Renewed::Fresh);
        }
        let source = load(self.connections, self.origin, self.wanted).await?;
        let mut current = self
            .current
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let same_shape = source.tracks.len() == current.tracks.len()
            && std::iter::zip(&source.tracks, &current.tracks).all(|(a, b)| a.same_shape(b));
        if !same_shape {
            return Err(PawketError::Network(
                "the stream changed while it was being saved".into(),
            ));
        }
        let same = std::iter::zip(&source.tracks, &current.tracks).all(|(a, b)| a.parts == b.parts);
        if same {
            return Ok(Renewed::Same);
        }
        *current = Current {
            tracks: source.tracks,
            age: age + 1,
        };
        Ok(Renewed::Fresh)
    }
}
