use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::NamedTempFile;

#[derive(Clone)]
pub(crate) struct Folder {
    setting: PathBuf,
}

impl Folder {
    pub fn new(output: &Path) -> Self {
        Self {
            setting: output.join("save-folder.json"),
        }
    }

    pub fn path(&self) -> io::Result<PathBuf> {
        match fs::read(&self.setting) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => usual(),
            Err(e) => Err(e),
        }
    }

    pub fn destination(&self) -> io::Result<PathBuf> {
        let path = self.path()?;
        if !self.setting.try_exists()? {
            fs::create_dir_all(&path)?;
        }
        if !path.is_dir() {
            return Err(io::Error::other(
                "Your Pawket folder is unavailable. Reconnect it or choose another folder.",
            ));
        }
        Ok(path)
    }

    /// The folder to save into: the Pawket folder, or the one called `name`
    /// inside it, made when it is missing.
    pub fn destination_in(&self, name: Option<&str>) -> io::Result<PathBuf> {
        let folder = self.destination()?;
        match name {
            Some(name) => named_in(&folder, name),
            None => Ok(folder),
        }
    }

    /// The folders inside the Pawket folder that hold files, by name.
    pub fn list(&self) -> io::Result<Vec<Listing>> {
        let folder = self.path()?;
        let entries = match fs::read_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut found: Vec<Listing> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                (is_folder && !name.starts_with('.')).then_some(())?;
                let files = files_in(&entry.path()).ok()?;
                (!files.is_empty()).then(|| Listing {
                    files: files.len(),
                    bytes: files.iter().map(|(_, bytes)| bytes).sum(),
                    name,
                })
            })
            .take(MAX_LISTED)
            .collect();
        found.sort_by_cached_key(|listing| listing.name.to_lowercase());
        Ok(found)
    }

    /// An existing folder inside the Pawket folder.
    pub fn existing(&self, name: &str) -> io::Result<PathBuf> {
        let name = clean_name(name).ok_or_else(|| io::Error::other(NEEDS_NAME))?;
        existing_in(&self.path()?, &name)
            .ok_or_else(|| io::Error::other("That folder isn’t in your Pawket folder any more."))
    }

    pub fn choose(&self) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        let output = Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose folder with prompt \"Choose your Pawket save folder\")",
            ])
            .output()?;
        #[cfg(windows)]
        let output = Command::new("powershell.exe").args(["-NoProfile","-STA","-Command","Add-Type -AssemblyName System.Windows.Forms; $p = New-Object System.Windows.Forms.FolderBrowserDialog; $p.Description='Choose your Pawket save folder'; [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); if ($p.ShowDialog() -eq 'OK') { [Console]::Write($p.SelectedPath) }"]).output()?;
        #[cfg(not(any(windows, target_os = "macos")))]
        let output = Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=Choose your Pawket save folder",
            ])
            .output()?;
        if !output.status.success() {
            if output.status.code() == Some(1)
                && (output.stderr.is_empty()
                    || String::from_utf8_lossy(&output.stderr).contains("(-128)"))
            {
                return Ok(());
            }
            return Err(io::Error::other(
                "Could not open the system folder chooser.",
            ));
        }
        let raw = String::from_utf8(output.stdout).map_err(io::Error::other)?;
        let name = raw.trim_end_matches(['\r', '\n']);
        if name.is_empty() {
            return Ok(());
        }
        self.remember(Path::new(name))
    }

    fn remember(&self, path: &Path) -> io::Result<()> {
        if !path.is_absolute() || !path.is_dir() {
            return Err(io::Error::other("Select an available folder."));
        }
        let mut tmp = NamedTempFile::new_in(self.setting.parent().unwrap())?;
        serde_json::to_writer(&mut tmp, &path)?;
        tmp.flush()?;
        tmp.persist(&self.setting)?;
        Ok(())
    }

    pub fn open(&self) -> io::Result<()> {
        show(&self.destination()?)
    }
}

/// Show `folder` in the system's file manager.
pub fn show(folder: &Path) -> io::Result<()> {
    launch(opener().arg(folder))
}

/// Play `file` in the program the person uses for it. Anything that isn't
/// plainly a video, a sound or a picture is only shown.
pub fn play(file: &Path) -> io::Result<()> {
    if is_media(file) {
        launch(opener().arg(file))
    } else {
        reveal(file)
    }
}

/// Show the folder `file` is in, with the file picked out where the system
/// can do that.
pub fn reveal(file: &Path) -> io::Result<()> {
    let mut command = opener();
    #[cfg(target_os = "macos")]
    command.arg("-R").arg(file);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer wants the quotes around the path alone.
        command.raw_arg(format!("/select,\"{}\"", file.display()));
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    command.arg(file.parent().unwrap_or(file));
    launch(&mut command)
}

/// The system's own "open this" program.
fn opener() -> Command {
    Command::new(if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
}

fn launch(command: &mut Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    // What it answers is its own business, but someone has to hear it end.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// File types that only ever hold video, sound or a picture.
const MEDIA: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "3gp", "ts", "mpg", "mpeg", "ogv", "mp3", "m4a",
    "aac", "opus", "ogg", "oga", "wav", "flac", "aiff", "aif", "wma", "weba", "mka", "jpg", "jpeg",
    "png", "gif", "webp", "avif", "heic", "bmp", "tiff",
];

fn is_media(file: &Path) -> bool {
    file.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| MEDIA.contains(&extension.to_ascii_lowercase().as_str()))
}

/// One folder inside the Pawket folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
}

/// Most folders listed, and most files counted in one.
const MAX_LISTED: usize = 200;
const MAX_COUNTED: usize = 5_000;
/// Longest folder name, in characters and in the bytes file systems count.
const MAX_NAME_CHARS: usize = 80;
const MAX_NAME_BYTES: usize = 200;
const NEEDS_NAME: &str = "Give the folder a name with letters or numbers.";

/// Where files go until a folder is chosen.
pub fn usual() -> io::Result<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .ok_or_else(|| io::Error::other("Choose a folder to save your files."))?;
    Ok(PathBuf::from(home).join("Downloads").join("Pawket"))
}

/// A folder name safe on every system and always a single step down: no
/// separators, no leading dots, no names Windows keeps for itself. `None`
/// when nothing is left.
pub fn clean_name(raw: &str) -> Option<String> {
    let spaced: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut name = String::new();
    for c in words
        .trim_start_matches(['.', ' '])
        .chars()
        .take(MAX_NAME_CHARS)
    {
        if name.len() + c.len_utf8() > MAX_NAME_BYTES {
            break;
        }
        name.push(c);
    }
    let name = name.trim_end_matches(['.', ' ']);
    if !name.chars().any(char::is_alphanumeric) {
        return None;
    }
    let stem = name.split('.').next().unwrap_or(name).trim().to_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit())
    };
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || numbered("COM")
        || numbered("LPT");
    Some(if reserved {
        format!("{name} files")
    } else {
        name.to_owned()
    })
}

/// The folder called `name` inside `folder`, whatever its capitals.
fn existing_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let wanted = name.to_lowercase();
    let mut matches: Vec<(bool, PathBuf)> = fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let found = entry.file_name().into_string().ok()?;
            (found.to_lowercase() == wanted && entry.path().is_dir())
                .then(|| (found != name, entry.path()))
        })
        .collect();
    // An exact match first, where capitals make a difference.
    matches.sort();
    matches.into_iter().next().map(|(_, path)| path)
}

/// The folder called `name` inside `folder`, made when it is missing.
pub fn named_in(folder: &Path, name: &str) -> io::Result<PathBuf> {
    let name = clean_name(name).ok_or_else(|| io::Error::other(NEEDS_NAME))?;
    if let Some(path) = existing_in(folder, &name) {
        return Ok(path);
    }
    let path = folder.join(name);
    fs::create_dir_all(&path)?;
    Ok(path)
}

/// The finished files directly in `folder`, by name.
pub fn files_in(folder: &Path) -> io::Result<Vec<(PathBuf, u64)>> {
    let mut files: Vec<(PathBuf, u64)> = fs::read_dir(folder)?
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| {
            let details = entry.metadata().ok()?;
            details.is_file().then(|| (entry.path(), details.len()))
        })
        .take(MAX_COUNTED)
        .collect();
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_media_is_played() {
        for name in ["a.mp4", "A.MP3", "b.c.webm", "photo.JPG"] {
            assert!(is_media(Path::new(name)), "{name}");
        }
        for name in ["a.command", "a.app", "a.exe", "a.html", "a.svg", "mp4", "a"] {
            assert!(!is_media(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_folder_name_is_always_one_safe_step_down() {
        for (raw, clean) in [
            ("ipod music", Some("ipod music")),
            ("  iPod   Music ", Some("iPod Music")),
            ("AC/DC", Some("AC DC")),
            ("../../etc", Some("etc")),
            ("..\\..\\Windows", Some("Windows")),
            (".hidden", Some("hidden")),
            ("Mr. Blue.", Some("Mr. Blue")),
            ("música 日本", Some("música 日本")),
            ("nul", Some("nul files")),
            ("COM1.old", Some("COM1.old files")),
            ("Command", Some("Command")),
            ("", None),
            (" .. ", None),
            ("///", None),
            ("\u{0}\n", None),
        ] {
            assert_eq!(clean_name(raw).as_deref(), clean, "{raw:?}");
        }
        assert_eq!(clean_name(&"a".repeat(500)).unwrap().len(), MAX_NAME_CHARS);
        assert!(clean_name(&"日".repeat(500)).unwrap().len() <= MAX_NAME_BYTES);
    }

    #[test]
    fn named_folders_are_made_reused_and_listed() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        let library = tempfile::tempdir()?;
        let folder = Folder::new(config.path());
        folder.remember(library.path())?;
        let first = folder.destination_in(Some("iPod Music"))?;
        assert_eq!(first, library.path().join("iPod Music"));
        // Capitals don't make a second folder.
        assert_eq!(folder.destination_in(Some("ipod music"))?, first);
        assert_eq!(folder.destination_in(None)?, library.path());
        // Empty folders and loose files aren't folders of saves.
        fs::create_dir(library.path().join("empty"))?;
        fs::write(library.path().join("loose.mp3"), b"12")?;
        assert_eq!(folder.list()?, []);
        fs::write(first.join("b.mp3"), b"12345")?;
        fs::write(first.join("a.mp3"), b"123")?;
        fs::write(first.join(".partial"), b"1")?;
        assert_eq!(
            folder.list()?,
            [Listing {
                name: "iPod Music".into(),
                files: 2,
                bytes: 8
            }]
        );
        assert_eq!(folder.existing("IPOD MUSIC")?, first);
        assert!(folder.existing("../..").is_err());
        assert!(folder.existing("nothing here").is_err());
        Ok(())
    }

    #[test]
    fn chosen_folder_survives_restart_and_reports_unavailable_storage() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        let library = tempfile::tempdir()?;
        Folder::new(config.path()).remember(library.path())?;
        let path = Folder::new(config.path()).destination()?;
        assert_eq!(path, library.path());
        drop(library);
        assert!(Folder::new(config.path()).destination().is_err());
        Ok(())
    }
}
