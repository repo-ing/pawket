//! The format picker's rules, independent of the DOM so they are unit tested
//! natively: which options exist, how a selection stays valid as the person
//! changes one control, and which format a selection means for each item.

use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Video,
    Audio,
    Image,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Video, Mode::Audio, Mode::Image];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Video => "video",
            Mode::Audio => "audio",
            Mode::Image => "image",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Video => "Video",
            Mode::Audio => "Audio",
            Mode::Image => "Photo",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioKind {
    Original,
    Mp3,
    Wav,
    Flac,
    Opus,
}

impl AudioKind {
    /// Display order: the most wanted first.
    pub const ALL: [AudioKind; 5] = [
        AudioKind::Mp3,
        AudioKind::Original,
        AudioKind::Wav,
        AudioKind::Flac,
        AudioKind::Opus,
    ];

    pub fn key(self) -> &'static str {
        match self {
            AudioKind::Original => "original",
            AudioKind::Mp3 => "mp3",
            AudioKind::Wav => "wav",
            AudioKind::Flac => "flac",
            AudioKind::Opus => "opus",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AudioKind::Original => "Original",
            AudioKind::Mp3 => "MP3",
            AudioKind::Wav => "WAV",
            AudioKind::Flac => "FLAC",
            AudioKind::Opus => "Opus",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

/// The engine's description of one format.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Choice {
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub sound: bool,
    #[serde(default)]
    pub compatible: bool,
    #[serde(default)]
    pub audio: Option<AudioKind>,
    #[serde(default)]
    pub kbps: Option<u32>,
}

/// One format as the picker sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub choice: Choice,
    pub item: Option<u32>,
    /// It is made to play everywhere by re-encoding it, which takes a while.
    pub slow: bool,
}

/// What the person has picked. Kept across links, so someone who wants
/// MP3s keeps getting MP3s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub mode: Mode,
    /// The person chose how videos should be. Until then a video is saved
    /// the easy way: one that plays everywhere.
    pub tuned: bool,
    pub height: Option<u32>,
    pub sound: bool,
    pub compatible: bool,
    pub audio: AudioKind,
    pub kbps: Option<u32>,
}

pub const DEFAULT_KBPS: u32 = 192;

impl Default for Selection {
    fn default() -> Self {
        Self {
            mode: Mode::Video,
            tuned: false,
            height: None,
            sound: true,
            compatible: false,
            audio: AudioKind::Mp3,
            kbps: Some(DEFAULT_KBPS),
        }
    }
}

fn of_mode(entries: &[Entry], mode: Mode) -> impl Iterator<Item = &Choice> {
    entries
        .iter()
        .map(|entry| &entry.choice)
        .filter(move |choice| choice.mode == mode)
}

pub fn modes(entries: &[Entry]) -> Vec<Mode> {
    Mode::ALL
        .into_iter()
        .filter(|mode| of_mode(entries, *mode).next().is_some())
        .collect()
}

/// Video heights, best first; `None` ("Best") last.
pub fn heights(entries: &[Entry]) -> Vec<Option<u32>> {
    let mut heights: Vec<Option<u32>> = of_mode(entries, Mode::Video).map(|c| c.height).collect();
    heights.sort_unstable_by(|a, b| match (a, b) {
        (Some(a), Some(b)) => b.cmp(a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    heights.dedup();
    heights
}

pub fn audio_kinds(entries: &[Entry]) -> Vec<AudioKind> {
    AudioKind::ALL
        .into_iter()
        .filter(|kind| of_mode(entries, Mode::Audio).any(|c| c.audio == Some(*kind)))
        .collect()
}

/// MP3 bitrates, highest first.
pub fn bitrates(entries: &[Entry]) -> Vec<u32> {
    let mut rates: Vec<u32> = of_mode(entries, Mode::Audio)
        .filter(|c| c.audio == Some(AudioKind::Mp3))
        .filter_map(|c| c.kbps)
        .collect();
    rates.sort_unstable_by(|a, b| b.cmp(a));
    rates.dedup();
    rates
}

/// Distinct item numbers in listing order.
pub fn items(entries: &[Entry]) -> Vec<u32> {
    let mut items = Vec::new();
    for item in entries.iter().filter_map(|entry| entry.item) {
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items
}

fn video_at(entries: &[Entry], height: Option<u32>) -> impl Iterator<Item = &Choice> {
    of_mode(entries, Mode::Video).filter(move |c| c.height == height)
}

/// Tallest video that is re-encoded without being asked for: 4K would take
/// far too long.
const EASY_HEIGHT: u32 = 1080;
/// A ready-made video this tall is good enough not to re-encode a bigger one.
const GOOD_HEIGHT: u32 = 720;

/// The video to save for someone who only said "video": with sound, playing
/// on any device, and as sharp as that gets without a long wait.
fn easy_video(entries: &[Entry], item: Option<u32>) -> Option<usize> {
    let of_item = || {
        entries
            .iter()
            .enumerate()
            .filter(move |(_, e)| e.item == item && e.choice.mode == Mode::Video)
    };
    let has_sound = of_item().any(|(_, e)| e.choice.sound);
    // The first of the tallest, because the engine lists its best first.
    let tallest = |slow: bool| {
        of_item()
            .filter(|(_, e)| e.choice.sound == has_sound && e.choice.compatible && e.slow == slow)
            .filter(|(_, e)| !slow || e.choice.height.is_none_or(|h| h <= EASY_HEIGHT))
            .rev()
            .max_by_key(|(_, e)| e.choice.height)
    };
    let (ready, slow) = (tallest(false), tallest(true));
    let is_good = |found: &(usize, &Entry)| {
        let height = found.1.choice.height;
        height.is_none_or(|h| h >= GOOD_HEIGHT)
            || slow.is_none_or(|(_, other)| other.choice.height <= height)
    };
    ready
        .filter(is_good)
        .or(slow)
        .or_else(|| of_item().find(|(_, e)| e.choice.sound == has_sound))
        .map(|(index, _)| index)
}

/// The nearest valid selection to `wanted`: each control keeps its value
/// when some format still has it, and otherwise takes the first available.
pub fn normalize(wanted: &Selection, entries: &[Entry]) -> Selection {
    let available = modes(entries);
    let mode = if available.contains(&wanted.mode) {
        wanted.mode
    } else {
        available.first().copied().unwrap_or_default()
    };
    let mut selection = Selection {
        mode,
        ..wanted.clone()
    };
    if !wanted.tuned {
        let item = entries.iter().find(|e| e.choice.mode == Mode::Video);
        if let Some(index) = item.and_then(|first| easy_video(entries, first.item)) {
            let choice = &entries[index].choice;
            selection.height = choice.height;
            selection.sound = choice.sound;
            selection.compatible = choice.compatible;
        }
    }
    let heights = heights(entries);
    if !heights.contains(&selection.height) {
        selection.height = heights.first().copied().flatten();
    }
    let at_height: Vec<&Choice> = video_at(entries, selection.height).collect();
    if !at_height.iter().any(|c| c.sound == selection.sound) {
        selection.sound = !selection.sound;
    }
    if !at_height
        .iter()
        .any(|c| c.sound == selection.sound && c.compatible == selection.compatible)
    {
        selection.compatible = !selection.compatible;
    }
    let kinds = audio_kinds(entries);
    if !kinds.contains(&selection.audio) {
        selection.audio = kinds.first().copied().unwrap_or(AudioKind::Mp3);
    }
    let rates = bitrates(entries);
    if selection.audio == AudioKind::Mp3 && !selection.kbps.is_some_and(|k| rates.contains(&k)) {
        selection.kbps = rates
            .iter()
            .copied()
            .find(|k| *k == DEFAULT_KBPS)
            .or_else(|| rates.first().copied());
    }
    selection
}

/// True when another format at the selected height has the other sound
/// setting, so the Sound switch can change.
pub fn can_change_sound(selection: &Selection, entries: &[Entry]) -> bool {
    video_at(entries, selection.height).any(|c| c.sound != selection.sound)
}

/// True when the "Plays everywhere" switch can change at this height and
/// sound setting.
pub fn can_change_compatible(selection: &Selection, entries: &[Entry]) -> bool {
    video_at(entries, selection.height)
        .any(|c| c.sound == selection.sound && c.compatible != selection.compatible)
}

fn matches(selection: &Selection, choice: &Choice) -> bool {
    if choice.mode != selection.mode {
        return false;
    }
    match choice.mode {
        Mode::Video => {
            choice.height == selection.height
                && choice.sound == selection.sound
                && choice.compatible == selection.compatible
        }
        Mode::Audio => {
            choice.audio == Some(selection.audio)
                && (selection.audio != AudioKind::Mp3 || choice.kbps == selection.kbps)
        }
        Mode::Image => true,
    }
}

/// The index of the format `selection` means for `item` (`None` for a
/// single-item source). Items without that exact choice fall back to their
/// best format of the same kind, then to their best format of any kind.
pub fn pick(selection: &Selection, entries: &[Entry], item: Option<u32>) -> Option<usize> {
    if selection.mode == Mode::Video && !selection.tuned {
        if let Some(index) = easy_video(entries, item) {
            return Some(index);
        }
    }
    let in_item = || {
        entries
            .iter()
            .enumerate()
            .filter(move |(_, e)| e.item == item)
    };
    in_item()
        .find(|(_, e)| matches(selection, &e.choice))
        .or_else(|| in_item().find(|(_, e)| e.choice.mode == selection.mode))
        .or_else(|| in_item().next())
        .map(|(index, _)| index)
}

/// One of the big buttons under a link's title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Easy {
    pub mode: Mode,
    /// "Save video", "Save 12 songs".
    pub label: String,
}

/// The big buttons that make sense for a link. Each one saves everything
/// that is ticked; only what a link really has gets a button.
pub fn easy_saves(entries: &[Entry], checked: &[u32]) -> Vec<Easy> {
    let items = items(entries);
    let files: Vec<Option<u32>> = if items.is_empty() {
        vec![None]
    } else {
        items.iter().copied().map(Some).collect()
    };
    let has = |item: Option<u32>, mode: Mode| {
        entries
            .iter()
            .any(|e| e.item == item && e.choice.mode == mode)
    };
    let main = |item: Option<u32>| {
        [Mode::Video, Mode::Image, Mode::Audio]
            .into_iter()
            .find(|mode| has(item, *mode))
    };
    let Some(first) = main(files[0]) else {
        return Vec::new();
    };
    let count = (files.len() > 1).then(|| items.iter().filter(|i| checked.contains(i)).count());
    let label = |one: &str| match count {
        None => format!("Save {one}"),
        Some(0) => format!("Save {one}s"),
        Some(1) => format!("Save 1 {one}"),
        Some(n) => format!("Save {n} {one}s"),
    };
    let word = |mode: Mode| match mode {
        Mode::Video => "video",
        Mode::Audio => "song",
        Mode::Image => "photo",
    };
    // A post with photos and videos is one set of files.
    if files.iter().any(|item| main(*item) != Some(first)) {
        return vec![Easy {
            mode: Mode::Video,
            label: label("file"),
        }];
    }
    let mut buttons = vec![Easy {
        mode: first,
        label: label(word(first)),
    }];
    if first == Mode::Video && files.iter().all(|item| has(*item, Mode::Audio)) {
        buttons.push(Easy {
            mode: Mode::Audio,
            label: label(word(Mode::Audio)),
        });
    }
    buttons
}

/// What a big button saves: always the same, whatever was picked before.
pub fn easy_selection(mode: Mode) -> Selection {
    Selection {
        mode,
        ..Selection::default()
    }
}

/// One control the person changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Mode(Mode),
    Height(Option<u32>),
    Sound(bool),
    Compatible(bool),
    Audio(AudioKind),
    Kbps(u32),
    Item { item: u32, on: bool },
    AllItems(bool),
}

/// Control names used in the DOM. Values come from `Mode::key`,
/// `AudioKind::key`, heights (or "best") and bitrates.
pub const MODE: &str = "pk-mode";
pub const HEIGHT: &str = "pk-height";
pub const SOUND: &str = "pk-sound";
pub const COMPATIBLE: &str = "pk-compatible";
pub const AUDIO: &str = "pk-audio";
pub const KBPS: &str = "pk-kbps";
pub const ITEM: &str = "pk-item";
pub const ALL_ITEMS: &str = "pk-all";

pub fn height_value(height: Option<u32>) -> String {
    height.map_or_else(|| "best".into(), |h| h.to_string())
}

/// Read a change event from a control's name, value and checked state.
pub fn parse_change(name: &str, value: &str, checked: bool) -> Option<Change> {
    match name {
        MODE => Mode::from_key(value).map(Change::Mode),
        HEIGHT if value == "best" => Some(Change::Height(None)),
        HEIGHT => value.parse().ok().map(|h| Change::Height(Some(h))),
        SOUND => Some(Change::Sound(checked)),
        COMPATIBLE => Some(Change::Compatible(checked)),
        AUDIO => AudioKind::from_key(value).map(Change::Audio),
        KBPS => value.parse().ok().map(Change::Kbps),
        ITEM => value
            .parse()
            .ok()
            .map(|item| Change::Item { item, on: checked }),
        ALL_ITEMS => Some(Change::AllItems(checked)),
        _ => None,
    }
}

/// The selection a change starts from: what the controls show, except that
/// "plays everywhere" counts only when the person asked for it. At 1080p it
/// comes for free; at 4K it means a long wait.
pub fn shown(selection: &Selection, entries: &[Entry]) -> Selection {
    Selection {
        compatible: selection.tuned && selection.compatible,
        ..normalize(selection, entries)
    }
}

/// Apply a change to the current selection and checked items.
pub fn apply(
    selection: &Selection,
    checked: &[u32],
    all_items: &[u32],
    change: Change,
) -> (Selection, Vec<u32>) {
    let mut next = selection.clone();
    next.tuned |= matches!(
        change,
        Change::Height(_) | Change::Sound(_) | Change::Compatible(_)
    );
    let selection = match change {
        Change::Mode(mode) => Selection { mode, ..next },
        Change::Height(height) => Selection { height, ..next },
        Change::Sound(sound) => Selection { sound, ..next },
        Change::Compatible(compatible) => Selection { compatible, ..next },
        Change::Audio(audio) => Selection { audio, ..next },
        Change::Kbps(kbps) => Selection {
            kbps: Some(kbps),
            ..next
        },
        Change::Item { .. } | Change::AllItems(_) => next,
    };
    let checked = match change {
        Change::Item { item, on: true } => all_items
            .iter()
            .copied()
            .filter(|i| *i == item || checked.contains(i))
            .collect(),
        Change::Item { item, on: false } => {
            checked.iter().copied().filter(|i| *i != item).collect()
        }
        Change::AllItems(true) => all_items.to_vec(),
        Change::AllItems(false) => Vec::new(),
        _ => checked.to_vec(),
    };
    (selection, checked)
}

/// "4K", "1440p", or "Best" when the height isn't known.
pub fn height_label(height: Option<u32>) -> String {
    match height {
        Some(h) if h >= 4320 => "8K".into(),
        Some(h) if h >= 2160 => "4K".into(),
        Some(h) => format!("{h}p"),
        None => "Best".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(height: Option<u32>, sound: bool, compatible: bool) -> Entry {
        Entry {
            choice: Choice {
                mode: Mode::Video,
                height,
                sound,
                compatible,
                ..Choice::default()
            },
            item: None,
            slow: false,
        }
    }

    fn slow(entry: Entry) -> Entry {
        Entry {
            slow: true,
            ..entry
        }
    }

    fn audio(kind: AudioKind, kbps: Option<u32>) -> Entry {
        Entry {
            choice: Choice {
                mode: Mode::Audio,
                sound: true,
                audio: Some(kind),
                kbps,
                ..Choice::default()
            },
            item: None,
            slow: false,
        }
    }

    /// A 4K YouTube video: no H.264 above 1080p.
    fn youtube() -> Vec<Entry> {
        vec![
            video(Some(2160), true, false),
            video(Some(2160), false, false),
            slow(video(Some(2160), true, true)),
            video(Some(1080), true, true),
            video(Some(1080), false, true),
            audio(AudioKind::Original, None),
            audio(AudioKind::Mp3, Some(320)),
            audio(AudioKind::Mp3, Some(192)),
            audio(AudioKind::Mp3, Some(128)),
            audio(AudioKind::Wav, None),
            audio(AudioKind::Flac, None),
        ]
    }

    #[test]
    fn lists_what_exists_in_display_order() {
        let entries = youtube();
        assert_eq!(modes(&entries), [Mode::Video, Mode::Audio]);
        assert_eq!(heights(&entries), [Some(2160), Some(1080)]);
        assert_eq!(
            audio_kinds(&entries),
            [
                AudioKind::Mp3,
                AudioKind::Original,
                AudioKind::Wav,
                AudioKind::Flac
            ]
        );
        assert_eq!(bitrates(&entries), [320, 192, 128]);
        assert_eq!(height_label(Some(2160)), "4K");
        assert_eq!(height_label(Some(720)), "720p");
        assert_eq!(height_label(None), "Best");
    }

    #[test]
    fn defaults_to_a_video_that_plays_everywhere_without_a_wait() {
        let entries = youtube();
        let selection = normalize(&Selection::default(), &entries);
        assert_eq!(
            (
                selection.mode,
                selection.height,
                selection.sound,
                selection.compatible
            ),
            (Mode::Video, Some(1080), true, true)
        );
        assert_eq!(pick(&selection, &entries, None), Some(3));
        // Asking for 4K gets the 4K there is, not an hour of re-encoding.
        let (asked, _) = apply(
            &shown(&Selection::default(), &entries),
            &[],
            &[],
            Change::Height(Some(2160)),
        );
        let at_4k = normalize(&asked, &entries);
        assert!(!at_4k.compatible);
        assert_eq!(pick(&at_4k, &entries, None), Some(0));
        assert!(can_change_sound(&at_4k, &entries));
        assert!(can_change_compatible(&at_4k, &entries));
        // Passing through 1080p on the way doesn't change that.
        let (at_1080, _) = apply(
            &shown(&asked, &entries),
            &[],
            &[],
            Change::Height(Some(1080)),
        );
        let (back, _) = apply(
            &shown(&at_1080, &entries),
            &[],
            &[],
            Change::Height(Some(2160)),
        );
        assert_eq!(pick(&normalize(&back, &entries), &entries, None), Some(0));
        // Asked for by name, it stays.
        let (wanted, _) = apply(&shown(&back, &entries), &[], &[], Change::Compatible(true));
        assert_eq!(pick(&normalize(&wanted, &entries), &entries, None), Some(2));
    }

    #[test]
    fn the_easy_video_plays_everywhere_and_re_encodes_only_when_it_must() {
        let easy = |entries: &[Entry]| {
            let picked = pick(&easy_selection(Mode::Video), entries, None);
            // The controls under "More choices" show the same one.
            let shown = normalize(&Selection::default(), entries);
            assert_eq!(pick(&shown, entries, None), picked);
            picked
        };
        // A vertical H.264 video is taller than 1080 and fine as it is.
        assert_eq!(
            easy(&[video(Some(1920), true, true), video(Some(1280), true, true)]),
            Some(0)
        );
        // No H.264 at all: re-encode, but not in 4K.
        let vp9 = [
            video(Some(2160), true, false),
            slow(video(Some(2160), true, true)),
            video(Some(1080), true, false),
            slow(video(Some(1080), true, true)),
        ];
        assert_eq!(easy(&vp9), Some(3));
        // H.264 only as a tiny version: a re-encoded big one is better.
        let tiny = [
            video(Some(1080), true, false),
            slow(video(Some(1080), true, true)),
            video(Some(360), true, true),
        ];
        assert_eq!(easy(&tiny), Some(1));
        assert_eq!(easy(&tiny[2..]), Some(0));
        // A plain WebM, and a plain MP4 nobody described.
        let webm = [video(None, true, false), slow(video(None, true, true))];
        assert_eq!(easy(&webm), Some(1));
        assert_eq!(
            easy(&[video(None, true, false), video(None, false, false)]),
            Some(0)
        );
        // Only 4K, or no sound: still something to save.
        assert_eq!(easy(&vp9[..2]), Some(0));
        assert_eq!(easy(&[video(Some(720), false, true)]), Some(0));
    }

    #[test]
    fn big_buttons_offer_only_what_a_link_has() {
        let labels = |entries: &[Entry], checked: &[u32]| -> Vec<String> {
            easy_saves(entries, checked)
                .into_iter()
                .map(|button| button.label)
                .collect()
        };
        let photo = Entry {
            choice: Choice {
                mode: Mode::Image,
                ..Choice::default()
            },
            item: None,
            slow: false,
        };
        let of = |entry: Entry, item| Entry {
            item: Some(item),
            ..entry
        };
        let clip = || video(Some(720), true, true);
        let song = || audio(AudioKind::Mp3, Some(192));
        assert_eq!(labels(&youtube(), &[]), ["Save video", "Save song"]);
        assert_eq!(labels(&[song()], &[]), ["Save song"]);
        assert_eq!(labels(&[clip()], &[]), ["Save video"]);
        assert_eq!(labels(std::slice::from_ref(&photo), &[]), ["Save photo"]);
        assert!(labels(&[], &[]).is_empty());
        let list = [of(clip(), 1), of(song(), 1), of(clip(), 2), of(song(), 2)];
        assert_eq!(labels(&list, &[1, 2]), ["Save 2 videos", "Save 2 songs"]);
        assert_eq!(labels(&list, &[2]), ["Save 1 video", "Save 1 song"]);
        assert_eq!(labels(&list, &[]), ["Save videos", "Save songs"]);
        let mixed = [of(clip(), 1), of(song(), 1), of(photo.clone(), 2)];
        assert_eq!(labels(&mixed, &[1, 2]), ["Save 2 files"]);
        // One button takes the photo as it is and the video that plays.
        let all = easy_selection(easy_saves(&mixed, &[1, 2])[0].mode);
        assert_eq!(pick(&all, &mixed, Some(1)), Some(0));
        assert_eq!(pick(&all, &mixed, Some(2)), Some(2));
        let photos = [of(photo.clone(), 1), of(photo, 2)];
        assert_eq!(labels(&photos, &[1, 2]), ["Save 2 photos"]);
    }

    #[test]
    fn switching_quality_keeps_choices_that_still_exist() {
        let entries = youtube();
        let at_4k = normalize(
            &Selection {
                tuned: true,
                height: Some(2160),
                ..Selection::default()
            },
            &entries,
        );
        let at_1080 = normalize(
            &Selection {
                height: Some(1080),
                ..at_4k
            },
            &entries,
        );
        // 1080p is already H.264, so "plays everywhere" turns on by itself
        // and can't be turned off.
        assert!(at_1080.compatible);
        assert!(!can_change_compatible(&at_1080, &entries));
        assert_eq!(pick(&at_1080, &entries, None), Some(3));
        let muted = normalize(
            &Selection {
                sound: false,
                ..at_1080
            },
            &entries,
        );
        assert_eq!(pick(&muted, &entries, None), Some(4));
        // Muted 4K has no H.264 version: the switch falls back.
        let muted_4k = normalize(
            &Selection {
                height: Some(2160),
                compatible: true,
                ..muted
            },
            &entries,
        );
        assert!(!muted_4k.compatible);
        assert_eq!(pick(&muted_4k, &entries, None), Some(1));
    }

    #[test]
    fn audio_picks_format_and_mp3_bitrate() {
        let entries = youtube();
        let mp3 = normalize(
            &Selection {
                mode: Mode::Audio,
                ..Selection::default()
            },
            &entries,
        );
        assert_eq!((mp3.audio, mp3.kbps), (AudioKind::Mp3, Some(192)));
        assert_eq!(pick(&mp3, &entries, None), Some(7));
        let high = Selection {
            kbps: Some(320),
            ..mp3.clone()
        };
        assert_eq!(pick(&high, &entries, None), Some(6));
        let flac = Selection {
            audio: AudioKind::Flac,
            ..mp3
        };
        assert_eq!(pick(&flac, &entries, None), Some(10));
        // A choice the source lacks falls back to what it has.
        let opus = normalize(
            &Selection {
                audio: AudioKind::Opus,
                ..flac
            },
            &entries,
        );
        assert_eq!(opus.audio, AudioKind::Mp3);
    }

    #[test]
    fn missing_modes_fall_back_and_photos_need_no_options() {
        let photo = vec![Entry {
            choice: Choice {
                mode: Mode::Image,
                ..Choice::default()
            },
            item: None,
            slow: false,
        }];
        let selection = normalize(&Selection::default(), &photo);
        assert_eq!(selection.mode, Mode::Image);
        assert_eq!(pick(&selection, &photo, None), Some(0));
    }

    #[test]
    fn reads_and_applies_control_changes() {
        assert_eq!(
            parse_change(MODE, "audio", true),
            Some(Change::Mode(Mode::Audio))
        );
        assert_eq!(
            parse_change(HEIGHT, "best", true),
            Some(Change::Height(None))
        );
        assert_eq!(
            parse_change(HEIGHT, "1080", true),
            Some(Change::Height(Some(1080)))
        );
        assert_eq!(parse_change(SOUND, "on", false), Some(Change::Sound(false)));
        assert_eq!(parse_change(KBPS, "320", true), Some(Change::Kbps(320)));
        assert_eq!(parse_change(HEIGHT, "big", true), None);
        assert_eq!(parse_change("other", "x", true), None);
        let all = [1, 2, 3];
        let (_, checked) = apply(
            &Selection::default(),
            &[1, 2, 3],
            &all,
            Change::Item { item: 2, on: false },
        );
        assert_eq!(checked, [1, 3]);
        let (_, checked) = apply(
            &Selection::default(),
            &[3],
            &all,
            Change::Item { item: 1, on: true },
        );
        assert_eq!(checked, [1, 3]);
        let (_, checked) = apply(&Selection::default(), &[1], &all, Change::AllItems(true));
        assert_eq!(checked, all);
        let (selection, _) = apply(
            &Selection::default(),
            &[],
            &all,
            Change::Audio(AudioKind::Wav),
        );
        assert_eq!(selection.audio, AudioKind::Wav);
    }

    #[test]
    fn each_item_gets_the_same_choice_or_its_best_of_that_kind() {
        let with_item = |mut entry: Entry, item| {
            entry.item = Some(item);
            entry
        };
        let entries = vec![
            with_item(video(None, true, false), 1),
            with_item(audio(AudioKind::Mp3, Some(320)), 1),
            with_item(video(None, true, false), 2),
            with_item(audio(AudioKind::Original, None), 2),
            with_item(
                Entry {
                    choice: Choice {
                        mode: Mode::Image,
                        ..Choice::default()
                    },
                    item: None,
                    slow: false,
                },
                3,
            ),
        ];
        assert_eq!(items(&entries), [1, 2, 3]);
        let selection = Selection {
            mode: Mode::Audio,
            audio: AudioKind::Mp3,
            kbps: Some(320),
            ..Selection::default()
        };
        assert_eq!(pick(&selection, &entries, Some(1)), Some(1));
        assert_eq!(pick(&selection, &entries, Some(2)), Some(3));
        assert_eq!(pick(&selection, &entries, Some(3)), Some(4));
        assert_eq!(pick(&selection, &entries, Some(9)), None);
    }
}
