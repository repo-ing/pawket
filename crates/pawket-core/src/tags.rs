//! Title, artist and album for a saved song, so music apps show more than a
//! file name. The words come from the site, through yt-dlp; everything else a
//! file might carry is still left out.

use serde::Deserialize;

/// What yt-dlp writes down about a video as it saves it. The path that
/// follows it on the command line is a template too: see [`template_path`].
pub(crate) const TEMPLATE: &str =
    "after_move:%(.{title,track,artist,creator,uploader,channel,album})j";
/// Longest tag kept, in characters.
const MAX_CHARS: usize = 300;
/// Largest details file read.
pub(crate) const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tags {
    pub(crate) title: Option<String>,
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Details {
    title: Option<String>,
    track: Option<String>,
    artist: Option<String>,
    creator: Option<String>,
    uploader: Option<String>,
    channel: Option<String>,
    album: Option<String>,
}

impl Tags {
    /// Tags from yt-dlp's details. Unreadable details mean no tags: a song
    /// without them is better than no song.
    pub(crate) fn from_details(json: &str) -> Self {
        let details: Details = json
            .lines()
            .next()
            .and_then(|line| serde_json::from_str(line).ok())
            .unwrap_or_default();
        let person = [
            details.artist,
            details.creator,
            details.uploader,
            details.channel,
        ];
        Self {
            title: [details.track, details.title].into_iter().find_map(clean),
            // YouTube calls a musician's own uploads "Name - Topic".
            artist: person.into_iter().find_map(clean).map(|name| {
                name.strip_suffix(" - Topic")
                    .map(str::to_owned)
                    .unwrap_or(name)
            }),
            album: clean(details.album),
        }
    }

    /// FFmpeg's arguments for these tags.
    pub(crate) fn arguments(&self) -> Vec<String> {
        [
            ("title", &self.title),
            ("artist", &self.artist),
            ("album", &self.album),
        ]
        .into_iter()
        .filter_map(|(key, value)| value.as_ref().map(|value| format!("{key}={value}")))
        .flat_map(|tag| ["-metadata".to_owned(), tag])
        .collect()
    }
}

fn clean(value: Option<String>) -> Option<String> {
    let text: String = value?
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_CHARS)
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty() && text != "NA").then_some(text)
}

/// `path` as yt-dlp's `--print-to-file` takes it, where `%` starts a field.
pub(crate) fn template_path(path: &str) -> String {
    path.replace('%', "%%")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_songs_own_names_win_over_the_videos() {
        let tags = Tags::from_details(
            r#"{"title":"Artist - Song (Official Video)","track":"Song","artist":"Artist","uploader":"ArtistVEVO","album":"Record"}"#,
        );
        assert_eq!(tags.title.as_deref(), Some("Song"));
        assert_eq!(tags.artist.as_deref(), Some("Artist"));
        assert_eq!(
            tags.arguments(),
            [
                "-metadata",
                "title=Song",
                "-metadata",
                "artist=Artist",
                "-metadata",
                "album=Record"
            ]
        );
    }

    #[test]
    fn the_uploader_stands_in_for_a_missing_artist() {
        let tags = Tags::from_details(
            r#"{"title":"Snowy\nNights\u0000","track":null,"artist":"","uploader":"Medusa KB - Topic"}"#,
        );
        assert_eq!(tags.title.as_deref(), Some("Snowy Nights"));
        assert_eq!(tags.artist.as_deref(), Some("Medusa KB"));
        assert_eq!(tags.album, None);
    }

    #[test]
    fn unreadable_details_mean_no_tags() {
        for text in ["", "NA", "{", r#"{"title":7}"#] {
            assert_eq!(Tags::from_details(text), Tags::default(), "{text}");
            assert!(Tags::from_details(text).arguments().is_empty());
        }
    }

    #[test]
    fn a_percent_in_the_path_is_not_a_field() {
        assert_eq!(template_path("/a/100%/b"), "/a/100%%/b");
    }
}
