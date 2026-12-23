use crate::{PawketError, Result};
use std::path::{Path, PathBuf};
use tempfile::TempPath;
use tokio::io::AsyncWriteExt;

/// A file whose lock ends when this is dropped. Closing the file isn't
/// enough: a program started at that moment has a copy of it for an instant,
/// and the lock would last as long.
pub(crate) struct Locked(std::fs::File);

impl Locked {
    /// Nothing when someone else holds the lock.
    pub(crate) fn new(file: std::fs::File) -> Option<Self> {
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

/// How the names of temporary files start.
pub(crate) const TEMPORARY: &str = ".pawket-part-";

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
        .take(100)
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
        // rename, it cannot clobber an existing download in a race.
        match tokio::fs::hard_link(temp, &destination).await {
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
        match tokio::fs::hard_link(&temporary, &destination).await {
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

    #[tokio::test]
    async fn unique_temporary_files_do_not_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let (_, first) = create_temporary(dir.path()).await.unwrap();
        let (_, second) = create_temporary(dir.path()).await.unwrap();
        assert_ne!(&*first, &*second);
    }
}
