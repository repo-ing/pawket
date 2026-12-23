use crate::{PawketError, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tempfile::{TempDir, TempPath};
use tokio::io::AsyncWriteExt;

/// A file whose lock ends when this is dropped. Closing the file isn't
/// enough: a program started at that moment has a copy of it for an instant,
/// and the lock would last as long.
pub struct Locked(std::fs::File);

impl Locked {
    /// Nothing when someone else holds the lock.
    pub fn new(file: std::fs::File) -> Option<Self> {
        file.try_lock().is_ok().then_some(Self(file))
    }
}

impl std::ops::Deref for Locked {
    type Target = std::fs::File;

    fn deref(&self) -> &std::fs::File {
        &self.0
    }
}

impl std::ops::DerefMut for Locked {
    fn deref_mut(&mut self) -> &mut std::fs::File {
        &mut self.0
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// How the names of temporary files and folders start.
pub(crate) const TEMPORARY: &str = ".pawket-part-";
/// How the names of a stream's files start, which a later save resumes.
pub(crate) const STREAM: &str = ".pawket-stream-";
/// Everything `clear_abandoned` may delete. Up to 0.4.0, yt-dlp worked in
/// folders with a name of their own.
const CLEARED: [&str; 3] = [TEMPORARY, STREAM, ".pawket-ytdlp-"];
/// What nothing has touched for this long belongs to a save nobody finished:
/// Pawket was killed before it could clean up.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// The most characters of a title in a file's name.
const MAX_NAME_CHARS: usize = 100;

/// A title with an ending that says what the file is, such as "frame 1500ms".
/// A long title is cut short, so that the ending is always there.
pub(crate) fn with_ending(title: &str, ending: &str) -> String {
    let room = MAX_NAME_CHARS.saturating_sub(ending.chars().count() + 1);
    let title: String = title.chars().take(room).collect();
    format!("{title} {ending}")
}

pub fn safe_basename(title: &str) -> String {
    let mut name: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(MAX_NAME_CHARS)
        .collect();
    name = name.trim_matches('-').to_string();
    while name.contains("--") {
        name = name.replace("--", "-");
    }
    if name.is_empty() {
        name = "media".into();
    }
    // All final names also receive an explicit extension. Prefix reserved DOS
    // names so the same downloads work when a source tree is used on Windows.
    let upper = name.to_ascii_uppercase();
    if [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ]
    .contains(&upper.as_str())
    {
        name.insert_str(0, "media-");
    }
    name
}

pub async fn create_temporary(directory: &Path) -> Result<(tokio::fs::File, TempPath)> {
    tokio::fs::create_dir_all(directory).await?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(TEMPORARY);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The committed hard link retains the usual output-file permissions.
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let temporary = builder.tempfile_in(directory)?;
    let (file, path) = temporary.into_parts();
    Ok((tokio::fs::File::from_std(file), path))
}

/// A folder in `directory` for files that are only needed for a while. It
/// goes when dropped; one that a killed Pawket left goes a day later.
pub fn temporary_folder(directory: &Path) -> Result<TempDir> {
    std::fs::create_dir_all(directory)?;
    clear_abandoned(directory);
    Ok(tempfile::Builder::new()
        .prefix(TEMPORARY)
        .tempdir_in(directory)?)
}

/// Remove the temporary files and folders that nobody has touched for a day.
pub(crate) fn clear_abandoned(directory: &Path) {
    let now = SystemTime::now();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // Neither of these follows a link: what it leads to isn't Pawket's.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let ours = CLEARED.iter().any(|prefix| name.starts_with(prefix));
        if !ours || !is_abandoned(&entry.path(), now) {
            continue;
        }
        let _ = if kind.is_dir() {
            std::fs::remove_dir_all(entry.path())
        } else {
            std::fs::remove_file(entry.path())
        };
    }
}

/// Whether nothing at `path`, or anywhere in it, changed in the last day.
/// Writing to a file doesn't change the time of the folder it is in.
fn is_abandoned(path: &Path, now: SystemTime) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let old = metadata
        .modified()
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|age| age > ABANDONED_AFTER);
    if !old || !metadata.is_dir() {
        return old;
    }
    std::fs::read_dir(path).is_ok_and(|entries| {
        entries
            .into_iter()
            .all(|entry| entry.is_ok_and(|entry| is_abandoned(&entry.path(), now)))
    })
}

/// A temporary file with a name of its own, in place of one a stopped save
/// left. That one is unlinked first: a program that outlived the save may
/// still be writing to it.
pub(crate) fn create_named(path: &Path) -> Result<(std::fs::File, TempPath)> {
    let _ = std::fs::remove_file(path);
    let file = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(path)?;
    Ok((file, TempPath::try_from_path(path)?))
}

pub async fn commit_temporary(
    temp: &Path,
    directory: &Path,
    title: &str,
    extension: &str,
) -> Result<PathBuf> {
    for name in file_names(title, extension)? {
        let destination = directory.join(name);
        // hard_link atomically fails if the destination already exists; unlike
        // rename, it cannot clobber an existing download in a race. It is
        // quick and not awaited: a call cancelled right here would leave a
        // file that the caller never learns of and never counts.
        match std::fs::hard_link(temp, &destination) {
            Ok(()) => return Ok(destination),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(name_taken())
}

/// Save text as a new file. `contents` is given the file's final name, so a
/// document can state its own.
pub async fn save_document(
    directory: &Path,
    title: &str,
    extension: &str,
    contents: impl Fn(&str) -> Result<String>,
) -> Result<(PathBuf, u64)> {
    for name in file_names(title, extension)? {
        let destination = directory.join(&name);
        if tokio::fs::symlink_metadata(&destination).await.is_ok() {
            continue;
        }
        let text = contents(&name)?;
        let (mut file, temporary) = create_temporary(directory).await?;
        file.write_all(text.as_bytes()).await?;
        file.sync_all().await?;
        drop(file);
        match std::fs::hard_link(&temporary, &destination) {
            Ok(()) => return Ok((destination, text.len() as u64)),
            // Taken since the look above: the text must state the next name.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(name_taken())
}

/// The names a file with this title may get, first choice first.
fn file_names(title: &str, extension: &str) -> Result<impl Iterator<Item = String>> {
    let name = safe_basename(title);
    let extension: String = extension
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if extension.is_empty() {
        return Err(PawketError::NotMedia);
    }
    Ok((0..1000).map(move |count| match count {
        0 => format!("{name}.{extension}"),
        _ => format!("{name}-{count}.{extension}"),
    }))
}

fn name_taken() -> PawketError {
    PawketError::Storage("Too many downloads already have this filename".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_document_states_the_name_it_was_saved_under() {
        let folder = tempfile::tempdir().unwrap();
        for expected in ["My-talk-ingest.json", "My-talk-ingest-1.json"] {
            let (path, bytes) = save_document(folder.path(), "My talk ingest", "json", |name| {
                Ok(name.into())
            })
            .await
            .unwrap();
            assert_eq!(path, folder.path().join(expected));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
            assert_eq!(bytes, expected.len() as u64);
        }
        // Nothing temporary is left behind.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn filenames_cannot_escape_download_directory() {
        for title in [
            "../../secret",
            "C:\\Windows\\system32",
            "/etc/passwd",
            "🪲",
            "\0\r\n",
            "CON",
            "...",
        ] {
            let name = safe_basename(title);
            assert!(!name.contains('/') && !name.contains('\\'));
            assert!(!name.contains('.') && !name.is_empty());
            assert_ne!(name, "CON");
        }
    }

    #[tokio::test]
    async fn commits_without_clobbering_and_keeps_bytes() {
        use tokio::io::AsyncWriteExt;
        let dir = tempfile::tempdir().unwrap();
        let (mut file, temp) = create_temporary(dir.path()).await.unwrap();
        file.write_all(b"new-media").await.unwrap();
        file.sync_all().await.unwrap();
        drop(file);
        tokio::fs::write(dir.path().join("clip.mp4"), b"original")
            .await
            .unwrap();
        let committed = commit_temporary(&temp, dir.path(), "clip", "mp4")
            .await
            .unwrap();
        assert_eq!(committed.file_name().unwrap(), "clip-1.mp4");
        assert_eq!(
            tokio::fs::read(dir.path().join("clip.mp4")).await.unwrap(),
            b"original"
        );
        assert_eq!(tokio::fs::read(committed).await.unwrap(), b"new-media");
    }

    #[test]
    fn a_long_title_leaves_room_for_the_ending() {
        let long = "word ".repeat(60);
        for ending in ["thumbnail", "frame 1500ms", "clip 604800000ms-604800001ms"] {
            let name = safe_basename(&with_ending(&long, ending));
            assert!(name.starts_with("word-word"), "{name}");
            assert!(name.ends_with(&ending.replace(' ', "-")), "{name}");
            assert!(name.len() <= MAX_NAME_CHARS, "{name}");
        }
        // Letters of several bytes are counted as one, as in the name itself.
        let name = safe_basename(&with_ending(&"é".repeat(300), "frame 0ms"));
        assert_eq!(name, "frame-0ms");
        assert_eq!(with_ending("My talk", "frame 0ms"), "My talk frame 0ms");
    }

    #[test]
    fn abandoned_files_and_folders_go_and_everything_else_stays() {
        let folder = tempfile::tempdir().unwrap();
        let old = SystemTime::now() - ABANDONED_AFTER - Duration::from_secs(60);
        let age = |path: &Path| {
            // Windows opens a folder only with a flag, so its time stays.
            if let Ok(file) = std::fs::File::open(path) {
                let _ = file.set_modified(old);
            }
        };
        let make = |name: &str, held: Option<&str>, aged: bool| {
            let path = folder.path().join(name);
            match held {
                None => std::fs::write(&path, "x").unwrap(),
                Some(held) => {
                    std::fs::create_dir_all(path.join("deep")).unwrap();
                    let held = path.join("deep").join(held);
                    std::fs::write(&held, "x").unwrap();
                    if aged {
                        let file = std::fs::File::options().write(true).open(&held);
                        file.unwrap().set_modified(old).unwrap();
                    }
                    age(&path.join("deep"));
                }
            }
            age(&path);
        };
        make(".pawket-part-file", None, true);
        make(".pawket-stream-old.part", None, true);
        make(".pawket-part-killed", Some("talk.mp4"), true);
        make(".pawket-ytdlp-killed", Some("video.mp4"), true);
        // Its folder is as old, but this file is still being written.
        make(".pawket-part-busy", Some("talk.mp4"), false);
        make("Holiday", Some("talk.mp4"), true);
        make("talk.mp4", None, true);
        std::fs::write(folder.path().join(".pawket-part-new"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            folder.path().join("Holiday"),
            folder.path().join(".pawket-part-busy/link"),
        )
        .unwrap();

        clear_abandoned(folder.path());
        let mut left: Vec<String> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        #[cfg(unix)]
        assert_eq!(
            left,
            [
                ".pawket-part-busy",
                ".pawket-part-new",
                "Holiday",
                "talk.mp4"
            ]
        );
        assert!(left.contains(&"Holiday".to_string()));
        assert!(folder.path().join("Holiday/deep/talk.mp4").exists());
        assert!(folder
            .path()
            .join(".pawket-part-busy/deep/talk.mp4")
            .exists());
    }

    /// A link that Pawket's own folder holds goes; what it leads to doesn't.
    #[cfg(unix)]
    #[test]
    fn clearing_never_follows_a_link() {
        let (folder, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let theirs = elsewhere.path().join("photo.jpg");
        std::fs::write(&theirs, "x").unwrap();
        let link = folder.path().join(".pawket-part-link");
        std::os::unix::fs::symlink(elsewhere.path(), &link).unwrap();
        let old = SystemTime::now() - ABANDONED_AFTER - Duration::from_secs(60);
        for path in [&theirs, elsewhere.path()] {
            let opened = std::fs::File::open(path).unwrap();
            opened.set_modified(old).unwrap();
        }
        // The link itself is new, whatever it leads to is old.
        clear_abandoned(folder.path());
        assert!(link.symlink_metadata().is_ok());
        let past = std::process::Command::new("touch")
            .args(["-h", "-t", "202001010000"])
            .arg(&link)
            .status();
        assert!(past.unwrap().success());
        clear_abandoned(folder.path());
        assert!(link.symlink_metadata().is_err());
        assert!(theirs.exists());
    }

    #[tokio::test]
    async fn unique_temporary_files_do_not_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let (_, first) = create_temporary(dir.path()).await.unwrap();
        let (_, second) = create_temporary(dir.path()).await.unwrap();
        assert_ne!(&*first, &*second);
    }
}
