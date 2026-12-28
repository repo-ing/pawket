//! A revision owns a private, single-writer directory. Never use a URL, path or
//! provider-controlled filename as a disk name. A cache hit is always rehashed.

use super::*;
use crate::storage::Locked;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
};
use tempfile::TempPath;
use tokio::io::AsyncReadExt;

fn private_dir(p: &Path, parents: bool) -> Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(parents);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(p).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            Error::Exists
        } else {
            Error::Storage
        }
    })
}
fn present(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(Error::Storage);
                }
            }
            Ok(Some(m))
        }
        Ok(_) => Err(Error::Storage),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Error::Storage),
    }
}

/// One recoverable staging area per canonical destination. An interrupted
/// process releases the OS lock even when no Rust destructor gets to run.
pub(super) struct Stage {
    _owner: Locked,
    root: PathBuf,
    work: PathBuf,
}
impl Stage {
    pub fn path(&self) -> &Path {
        &self.work
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        // Never recurse into the parent or the destination. Keep the marker
        // on cleanup failure so a future retry can recover this same job.
        if fs::remove_dir_all(&self.work).is_ok() {
            let _ = fs::remove_file(self.root.join("owner"));
            let _ = fs::remove_dir(&self.root);
        }
    }
}

fn check_private(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() {
        return Err(Error::Storage);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid simply returns this process's effective uid.
        if m.mode() & 0o077 != 0 || m.uid() != unsafe { libc::geteuid() } {
            return Err(Error::Storage);
        }
    }
    Ok(())
}

pub(super) fn staging(out: &Path) -> Result<(PathBuf, Stage)> {
    if !out.is_absolute() || out.file_name().is_none() {
        return Err(Error::Invalid);
    }
    let parent = out.parent().ok_or(Error::Invalid)?.canonicalize()?;
    let out = parent.join(out.file_name().ok_or(Error::Invalid)?);
    if fs::symlink_metadata(&out).is_ok() {
        return Err(Error::Exists);
    }
    let key = digest(out.as_os_str().as_encoded_bytes());
    let root = parent.join(format!(".pawket-episode-{key}"));
    let fresh = match private_dir(&root, false) {
        Ok(()) => true,
        Err(Error::Exists) => false,
        Err(e) => return Err(e),
    };
    check_private(&root)?;
    let owner = root.join("owner");
    if !fresh && present(&owner)?.is_none() {
        return Err(Error::Busy);
    }
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create_new(fresh);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut lock = Locked::new(opts.open(&owner)?).ok_or(Error::Busy)?;
    let mark = format!("{FORMAT}/staging/{key}\n");
    let work = root.join("work");
    if fresh {
        lock.write_all(mark.as_bytes())?;
        lock.sync_all()?;
    } else {
        use std::io::Read;
        if lock.metadata()?.len() != mark.len() as u64 {
            return Err(Error::Storage);
        }
        let mut bytes = vec![0; mark.len()];
        lock.read_exact(&mut bytes)?;
        if bytes != mark.as_bytes() {
            return Err(Error::Storage);
        }
        if fs::symlink_metadata(&work).is_ok() {
            check_private(&work)?;
            fs::remove_dir_all(&work)?;
        }
    }
    private_dir(&work, false)?;
    Ok((
        out,
        Stage {
            _owner: lock,
            root,
            work,
        },
    ))
}

/// Publish movie and captions together in one no-replace directory rename.
/// A crash before this call leaves the visible destination entirely absent.
#[cfg(target_os = "macos")]
pub(super) fn publish(out: &Path, movie: &Path, subtitles: Option<&Path>) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let ready = movie.parent().ok_or(Error::Storage)?.join("ready");
    private_dir(&ready, false)?;
    fs::rename(movie, ready.join("movie.mp4"))?;
    if let Some(path) = subtitles {
        fs::rename(path, ready.join("subtitles.vtt"))?;
    }
    let arg = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| Error::Invalid);
    let (from, to) = (arg(&ready)?, arg(out)?);
    // SAFETY: both owned C strings live through renamex_np. The private
    // staging root and destination are siblings on the same filesystem.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        Err(Error::Exists)
    } else {
        Err(Error::Storage)
    }
}

#[cfg(not(target_os = "macos"))]
/// Simultaneous jobs cannot replace a destination, even an empty directory.
pub(super) fn publish(out: &Path, movie: &Path, subtitles: Option<&Path>) -> Result<()> {
    private_dir(out, false)?;
    let side = out.join("subtitles.vtt");
    if let Some(path) = subtitles {
        if fs::hard_link(path, &side).is_err() {
            let _ = fs::remove_dir(out);
            return Err(Error::Storage);
        }
    }
    if fs::hard_link(movie, out.join("movie.mp4")).is_err() {
        if subtitles.is_some() {
            let _ = fs::remove_file(side);
        }
        let _ = fs::remove_dir(out);
        return Err(Error::Storage);
    }
    Ok(())
}

pub(super) async fn hash_file(path: &Path) -> Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut seen = 0;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        if seen > MAX_BYTES {
            return Err(Error::Limit);
        }
        hash.update(&buf[..n]);
    }
    Ok(hex_bytes(&hash.finalize()))
}

pub(super) struct Cache {
    _lock: Locked,
    written: std::sync::Mutex<Vec<Slot>>,
    pub dir: PathBuf,
    pub interrupted: bool,
    pub revision: String,
    pub persistent: bool,
}

impl Cache {
    pub fn open(cache: Option<&Path>, work: &Path, revision: &str) -> Result<Self> {
        let root = cache.unwrap_or(work);
        if !root.is_absolute() {
            return Err(Error::Invalid);
        }
        private_dir(root, true)?;
        if !fs::symlink_metadata(root)?.is_dir() {
            return Err(Error::Storage);
        }
        let dir = root.canonicalize()?.join(format!("pawket-{revision}"));
        private_dir(&dir, true)?;
        check_private(&dir)?;
        let path = dir.join("lock");
        present(&path)?;
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NOFOLLOW);
        }
        let lock = Locked::new(opts.open(&path)?).ok_or(Error::Busy)?;
        let marker = dir.join("active");
        let interrupted = present(&marker)?.is_some();
        if !interrupted {
            File::create_new(marker)?;
        } else {
            // Only uncommitted private temporary files from this revision.
            // Verified .part files and their SHA-256 records remain resumable.
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let suffix = name
                    .strip_prefix(crate::storage::TEMPORARY)
                    .or_else(|| name.strip_prefix(".pawket-meta-"));
                if suffix
                    .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                    && present(&entry.path())?.is_some()
                {
                    fs::remove_file(entry.path())?;
                }
            }
        }
        Ok(Self {
            _lock: lock,
            written: std::sync::Mutex::new(Vec::new()),
            dir,
            interrupted,
            revision: revision.to_owned(),
            persistent: cache.is_some(),
        })
    }
    pub fn store(&self, slot: Slot, path: TempPath, record: &Record) -> Result<PathBuf> {
        if !self.persistent {
            path.persist(&slot.data).map_err(|_| Error::Storage)?;
            return Ok(slot.data);
        }
        slot.store(path, record)?;
        let data = slot.data.clone();
        self.written.lock().map_err(|_| Error::Storage)?.push(slot);
        Ok(data)
    }
    /// A manifest can omit a container's protection declaration. If a probe
    /// discovers one, roll back the new objects recorded by this job alone.
    pub fn checked<T>(&self, result: Result<T>) -> Result<T> {
        if matches!(&result, Err(Error::Protected)) {
            for slot in self.written.lock().map_err(|_| Error::Storage)?.drain(..) {
                fs::remove_file(slot.data)?;
                fs::remove_file(slot.meta)?;
            }
            self.completed()?;
        }
        result
    }
    pub fn completed(&self) -> Result<()> {
        fs::remove_file(self.dir.join("active"))?;
        Ok(())
    }
    pub fn slot(
        &self,
        piece: &Piece,
        index: usize,
        role: Role,
        single: Option<&'static str>,
    ) -> Slot {
        let key = digest(format!("{role:?}:{index}:{}:{:?}", piece.url, piece.range));
        Slot {
            // A single object is already a complete demuxer input. Keep a
            // closed, application-defined extension and avoid a second copy.
            data: self.dir.join(match single {
                Some(ext) => format!(".{key}.part.{ext}"),
                None => format!("{key}.part"),
            }),
            meta: self.dir.join(format!("{key}.json")),
        }
    }
}

pub(super) struct Slot {
    pub data: PathBuf,
    meta: PathBuf,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    pub bytes: u64,
    pub sha256: String,
    pub etag: Option<String>,
    pub stamp: Option<String>,
}

impl Slot {
    /// A crash while replacing a part leaves a stale record. Such records are misses.
    pub async fn load(&self) -> Result<Option<Record>> {
        let Some(m) = present(&self.data)? else {
            return Ok(None);
        };
        if !present(&self.meta)?.is_some_and(|v| v.len() <= 2048) {
            return Ok(None);
        }
        let Ok(r) = serde_json::from_slice::<Record>(&fs::read(&self.meta)?) else {
            return Ok(None);
        };
        if r.bytes == 0
            || r.bytes > MAX_BYTES
            || m.len() != r.bytes
            || !hex(&r.sha256)
            || r.etag.as_deref().is_some_and(|s| !provider::valid_tag(s))
        {
            return Ok(None);
        }
        if hash_file(&self.data).await? != r.sha256 {
            return Ok(None);
        }
        Ok(Some(r))
    }
    fn store(&self, path: TempPath, record: &Record) -> Result<()> {
        let mut meta = tempfile::Builder::new()
            .prefix(".pawket-meta-")
            .tempfile_in(self.meta.parent().ok_or(Error::Storage)?)?;
        meta.write_all(&serde_json::to_vec(record).map_err(|_| Error::Storage)?)?;
        meta.as_file().sync_all()?;
        path.persist(&self.data).map_err(|_| Error::Storage)?;
        meta.persist(&self.meta).map_err(|_| Error::Storage)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_lock_does_not_steal_or_replace_an_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("episode");
        let (canonical, work) = staging(&out).unwrap();
        assert!(matches!(staging(&out), Err(Error::Busy)));
        fs::create_dir(&out).unwrap();
        let movie = work.path().join("movie.mp4");
        fs::write(&movie, b"verified").unwrap();
        assert_eq!(publish(&canonical, &movie, None), Err(Error::Exists));
        assert!(fs::read_dir(out).unwrap().next().is_none());
    }

    #[test]
    fn unknown_staging_directory_is_never_removed() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().canonicalize().unwrap().join("episode");
        let hash = digest(out.as_os_str().as_encoded_bytes());
        let path = dir.path().join(format!(".pawket-episode-{hash}"));
        private_dir(&path, false).unwrap();
        fs::write(path.join("owner"), b"somebody else").unwrap();
        private_dir(&path.join("work"), false).unwrap();
        let file = path.join("work/keep");
        fs::write(&file, b"do not touch").unwrap();
        assert!(matches!(staging(&out), Err(Error::Storage)));
        assert_eq!(fs::read(file).unwrap(), b"do not touch");
    }

    #[test]
    fn isolated_locked_and_no_replace() {
        let dir = tempfile::tempdir().unwrap();
        let cache = || Cache::open(None, dir.path(), "key");
        let first = cache().unwrap();
        assert!(matches!(cache(), Err(Error::Busy)));
        drop(first);
        let second = cache().unwrap();
        assert!(second.interrupted);
        second.completed().unwrap();
        drop(second);
        assert!(!cache().unwrap().interrupted);
        assert!(matches!(staging(dir.path()), Err(Error::Exists)));
    }
}
