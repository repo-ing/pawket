//! Finds optional helper programs (FFmpeg, yt-dlp), so `pawket serve` works
//! without flags when they are installed.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

/// Add the places helpers usually are to PATH, after everything already in it.
/// An app opened from the Dock starts Pawket with a PATH that has none of them,
/// and yt-dlp looks for Deno there too. Call before any thread starts.
pub(crate) fn widen_path() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(wider) = wider(&path, usual_places()) {
        std::env::set_var("PATH", wider);
    }
}

/// `path` with those of `places` that exist and aren't in it, if there are any.
fn wider(path: &OsStr, places: Vec<PathBuf>) -> Option<OsString> {
    // An empty PATH would otherwise turn into an empty entry: the current folder.
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path)
        .filter(|_| !path.is_empty())
        .collect();
    let known = dirs.len();
    for place in places {
        if place.is_dir() && !dirs.contains(&place) {
            dirs.push(place);
        }
    }
    (dirs.len() > known)
        .then(|| std::env::join_paths(dirs).ok())
        .flatten()
}

fn usual_places() -> Vec<PathBuf> {
    let program = std::env::current_exe().ok();
    let mut places: Vec<PathBuf> = program.as_deref().and_then(bundled).into_iter().collect();
    if cfg!(unix) {
        places.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        // Where pipx puts yt-dlp.
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
        places.extend(home.map(|home| Path::new(&home).join(".local/bin")));
    }
    places
}

/// Where Pawket's own Mac and Windows apps keep the helpers they come with.
fn bundled(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    if cfg!(windows) {
        Some(folder.join("media-tools"))
    } else {
        folder
            .ends_with("Pawket.app/Contents/Helpers")
            .then(|| folder.to_path_buf())
    }
}

/// The first executable called `name` in `dirs`.
pub(crate) fn find_in<I>(dirs: I, name: &str) -> Option<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    dirs.into_iter()
        .map(|dir| dir.join(&file))
        .find(|candidate| is_executable(candidate))
}

/// The first executable called `name` on PATH.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_in(std::env::split_paths(&path), name)
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widens_path_with_places_that_exist_and_are_new() {
        let known = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let (known, new) = (known.path().to_path_buf(), new.path().to_path_buf());
        let missing = new.join("missing");
        let split = |path: OsString| std::env::split_paths(&path).collect::<Vec<_>>();
        let places = || vec![known.clone(), missing.clone(), new.clone()];
        let wide = wider(known.as_os_str(), places()).map(split);
        assert_eq!(wide, Some(vec![known.clone(), new.clone()]));
        assert_eq!(wider(known.as_os_str(), vec![known.clone()]), None);
        // Never the current folder.
        let wide = wider(OsStr::new(""), places()).map(split);
        assert_eq!(wide, Some(vec![known.clone(), new.clone()]));
    }

    #[test]
    fn finds_the_apps_own_helpers() {
        if cfg!(windows) {
            assert_eq!(
                bundled(Path::new(r"C:\Pawket\pawket.exe")),
                Some(PathBuf::from(r"C:\Pawket\media-tools"))
            );
        } else {
            let helpers = "/Applications/Pawket.app/Contents/Helpers";
            let program = Path::new(helpers).join("pawket");
            assert_eq!(bundled(&program), Some(PathBuf::from(helpers)));
            assert_eq!(bundled(Path::new("/home/a/Downloads/pawket")), None);
        }
    }

    #[test]
    fn finds_the_first_executable_and_skips_plain_files() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        std::fs::write(first.path().join(name), b"not executable").unwrap();
        let wanted = second.path().join(name);
        std::fs::write(&wanted, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&wanted, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let dirs = || vec![first.path().to_path_buf(), second.path().to_path_buf()];
        if cfg!(unix) {
            assert_eq!(find_in(dirs(), "yt-dlp"), Some(wanted));
        }
        assert_eq!(find_in(dirs(), "ffmpeg"), None);
        assert_eq!(find_in(Vec::new(), "yt-dlp"), None);
    }
}
