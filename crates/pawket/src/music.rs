//! Putting a folder of saved songs into Apple Music, only when asked.
//!
//! On a Mac the Music app is asked to add the files to a playlist named
//! after the folder. On Windows the files are copied into the folder that
//! Apple Music or iTunes takes new songs from.

use crate::folder::files_in;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

/// What Apple Music plays, by file extension.
const PLAYABLE: [&str; 6] = ["mp3", "m4a", "aac", "wav", "aif", "aiff"];
/// Most folders remembered as added.
const MAX_REMEMBERED: usize = 500;

/// Answers whether the playlist named by the first argument exists.
#[cfg(not(windows))]
const HAS_PLAYLIST: &str = r#"on run argv
  set playlistName to item 1 of argv
  tell application "Music" to return exists user playlist playlistName
end run"#;

/// Adds the files after the first argument to the playlist it names, and
/// answers with the position of each one Music took. File names arrive as
/// arguments, so nothing in one can change the script.
#[cfg(not(windows))]
const ADD: &str = r#"on run argv
  set playlistName to item 1 of argv
  set taken to ""
  set lastItem to count of argv
  with timeout of 1800 seconds
    tell application "Music"
      if not (exists user playlist playlistName) then make new user playlist with properties {name:playlistName}
      set target to user playlist playlistName
    end tell
    repeat with i from 2 to lastItem
      try
        set songFile to (POSIX file (item i of argv)) as alias
        tell application "Music" to set addedTrack to add songFile to target
        if addedTrack is not missing value then set taken to taken & (i - 1) & linefeed
      end try
    end repeat
  end timeout
  return taken
end run"#;

/// How adding a folder went.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Added {
    /// Songs added now.
    pub added: usize,
    /// Songs added by an earlier press.
    pub already: usize,
    /// Files Apple Music can't play, such as FLAC or video.
    pub unplayable: usize,
    /// Songs Apple Music didn't take.
    pub refused: usize,
}

/// The files of one folder that were added, so pressing the button again
/// adds only what is new.
#[derive(Serialize, Deserialize)]
struct FolderSongs {
    name: String,
    songs: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Remembered {
    folders: Vec<FolderSongs>,
}

pub struct Music {
    ledger: PathBuf,
    /// The program that talks to the Music app, replaced in tests.
    #[cfg(not(windows))]
    osascript: PathBuf,
    busy: Mutex<()>,
}

impl Music {
    pub fn new(output: &Path) -> Self {
        Self {
            ledger: output.join("apple-music.json"),
            #[cfg(not(windows))]
            osascript: "/usr/bin/osascript".into(),
            busy: Mutex::new(()),
        }
    }

    /// Whether this computer has an Apple Music to add songs to.
    pub fn available(&self) -> bool {
        #[cfg(target_os = "macos")]
        return true;
        #[cfg(windows)]
        return intake_folder().is_some();
        #[cfg(not(any(target_os = "macos", windows)))]
        return false;
    }

    /// Add the songs in `folder` that weren't added before.
    pub fn add(&self, folder: &Path) -> io::Result<Added> {
        let _one_at_a_time = self
            .busy
            .try_lock()
            .map_err(|_| io::Error::other("Apple Music is still adding songs. Wait a moment."))?;
        let name = folder
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::other("That folder can’t be added."))?;
        let files = files_in(folder)?;
        let total = files.len();
        let songs: Vec<(PathBuf, String)> = files
            .into_iter()
            .filter(|(path, _)| is_playable(path))
            .filter_map(|(path, bytes)| {
                let mark = format!("{}:{bytes}", path.file_name()?.to_str()?);
                Some((path, mark))
            })
            .collect();
        let mut done = Added {
            unplayable: total - songs.len(),
            ..Added::default()
        };
        if songs.is_empty() {
            return Err(io::Error::other(
                "There are no songs in that folder that Apple Music can play.",
            ));
        }
        let still_there = self.keeps_earlier_songs(name)?;
        let (known, mut folders): (Vec<_>, Vec<_>) = self
            .read()
            .folders
            .into_iter()
            .partition(|folder| folder.name == name);
        let known: Vec<String> = known
            .into_iter()
            .filter(|_| still_there)
            .flat_map(|folder| folder.songs)
            .collect();
        let fresh: Vec<&(PathBuf, String)> = songs
            .iter()
            .filter(|(_, mark)| !known.contains(mark))
            .collect();
        done.already = songs.len() - fresh.len();
        if fresh.is_empty() {
            return Ok(done);
        }
        let paths: Vec<&Path> = fresh.iter().map(|(path, _)| path.as_path()).collect();
        let taken = self.hand_over(name, &paths)?;
        done.added = taken.len();
        done.refused = fresh.len() - taken.len();
        let marks = taken.iter().map(|index| fresh[*index].1.clone());
        let kept: Vec<String> = known.iter().cloned().chain(marks).collect();
        folders.push(FolderSongs {
            name: name.to_owned(),
            songs: kept,
        });
        let extra = folders.len().saturating_sub(MAX_REMEMBERED);
        folders.drain(..extra);
        self.write(&Remembered { folders })?;
        if done.added == 0 {
            return Err(io::Error::other(
                "Apple Music didn’t take those songs. Open it once, then try again.",
            ));
        }
        Ok(done)
    }

    /// Whether songs added before are still there. A playlist that was
    /// deleted starts over.
    #[cfg(not(windows))]
    fn keeps_earlier_songs(&self, name: &str) -> io::Result<bool> {
        Ok(self.script(HAS_PLAYLIST, name, &[])?.trim() == "true")
    }

    #[cfg(windows)]
    fn keeps_earlier_songs(&self, _name: &str) -> io::Result<bool> {
        Ok(true)
    }

    /// Give `files` to Apple Music. Returns which ones it took.
    #[cfg(not(windows))]
    fn hand_over(&self, name: &str, files: &[&Path]) -> io::Result<Vec<usize>> {
        let answer = self.script(ADD, name, files)?;
        let mut taken: Vec<usize> = answer
            .lines()
            .filter_map(|line| line.trim().parse::<usize>().ok()?.checked_sub(1))
            .filter(|index| *index < files.len())
            .collect();
        taken.sort_unstable();
        taken.dedup();
        Ok(taken)
    }

    #[cfg(windows)]
    fn hand_over(&self, _name: &str, files: &[&Path]) -> io::Result<Vec<usize>> {
        let intake = intake_folder().ok_or_else(|| {
            io::Error::other("Install Apple Music or iTunes and open it once, then try again.")
        })?;
        Ok(copy_into(&intake, files))
    }

    #[cfg(not(windows))]
    fn script(&self, script: &str, name: &str, files: &[&Path]) -> io::Result<String> {
        let output = Command::new(&self.osascript)
            .args(["-e", script, "--", name])
            .args(files)
            .output()
            .map_err(|_| io::Error::other("Apple Music isn’t on this computer."))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        Err(io::Error::other(if said.contains("-1743") {
            "Pawket isn’t allowed to use Music yet. Open System Settings › Privacy & Security › Automation and turn on Music."
        } else {
            "Apple Music didn’t answer. Open the Music app once, then try again."
        }))
    }

    /// An unreadable list starts over: the worst that happens is a song
    /// being added twice.
    fn read(&self) -> Remembered {
        fs::read(&self.ledger)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write(&self, remembered: &Remembered) -> io::Result<()> {
        let parent = self.ledger.parent().unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut file, remembered)?;
        file.flush()?;
        file.persist(&self.ledger)?;
        Ok(())
    }
}

fn is_playable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| PLAYABLE.contains(&extension.to_ascii_lowercase().as_str()))
}

/// The folder Apple Music or iTunes takes new songs from. Its exact name
/// depends on the app and its version, so look for it.
#[cfg(any(windows, test))]
fn intake_in(music: &Path) -> Option<PathBuf> {
    const DEPTH: usize = 3;
    fn search(folder: &Path, depth: usize) -> Option<PathBuf> {
        let folders: Vec<PathBuf> = fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        let named = folders.iter().find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("Automatically Add to "))
        });
        named.cloned().or_else(|| {
            (depth > 1)
                .then(|| folders.iter().find_map(|path| search(path, depth - 1)))
                .flatten()
        })
    }
    ["Apple Music", "iTunes"]
        .iter()
        .find_map(|app| search(&music.join(app), DEPTH))
}

#[cfg(windows)]
fn intake_folder() -> Option<PathBuf> {
    intake_in(&PathBuf::from(std::env::var_os("USERPROFILE")?).join("Music"))
}

/// Copy `files` into `intake`, never replacing one still waiting there.
/// Each appears under its name only once it is whole.
#[cfg(any(windows, test))]
fn copy_into(intake: &Path, files: &[&Path]) -> Vec<usize> {
    let copy = |file: &Path| -> io::Result<()> {
        let name = file.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let mut waiting = tempfile::Builder::new()
            .prefix("pawket-")
            .suffix(".part")
            .tempfile_in(intake.parent().unwrap_or(intake))?;
        io::copy(&mut fs::File::open(file)?, &mut waiting)?;
        waiting.persist_noclobber(intake.join(name))?;
        Ok(())
    };
    files
        .iter()
        .enumerate()
        .filter(|(_, file)| copy(file).is_ok())
        .map(|(index, _)| index)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Music app keeps some words for itself, which only the real
    /// AppleScript compiler knows. This doesn't open the app or run anything.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_scripts_are_valid_for_the_real_music_app() -> io::Result<()> {
        if !Path::new("/System/Applications/Music.app").exists() {
            return Ok(());
        }
        let directory = tempfile::tempdir()?;
        for script in [HAS_PLAYLIST, ADD] {
            let compiled = std::process::Command::new("/usr/bin/osacompile")
                .arg("-o")
                .arg(directory.path().join("script.scpt"))
                .args(["-e", script])
                .output()?;
            assert!(
                compiled.status.success(),
                "{}",
                String::from_utf8_lossy(&compiled.stderr)
            );
        }
        Ok(())
    }

    #[test]
    fn finds_the_folder_windows_takes_songs_from() -> io::Result<()> {
        let music = tempfile::tempdir()?;
        assert_eq!(intake_in(music.path()), None);
        let itunes = music
            .path()
            .join("iTunes/iTunes Media/Automatically Add to iTunes");
        fs::create_dir_all(&itunes)?;
        assert_eq!(intake_in(music.path()), Some(itunes.clone()));
        let apple = music
            .path()
            .join("Apple Music/Media/Automatically Add to Music");
        fs::create_dir_all(&apple)?;
        assert_eq!(intake_in(music.path()), Some(apple.clone()));

        let song = music.path().join("song.mp3");
        fs::write(&song, b"sound")?;
        assert_eq!(copy_into(&apple, &[&song]), [0]);
        assert_eq!(fs::read(apple.join("song.mp3"))?, b"sound");
        // One still waiting there is left alone.
        assert_eq!(copy_into(&apple, &[&song]), [] as [usize; 0]);
        Ok(())
    }

    /// Stands in for the Music app: playlists are text files of songs.
    #[cfg(unix)]
    fn pretend_music(directory: &Path) -> io::Result<Music> {
        use std::os::unix::fs::PermissionsExt;
        let program = directory.join("osascript");
        fs::write(
            &program,
            r#"#!/bin/sh
[ -e "$(dirname "$0")/denied" ] && { echo "Not authorized (-1743)" >&2; exit 1; }
script="$2"; list="$(dirname "$0")/$4.playlist"; shift 4
case "$script" in *"set taken"*) ;; *) [ -e "$list" ] && echo true || echo false; exit;; esac
n=0
for song in "$@"; do
  n=$((n + 1))
  case "$song" in *broken*) continue;; esac
  echo "$song" >> "$list"; echo "$n"
done
"#,
        )?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755))?;
        Ok(Music {
            osascript: program,
            ..Music::new(directory)
        })
    }

    #[cfg(unix)]
    #[test]
    fn only_new_songs_are_added_until_the_playlist_is_deleted() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        let library = tempfile::tempdir()?;
        let folder = library.path().join("ipod music");
        fs::create_dir(&folder)?;
        let music = pretend_music(config.path())?;
        fs::write(folder.join("notes.flac"), b"1")?;
        assert!(music.add(&folder).is_err(), "nothing Apple Music plays");
        for name in ["one.mp3", "it's \"two\".M4A", "broken.mp3"] {
            fs::write(folder.join(name), name)?;
        }
        let first = music.add(&folder)?;
        assert_eq!(
            first,
            Added {
                added: 2,
                already: 0,
                unplayable: 1,
                refused: 1
            }
        );
        fs::remove_file(folder.join("broken.mp3"))?;
        fs::write(folder.join("three.mp3"), b"3")?;
        let second = music.add(&folder)?;
        assert_eq!((second.added, second.already), (1, 2));
        let third = music.add(&folder)?;
        assert_eq!((third.added, third.already), (0, 3));
        let list = config.path().join("ipod music.playlist");
        assert_eq!(fs::read_to_string(&list)?.lines().count(), 3);
        fs::remove_file(&list)?;
        assert_eq!(music.add(&folder)?.added, 3);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_permission_says_where_to_turn_it_on() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        let library = tempfile::tempdir()?;
        fs::write(library.path().join("one.mp3"), b"1")?;
        fs::write(config.path().join("denied"), b"")?;
        let error = pretend_music(config.path())?
            .add(library.path())
            .unwrap_err();
        assert!(error.to_string().contains("Automation"), "{error}");
        Ok(())
    }
}
