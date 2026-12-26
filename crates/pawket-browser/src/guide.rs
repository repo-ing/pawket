//! What a phone shows: one step at a time, with one thing to do on it.
//! Works out the step and its words; `browser::phone` puts them on the page.

/// Said when what was pasted has no link in it.
pub const NOT_A_LINK: &str =
    "That’s not a link. Go back to the other app, tap Share, then Copy link.";
pub const ELSE: &str = "Use a different link";
/// Said when the button for pasting came to nothing.
pub const NOT_PASTED: &str =
    "Nothing was pasted. Tap Paste, then tap the small Paste that pops up.";
const ASKS: &str = "When your iPhone asks, tap Download.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Connect,
    Paste,
    Looking,
    Choose,
    Getting,
    Ready,
    /// The file was handed to the phone: how to find it there.
    Find,
    /// More than one file, as a list.
    Many,
    Trouble,
}

impl Step {
    /// For the styles.
    pub fn name(self) -> &'static str {
        match self {
            Step::Connect => "connect",
            Step::Paste => "paste",
            Step::Looking => "looking",
            Step::Choose => "choose",
            Step::Getting => "getting",
            Step::Ready => "ready",
            Step::Find => "find",
            Step::Many => "many",
            Step::Trouble => "trouble",
        }
    }

    pub fn count(self) -> &'static str {
        match self {
            Step::Connect | Step::Trouble => "",
            Step::Paste | Step::Looking => "Step 1 of 3",
            Step::Choose => "Step 2 of 3",
            Step::Getting | Step::Ready | Step::Many => "Step 3 of 3",
            Step::Find => "Done",
        }
    }
}

/// What the main button does when it is not the file itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Paste,
    TryAgain,
    Another,
}

/// One file this phone asked for.
#[derive(Clone, Debug, Default)]
pub struct Save {
    pub title: String,
    pub status: String,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub filename: Option<String>,
    pub error: Option<String>,
    pub can_retry: bool,
    /// The computer has the file and can send it.
    pub is_ready: bool,
    pub is_taken: bool,
}

impl Save {
    pub fn is_active(&self) -> bool {
        !self.is_ready && matches!(self.status.as_str(), "queued" | "running" | "done")
    }

    fn percent(&self) -> Option<u8> {
        let total = self.bytes_total.filter(|total| *total > 0)?;
        Some((self.bytes_done.min(total) * 100 / total) as u8)
    }

    /// How far it is, in a word or two.
    pub fn progress(&self) -> String {
        match (self.status.as_str(), self.percent()) {
            ("queued", _) => "Waiting its turn".to_owned(),
            // The last part, such as making the MP3, has no numbers.
            ("done", _) | (_, Some(100)) => "Almost done".to_owned(),
            (_, Some(percent)) if percent > 0 => format!("{percent}%"),
            (_, None) if self.bytes_done > 0 => "On its way".to_owned(),
            _ => "Starting".to_owned(),
        }
    }

    /// The same for the ears: quarters only.
    fn spoken(&self) -> String {
        match (self.status.as_str(), self.percent()) {
            ("running", Some(percent)) if percent < 100 => match percent / 25 * 25 {
                0 => String::new(),
                quarter => format!("{quarter}%"),
            },
            _ => self.progress(),
        }
    }

    pub fn problem(&self) -> String {
        self.error
            .clone()
            .unwrap_or_else(|| "The save stopped before it was done.".to_owned())
    }

    fn is_for_photos(&self) -> bool {
        matches!(self.kind(), Kind::Video | Kind::Photo)
    }

    fn kind(&self) -> Kind {
        let name = self.filename.as_deref().unwrap_or_default();
        let end = name.rsplit_once('.').map_or("", |(_, end)| end);
        match end.to_ascii_lowercase().as_str() {
            "mp4" | "mov" | "m4v" => Kind::Video,
            "jpg" | "jpeg" | "png" | "gif" | "heic" | "webp" => Kind::Photo,
            "mp3" | "m4a" | "aac" | "wav" | "flac" | "opus" | "ogg" => Kind::Song,
            _ => Kind::Other,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Video,
    Photo,
    Song,
    Other,
}

/// What the link has, for the choosing step.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub title: String,
    pub has_video: bool,
    pub has_song: bool,
    /// How many big buttons there are; none when it is a plain list.
    pub buttons: usize,
    /// Something to know first, such as a playlist that was cut short.
    pub note: String,
}

/// The shortcut that saves to Photos. A page can't look for it, so this is what
/// the person did here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shortcut {
    #[default]
    None,
    /// Shortcuts was asked to add it.
    Taken,
    /// It was started from here, and knows this phone's code.
    Used,
}

impl Shortcut {
    pub fn name(self) -> &'static str {
        match self {
            Shortcut::None => "none",
            Shortcut::Taken => "taken",
            Shortcut::Used => "used",
        }
    }

    pub fn named(name: &str) -> Self {
        [Shortcut::Taken, Shortcut::Used]
            .into_iter()
            .find(|it| it.name() == name)
            .unwrap_or_default()
    }

    /// Opens Shortcuts with the shortcut to add.
    pub fn add(origin: &str) -> String {
        let file = encoded(&format!("{origin}/Pawket.shortcut"));
        format!("shortcuts://import-shortcut?name=Pawket&url={file}")
    }

    /// Starts it, with this phone's code and the file for Photos, if any:
    /// scripts/iphone/make_shortcut.py.
    pub fn run(code: &str, file: Option<&str>) -> String {
        let input = match file {
            Some(file) => format!("{code}\n{file}"),
            None => code.to_owned(),
        };
        let input = encoded(&input);
        format!("shortcuts://run-shortcut?name=Pawket&input=text&text={input}")
    }
}

fn encoded(text: &str) -> String {
    text.bytes().fold(String::new(), |mut all, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            all.push(char::from(byte));
        } else {
            all.push_str(&format!("%{byte:02X}"));
        }
        all
    })
}

#[derive(Clone, Debug, Default)]
pub struct Situation {
    /// The phone has no code, or one that no longer works.
    pub is_stranger: bool,
    /// Something went wrong; whether the computer is out of reach.
    pub trouble: Option<(String, bool)>,
    pub is_looking: bool,
    pub found: Option<Found>,
    pub saves: Vec<Save>,
    pub is_iphone: bool,
    /// The browser lets a button paste.
    pub can_paste: bool,
    pub shortcut: Shortcut,
}

/// One screen. An empty text is not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub step: Step,
    pub title: String,
    /// The name of what is being saved.
    pub subject: String,
    pub help: String,
    pub progress: String,
    /// Said aloud by a screen reader, now and then rather than at every change.
    pub spoken: String,
    /// How full the cat is, of 100.
    pub level: u8,
    pub places: Vec<&'static str>,
    /// The words on the link to the file.
    pub take: &'static str,
    /// That link starts the shortcut, which puts the file in Photos.
    pub is_for_photos: bool,
    pub go: Option<Go>,
    pub note: &'static str,
    pub back: &'static str,
    /// Show the way to skip these steps next time.
    pub is_offering: bool,
}

impl Screen {
    fn new(step: Step, title: &str) -> Self {
        Screen {
            step,
            title: title.to_owned(),
            subject: String::new(),
            help: String::new(),
            progress: String::new(),
            spoken: String::new(),
            level: 0,
            places: Vec::new(),
            take: "",
            is_for_photos: false,
            go: None,
            note: "",
            back: "",
            is_offering: false,
        }
    }
}

pub fn screen(now: &Situation) -> Screen {
    if now.is_stranger {
        let mut screen = Screen::new(Step::Connect, "Connect this phone");
        screen.help = "On your computer, open Pawket and press More. Then point this phone’s camera at the code.".to_owned();
        return screen;
    }
    if let Some((message, is_away)) = &now.trouble {
        let title = if *is_away {
            "Can’t reach your computer"
        } else {
            "That didn’t work"
        };
        let mut screen = Screen::new(Step::Trouble, title);
        screen.help = message.clone();
        screen.go = Some(Go::TryAgain);
        screen.back = if *is_away { "" } else { ELSE };
        return screen;
    }
    if now.is_looking {
        let mut screen = Screen::new(Step::Looking, "Finding it");
        screen.help = "This takes a few seconds.".to_owned();
        screen.back = ELSE;
        return screen;
    }
    if let Some(found) = &now.found {
        let title = match (found.buttons, found.has_video, found.has_song) {
            (0, ..) => "Pick one to save",
            (1, ..) => "Found it",
            (2, true, true) => "Video or song?",
            _ => "What do you want?",
        };
        let mut screen = Screen::new(Step::Choose, title);
        screen.subject = found.title.clone();
        screen.help = found.note.clone();
        screen.back = ELSE;
        return screen;
    }
    match now.saves.as_slice() {
        [] => {
            let mut screen = Screen::new(Step::Paste, "Paste your link");
            screen.help =
                "In YouTube, TikTok or any other app, tap Share, then Copy link.".to_owned();
            if now.can_paste {
                screen.go = Some(Go::Paste);
                screen.note = "When your phone asks, tap Paste again.";
            }
            screen
        }
        [save] => {
            let mut screen = one(save, now);
            // The shortcut puts these in Photos by itself.
            screen.is_offering = screen.step == Step::Find
                && now.is_iphone
                && now.shortcut == Shortcut::None
                && save.is_for_photos();
            screen
        }
        saves => many(saves),
    }
}

fn one(save: &Save, now: &Situation) -> Screen {
    let is_iphone = now.is_iphone;
    let is_for_photos = is_iphone && now.shortcut != Shortcut::None && save.is_for_photos();
    let mut screen = if save.is_taken && is_for_photos {
        let mut screen = Screen::new(Step::Find, "Look in your Photos");
        screen.level = 100;
        screen.go = Some(Go::Another);
        screen.take = "Not there? Save it to Files";
        screen
    } else if save.is_taken {
        find(save.kind(), is_iphone)
    } else if save.is_ready {
        let mut screen = Screen::new(Step::Ready, "It’s ready");
        screen.level = 100;
        screen.is_for_photos = is_for_photos;
        screen.take = if is_for_photos {
            "Save to Photos"
        } else {
            "Save to this phone"
        };
        if is_for_photos {
            screen.note = "When your iPhone asks, tap Open.";
        } else if is_iphone {
            screen.note = ASKS;
        }
        screen.back = "Skip this one";
        screen
    } else if save.is_active() {
        let mut screen = Screen::new(Step::Getting, "Getting it ready");
        screen.help = "Keep this page open.".to_owned();
        screen.progress = save.progress();
        screen.spoken = save.spoken();
        screen.level = save.percent().unwrap_or(0);
        // With the shortcut, a video asks something else.
        if is_iphone && now.shortcut == Shortcut::None {
            screen.note = ASKS;
        }
        screen.back = "Cancel";
        screen
    } else {
        let mut screen = Screen::new(Step::Trouble, "That didn’t work");
        screen.help = save.problem();
        if save.can_retry {
            screen.go = Some(Go::TryAgain);
        }
        screen.back = ELSE;
        screen
    };
    screen.subject = save.title.clone();
    screen
}

/// A web page can't see where the phone put the file, or whether the person
/// said yes. It can say where to look.
fn find(kind: Kind, is_iphone: bool) -> Screen {
    const FILES: &str = "Open the Files app, tap Browse, then Downloads.";
    let (title, places) = match (is_iphone, kind) {
        (true, Kind::Video) => (
            "Put it in your Photos",
            vec![FILES, "Tap your video.", "Tap Share, then Save Video."],
        ),
        (true, Kind::Photo) => (
            "Put it in your Photos",
            vec![FILES, "Tap your photo.", "Tap Share, then Save Image."],
        ),
        (true, Kind::Song) => ("Play your song", vec![FILES, "Tap your song."]),
        _ => ("Where to find it", vec![FILES]),
    };
    let mut screen = Screen::new(Step::Find, title);
    screen.level = 100;
    screen.places = places;
    screen.go = Some(Go::Another);
    screen.take = "Didn’t get it? Save it again";
    screen
}

fn many(saves: &[Save]) -> Screen {
    let count = |test: fn(&Save) -> bool| saves.iter().filter(|save| test(save)).count();
    let ready = count(|save| save.is_ready);
    let is_all_taken = count(|save| save.is_ready && !save.is_taken) == 0;
    let is_active = count(Save::is_active) > 0;
    let mut screen = if is_active {
        let mut screen = Screen::new(Step::Many, &format!("{ready} of {} ready", saves.len()));
        screen.help = "Keep this page open. Tap each one to save it to this phone.".to_owned();
        screen.back = "Cancel the rest";
        screen
    } else if is_all_taken && ready > 0 {
        let mut screen = Screen::new(Step::Many, "All saved");
        screen.help = "They’re in the Files app, under Downloads.".to_owned();
        screen.go = Some(Go::Another);
        screen
    } else {
        let mut screen = Screen::new(Step::Many, &format!("{ready} of {} ready", saves.len()));
        screen.help = "Tap each one to save it to this phone.".to_owned();
        screen.back = "Skip the rest";
        screen
    };
    screen.level = (ready * 100 / saves.len()) as u8;
    screen.spoken = screen.title.clone();
    screen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::Language;

    fn running(done: u64, total: Option<u64>) -> Save {
        Save {
            title: "Snowy Nights".to_owned(),
            status: "running".to_owned(),
            bytes_done: done,
            bytes_total: total,
            ..Save::default()
        }
    }

    fn ready(name: &str) -> Save {
        Save {
            status: "done".to_owned(),
            filename: Some(name.to_owned()),
            is_ready: true,
            ..running(10, Some(10))
        }
    }

    fn with(saves: Vec<Save>) -> Situation {
        Situation {
            saves,
            is_iphone: true,
            ..Situation::default()
        }
    }

    #[test]
    fn goes_from_the_link_to_the_file() {
        let mut now = with(Vec::new());
        assert_eq!(screen(&now).step, Step::Paste);
        now.is_looking = true;
        assert_eq!(screen(&now).step, Step::Looking);
        now.is_looking = false;
        now.found = Some(Found {
            title: "Snowy Nights".to_owned(),
            has_video: true,
            has_song: true,
            buttons: 2,
            note: String::new(),
        });
        let choose = screen(&now);
        assert_eq!(
            (choose.step, choose.title.as_str()),
            (Step::Choose, "Video or song?")
        );

        let getting = screen(&with(vec![running(42, Some(100))]));
        assert_eq!((getting.step, getting.level), (Step::Getting, 42));
        assert_eq!(getting.progress, "42%");
        let done = screen(&with(vec![ready("a.mp4")]));
        assert_eq!((done.step, done.take), (Step::Ready, "Save to this phone"));
        assert!(done.go.is_none(), "one main button");
    }

    #[test]
    fn a_button_pastes_where_the_phone_lets_it() {
        let mut now = with(Vec::new());
        assert!(screen(&now).go.is_none(), "the box itself is what to press");
        now.can_paste = true;
        assert_eq!(screen(&now).go, Some(Go::Paste));
    }

    #[test]
    fn a_screen_reader_hears_quarters() {
        let said = |done| screen(&with(vec![running(done, Some(100))])).spoken;
        assert_eq!(
            [3, 24, 25, 49, 74, 99].map(said),
            ["", "", "25%", "25%", "50%", "75%"]
        );
        assert_eq!(said(100), "Almost done");
        let saves = vec![ready("a.mp3"), running(3, Some(100))];
        assert_eq!(screen(&with(saves)).spoken, "1 of 2 ready");
    }

    #[test]
    fn offers_the_shortcut_where_it_saves_steps() {
        let taken = |name| Save {
            is_taken: true,
            ..ready(name)
        };
        assert!(screen(&with(vec![taken("a.mp4")])).is_offering);
        assert!(!screen(&with(vec![ready("a.mp4")])).is_offering);
        // A song goes to Files either way.
        assert!(!screen(&with(vec![taken("a.mp3")])).is_offering);
        let mut now = with(vec![taken("a.mp4")]);
        now.shortcut = Shortcut::Taken;
        assert!(!screen(&now).is_offering);
        now.shortcut = Shortcut::None;
        now.is_iphone = false;
        assert!(!screen(&now).is_offering);
    }

    #[test]
    fn puts_videos_in_photos_once_the_shortcut_is_there() {
        let mut now = with(vec![ready("a.mp4")]);
        assert!(!screen(&now).is_for_photos);
        now.shortcut = Shortcut::Taken;
        let getting = screen(&Situation {
            saves: vec![running(1, None)],
            ..now.clone()
        });
        assert_eq!(getting.note, "", "it won’t ask to download");
        let video = screen(&now);
        assert!(video.is_for_photos);
        assert_eq!(video.take, "Save to Photos");
        now.saves[0].is_taken = true;
        let after = screen(&now);
        assert_eq!(after.title, "Look in your Photos");
        assert!(!after.is_for_photos, "the second way is the file itself");
        // Shortcuts can't add songs to the Music app.
        now.saves = vec![ready("a.mp3")];
        assert!(!screen(&now).is_for_photos);
        now.saves = vec![ready("a.mp4")];
        now.is_iphone = false;
        assert!(!screen(&now).is_for_photos);
    }

    #[test]
    fn hands_shortcuts_what_it_needs() {
        assert_eq!(
            Shortcut::add("http://192.168.1.20:3988"),
            "shortcuts://import-shortcut?name=Pawket&url=http%3A%2F%2F192.168.1.20%3A3988%2FPawket.shortcut"
        );
        let code = "http://my-mac.local:3988/#k=0f";
        let start = "shortcuts://run-shortcut?name=Pawket&input=text&text=http%3A%2F%2Fmy-mac.local%3A3988%2F%23k%3D0f";
        assert_eq!(Shortcut::run(code, None), start);
        assert_eq!(
            Shortcut::run(code, Some("/v1/files/1?ticket=2")),
            format!("{start}%0A%2Fv1%2Ffiles%2F1%3Fticket%3D2")
        );
        for it in [Shortcut::None, Shortcut::Taken, Shortcut::Used] {
            assert_eq!(Shortcut::named(it.name()), it);
        }
    }

    #[test]
    fn every_screen_has_one_way_on() {
        let failed = Save {
            status: "failed".to_owned(),
            can_retry: true,
            ..running(0, None)
        };
        let taken = Save {
            is_taken: true,
            ..ready("a.mp3")
        };
        for saves in [vec![ready("a.mp4")], vec![failed], vec![taken]] {
            let screen = screen(&with(saves));
            let is_file_first = screen.step == Step::Ready;
            assert_ne!(is_file_first, screen.go.is_some(), "{screen:?}");
        }
    }

    #[test]
    fn trouble_comes_first_and_says_what_to_do() {
        let mut now = with(vec![running(1, Some(2))]);
        now.trouble = Some(("Check the Wi-Fi.".to_owned(), true));
        let away = screen(&now);
        assert_eq!(away.title, "Can’t reach your computer");
        assert_eq!(away.back, "", "a different link won’t help");
        now.trouble = Some(("No files at that link.".to_owned(), false));
        assert_eq!(screen(&now).back, ELSE);
        now.is_stranger = true;
        assert_eq!(screen(&now).step, Step::Connect);
    }

    #[test]
    fn says_where_the_file_went() {
        let taken = |name: &str| Save {
            is_taken: true,
            ..ready(name)
        };
        assert_eq!(screen(&with(vec![taken("a.MP4")])).places.len(), 3);
        assert_eq!(screen(&with(vec![taken("a.mp3")])).title, "Play your song");
        let mut android = with(vec![taken("a.mp4")]);
        android.is_iphone = false;
        assert_eq!(screen(&android).places.len(), 1);
    }

    #[test]
    fn counts_a_playlist() {
        let mut saves = vec![ready("a.mp3"), ready("b.mp3"), running(1, None)];
        let some = screen(&with(saves.clone()));
        assert_eq!(
            (some.step, some.title.as_str()),
            (Step::Many, "2 of 3 ready")
        );
        assert_eq!(some.back, "Cancel the rest");
        saves.pop();
        saves.iter_mut().for_each(|save| save.is_taken = true);
        let all = screen(&with(saves));
        assert_eq!(
            (all.title.as_str(), all.go),
            ("All saved", Some(Go::Another))
        );
    }

    #[test]
    fn progress_never_looks_stuck_or_wrong() {
        assert_eq!(running(0, None).progress(), "Starting");
        assert_eq!(running(5, None).progress(), "On its way");
        assert_eq!(running(10, Some(10)).progress(), "Almost done");
        assert_eq!(running(20, Some(10)).progress(), "Almost done");
        assert_eq!(running(3, Some(0)).progress(), "On its way");
    }

    #[test]
    fn every_screen_is_known_in_every_language() {
        let failed = Save {
            status: "failed".to_owned(),
            ..running(1, None)
        };
        let taken = |name: &str| Save {
            is_taken: true,
            ..ready(name)
        };
        let found = |buttons, has_video, has_song| Situation {
            found: Some(Found {
                buttons,
                has_video,
                has_song,
                ..Found::default()
            }),
            ..Situation::default()
        };
        let mut all = vec![
            Situation {
                is_stranger: true,
                ..Situation::default()
            },
            Situation {
                trouble: Some((NOT_A_LINK.to_owned(), true)),
                ..Situation::default()
            },
            Situation {
                trouble: Some((NOT_PASTED.to_owned(), false)),
                ..Situation::default()
            },
            Situation {
                is_looking: true,
                ..Situation::default()
            },
            Situation {
                can_paste: true,
                ..Situation::default()
            },
            found(0, false, false),
            found(1, true, false),
            found(2, true, true),
            found(3, true, true),
            with(vec![running(0, None), ready("a.mp3")]),
            with(vec![ready("a.mp3"), failed.clone()]),
            with(vec![taken("a.mp3"), taken("b.mp3")]),
        ];
        let saves = [
            running(0, None),
            running(3, None),
            running(10, Some(10)),
            Save {
                status: "queued".to_owned(),
                ..running(0, None)
            },
            failed,
            ready("a.mp4"),
            taken("a.mp4"),
            taken("a.jpg"),
            taken("a.mp3"),
            taken("a.zip"),
        ];
        all.extend(saves.map(|save| with(vec![save])));
        for now in &all {
            let screen = screen(now);
            let words = [
                screen.step.count(),
                &screen.title,
                &screen.help,
                &screen.progress,
                &screen.spoken,
                screen.take,
                screen.note,
                screen.back,
            ];
            for english in words.into_iter().chain(screen.places.iter().copied()) {
                for language in [Language::Spanish, Language::Brazil] {
                    let is_said = english.is_empty() || language.say(english) != english;
                    assert!(is_said, "{language:?}: {english}");
                }
            }
        }
    }
}
