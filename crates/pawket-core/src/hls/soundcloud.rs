//! SoundCloud tracks. A track's public page holds, as JSON, everything
//! SoundCloud's own player starts from: the title, the streams on offer and
//! the ID that asks for one. So a save takes one request for the page and
//! one for the stream's address, with no login, and the engine does the rest.
//!
//! Tracks SoundCloud only previews without a paid account, and tracks it
//! encrypts, are refused.

use super::drm;
use crate::network::{read_limited, Connections};
use crate::{providers::host_matches, ytdlp, PawketError, Result, MAX_HTML_BYTES};
use serde::Deserialize;
use url::Url;

pub(crate) const PROVIDER: &str = "soundcloud";
const DOMAIN: &str = "soundcloud.com";
/// The page's data follows this, as a JSON array.
const DATA: &str = "window.__sc_hydration = ";
/// The answer with a stream's address holds little else.
const ANSWER_LIMIT: u64 = 64 * 1024;
/// First parts of a path that aren't someone's name.
const SITE_PAGES: [&str; 14] = [
    "discover",
    "search",
    "stream",
    "you",
    "upload",
    "charts",
    "stations",
    "pages",
    "settings",
    "messages",
    "tags",
    "terms-of-use",
    "jobs",
    "feed",
];
/// Second parts that list tracks instead of naming one.
const LISTS: [&str; 10] = [
    "tracks",
    "albums",
    "sets",
    "reposts",
    "likes",
    "followers",
    "following",
    "popular-tracks",
    "toptracks",
    "comments",
];
const PREVIEW: &str = "SoundCloud plays only a preview of this track without a paid account, \
     so Pawket can’t save it.";

/// Whether a link names one track: `soundcloud.com/<name>/<track>`, and a
/// third part when it was shared by a private link.
pub(super) fn is_track(url: &Url) -> bool {
    let own = url
        .host_str()
        .is_some_and(|host| [DOMAIN, "www.soundcloud.com", "m.soundcloud.com"].contains(&host));
    let parts: Vec<&str> = url
        .path_segments()
        .map(|parts| parts.filter(|part| !part.is_empty()).collect())
        .unwrap_or_default();
    own && match parts[..] {
        [name, track] => !SITE_PAGES.contains(&name) && !LISTS.contains(&track),
        [name, track, secret] => {
            !SITE_PAGES.contains(&name) && !LISTS.contains(&track) && secret.starts_with("s-")
        }
        _ => false,
    }
}

/// What a track's page says about it.
#[derive(Debug)]
pub(super) struct Page {
    pub title: String,
    pub duration_ms: Option<u64>,
    pub artwork: Option<String>,
    /// AAC at this many kbps, or MP3.
    kbps: u32,
    is_mp3: bool,
    /// Where to ask for the stream's address.
    ask: Url,
}

#[derive(Deserialize)]
struct Hydrated {
    hydratable: String,
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Deserialize)]
struct Client {
    id: String,
}

#[derive(Deserialize)]
struct Track {
    title: String,
    #[serde(default)]
    duration: Option<u64>,
    #[serde(default)]
    artwork_url: Option<String>,
    #[serde(default)]
    track_authorization: Option<String>,
    #[serde(default)]
    media: Media,
}

#[derive(Default, Deserialize)]
struct Media {
    #[serde(default)]
    transcodings: Vec<Transcoding>,
}

#[derive(Deserialize)]
struct Transcoding {
    url: String,
    #[serde(default)]
    preset: String,
    /// Only the first seconds, for people without a paid account.
    #[serde(default)]
    snipped: bool,
    #[serde(default)]
    quality: Option<String>,
    format: Format,
}

#[derive(Deserialize)]
struct Format {
    protocol: String,
    #[serde(default)]
    mime_type: String,
}

impl Transcoding {
    /// AAC before MP3, then the higher rate. None for what the engine can't
    /// read, or SoundCloud doesn't give everyone.
    fn rank(&self) -> Option<(bool, u32)> {
        let is_mp3 = self.format.mime_type.starts_with("audio/mpeg") && !self.is_list();
        let is_aac = self.format.mime_type.contains("mp4a");
        let open =
            self.format.protocol == "hls" && !self.snipped && self.quality.as_deref() != Some("hq");
        // "aac_160k"
        let kbps = self.preset.rsplit('_').next()?.trim_end_matches('k');
        (open && (is_aac || is_mp3)).then(|| (is_aac, kbps.parse().unwrap_or(0)))
    }

    fn is_list(&self) -> bool {
        self.format.mime_type.contains("mpegurl")
    }
}

fn parse(html: &str) -> Result<Page> {
    // A page that isn't a track's, or one in a shape not known here.
    let (_, data) = html.split_once(DATA).ok_or(PawketError::NotMedia)?;
    let all = serde_json::Deserializer::from_str(data)
        .into_iter::<Vec<Hydrated>>()
        .next()
        .and_then(|all| all.ok())
        .ok_or(PawketError::NotMedia)?;
    let find = |name: &str| all.iter().find(|one| one.hydratable == name);
    let sound = find("sound").ok_or(PawketError::NotMedia)?;
    let track = Track::deserialize(&sound.data).map_err(|_| PawketError::NotMedia)?;
    let streams = &track.media.transcodings;
    let best = streams
        .iter()
        .filter_map(|stream| Some((stream.rank()?, stream)))
        .max_by_key(|(rank, _)| *rank);
    let Some(((is_aac, kbps), stream)) = best else {
        let any = |test: fn(&Transcoding) -> bool| streams.iter().any(test);
        return Err(if any(|stream| stream.snipped) {
            PawketError::SourceUnavailable(PREVIEW.into())
        } else if any(|stream| stream.format.protocol.contains("encrypted")) {
            drm()
        } else {
            PawketError::Unsupported
        });
    };
    let client = find("apiClient")
        .and_then(|one| Client::deserialize(&one.data).ok())
        .ok_or(PawketError::Unsupported)?;
    let mut ask = Url::parse(&stream.url).map_err(|_| PawketError::Unsupported)?;
    // The page says where to ask; the ID and token are only for SoundCloud.
    if !cfg!(test)
        && !ask
            .host_str()
            .is_some_and(|host| host_matches(host, DOMAIN))
    {
        return Err(PawketError::Unsupported);
    }
    ask.query_pairs_mut().append_pair("client_id", &client.id);
    if let Some(token) = &track.track_authorization {
        ask.query_pairs_mut()
            .append_pair("track_authorization", token);
    }
    Ok(Page {
        title: track.title,
        duration_ms: track.duration,
        // "large" is 100 pixels wide.
        artwork: track
            .artwork_url
            .map(|url| url.replace("-large.", "-t500x500.")),
        kbps,
        is_mp3: !is_aac,
        ask,
    })
}

/// Read a track's page.
pub(super) async fn read(connections: &Connections, link: &Url) -> Result<Page> {
    let mut link = link.clone();
    // How the link was shared, which the page doesn't need.
    link.set_query(None);
    link.set_fragment(None);
    let fetched = connections.fetch(link, |_| true).await?;
    let html = read_limited(fetched.response, MAX_HTML_BYTES).await?;
    parse(&String::from_utf8_lossy(&html))
}

impl Page {
    /// Ask for the stream's playlist. Its links work for a while only, and
    /// so does this page's token: read the page again for fresh ones.
    pub(super) async fn playlist(&self, connections: &Connections) -> Result<Url> {
        #[derive(Deserialize)]
        struct Answer {
            url: String,
        }
        let fetched = connections.fetch(self.ask.clone(), |_| true).await?;
        let body = read_limited(fetched.response, ANSWER_LIMIT).await?;
        let answer: Answer = serde_json::from_slice(&body).map_err(|_| PawketError::Unsupported)?;
        Url::parse(&answer.url).map_err(|_| PawketError::Unsupported)
    }

    pub(super) fn track(&self) -> ytdlp::Track {
        ytdlp::Track {
            audio_only: true,
            has_audio: Some(true),
            extension: Some(if self.is_mp3 { "mp3" } else { "m4a" }.into()),
            audio_rate: f64::from(self.kbps),
            ..Default::default()
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    /// A track's page, cut down to what is read from it.
    pub(crate) fn page(transcodings: serde_json::Value) -> String {
        let data = json!([
            {"hydratable": "anonymousId", "data": "1-2-3"},
            {"hydratable": "apiClient", "data": {"id": "client", "isExpiring": true}},
            {"hydratable": "sound", "data": {
                "id": 293, "kind": "track", "title": "Flickermood; \"live\"",
                "duration": 6000, "policy": "ALLOW", "track_authorization": "a.b-c",
                "artwork_url": "https://i1.sndcdn.com/artworks-000-large.jpg",
                "media": {"transcodings": transcodings}}},
        ]);
        format!("<html><script>window.__sc_hydration = {data};</script><p>[</p></html>")
    }

    pub(crate) fn stream(preset: &str, protocol: &str, mime: &str, url: &str) -> serde_json::Value {
        json!({"url": url, "preset": preset, "duration": 6000, "snipped": false,
               "quality": "sq", "format": {"protocol": protocol, "mime_type": mime}})
    }

    const AAC: &str = "audio/mp4; codecs=\"mp4a.40.2\"";
    const ASK: &str = "https://api-v2.soundcloud.com/media/1/stream/hls";

    #[test]
    fn a_track_link_is_told_from_the_rest_of_the_site() {
        for (link, expected) in [
            (
                "https://soundcloud.com/nasa/searching-for-impact-flashes",
                true,
            ),
            (
                "https://m.soundcloud.com/forss/flickermood?si=1&utm_source=x",
                true,
            ),
            ("https://www.soundcloud.com/a/b/s-AbC123", true),
            ("https://soundcloud.com/nasa", false),
            ("https://soundcloud.com/nasa/tracks", false),
            ("https://soundcloud.com/nasa/sets/earth", false),
            ("https://soundcloud.com/a/b/recommended", false),
            ("https://soundcloud.com/discover/sets", false),
            ("https://soundcloud.com/you/library", false),
            ("https://notsoundcloud.com/a/b", false),
            ("https://soundcloud.com.evil.example/a/b", false),
        ] {
            assert_eq!(is_track(&Url::parse(link).unwrap()), expected, "{link}");
        }
    }

    #[test]
    fn the_best_open_stream_is_chosen_and_asked_for() {
        let mut paid = stream("aac_256k", "hls", AAC, ASK);
        paid["quality"] = "hq".into();
        let best = "https://api-v2.soundcloud.com/media/best/stream/hls";
        let page = parse(&page(json!([
            paid,
            stream("mp3_1_0", "hls", "audio/mpeg", ASK),
            stream("mp3_1_0", "progressive", "audio/mpeg", ASK),
            stream("aac_96k", "hls", AAC, ASK),
            stream("aac_160k", "hls", AAC, best),
            stream("aac_160k", "ctr-encrypted-hls", AAC, ASK),
            stream("opus_0_0", "hls", "audio/ogg; codecs=\"opus\"", ASK),
            stream("abr_sq", "hls", "audio/mpegurl", ASK),
        ])))
        .unwrap();
        assert_eq!(page.title, "Flickermood; \"live\"");
        assert_eq!((page.kbps, page.is_mp3), (160, false));
        assert_eq!(page.duration_ms, Some(6000));
        assert_eq!(
            page.ask.as_str(),
            format!("{best}?client_id=client&track_authorization=a.b-c")
        );
        assert_eq!(
            page.artwork.as_deref(),
            Some("https://i1.sndcdn.com/artworks-000-t500x500.jpg")
        );
    }

    #[test]
    fn previews_and_encrypted_tracks_are_refused() {
        let mut snipped = stream("aac_160k", "hls", AAC, ASK);
        snipped["snipped"] = true.into();
        let refused = parse(&page(json!([snipped]))).unwrap_err();
        assert!(refused.to_string().contains("only a preview"));
        assert!(!super::super::falls_back(&refused));

        let encrypted = stream("aac_160k", "cbc-encrypted-hls", AAC, ASK);
        let refused = parse(&page(json!([encrypted]))).unwrap_err();
        assert!(refused.to_string().contains("DRM"));
        assert!(!super::super::falls_back(&refused));
    }

    #[test]
    fn a_page_without_a_track_is_left_to_yt_dlp() {
        for html in [
            "<html>nothing</html>".to_string(),
            "window.__sc_hydration = [{\"hydratable\":\"user\",\"data\":{}}];".into(),
            "window.__sc_hydration = [{\"hydra".into(),
            page(json!([])),
            page(json!([stream("mp3_1_0", "progressive", "audio/mpeg", ASK)])),
        ] {
            assert!(super::super::falls_back(&parse(&html).unwrap_err()));
        }
    }
}
