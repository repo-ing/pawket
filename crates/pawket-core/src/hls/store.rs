//! A track's file while it is being saved: its segments one after another,
//! and a record beside it so a save that is stopped carries on.
//!
//! The record names the playlist it belongs to and how many segments the
//! file holds. That alone can't tell whether the site has replaced the
//! stream since, so a resumed save fetches the last recorded segment again
//! and compares it with the file, byte for byte. Only then does it carry on;
//! otherwise it starts the track over, and old and new never mix.
//!
//! The file is also what FFmpeg reads, through [`Feed`], while it grows.

use super::clock::{Clock, Mark, Shifts};
use super::sniff::Contents;
use crate::{PawketError, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempPath;

pub(super) const PREFIX: &str = ".pawket-stream-";
/// Files untouched for this long belong to saves nobody finished.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// How often progress is recorded, and at most what share of the time the
/// disk may spend on it: a stopped save loses what came since.
const CHECKPOINT: Duration = Duration::from_millis(250);
const CHECKPOINT_SHARE: u32 = 4;
/// How much of the file one read hands to FFmpeg.
const CHUNK: usize = 1024 * 1024;

/// What a save needs to know to carry on from a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    /// The playlist's segments, as `Track::fingerprint` sums them up.
    playlist: String,
    /// Segments in the file, and where the last one starts and ends.
    done: usize,
    last: u64,
    length: u64,
    /// The length of the init section the file starts with, if any.
    init: u64,
    /// The clock as it stood before the last segment.
    clock: Mark,
    contents: Option<Contents>,
}

pub(super) struct Store {
    file: Arc<File>,
    path: PathBuf,
    /// Without a record (another save holds it) the file is a temporary one.
    record: Option<PathBuf>,
    /// Leave the file and its record behind for a later save.
    keep: bool,
    _temporary: Option<TempPath>,
    state: Record,
    /// The state after the last segment, which a later save can check. An
    /// init section that came after it isn't one.
    resume_at: Option<Record>,
    clock: Clock,
    feed: Arc<Feed>,
    /// The length of the file a resumed save must match before it goes on.
    unverified: Option<u64>,
    recorder: Option<Recorder>,
}

/// What became of a segment handed to a store.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kept {
    Written,
    /// It differs from the one an earlier save recorded: the file belongs
    /// to a stream that is no longer there.
    Changed,
}

impl Store {
    /// The file for `name` in `directory`, carrying on from an earlier save
    /// of the same `playlist` when there is one.
    pub(super) fn open(directory: &Path, name: &str, playlist: &str, clock: Clock) -> Result<Self> {
        std::fs::create_dir_all(directory)?;
        clear_abandoned(directory);
        let path = directory.join(format!("{PREFIX}{name}.part"));
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        if file.try_lock().is_err() {
            // Another save of this stream into this folder is under way.
            let (file, temporary) = tempfile::Builder::new()
                .prefix(crate::storage::TEMPORARY)
                .tempfile_in(directory)?
                .into_parts();
            let path = temporary.to_path_buf();
            return Ok(Self::new(
                file,
                path,
                None,
                Some(temporary),
                playlist,
                clock,
            ));
        }
        let record = path.with_extension("json");
        let known = std::fs::read(&record)
            .ok()
            .and_then(|text| serde_json::from_slice::<Record>(&text).ok());
        let length = file.metadata()?.len();
        let mut store = Self::new(file, path, Some(record), None, playlist, clock);
        match known {
            Some(known)
                if known.playlist == playlist
                    && known.done > 0
                    && known.init <= known.last
                    && known.last < known.length
                    && known.length <= length =>
            {
                store.carry_on(known)?;
            }
            _ => store.file.set_len(0)?,
        }
        Ok(store)
    }

    fn new(
        file: File,
        path: PathBuf,
        record: Option<PathBuf>,
        temporary: Option<TempPath>,
        playlist: &str,
        clock: Clock,
    ) -> Self {
        Self {
            file: Arc::new(file),
            path,
            record,
            keep: false,
            _temporary: temporary,
            state: Record {
                playlist: playlist.into(),
                ..Record::default()
            },
            resume_at: None,
            clock,
            feed: Arc::default(),
            unverified: None,
            recorder: None,
        }
    }

    /// Step back to before the last recorded segment, to check it.
    fn carry_on(&mut self, known: Record) -> Result<()> {
        let mut init = vec![0; known.init as usize];
        read_exact_at(&self.file, &mut init, 0)?;
        self.clock
            .restore(known.clock.clone(), (known.init > 0).then_some(&init[..]));
        self.unverified = Some(known.length);
        self.state = Record {
            done: known.done - 1,
            length: known.last,
            ..known
        };
        Ok(())
    }

    /// The segment to fetch next.
    pub(super) fn next(&self) -> usize {
        self.state.done
    }

    /// Bytes in the file.
    pub(super) fn length(&self) -> u64 {
        self.state.length
    }

    pub(super) fn feed(&self) -> Arc<Feed> {
        self.feed.clone()
    }

    pub(super) fn file(&self) -> Arc<File> {
        self.file.clone()
    }

    /// Where to put the joined file: one name per stream, so that a save
    /// that was killed leaves one file at most, which the next replaces.
    pub(super) fn joined(&self) -> Option<PathBuf> {
        let known = self.record.is_some();
        known.then(|| self.path.with_extension("joined"))
    }

    pub(super) fn shifts(&self) -> Arc<Shifts> {
        self.clock.shifts.clone()
    }

    pub(super) fn contents(&self) -> Option<Contents> {
        self.state.contents
    }

    /// Add the next segment, or an init section.
    pub(super) fn add(&mut self, mut data: Vec<u8>, is_init: bool, run: usize) -> Result<Kept> {
        let before = self.clock.mark.clone();
        if is_init {
            super::sniff::container(&data).ok_or(PawketError::NotMedia)?;
            if !self.clock.init(&data)? {
                data.clear();
            }
        } else {
            self.clock.place(run, &mut data)?;
            let contents = Contents::of(&data, self.init_section()?.as_deref())?;
            match self.state.contents {
                None => self.state.contents = Some(contents),
                Some(known) if known.container != contents.container => {
                    return Err(PawketError::Unsupported)
                }
                Some(_) => {}
            }
        }
        if let Some(recorded) = self.unverified.take() {
            if !self.matches(&data, recorded)? {
                return Ok(Kept::Changed);
            }
            self.file.set_len(recorded)?;
        } else {
            write_all_at(&self.file, &data, self.state.length)?;
        }
        if is_init && self.state.length == 0 {
            self.state.init = data.len() as u64;
        }
        self.state.last = self.state.length;
        self.state.length += data.len() as u64;
        self.state.done += 1;
        self.state.clock = before;
        self.feed.reach(self.state.length);
        if !is_init {
            self.resume_at = Some(self.state.clone());
            self.checkpoint();
        }
        Ok(Kept::Written)
    }

    /// The init section, while the first segment still has to be looked at.
    fn init_section(&self) -> Result<Option<Vec<u8>>> {
        if self.state.contents.is_some() || self.state.init == 0 {
            return Ok(None);
        }
        let mut init = vec![0; self.state.init as usize];
        read_exact_at(&self.file, &mut init, 0)?;
        Ok(Some(init))
    }

    /// Whether `data` is what the file holds from here to `recorded`.
    fn matches(&self, data: &[u8], recorded: u64) -> Result<bool> {
        if self.state.length + data.len() as u64 != recorded {
            return Ok(false);
        }
        let mut held = vec![0; data.len()];
        read_exact_at(&self.file, &mut held, self.state.length)?;
        Ok(held == data)
    }

    /// Have what is done recorded when it is next time to.
    fn checkpoint(&mut self) {
        let (Some(path), Some(state)) = (&self.record, &self.resume_at) else {
            return;
        };
        self.recorder
            .get_or_insert_with(|| Recorder::start(self.file.clone(), path.clone()))
            .note(state.clone());
    }

    /// Stop recording: how many segments the record on disk covers.
    fn settle(&mut self) -> usize {
        self.recorder.take().map_or(0, Recorder::stop)
    }

    /// The save stopped before the end and trying again can help: leave the
    /// file for next time. Otherwise it goes when the store is dropped.
    pub(super) fn keep(mut self) {
        let recorded = self.settle();
        // A file nothing was added to keeps the record it came with.
        if let (Some(record), Some(state)) = (&self.record, &self.resume_at) {
            if state.done != recorded {
                let _ = write_record(&self.file, record, state);
            }
        }
        self.keep = true;
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.settle();
        if let Some(record) = self.record.as_ref().filter(|_| !self.keep) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_file(record);
        }
        // Closing the file isn't enough: a program started at this moment
        // has a copy of it for an instant, and the lock would last as long.
        let _ = self.file.unlock();
    }
}

/// Records progress in the background while segments keep arriving. It takes
/// the latest there is each time: segments come in bursts, and recording at
/// the first of one would leave out the rest.
struct Recorder {
    shared: Arc<(Mutex<Pending>, Condvar)>,
    thread: JoinHandle<usize>,
}

#[derive(Default)]
struct Pending {
    state: Option<Record>,
    stopped: bool,
}

impl Recorder {
    fn start(file: Arc<File>, path: PathBuf) -> Self {
        let shared: Arc<(Mutex<Pending>, Condvar)> = Arc::default();
        let own = shared.clone();
        let thread = std::thread::spawn(move || {
            let (pending, stop) = &*own;
            let (mut wait, mut recorded) = (CHECKPOINT, 0);
            loop {
                let state = {
                    let (mut pending, _) = stop
                        .wait_timeout_while(super::lock(pending), wait, |p| !p.stopped)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if pending.stopped {
                        return recorded;
                    }
                    pending.state.take()
                };
                let Some(state) = state else { continue };
                let started = Instant::now();
                // A failed checkpoint only means less to carry on from.
                if write_record(&file, &path, &state).is_ok() {
                    recorded = state.done;
                }
                wait = CHECKPOINT.max(started.elapsed() * CHECKPOINT_SHARE);
            }
        });
        Self { shared, thread }
    }

    fn note(&self, state: Record) {
        super::lock(&self.shared.0).state = Some(state);
    }

    fn stop(self) -> usize {
        super::lock(&self.shared.0).stopped = true;
        self.shared.1.notify_all();
        self.thread.join().unwrap_or_default()
    }
}

fn write_record(file: &File, path: &Path, state: &Record) -> Result<()> {
    sync(file)?;
    let text = serde_json::to_vec(state).map_err(|e| PawketError::Storage(e.to_string()))?;
    let new = path.with_extension("new");
    File::create(&new)?.write_all(&text)?;
    std::fs::rename(&new, path)?;
    Ok(())
}

/// Hand a file's bytes to the disk ahead of anything written after them.
/// On macOS that is a barrier: a full flush (what `sync_data` does there)
/// also empties the drive's own cache, which can take a tenth of a second.
pub(super) fn sync(file: &File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for as long as `file` is borrowed,
        // and this command takes no other argument.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } != -1 {
            return Ok(());
        }
    }
    file.sync_data()
}

/// Remove every resume file whose name starts with `tag` in `directory`.
pub(super) fn discard(directory: &Path, tag: &str) {
    each_file(directory, &format!("{PREFIX}{tag}"), |entry| {
        let _ = std::fs::remove_file(entry.path());
    });
}

fn clear_abandoned(directory: &Path) {
    let clear = |entry: &std::fs::DirEntry| {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|age| age > ABANDONED_AFTER);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    };
    each_file(directory, PREFIX, clear);
    each_file(directory, crate::storage::TEMPORARY, clear);
}

fn each_file(directory: &Path, prefix: &str, mut act: impl FnMut(&std::fs::DirEntry)) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(prefix) {
            act(&entry);
        }
    }
}

/// How much of a growing file is ready, for the thread that hands it on.
#[derive(Debug, Default)]
pub(super) struct Feed {
    state: Mutex<FeedState>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct FeedState {
    ready: u64,
    ended: bool,
    stopped: bool,
}

impl Feed {
    fn reach(&self, length: u64) {
        super::lock(&self.state).ready = length;
        self.changed.notify_all();
    }

    /// The file is complete.
    pub(super) fn end(&self) {
        super::lock(&self.state).ended = true;
        self.changed.notify_all();
    }

    /// The save was stopped: hand on nothing more.
    pub(super) fn stop(&self) {
        super::lock(&self.state).stopped = true;
        self.changed.notify_all();
    }

    /// Wait for bytes after `from`: how many there are, or None at the end.
    fn after(&self, from: u64) -> Option<u64> {
        let mut state = super::lock(&self.state);
        loop {
            if state.stopped {
                return None;
            }
            if state.ready > from {
                return Some(state.ready - from);
            }
            if state.ended {
                return None;
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Write the file to `pipe` as it grows, until it ends or the reader
    /// goes away.
    pub(super) fn pump(&self, file: &File, mut pipe: impl Write) {
        let mut buffer = vec![0; CHUNK];
        let mut at = 0;
        while let Some(ready) = self.after(at) {
            let size = ready.min(CHUNK as u64) as usize;
            if read_exact_at(file, &mut buffer[..size], at).is_err()
                || pipe.write_all(&buffer[..size]).is_err()
            {
                return;
            }
            at += size as u64;
        }
    }
}

/// Reads and writes that say where, so the thread adding segments and the
/// one reading them can share a file.
fn read_exact_at(file: &File, mut buffer: &mut [u8], mut at: u64) -> std::io::Result<()> {
    while !buffer.is_empty() {
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(file, buffer, at)?;
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(file, buffer, at)?;
        if read == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buffer = &mut buffer[read..];
        at += read as u64;
    }
    Ok(())
}

fn write_all_at(file: &File, mut data: &[u8], mut at: u64) -> std::io::Result<()> {
    while !data.is_empty() {
        #[cfg(unix)]
        let written = std::os::unix::fs::FileExt::write_at(file, data, at)?;
        #[cfg(windows)]
        let written = std::os::windows::fs::FileExt::seek_write(file, data, at)?;
        if written == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        data = &data[written..];
        at += written as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::ts::tests::packet;
    use super::*;

    fn segment(at: i64, body: &[u8]) -> Vec<u8> {
        [
            packet(256, 0xe0, at, None, body),
            packet(256, 0xe0, at + 3_000, None, body),
        ]
        .concat()
    }

    fn open(directory: &Path, playlist: &str) -> Store {
        let clock = Clock::new(true, false, Arc::default());
        Store::open(directory, "tag-video", playlist, clock).unwrap()
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Everything a feed hands on once the store is complete.
    fn fed(store: &Store) -> Vec<u8> {
        let mut out = Vec::new();
        store.feed.end();
        store.feed.pump(&store.file, &mut out);
        out
    }

    #[test]
    fn a_stopped_save_carries_on_after_checking_its_last_segment() {
        let dir = tempfile::tempdir().unwrap();
        // The second run starts back at zero, so the clock matters too.
        let parts = [(0, 90_000), (0, 96_000), (1, 0), (1, 6_000)];
        let mut whole = open(dir.path(), "one");
        for (run, at) in parts {
            whole.add(segment(at, b"new"), false, run).unwrap();
        }
        let expected = fed(&whole);
        drop(whole);
        assert!(files(dir.path()).is_empty());

        for stop in 1..parts.len() {
            let mut first = open(dir.path(), "one");
            for (run, at) in &parts[..stop] {
                first.add(segment(*at, b"new"), false, *run).unwrap();
            }
            first.keep();
            let mut second = open(dir.path(), "one");
            assert_eq!(second.next(), stop - 1, "the last one is fetched again");
            for (run, at) in &parts[stop - 1..] {
                let kept = second.add(segment(*at, b"new"), false, *run).unwrap();
                assert_eq!(kept, Kept::Written);
            }
            assert_eq!(fed(&second), expected, "stopped after {stop}");
            drop(second);
        }
    }

    #[test]
    fn a_program_started_meanwhile_does_not_hold_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = open(dir.path(), "one");
        first.add(segment(0, b"new"), false, 0).unwrap();
        first.add(segment(6_000, b"new"), false, 0).unwrap();
        // What a new process has until it runs its own program.
        let inherited = first.file().try_clone().unwrap();
        first.keep();
        assert_eq!(open(dir.path(), "one").next(), 1);
        drop(inherited);
    }

    #[test]
    fn a_stream_that_changed_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let mut old = open(dir.path(), "one");
        old.add(segment(0, b"old"), false, 0).unwrap();
        old.add(segment(6_000, b"old"), false, 0).unwrap();
        old.keep();
        let mut new = open(dir.path(), "one");
        assert_eq!(new.next(), 1);
        // Nothing of the old file is handed on before the check.
        assert_eq!(super::super::lock(&new.feed.state).ready, 0);
        let kept = new.add(segment(6_000, b"new"), false, 0).unwrap();
        assert_eq!(kept, Kept::Changed);
        assert_eq!(super::super::lock(&new.feed.state).ready, 0);
        drop(new);
        let mut new = open(dir.path(), "one");
        assert_eq!(new.next(), 0);
        new.add(segment(0, b"new"), false, 0).unwrap();
        new.add(segment(6_000, b"new"), false, 0).unwrap();
        let expected = [segment(0, b"new"), segment(6_000, b"new")].concat();
        assert_eq!(fed(&new), expected);
    }

    #[test]
    fn another_playlist_a_short_file_or_a_broken_record_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join(format!("{PREFIX}tag-video.json"));
        let part = dir.path().join(format!("{PREFIX}tag-video.part"));
        let save = || {
            let mut store = open(dir.path(), "one");
            store.add(segment(0, b"old"), false, 0).unwrap();
            store.add(segment(6_000, b"old"), false, 0).unwrap();
            store.keep();
        };
        save();
        assert_eq!(open(dir.path(), "two").next(), 0);
        save();
        File::options()
            .write(true)
            .open(&part)
            .unwrap()
            .set_len(200)
            .unwrap();
        assert_eq!(open(dir.path(), "one").next(), 0);
        save();
        std::fs::write(&record, "{").unwrap();
        let store = open(dir.path(), "one");
        assert_eq!(
            (store.next(), std::fs::metadata(&part).unwrap().len()),
            (0, 0)
        );
    }

    #[test]
    fn two_saves_of_one_stream_do_not_share_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = open(dir.path(), "one");
        first.add(segment(0, b"first"), false, 0).unwrap();
        let mut second = open(dir.path(), "one");
        second.add(segment(0, b"other"), false, 0).unwrap();
        assert_eq!(fed(&first), segment(0, b"first"));
        assert_eq!(fed(&second), segment(0, b"other"));
        second.keep();
        drop(first);
        assert!(files(dir.path()).is_empty(), "{:?}", files(dir.path()));
    }

    #[test]
    fn a_feed_follows_the_file_until_it_ends_or_stops() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path(), "one");
        let (feed, file) = (store.feed(), store.file());
        let reading = std::thread::spawn(move || {
            let mut out = Vec::new();
            feed.pump(&file, &mut out);
            out
        });
        let mut expected = Vec::new();
        for at in 0..3 {
            let data = segment(at * 6_000, b"data");
            expected.extend(data.clone());
            store.add(data, false, 0).unwrap();
        }
        store.feed.end();
        assert_eq!(reading.join().unwrap(), expected);
        let feed = Feed::default();
        feed.stop();
        assert_eq!(feed.after(0), None);
        drop(store);
    }

    #[test]
    fn a_segment_of_another_kind_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path(), "one");
        store.add(segment(0, b"ts"), false, 0).unwrap();
        let page = b"<!DOCTYPE html><title>Sign in</title>".to_vec();
        assert!(store.add(page, false, 0).is_err());
        drop(store);
        assert!(files(dir.path()).is_empty());
    }
}
