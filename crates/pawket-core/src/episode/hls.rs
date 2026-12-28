//! A VOD-only profile over Pawket's native HLS parser.

use super::*;
use crate::hls::{
    playlist::{self, Rendition},
    Part,
};

fn validate(text: &str) -> Result<()> {
    if !playlist::is_playlist(text) {
        return Err(Error::Unsupported);
    }
    let mut maps = 0;
    let mut resources = 0;
    for (i, line) in text.lines().map(str::trim).enumerate() {
        resources += usize::from(!line.is_empty() && !line.starts_with('#'));
        if i > MAX_SEGMENTS * 6 || resources > MAX_SEGMENTS {
            return Err(Error::Limit);
        }
        if line.starts_with("#EXT-X-MAP:") {
            maps += 1;
            if maps > 32 {
                return Err(Error::Limit);
            }
        }
        if line.starts_with("#EXT-X-SESSION-KEY")
            || line.starts_with("#EXT-X-FAXS-CM")
            || (line.starts_with("#EXT-X-KEY") && line != "#EXT-X-KEY:METHOD=NONE")
        {
            return Err(Error::Protected);
        }
        if line.starts_with("#EXT-X-SKIP")
            || line.starts_with("#EXT-X-PART:")
            || line.starts_with("#EXT-X-PRELOAD-HINT")
        {
            return Err(Error::Live);
        }
    }
    Ok(())
}

fn select<'a>(
    list: &'a [Rendition],
    group: Option<&str>,
    requested: Option<&str>,
) -> Option<&'a Rendition> {
    let group = group?;
    list.iter()
        .filter(|r| {
            r.group == group
                && requested
                    .is_none_or(|l| same_language(l, r.language.as_deref().unwrap_or("und")))
        })
        .max_by_key(|r| {
            (
                requested
                    .zip(r.language.as_deref())
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)),
                r.default,
            )
        })
}

fn piece(src: &Source, part: &Part, seconds: f64, run: usize) -> Result<Piece> {
    if part.encrypted() {
        return Err(Error::Protected);
    }
    src.check(&part.url)?;
    Ok(Piece {
        url: part.url.clone(),
        range: part.range,
        seconds,
        run,
    })
}

fn media(src: &Source, u: &Url, text: &str, role: Role, language: Option<String>) -> Result<Track> {
    validate(text)?;
    if playlist::is_master(text) {
        return Err(Error::Unsupported);
    }
    if !text.lines().any(|l| l.trim() == "#EXT-X-ENDLIST") {
        return Err(Error::Live);
    }
    let p = playlist::media(text, u)?;
    if p.segments.len() > MAX_SEGMENTS {
        return Err(Error::Limit);
    }
    let mut duration = 0.;
    let mut pieces = Vec::new();
    let mut init = None;
    let mut run = 0;
    for segment in p.segments {
        if segment.seconds <= 0. || segment.run > 128 {
            return Err(Error::Unsupported);
        }
        if segment.init != init {
            // A new initialization is lawful only on a new timeline. The
            // native HLS clock also checks the complete track descriptions.
            if !pieces.is_empty() && (segment.run == run || init.is_none()) {
                return Err(Error::Unsupported);
            }
            let i = segment.init.ok_or(Error::Unsupported)?;
            pieces.push(piece(src, &p.inits[i], 0., segment.run)?);
            init = segment.init;
        }
        run = segment.run;
        duration += segment.seconds;
        if duration > MAX_SECONDS {
            return Err(Error::Limit);
        }
        pieces.push(piece(src, &segment.part, segment.seconds, run)?)
    }
    Ok(Track {
        role,
        pieces,
        language,
    })
}

async fn child(src: &Source, uri: &str, role: Role, lang: Option<String>) -> Result<Track> {
    let u = src.join(&src.url, uri)?;
    if provider::extension(&u) != "m3u8" {
        return Err(Error::Unsupported);
    }
    let text = src.manifest(&u).await?;
    media(src, &u, &text, role, lang)
}

pub(super) async fn parse(src: &Source, q: &Request, text: &str) -> Result<Presentation> {
    validate(text)?;
    let mut p = Presentation::default();
    if !playlist::is_master(text) {
        p.streams
            .push(media(src, &src.url, text, Role::Video, None)?);
        return Ok(p);
    }
    let master = playlist::master(text)?;
    if master.variants.len() + master.audio.len() + master.subtitles.len() > 512 {
        return Err(Error::Limit);
    }
    for v in &master.variants {
        if let Some(h) = v.height {
            p.tracks.heights.push(h)
        }
        p.tracks.codecs(&v.codecs);
    }
    for r in &master.audio {
        p.tracks.audio.push(language(r.language.as_deref()))
    }
    for r in &master.subtitles {
        p.tracks.subtitles.push(language(r.language.as_deref()))
    }
    let variant = master
        .variants
        .iter()
        .filter(|v| !v.is_audio_only() && supported_video(&v.codecs) && height_allowed(v.height, q))
        .filter_map(|v| {
            let a = select(&master.audio, v.audio.as_deref(), q.audio.as_deref());
            let s = select(
                &master.subtitles,
                v.subtitles.as_deref(),
                q.subtitle.as_deref(),
            );
            if v.audio.is_some() && a.is_none()
                || q.subtitle.is_some() && s.and_then(|r| r.uri.as_ref()).is_none()
            {
                return None;
            }
            Some((v, a, s))
        })
        .max_by_key(|(v, a, _)| {
            (
                q.audio.is_some() && a.is_some(),
                v.height,
                v.codecs.contains("avc"),
                v.bandwidth,
            )
        })
        .ok_or(Error::Selection)?;
    let (v, a, s) = variant;
    p.fallback = master
        .variants
        .iter()
        .any(|other| other.height > v.height && height_allowed(other.height, q));
    p.streams.push(child(src, &v.uri, Role::Video, None).await?);
    if let Some(a) = a {
        if let Some(uri) = a.uri.as_deref() {
            p.streams
                .push(child(src, uri, Role::Audio, Some(language(a.language.as_deref()))).await?)
        }
    }
    if let Some(s) = s.filter(|_| q.subtitle.is_some()) {
        p.streams.push(
            child(
                src,
                s.uri.as_deref().ok_or(Error::Selection)?,
                Role::Subtitle,
                Some(language(s.language.as_deref())),
            )
            .await?,
        )
    }
    // Subtitle maps refer to their own clock. Never guess their offset
    // through a discontinuity or let separate sound follow the wrong run.
    let runs = p.streams[0].pieces.last().ok_or(Error::Unsupported)?.run;
    for track in &p.streams[1..] {
        if track.pieces.last().is_none_or(|piece| piece.run != runs)
            || runs != 0 && track.role == Role::Subtitle
        {
            return Err(Error::Unsupported);
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_protected_incomplete_and_foreign() {
        let src = Source::open("https://example.com/v.m3u8").unwrap();
        let check = |body: &str| {
            media(
                &src,
                &src.url,
                &format!("#EXTM3U\n{body}\n"),
                Role::Video,
                None,
            )
        };
        assert_eq!(
            check("#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXT-X-ENDLIST").unwrap_err(),
            Error::Protected
        );
        assert_eq!(check("#EXTINF:2,\nx.ts").unwrap_err(), Error::Live);
        assert_eq!(
            check("#EXTINF:2,\nhttps://foreign.com/x.ts\n#EXT-X-ENDLIST").unwrap_err(),
            Error::Blocked
        );
        let t=check("#EXTINF:2,\n#EXT-X-BYTERANGE:2@1\nx.ts\n#EXTINF:1,\n#EXT-X-BYTERANGE:4\nx.ts\n#EXT-X-ENDLIST").unwrap();
        assert_eq!(t.pieces[1].range, Some((3, 6)));
    }
}
