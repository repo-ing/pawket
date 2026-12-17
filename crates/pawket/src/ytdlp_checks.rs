//! Remembering which yt-dlp and FFmpeg files ran, so one-off commands
//! needn't start yt-dlp just to ask its version, or FFmpeg to list its
//! encoders. A check is reused only for the same file, unchanged, for a
//! day; after that, after any change, or after a failure, it is made again.

use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "checks.json";
/// Records from another layout, or another set of rules, are ignored.
const FORMAT: u32 = 1;
/// How long a check stays good for a file that hasn't changed.
const KEEP_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// Checks kept: the found copy, the updated one, and a few older ones.
const MAX_CHECKS: usize = 8;
/// A record larger than this isn't Pawket's and is ignored.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// A file's identity: where it really is, its size and when it changed.
/// On Unix also its device, inode and status-change time, which change even
/// when a copy keeps the old modification time, or only the mode changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Fingerprint {
    path: PathBuf,
    size: u64,
    modified_s: u64,
    modified_ns: u32,
    device: u64,
    inode: u64,
    changed_s: i64,
    changed_ns: i64,
}

impl Fingerprint {
    /// Identify the file `executable` leads to, following links.
    pub(crate) fn of(executable: &Path) -> Option<Self> {
        let path = std::fs::canonicalize(executable).ok()?;
        let metadata = std::fs::metadata(&path).ok()?;
        let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let (device, inode, changed_s, changed_ns) = status(&metadata);
        Some(Self {
            path,
            size: metadata.len(),
            modified_s: modified.as_secs(),
            modified_ns: modified.subsec_nanos(),
            device,
            inode,
            changed_s,
            changed_ns,
        })
    }

    /// The file's real path, links followed.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(unix)]
fn status(metadata: &std::fs::Metadata) -> (u64, u64, i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    )
}

#[cfg(not(unix))]
fn status(_: &std::fs::Metadata) -> (u64, u64, i64, i64) {
    (0, 0, 0, 0)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Check {
    #[serde(flatten)]
    file: Fingerprint,
    version: String,
    checked_at: u64,
}

impl Check {
    fn fresh(&self, now: u64) -> bool {
        // A clock set back makes `checked_at` lie in the future: check again.
        self.checked_at <= now && now - self.checked_at < KEEP_FOR.as_secs()
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    format: u32,
    checks: Vec<Check>,
}

impl Record {
    fn new(checks: Vec<Check>) -> Self {
        Self {
            format: FORMAT,
            checks,
        }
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

    /// The version an earlier check found for exactly this file, if that
    /// check is less than a day old.
    pub(crate) fn known(&self, file: &Fingerprint) -> Option<String> {
        let now = now();
        self.load()
            .into_iter()
            .find(|check| &check.file == file && check.fresh(now))
            .map(|check| check.version)
    }

    /// Note that `file`, identified before it was asked, printed `version`.
    /// Best effort: a check that can't be saved is made again next time.
    pub(crate) fn remember(&self, file: Fingerprint, version: &str) {
        let others: Vec<Check> = self
            .load()
            .into_iter()
            .filter(|old| old.file.path != file.path)
            .collect();
        let check = Check {
            file,
            version: version.to_owned(),
            checked_at: now(),
        };
        let checks = std::iter::once(check)
            .chain(others)
            .take(MAX_CHECKS)
            .collect();
        let _ = self.save(&Record::new(checks));
    }

    /// Drop any check of this file, so it is asked again next time.
    pub(crate) fn forget(&self, executable: &Path) {
        let Ok(path) = std::fs::canonicalize(executable) else {
            return;
        };
        let checks = self.load();
        if checks.iter().any(|check| check.file.path == path) {
            let kept = checks
                .into_iter()
                .filter(|check| check.file.path != path)
                .collect();
            let _ = self.save(&Record::new(kept));
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    fn load(&self) -> Vec<Check> {
        let Ok(file) = std::fs::File::open(self.path()) else {
            return Vec::new();
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_RECORD_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_RECORD_BYTES
        {
            return Vec::new();
        }
        serde_json::from_slice::<Record>(&bytes)
            .ok()
            .filter(|record| record.format == FORMAT)
            .map(|record| record.checks)
            .unwrap_or_default()
    }

    /// Through a temporary file and a rename, so a reader sees the old
    /// record or the new one, never part of it; readable by this user only.
    /// Not synced to disk: losing it costs one check.
    fn save(&self, record: &Record) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer_pretty(&mut file, record)?;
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

    fn known(checks: &Checks, program: &Path) -> Option<String> {
        checks.known(&Fingerprint::of(program)?)
    }

    fn remember(checks: &Checks, program: &Path, version: &str) {
        checks.remember(Fingerprint::of(program).unwrap(), version);
    }

    fn rewrite(checks: &Checks, change: impl FnOnce(&mut Record)) {
        let mut record = Record::new(checks.load());
        change(&mut record);
        checks.save(&record).unwrap();
    }

    #[test]
    fn a_check_is_reused_for_the_same_unchanged_file() {
        let (_dir, checks, program) = setup();
        assert_eq!(known(&checks, &program), None);
        remember(&checks, &program, "2026.12.12");
        assert_eq!(known(&checks, &program).as_deref(), Some("2026.12.12"));
    }

    #[test]
    fn a_changed_file_is_checked_again() {
        let (_dir, checks, program) = setup();
        remember(&checks, &program, "2026.12.12");
        std::fs::write(&program, "#!/bin/sh\necho 2027.01.01 # a new build\n").unwrap();
        assert_eq!(known(&checks, &program), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_same_size_copy_that_keeps_the_old_time_is_checked_again() {
        let (_dir, checks, program) = setup();
        let modified = std::fs::metadata(&program).unwrap().modified().unwrap();
        remember(&checks, &program, "2026.12.12");
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&program, "#!/bin/sh\necho 2027.01.01\n").unwrap();
        let file = std::fs::File::options().write(true).open(&program).unwrap();
        file.set_modified(modified).unwrap();
        assert_eq!(known(&checks, &program), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_permission_change_is_checked_again() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, checks, program) = setup();
        remember(&checks, &program, "2026.12.12");
        std::thread::sleep(Duration::from_millis(20));
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(known(&checks, &program), None);
    }

    #[test]
    fn another_file_or_a_missing_one_is_not_known() {
        let (dir, checks, program) = setup();
        remember(&checks, &program, "2026.12.12");
        let other = dir.path().join("other");
        std::fs::copy(&program, &other).unwrap();
        assert_eq!(known(&checks, &other), None);
        std::fs::remove_file(&program).unwrap();
        assert_eq!(known(&checks, &program), None);
    }

    #[test]
    fn a_check_older_than_a_day_or_from_the_future_is_not_used() {
        let (_dir, checks, program) = setup();
        remember(&checks, &program, "2026.12.12");
        rewrite(&checks, |record| {
            record.checks[0].checked_at = now() - KEEP_FOR.as_secs() - 1;
        });
        assert_eq!(known(&checks, &program), None);
        rewrite(&checks, |record| {
            record.checks[0].checked_at = now() + 3_600
        });
        assert_eq!(known(&checks, &program), None);
    }

    #[test]
    fn a_forgotten_check_is_made_again() {
        let (dir, checks, program) = setup();
        let other = dir.path().join("other");
        std::fs::copy(&program, &other).unwrap();
        remember(&checks, &program, "2026.12.12");
        remember(&checks, &other, "2026.12.12");
        checks.forget(&program);
        assert_eq!(known(&checks, &program), None);
        assert_eq!(known(&checks, &other).as_deref(), Some("2026.12.12"));
    }

    #[test]
    fn a_damaged_or_foreign_record_is_ignored_and_replaced() {
        let (_dir, checks, program) = setup();
        std::fs::create_dir_all(&checks.dir).unwrap();
        std::fs::write(checks.path(), "{not json").unwrap();
        assert_eq!(known(&checks, &program), None);
        remember(&checks, &program, "2026.12.12");
        assert_eq!(known(&checks, &program).as_deref(), Some("2026.12.12"));
        // Another layout of the record.
        rewrite(&checks, |record| record.format = FORMAT + 1);
        assert_eq!(known(&checks, &program), None);
        // Far larger than Pawket ever writes.
        remember(&checks, &program, "2026.12.12");
        let padded = std::fs::read_to_string(checks.path()).unwrap()
            + &" ".repeat(MAX_RECORD_BYTES as usize);
        std::fs::write(checks.path(), padded).unwrap();
        assert_eq!(known(&checks, &program), None);
    }

    #[test]
    fn keeps_one_check_per_file_and_a_few_files() {
        let (dir, checks, program) = setup();
        remember(&checks, &program, "2026.11.23");
        remember(&checks, &program, "2026.12.12");
        assert_eq!(checks.load().len(), 1);
        for number in 0..MAX_CHECKS + 3 {
            let copy = dir.path().join(format!("copy-{number}"));
            std::fs::copy(&program, &copy).unwrap();
            remember(&checks, &copy, "2026.12.12");
        }
        let kept = checks.load();
        assert_eq!(kept.len(), MAX_CHECKS);
        assert!(kept[0]
            .file
            .path
            .ends_with(format!("copy-{}", MAX_CHECKS + 2)));
    }

    #[cfg(unix)]
    #[test]
    fn the_record_is_readable_by_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, checks, program) = setup();
        remember(&checks, &program, "2026.12.12");
        let mode = std::fs::metadata(checks.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
