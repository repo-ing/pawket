//! Reading a plain sentence such as "save this playlist example.com/list to
//! my ipod music folder": which link, which folder, and music or video. Pure
//! rules, tested natively. Only for words the person typed or pasted into
//! the link box, never for links that arrive from another page or app.

use crate::{
    intake,
    picker::{AudioKind, Mode, Selection},
};

/// What a sentence asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub link: String,
    /// The folder inside the Pawket folder; empty for the Pawket folder
    /// itself, `None` when the sentence doesn't say.
    pub folder: Option<String>,
    pub kind: Option<Kind>,
    /// The sentence says both "save" and where, so nothing is left to ask.
    pub go: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio(AudioKind),
    /// The height, when the sentence names one.
    Video(Option<u32>),
}

impl Kind {
    /// The person's earlier picks, changed to what they asked for now.
    pub fn applied_to(self, selection: &Selection) -> Selection {
        let next = selection.clone();
        match self {
            Kind::Audio(audio) => Selection {
                mode: Mode::Audio,
                audio,
                ..next
            },
            Kind::Video(height) => Selection {
                mode: Mode::Video,
                tuned: next.tuned || height.is_some(),
                height: height.or(next.height),
                ..next
            },
        }
    }
}

/// Longest text read as a sentence.
const MAX_CHARS: usize = 4_096;
/// A folder's name has no more words than this; longer is prose.
const MAX_FOLDER_WORDS: usize = 8;

const VERBS: &[&str] = &[
    "save", "download", "get", "grab", "put", "add", "store", "keep", "rip", "send",
];
/// Words people start with before the verb.
const OPENERS: &[&str] = &[
    "please", "pls", "plz", "can", "could", "would", "you", "hey", "hi", "yo", "ok", "okay",
    "pawket", "just", "now", "and",
];
const PLACES: &[&str] = &["to", "into", "in", "inside", "under"];
/// Words before a folder's name that aren't part of it.
const FILLERS: &[&str] = &["my", "the", "a", "an", "new", "our", "this", "that", "your"];
/// Words that end a folder's name.
const ENDERS: &[&str] = &["please", "pls", "plz", "thanks", "thx", "as", "lol"];
/// "Save it to my computer" names a device, not a folder.
const DEVICES: &[&str] = &[
    "computer",
    "phone",
    "iphone",
    "laptop",
    "mac",
    "macbook",
    "pc",
    "desktop",
    "downloads",
    "me",
    "it",
    "here",
    "there",
    "disk",
    "drive",
    "files",
];
const MUSIC: &[&str] = &[
    "music", "song", "songs", "audio", "sound", "ipod", "album", "albums", "track", "tracks",
    "tune", "tunes", "beat", "beats", "podcast", "podcasts", "mixtape",
];
const VIDEO: &[&str] = &[
    "video", "videos", "movie", "movies", "clip", "clips", "film", "films",
];
/// Music unless the sentence says video: a guess of 60 songs is small and
/// quick to undo, a guess of 60 videos fills a disk.
const LISTS: &[&str] = &["playlist", "playlists"];

/// Read what was typed. `None` when there is no link in it.
pub fn read(text: &str) -> Option<Ask> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_CHARS {
        return None;
    }
    // A whole address on its own is used as it is, odd characters included.
    let lower = text.to_ascii_lowercase();
    if !text.contains(char::is_whitespace)
        && (lower.starts_with("https://") || lower.starts_with("http://"))
        && text.len() > lower.find("://").unwrap_or(0) + 3
    {
        return Some(Ask {
            link: text.to_owned(),
            folder: None,
            kind: None,
            go: false,
        });
    }
    let (link, before, after) = split_at_link(text)?;
    let (before, after) = (words(before), words(after));
    let place = explicit_folder(&after).or_else(|| explicit_folder(&before));
    let is_explicit = place.is_some();
    let folder = place
        .or_else(|| hinted_folder(&after))
        .or_else(|| hinted_folder(&before));
    let mut said: Vec<String> = before.iter().chain(&after).map(|word| word.key()).collect();
    said.retain(|word| !word.is_empty());
    let starts_with_verb = said
        .iter()
        .find(|word| !OPENERS.contains(&word.as_str()))
        .is_some_and(|word| VERBS.contains(&word.as_str()));
    Some(Ask {
        link,
        folder,
        kind: kind_in(&said),
        go: starts_with_verb && is_explicit,
    })
}

/// The link and the text on either side of it.
fn split_at_link(text: &str) -> Option<(String, &str, &str)> {
    if let Some(link) = intake::link_in(text) {
        let at = text.find(&link)?;
        return Some((link.clone(), &text[..at], &text[at + link.len()..]));
    }
    let only_word = text.split_whitespace().count() == 1;
    text.split_whitespace().find_map(|word| {
        let bare = word
            .trim_start_matches(['(', '<', '"', '\'', '“', '‘', '['])
            .trim_end_matches([
                '.', ',', ';', ':', '!', '?', ')', '>', '"', '\'', '”', '’', ']',
            ]);
        if !is_address(bare, only_word) {
            return None;
        }
        let at = bare.as_ptr() as usize - text.as_ptr() as usize;
        Some((
            format!("https://{bare}"),
            &text[..at],
            &text[at + bare.len()..],
        ))
    })
}

/// A web address without its `https://`. Among other words it needs `www.`
/// or a path, so "song.wav" or "e.g." isn't taken for a site.
fn is_address(word: &str, only_word: bool) -> bool {
    let host_end = word.find(['/', '?', '#']).unwrap_or(word.len());
    let host = &word[..host_end];
    let starts_www = host
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("www."));
    if !(only_word || starts_www || word[host_end..].starts_with('/')) {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let named = labels.len() >= if starts_www { 3 } else { 2 };
    let plain = labels.iter().all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    });
    let ending = labels.last().copied().unwrap_or_default();
    named && plain && ending.len() >= 2 && ending.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// One word, and whether quotes start or end at it.
struct Word<'a> {
    text: &'a str,
    opens: bool,
    closes: bool,
}

impl Word<'_> {
    /// The word as rules compare it: lowercase, without punctuation.
    fn key(&self) -> String {
        self.text
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    }

    fn ends_sentence(&self) -> bool {
        self.text.ends_with(['.', ',', ';', '!', '?', ':'])
    }
}

const QUOTES: &[char] = &['"', '“', '”', '‘', '’', '\''];

fn words(text: &str) -> Vec<Word<'_>> {
    text.split_whitespace()
        .map(|word| {
            let core = word.trim_end_matches(['.', ',', ';', '!', '?', ':']);
            Word {
                text: word,
                opens: core.starts_with(QUOTES),
                closes: core.chars().count() > 1 && core.ends_with(QUOTES),
            }
        })
        .collect()
}

fn keys(words: &[Word<'_>]) -> Vec<String> {
    words.iter().map(Word::key).collect()
}

/// A folder the sentence names as one: "to my gym folder", "folder called
/// Road Trip", "to gym in pawket", `to "Gym"`.
fn explicit_folder(words: &[Word<'_>]) -> Option<String> {
    let keys = keys(words);
    let is =
        |index: usize, set: &[&str]| keys.get(index).is_some_and(|k| set.contains(&k.as_str()));
    let folder_word = |index: usize| is(index, &["folder", "folders", "directory"]);

    // "folder called X", "folder named X"
    if let Some(at) = (0..keys.len()).find(|&i| folder_word(i) && is(i + 1, &["called", "named"])) {
        return named(words, &keys, at + 2);
    }
    // "to my X folder". The last "to my" wins over an earlier bare "to", so
    // "to listen to in my gym folder" means gym.
    if let Some(end) = (0..keys.len()).find(|&i| folder_word(i)) {
        let starts = || (0..end).filter(|&i| is(i, PLACES) && !is_format(&keys[i + 1]));
        let start = starts()
            .rfind(|&i| is(i + 1, FILLERS))
            .or_else(|| starts().next());
        if let Some(start) = start {
            let from = skip_fillers(&keys, start + 1);
            if from < end {
                return clean(&words[from..end], &keys[from..end]);
            }
            // "to folder X", "in the folder X"
            if end + 1 < keys.len() && !is(end + 1, PLACES) {
                return named(words, &keys, end + 1);
            }
        }
    }
    // "to X in pawket"
    if let Some(end) = (1..keys.len())
        .rev()
        .find(|&i| keys[i] == "pawket" && is(i - 1, &["in", "on", "inside"]))
    {
        let start = (0..end - 1).find(|&i| is(i, PLACES) && !is_format(&keys[i + 1]));
        if let Some(start) = start {
            let from = skip_fillers(&keys, start + 1);
            if from < end - 1 && !is_device(&keys[from..end - 1]) {
                return clean(&words[from..end - 1], &keys[from..end - 1]);
            }
        }
    }
    // `to "X"`
    let quoted = (1..words.len()).find(|&i| words[i].opens && is(i - 1, PLACES))?;
    let last = (quoted..words.len()).find(|&i| words[i].closes)?;
    clean(&words[quoted..=last], &keys[quoted..=last])
}

/// "to gym" at the end of a sentence: likely a folder, so it is offered in
/// the folder box and nothing starts by itself.
fn hinted_folder(words: &[Word<'_>]) -> Option<String> {
    let keys = keys(words);
    let start = (0..keys.len().saturating_sub(1))
        .find(|&i| matches!(keys[i].as_str(), "to" | "into") && !is_format(&keys[i + 1]))?;
    let from = skip_fillers(&keys, start + 1);
    let end = name_end(words, &keys, from);
    if from >= end || is_device(&keys[from..end]) {
        return None;
    }
    clean(&words[from..end], &keys[from..end])
}

/// The name that starts at `from` and runs to the end of the sentence.
fn named(words: &[Word<'_>], keys: &[String], from: usize) -> Option<String> {
    if words.get(from)?.opens {
        if let Some(last) = (from..words.len()).find(|&i| words[i].closes) {
            return clean(&words[from..=last], &keys[from..=last]);
        }
    }
    let end = name_end(words, keys, from);
    clean(&words[from..end], &keys[from..end])
}

fn name_end(words: &[Word<'_>], keys: &[String], from: usize) -> usize {
    for index in from..words.len() {
        let in_pawket = matches!(keys[index].as_str(), "in" | "on")
            && keys.get(index + 1).is_some_and(|key| key == "pawket");
        let for_me = keys[index] == "for" && keys.get(index + 1).is_some_and(|key| key == "me");
        if in_pawket || for_me || (index > from && ENDERS.contains(&keys[index].as_str())) {
            return index;
        }
        if words[index].ends_sentence() {
            return index + 1;
        }
    }
    words.len()
}

fn skip_fillers(keys: &[String], from: usize) -> usize {
    (from..keys.len())
        .find(|&i| !FILLERS.contains(&keys[i].as_str()))
        .unwrap_or(keys.len())
}

fn is_device(keys: &[String]) -> bool {
    keys.len() == 1 && DEVICES.contains(&keys[0].as_str())
}

/// The name as written, without quotes and punctuation around it. The Pawket
/// folder itself is an empty name.
fn clean(words: &[Word<'_>], keys: &[String]) -> Option<String> {
    if words.is_empty() || words.len() > MAX_FOLDER_WORDS {
        return None;
    }
    if keys.len() == 1 && keys[0] == "pawket" {
        return Some(String::new());
    }
    let name = words
        .iter()
        .map(|word| word.text)
        .collect::<Vec<_>>()
        .join(" ");
    let name = name.trim_matches(|c: char| {
        c.is_whitespace() || QUOTES.contains(&c) || matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
    });
    name.chars()
        .any(char::is_alphanumeric)
        .then(|| name.to_owned())
}

/// Words that say what kind of file, which are never a folder's first word.
fn is_format(word: &str) -> bool {
    audio_format(word).is_some() || video_height(word).is_some() || word == "mp4"
}

fn audio_format(word: &str) -> Option<AudioKind> {
    match word {
        "mp3" | "mp3s" => Some(AudioKind::Mp3),
        "wav" => Some(AudioKind::Wav),
        "flac" => Some(AudioKind::Flac),
        "opus" => Some(AudioKind::Opus),
        _ => None,
    }
}

fn video_height(word: &str) -> Option<u32> {
    match word {
        "8k" => return Some(4320),
        "4k" => return Some(2160),
        _ => {}
    }
    let height = word.strip_suffix('p')?.parse().ok()?;
    (144..=4320).contains(&height).then_some(height)
}

/// Music or video. A named format decides; otherwise music words win over
/// "this video", since songs on YouTube are videos too.
fn kind_in(words: &[String]) -> Option<Kind> {
    let has = |set: &[&str]| words.iter().any(|word| set.contains(&word.as_str()));
    if let Some(audio) = words.iter().find_map(|word| audio_format(word)) {
        return Some(Kind::Audio(audio));
    }
    if let Some(height) = words.iter().find_map(|word| video_height(word)) {
        return Some(Kind::Video(Some(height)));
    }
    let music_video = words
        .windows(2)
        .any(|pair| pair[0] == "music" && matches!(pair[1].as_str(), "video" | "videos"));
    if music_video || has(&["mp4"]) {
        return Some(Kind::Video(None));
    }
    if has(MUSIC) {
        return Some(Kind::Audio(AudioKind::Mp3));
    }
    if has(VIDEO) {
        return Some(Kind::Video(None));
    }
    has(LISTS).then_some(Kind::Audio(AudioKind::Mp3))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "https://www.youtube.com/playlist?list=PL1";
    const MP3: Option<Kind> = Some(Kind::Audio(AudioKind::Mp3));

    fn folder(text: &str) -> Option<String> {
        read(text).and_then(|ask| ask.folder)
    }

    #[test]
    fn a_whole_sentence_says_everything() {
        let ask =
            read("save this playlist www.yyyyyyyyyssdbdbd.xyz but to ipod music folder in pawket")
                .unwrap();
        assert_eq!(
            ask,
            Ask {
                link: "https://www.yyyyyyyyyssdbdbd.xyz".into(),
                folder: Some("ipod music".into()),
                kind: MP3,
                go: true,
            }
        );
    }

    #[test]
    fn a_link_alone_asks_for_nothing_else() {
        for (text, link) in [
            (LIST, LIST),
            ("youtube.com/watch?v=a", "https://youtube.com/watch?v=a"),
            ("  example.com ", "https://example.com"),
            ("www.example.com.", "https://www.example.com"),
            (
                "https://a.com/clip[1]<2>.mp4",
                "https://a.com/clip[1]<2>.mp4",
            ),
        ] {
            let ask = read(text).unwrap();
            assert_eq!(ask.link, link);
            assert_eq!(
                (ask.folder, ask.kind, ask.go),
                (None, None, false),
                "{text}"
            );
        }
    }

    #[test]
    fn text_without_a_link_is_not_an_ask() {
        for text in [
            "",
            "save this to my gym folder",
            "song.wav please",
            "e.g. this",
            "me@example.com",
            "1.5/2",
            "javascript:alert(1)",
            "ftp://example.com/a",
            "www.",
            "www.example",
            "https://",
            "a..com/x",
            "1080p.mp4",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn folders_are_found_however_they_are_said() {
        for (text, name) in [
            ("save LINK to my Gym folder", "Gym"),
            ("put this in the road trip folder: LINK", "road trip"),
            (
                "download LINK into a new folder called Late Night Drives",
                "Late Night Drives",
            ),
            (
                "save LINK in a folder named \"Rock and Roll\" please",
                "Rock and Roll",
            ),
            ("get LINK to folder workouts", "workouts"),
            ("add LINK to gym in pawket", "gym"),
            ("save LINK to “Mum’s songs”", "Mum’s songs"),
            ("save LINK as mp3 to my gym folder", "gym"),
            ("save LINK to mp3 in my gym folder", "gym"),
            ("save LINK to listen to in my gym folder", "gym"),
            ("save LINK to my songs to learn folder", "songs to learn"),
            ("Please can you save LINK to the música folder?", "música"),
            ("save LINK to my pawket folder", ""),
        ] {
            let ask = read(&text.replace("LINK", LIST)).unwrap();
            assert_eq!(ask.folder.as_deref(), Some(name), "{text}");
            assert_eq!(ask.link, LIST, "{text}");
            assert!(ask.go, "{text}");
        }
    }

    #[test]
    fn a_likely_folder_is_offered_but_nothing_starts() {
        for (text, name) in [
            ("save LINK to gym", Some("gym")),
            ("LINK to ipod music please", Some("ipod music")),
            ("LINK to my gym folder", Some("gym")),
            ("save LINK", None),
            ("save LINK to my computer", None),
            ("save LINK to mp3", None),
            ("I was listening to this LINK", None),
        ] {
            let ask = read(&text.replace("LINK", LIST)).unwrap();
            assert_eq!(ask.folder.as_deref(), name, "{text}");
            assert!(!ask.go, "{text}");
        }
    }

    #[test]
    fn long_prose_is_not_a_folder() {
        let text = format!("save {LIST} to one two three four five six seven eight nine folder");
        assert_eq!(folder(&text), None);
        assert_eq!(read(&"word ".repeat(2_000)), None);
    }

    #[test]
    fn music_or_video() {
        for (text, kind) in [
            ("save LINK to my songs folder", MP3),
            ("save this video LINK to my ipod folder", MP3),
            (
                "save this music video LINK to clips folder",
                Some(Kind::Video(None)),
            ),
            ("save LINK as flac", Some(Kind::Audio(AudioKind::Flac))),
            ("save LINK in 1080p", Some(Kind::Video(Some(1080)))),
            (
                "save LINK in 4K to my movies folder",
                Some(Kind::Video(Some(2160))),
            ),
            ("save this clip LINK", Some(Kind::Video(None))),
            ("save this playlist LINK to my gym folder", MP3),
            (
                "save this video playlist LINK to my gym folder",
                Some(Kind::Video(None)),
            ),
            (
                "save this playlist LINK to my gym folder in 720p",
                Some(Kind::Video(Some(720))),
            ),
            ("save LINK to my gym folder", None),
        ] {
            assert_eq!(
                read(&text.replace("LINK", LIST)).unwrap().kind,
                kind,
                "{text}"
            );
        }
    }

    #[test]
    fn a_kind_changes_only_what_it_names() {
        let before = Selection {
            height: Some(720),
            kbps: Some(320),
            ..Selection::default()
        };
        let music = Kind::Audio(AudioKind::Mp3).applied_to(&before);
        assert_eq!((music.mode, music.kbps), (Mode::Audio, Some(320)));
        assert_eq!(Kind::Video(None).applied_to(&music).height, Some(720));
        assert_eq!(
            Kind::Video(Some(1080)).applied_to(&music).height,
            Some(1080)
        );
    }
}
