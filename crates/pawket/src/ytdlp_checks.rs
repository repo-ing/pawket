//! Remembering which yt-dlp files ran, so Pawket needn't start yt-dlp just
//! to ask its version every time it starts. A check is reused only for the
//! same file, unchanged (same size and modification time), for a day; after
//! that, or after any change, yt-dlp is asked again.

use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "checks.json";
/// How long a check stays good for a file that hasn't changed.
const KEEP_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// Checks kept: the found copy, the updated one, and a few older ones.
const MAX_CHECKS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Check {
    path: PathBuf,
    size: u64,
    modified_s: u64,
    modified_ns: u32,
    version: String,
    checked_at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    checks: Vec<Check>,
}

/// The file's identity: where it really is, its size and when it changed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fingerprint {
    path: PathBuf,
    size: u64,
    modified_s: u64,
    modified_ns: u32,
}

fn fingerprint(executable: &Path) -> Option<Fingerprint> {
    let path = std::fs::canonicalize(executable).ok()?;
    let metadata = std::fs::metadata(&path).ok()?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(Fingerprint {
        path,
        size: metadata.len(),
        modified_s: modified.as_secs(),
        modified_ns: modified.subsec_nanos(),
    })
}

impl Check {
    fn matches(&self, file: &Fingerprint) -> bool {
        self.path == file.path
            && self.size == file.size
            && self.modified_s == file.modified_s
            && self.modified_ns == file.modified_ns
    }

    fn fresh(&self, now: u64) -> bool {
        // A clock set back makes `checked_at` lie in the future: check again.
        self.checked_at <= now && now - self.checked_at < KEEP_FOR.as_secs()
    }
}

/// Past checks, kept in Pawket's yt-dlp folder.
#[derive(Clone, Debug)]
pub(crate) struct Checks {
    dir: PathBuf,
}

impl Checks {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The version an earlier check found for this file, if the file hasn't
    /// changed since and the check is less than a day old.
    pub(crate) fn known(&self, executable: &Path) -> Option<String> {
        let file = fingerprint(executable)?;
        let now = now();
        self.load()
            .checks
            .into_iter()
            .find(|check| check.matches(&file) && check.fresh(now))
            .map(|check| check.version)
    }

    /// Note that this file ran and printed `version`. Best effort: a check
    /// that can't be saved is simply made again next time.
    pub(crate) fn remember(&self, executable: &Path, version: &str) {
        let Some(file) = fingerprint(executable) else {
            return;
        };
        let check = Check {
            path: file.path.clone(),
            size: file.size,
            modified_s: file.modified_s,
            modified_ns: file.modified_ns,
            version: version.to_owned(),
            checked_at: now(),
        };
        let others = self
            .load()
            .checks
            .into_iter()
            .filter(|old| old.path != file.path);
        let checks = std::iter::once(check)
            .chain(others)
            .take(MAX_CHECKS)
            .collect();
        let _ = self.save(&Record { checks });
    }

    /// Drop any check of this file, so the next start asks yt-dlp again.
    pub(crate) fn forget(&self, executable: &Path) {
        let Ok(path) = std::fs::canonicalize(executable) else {
            return;
        };
        let record = self.load();
        if record.checks.iter().any(|check| check.path == path) {
            let checks = record
                .checks
                .into_iter()
                .filter(|check| check.path != path)
                .collect();
            let _ = self.save(&Record { checks });
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    fn load(&self) -> Record {
        std::fs::read(self.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Through a temporary file and a rename, readable by this user only.
    fn save(&self, record: &Record) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer_pretty(&mut file, record)?;
        file.as_file().sync_all()?;
        file.persist(self.path())?;
        Ok(())
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Checks, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let checks = Checks::new(dir.path().join("state"));
        let program = dir.path().join("yt-dlp");
        std::fs::write(&program, "#!/bin/sh\necho 2026.12.12\n").unwrap();
        (dir, checks, program)
    }

    #[test]
    fn a_check_is_reused_for_the_same_unchanged_file() {
        let (_dir, checks, program) = setup();
        assert_eq!(checks.known(&program), None);
        checks.remember(&program, "2026.12.12");
        assert_eq!(checks.known(&program).as_deref(), Some("2026.12.12"));
    }

    #[test]
    fn a_changed_file_is_checked_again() {
        let (_dir, checks, program) = setup();
        checks.remember(&program, "2026.12.12");
        std::fs::write(&program, "#!/bin/sh\necho 2027.01.01 # a new build\n").unwrap();
        assert_eq!(checks.known(&program), None);
    }

    #[test]
    fn another_file_or_a_missing_one_is_not_known() {
        let (dir, checks, program) = setup();
        checks.remember(&program, "2026.12.12");
        let other = dir.path().join("other");
        std::fs::copy(&program, &other).unwrap();
        assert_eq!(checks.known(&other), None);
        std::fs::remove_file(&program).unwrap();
        assert_eq!(checks.known(&program), None);
    }

    #[test]
    fn a_check_older_than_a_day_or_from_the_future_is_not_used() {
        let (_dir, checks, program) = setup();
        checks.remember(&program, "2026.12.12");
        let mut record = checks.load();
        record.checks[0].checked_at = now() - KEEP_FOR.as_secs() - 1;
        checks.save(&record).unwrap();
        assert_eq!(checks.known(&program), None);
        record.checks[0].checked_at = now() + 3_600;
        checks.save(&record).unwrap();
        assert_eq!(checks.known(&program), None);
    }

    #[test]
    fn a_forgotten_check_is_made_again() {
        let (dir, checks, program) = setup();
        let other = dir.path().join("other");
        std::fs::copy(&program, &other).unwrap();
        checks.remember(&program, "2026.12.12");
        checks.remember(&other, "2026.12.12");
        checks.forget(&program);
        assert_eq!(checks.known(&program), None);
        assert_eq!(checks.known(&other).as_deref(), Some("2026.12.12"));
    }

    #[test]
    fn a_damaged_record_is_ignored_and_replaced() {
        let (_dir, checks, program) = setup();
        std::fs::create_dir_all(&checks.dir).unwrap();
        std::fs::write(checks.path(), "{not json").unwrap();
        assert_eq!(checks.known(&program), None);
        checks.remember(&program, "2026.12.12");
        assert_eq!(checks.known(&program).as_deref(), Some("2026.12.12"));
    }

    #[test]
    fn keeps_one_check_per_file_and_a_few_files() {
        let (dir, checks, program) = setup();
        checks.remember(&program, "2026.11.23");
        checks.remember(&program, "2026.12.12");
        assert_eq!(checks.load().checks.len(), 1);
        for number in 0..MAX_CHECKS + 3 {
            let copy = dir.path().join(format!("copy-{number}"));
            std::fs::copy(&program, &copy).unwrap();
            checks.remember(&copy, "2026.12.12");
        }
        let kept = checks.load().checks;
        assert_eq!(kept.len(), MAX_CHECKS);
        assert!(kept[0].path.ends_with(format!("copy-{}", MAX_CHECKS + 2)));
    }

    #[cfg(unix)]
    #[test]
    fn the_record_is_readable_by_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, checks, program) = setup();
        checks.remember(&program, "2026.12.12");
        let mode = std::fs::metadata(checks.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
