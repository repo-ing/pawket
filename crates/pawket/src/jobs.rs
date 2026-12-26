//! Durable job intentions, with disposable per-attempt execution state.
//!
//! Restarting never starts downloads. Interrupted work needs an explicit retry,
//! which reinspects the original source instead of replaying a saved CDN URL.

mod selection;
pub use selection::Selection;

use pawket_core::{Locked, Progress};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;

/// Room for a whole playlist (200 items) and what was saved before it.
pub const MAX_JOBS: usize = 300;
pub const MAX_ACTIVE_JOBS: usize = 250;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    Interrupted,
}

impl JobStatus {
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }

    fn retryable(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled | Self::Interrupted)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobSpec {
    /// The user-supplied page URL, never an extractor's resolved media URL.
    pub source_url: String,
    pub selection: Selection,
    pub save_to_folder: bool,
    /// The folder inside the Pawket folder to save into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    id: String,
    title: String,
    label: Option<String>,
    client: String,
    status: JobStatus,
    spec: JobSpec,
    attempt: u64,
    filename: Option<String>,
    /// A completed user-folder copy. Temporary/session paths are never saved.
    local_path: Option<PathBuf>,
    error: Option<JobError>,
    delivered: bool,
    updated_at: u64,
    bytes_done: u64,
    /// A journaled publication intent is not yet a confirmed completed file.
    #[serde(default)]
    publishing: bool,
    /// What the engine wants the person to know about how it was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

struct Runtime {
    attempt: u64,
    progress: Arc<Progress>,
    cancel: watch::Sender<bool>,
    cancelled: Arc<AtomicBool>,
    stopped: watch::Receiver<bool>,
    file_url: Option<String>,
}

/// One attempt owns this guard. Dropping it acknowledges that its async work
/// has stopped; its monotonically increasing attempt fences late callbacks.
pub struct JobRun {
    pub id: String,
    pub attempt: u64,
    pub progress: Arc<Progress>,
    pub cancelled: Arc<AtomicBool>,
    cancel: watch::Receiver<bool>,
    stopped: watch::Sender<bool>,
}

impl JobRun {
    pub fn cancellation(&self) -> watch::Receiver<bool> {
        self.cancel.clone()
    }
}

impl Drop for JobRun {
    fn drop(&mut self) {
        self.stopped.send_replace(true);
    }
}

pub async fn wait_for_signal(mut signal: watch::Receiver<bool>) {
    while !*signal.borrow_and_update() {
        if signal.changed().await.is_err() {
            break;
        }
    }
}

/// What clients see. Only live, current-session jobs can have ticket URLs.
#[derive(Clone, Debug, Serialize)]
pub struct JobView {
    pub id: String,
    pub title: String,
    pub source_url: String,
    /// The folder inside the Pawket folder this was saved into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub client: String,
    pub status: JobStatus,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JobError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub delivered: bool,
    /// The finished file is in the person's folder, so it can be played and
    /// shown from here.
    pub openable: bool,
    pub cancellable: bool,
    pub retryable: bool,
}

#[derive(Serialize, Deserialize)]
struct Journal {
    version: u32,
    jobs: Vec<Record>,
}

#[derive(Default)]
struct State {
    records: Vec<Record>,
    runtime: HashMap<String, Runtime>,
    shutting_down: bool,
}

#[derive(Debug)]
pub enum StoreError {
    Missing,
    Busy,
    Inactive,
    Stopping,
    Storage(io::Error),
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Storage(error)
    }
}

pub struct JobStore {
    state: Mutex<State>,
    path: Option<PathBuf>,
    // An OS lock is released even after a crash. Never remove its inode.
    _lock: Option<Locked>,
}

impl JobStore {
    pub fn load(directory: &Path) -> io::Result<Self> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("jobs.lock"))?;
        let lock = Locked::new(lock).ok_or_else(|| {
            io::Error::other("Another Pawket engine is using this download state.")
        })?;
        let path = directory.join("jobs.json");
        let mut records = match std::fs::metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
            Ok(metadata) => {
                if metadata.len() > MAX_FILE_BYTES {
                    return Err(io::Error::other(
                        "Pawket jobs.json is too large; it was left unchanged.",
                    ));
                }
                let journal: Journal =
                    serde_json::from_slice(&std::fs::read(&path)?).map_err(|error| {
                        io::Error::other(format!(
                            "Cannot read Pawket jobs.json; it was left unchanged: {error}"
                        ))
                    })?;
                if journal.version != 1 || journal.jobs.len() > MAX_JOBS {
                    return Err(io::Error::other(
                        "Unsupported Pawket job journal; it was left unchanged.",
                    ));
                }
                let mut ids = std::collections::HashSet::new();
                for job in &journal.jobs {
                    if job.id.is_empty()
                        || job.id.len() > 128
                        || !job
                            .id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                        || !ids.insert(&job.id)
                    {
                        return Err(io::Error::other(
                            "Invalid job identity in jobs.json; it was left unchanged.",
                        ));
                    }
                }
                journal.jobs
            }
        };
        for job in &mut records {
            if job.publishing {
                interrupt(job, "save_unconfirmed", "Pawket stopped while saving this file. Check your folder before retrying; a copy may already exist.");
            } else if job.status.active() {
                interrupt(
                    job,
                    "engine_restarted",
                    "Pawket stopped before this download finished. Retry starts a fresh download.",
                );
            } else if job.status == JobStatus::Done {
                match &job.local_path {
                    Some(path) if path.is_file() => {}
                    Some(_) => interrupt(job, "output_missing", "The saved file is no longer available. Retry saves a new copy to your current Pawket folder."),
                    None => interrupt(job, "prepared_file_expired", "The prepared file belonged to a previous session. Retry prepares a fresh copy; check Downloads first if you already saved it."),
                }
            }
        }
        let store = Self {
            state: Mutex::new(State {
                records,
                ..State::default()
            }),
            path: Some(path),
            _lock: Some(lock),
        };
        store.persist(&store.lock().records)?;
        Ok(store)
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self {
            state: Mutex::new(State::default()),
            path: None,
            _lock: None,
        }
    }

    /// Admission and persistence happen under one lock. Concurrent requests
    /// cannot oversubscribe the queue or start work before its intent is saved.
    pub fn enqueue(
        &self,
        id: &str,
        title: &str,
        label: Option<&str>,
        client: &str,
        spec: JobSpec,
    ) -> Result<JobRun, StoreError> {
        let mut state = self.lock();
        admit(&state)?;
        if state.records.iter().any(|job| job.id == id) {
            return Err(StoreError::Inactive);
        }
        let mut records = state.records.clone();
        records.insert(
            0,
            Record {
                id: id.into(),
                title: title.into(),
                label: label.map(str::to_owned),
                client: client.into(),
                status: JobStatus::Queued,
                spec,
                attempt: 1,
                filename: None,
                local_path: None,
                error: None,
                delivered: false,
                updated_at: now(),
                bytes_done: 0,
                publishing: false,
                note: None,
            },
        );
        prune(&mut records);
        self.persist(&records)?;
        state.records = records;
        let run = new_runtime(&mut state, id, 1);
        retain_runtime(&mut state);
        Ok(run)
    }

    pub fn retry(&self, id: &str) -> Result<(JobRun, JobSpec), StoreError> {
        let mut state = self.lock();
        let index = state
            .records
            .iter()
            .position(|job| job.id == id)
            .ok_or(StoreError::Missing)?;
        if !state.records[index].status.retryable() {
            return Err(StoreError::Inactive);
        }
        if state
            .runtime
            .get(id)
            .is_some_and(|run| !*run.stopped.borrow())
        {
            return Err(StoreError::Stopping);
        }
        admit(&state)?;
        let mut records = state.records.clone();
        let job = &mut records[index];
        job.attempt = job.attempt.checked_add(1).ok_or(StoreError::Inactive)?;
        job.status = JobStatus::Queued;
        job.error = None;
        job.filename = None;
        job.local_path = None;
        job.bytes_done = 0;
        job.delivered = false;
        job.updated_at = now();
        job.publishing = false;
        job.note = None;
        let attempt = job.attempt;
        let spec = job.spec.clone();
        self.persist(&records)?;
        state.records = records;
        Ok((new_runtime(&mut state, id, attempt), spec))
    }

    pub fn start(&self, run: &JobRun) -> Result<bool, StoreError> {
        self.change_active(run, |job| job.status = JobStatus::Running)
    }

    pub fn check_admission(&self) -> Result<(), StoreError> {
        admit(&self.lock())
    }

    pub fn fail(&self, run: &JobRun, code: &str, message: &str) -> Result<bool, StoreError> {
        let outcome = self.change_active(run, |job| {
            job.status = JobStatus::Failed;
            job.error = Some(JobError {
                code: code.into(),
                // Extractors sometimes echo signed media URLs in failures.
                // Keep the actionable wording without persisting those links.
                message: error_message(message),
            });
            job.bytes_done = run.progress.written();
        });
        if let Err(StoreError::Storage(error)) = &outcome {
            // There is no running work left to report. Keep the UI truthful
            // even if the disk no longer accepts transitions. The durable
            // queued/running record recovers as interrupted after restart.
            let mut state = self.lock();
            if let Some(index) = active_index(&state, run) {
                interrupt(
                    &mut state.records[index],
                    "storage_error",
                    &format!("This download stopped, but its state could not be saved: {error}"),
                );
            }
        }
        outcome
    }

    /// Cleanup can fail after cancellation or another terminal error. Report
    /// that failure without changing a published file's successful outcome,
    /// and never let an older attempt change the state of a newer retry.
    pub fn cleanup_failed(&self, run: &JobRun, message: &str) -> Result<bool, StoreError> {
        let mut state = self.lock();
        let Some(index) = state.records.iter().position(|job| {
            job.id == run.id && job.attempt == run.attempt && job.status.retryable()
        }) else {
            return Ok(false);
        };
        let mut records = state.records.clone();
        let prior = records[index]
            .error
            .as_ref()
            .filter(|error| error.code != "cancelled" && error.code != "cleanup_failed")
            .map(|error| format!(" Previous error: {}", error.message))
            .unwrap_or_default();
        interrupt(
            &mut records[index],
            "cleanup_failed",
            &error_message(&format!(
                "This download stopped, but Pawket could not remove its temporary files. Retry can start a fresh download. Cleanup error: {message}.{prior}"
            )),
        );
        let persisted = self.persist(&records);
        // The cleanup failure already happened. Even if the journal is also
        // unavailable, do not tell the current client that cleanup succeeded.
        state.records = records;
        persisted?;
        Ok(true)
    }

    fn change_active(
        &self,
        run: &JobRun,
        change: impl FnOnce(&mut Record),
    ) -> Result<bool, StoreError> {
        let mut state = self.lock();
        let Some(index) = active_index(&state, run) else {
            return Ok(false);
        };
        let mut records = state.records.clone();
        change(&mut records[index]);
        records[index].updated_at = now();
        self.persist(&records)?;
        state.records = records;
        Ok(true)
    }

    /// Keep the engine's note about a save with its job. It is written to
    /// disk when the job is published, right after this.
    pub fn annotate(&self, run: &JobRun, note: Option<&str>) {
        let mut state = self.lock();
        if let Some(index) = active_index(&state, run) {
            state.records[index].note = note.map(str::to_owned);
        }
    }

    /// Serialize durable completion and the final publication with cancellation.
    /// The callback only performs the final atomic file/link publication; it
    /// must not await or copy media. A pending-publication marker stays durable
    /// until the commit is confirmed; recovery requires manual checking/retry
    /// even if an unrelated file already exists at the candidate path.
    pub fn publish(
        &self,
        run: &JobRun,
        filename: &str,
        local_path: Option<PathBuf>,
        file_url: Option<String>,
        bytes: u64,
        commit: impl FnOnce() -> io::Result<()>,
    ) -> Result<bool, StoreError> {
        let mut state = self.lock();
        let Some(index) = active_index(&state, run) else {
            return Ok(false);
        };
        let mut records = state.records.clone();
        let job = &mut records[index];
        job.status = JobStatus::Done;
        job.filename = Some(filename.into());
        job.delivered = local_path.is_some();
        job.local_path = local_path;
        job.bytes_done = bytes;
        job.updated_at = now();
        job.error = None;
        job.publishing = true;
        self.persist(&records)?;
        if let Err(error) = commit() {
            interrupt(
                &mut records[index],
                "publish_failed",
                "The final file could not be saved. Retry or choose an available folder.",
            );
            // Keep the truthful in-memory state even if a disk that just
            // accepted the journal has failed. Recovery also checks the path.
            let persisted = self.persist(&records);
            state.records = records;
            persisted?;
            return Err(StoreError::Storage(error));
        }
        records[index].publishing = false;
        if let Err(error) = self.persist(&records) {
            interrupt(&mut records[index], "save_unconfirmed", "The file was published, but completion could not be recorded. Check your folder before retrying.");
            state.records = records;
            return Err(StoreError::Storage(error));
        }
        state.records = records;
        if let Some(runtime) = state.runtime.get_mut(&run.id) {
            runtime.file_url = file_url;
        }
        Ok(true)
    }

    pub fn cancel(&self, id: &str) -> Result<watch::Receiver<bool>, StoreError> {
        let mut state = self.lock();
        let index = state
            .records
            .iter()
            .position(|job| job.id == id)
            .ok_or(StoreError::Missing)?;
        if !state.records[index].status.active() {
            return Err(StoreError::Inactive);
        }
        let mut records = state.records.clone();
        let runtime = state.runtime.get(id).ok_or(StoreError::Inactive)?;
        let job = &mut records[index];
        job.status = JobStatus::Cancelled;
        job.error = Some(JobError {
            code: "cancelled".into(),
            message: "Cancelled. Retry starts a fresh download.".into(),
        });
        job.updated_at = now();
        job.bytes_done = runtime.progress.written();
        self.persist(&records)?;
        runtime.cancelled.store(true, Ordering::Release);
        runtime.cancel.send_replace(true);
        let stopped = runtime.stopped.clone();
        state.records = records;
        Ok(stopped)
    }

    pub fn interrupt_all(&self) -> (Vec<watch::Receiver<bool>>, io::Result<()>) {
        let mut state = self.lock();
        state.shutting_down = true;
        let mut records = state.records.clone();
        for job in records.iter_mut().filter(|job| job.status.active()) {
            interrupt(
                job,
                "engine_stopped",
                "Pawket stopped before this download finished. Retry starts a fresh download.",
            );
        }
        let persisted = self.persist(&records);
        // Even a full disk must not prevent shutdown from stopping work. The
        // older on-disk active records become interrupted on the next load.
        state.records = records;
        let stopped = state
            .runtime
            .values()
            .map(|run| {
                run.cancelled.store(true, Ordering::Release);
                run.cancel.send_replace(true);
                run.stopped.clone()
            })
            .collect();
        (stopped, persisted)
    }

    pub fn claim_delivery(&self, id: &str) -> Result<bool, StoreError> {
        let mut state = self.lock();
        let index = state
            .records
            .iter()
            .position(|job| job.id == id)
            .ok_or(StoreError::Missing)?;
        if state.records[index].status != JobStatus::Done {
            return Err(StoreError::Inactive);
        }
        if state.records[index].delivered {
            return Ok(false);
        }
        let mut records = state.records.clone();
        records[index].delivered = true;
        self.persist(&records)?;
        state.records = records;
        Ok(true)
    }

    /// Where a finished job's file went in the person's folder.
    pub fn saved_path(&self, id: &str) -> Result<PathBuf, StoreError> {
        let state = self.lock();
        let job = state
            .records
            .iter()
            .find(|job| job.id == id)
            .ok_or(StoreError::Missing)?;
        job.local_path
            .clone()
            .filter(|_| job.status == JobStatus::Done)
            .ok_or(StoreError::Inactive)
    }

    pub fn expire_prepared(&self, ids: &[String]) -> io::Result<()> {
        let mut state = self.lock();
        let mut records = state.records.clone();
        for job in &mut records {
            if ids.contains(&job.id) && job.status == JobStatus::Done && job.local_path.is_none() {
                interrupt(job, "prepared_file_expired", "This prepared file expired. Retry makes a fresh copy; check Downloads first if you already saved it.");
            }
        }
        self.persist(&records)?;
        state.records = records;
        for id in ids {
            if let Some(run) = state.runtime.get_mut(id) {
                run.file_url = None;
            }
        }
        Ok(())
    }

    pub fn clear_finished(&self) -> io::Result<()> {
        let mut state = self.lock();
        let records: Vec<_> = state
            .records
            .iter()
            .filter(|job| job.status.active())
            .cloned()
            .collect();
        self.persist(&records)?;
        state.records = records;
        retain_runtime(&mut state);
        Ok(())
    }

    pub fn list(&self) -> Vec<JobView> {
        let state = self.lock();
        state
            .records
            .iter()
            .map(|job| {
                let runtime = state
                    .runtime
                    .get(&job.id)
                    .filter(|run| run.attempt == job.attempt);
                JobView {
                    id: job.id.clone(),
                    title: job.title.clone(),
                    source_url: job.spec.source_url.clone(),
                    folder: job.spec.folder.clone(),
                    label: job.label.clone(),
                    client: job.client.clone(),
                    status: job.status,
                    bytes_done: runtime
                        .filter(|_| job.status.active())
                        .map_or(job.bytes_done, |run| run.progress.written()),
                    bytes_total: runtime
                        .filter(|_| job.status.active())
                        .and_then(|run| run.progress.total()),
                    filename: job.filename.clone(),
                    url: runtime
                        .filter(|_| job.status == JobStatus::Done)
                        .and_then(|run| run.file_url.clone()),
                    error: job.error.clone(),
                    note: job.note.clone(),
                    delivered: job.delivered,
                    openable: job.status == JobStatus::Done && job.local_path.is_some(),
                    cancellable: job.status.active() && !state.shutting_down,
                    retryable: job.status.retryable()
                        && !state.shutting_down
                        && runtime.is_none_or(|run| *run.stopped.borrow()),
                }
            })
            .collect()
    }

    fn persist(&self, records: &[Record]) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let data = serde_json::to_vec(&Journal {
            version: 1,
            jobs: records.to_vec(),
        })
        .map_err(io::Error::other)?;
        if data.len() as u64 > MAX_FILE_BYTES {
            return Err(io::Error::other("The job history is too large to save."));
        }
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing job directory"))?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        #[cfg(unix)]
        std::fs::File::open(directory)?.sync_all()?;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn active_index(state: &State, run: &JobRun) -> Option<usize> {
    state
        .records
        .iter()
        .position(|job| job.id == run.id && job.attempt == run.attempt && job.status.active())
}

fn admit(state: &State) -> Result<(), StoreError> {
    if state.shutting_down {
        return Err(StoreError::Stopping);
    }
    if state
        .records
        .iter()
        .filter(|job| job.status.active())
        .count()
        >= MAX_ACTIVE_JOBS
    {
        return Err(StoreError::Busy);
    }
    Ok(())
}

fn new_runtime(state: &mut State, id: &str, attempt: u64) -> JobRun {
    let (cancel, receiver) = watch::channel(false);
    let (stopped, finished) = watch::channel(false);
    let progress = Arc::new(Progress::default());
    let cancelled = Arc::new(AtomicBool::new(false));
    state.runtime.insert(
        id.into(),
        Runtime {
            attempt,
            progress: progress.clone(),
            cancel,
            cancelled: cancelled.clone(),
            stopped: finished,
            file_url: None,
        },
    );
    JobRun {
        id: id.into(),
        attempt,
        progress,
        cancelled,
        cancel: receiver,
        stopped,
    }
}

fn retain_runtime(state: &mut State) {
    state
        .runtime
        .retain(|id, _| state.records.iter().any(|job| &job.id == id));
}

fn prune(records: &mut Vec<Record>) {
    while records.len() > MAX_JOBS {
        let Some(index) = records.iter().rposition(|job| !job.status.active()) else {
            break;
        };
        records.remove(index);
    }
}

fn interrupt(job: &mut Record, code: &str, message: &str) {
    job.status = JobStatus::Interrupted;
    job.error = Some(JobError {
        code: code.into(),
        message: message.into(),
    });
    job.delivered = false;
    job.updated_at = now();
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn error_message(message: &str) -> String {
    message
        .split_whitespace()
        .map(|word| if word.contains("://") { "[link]" } else { word })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(2048)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawket_core::{MediaFormat, MediaInfo};

    pub(super) fn spec() -> JobSpec {
        let info = MediaInfo {
            provider: "html_media".into(),
            ..MediaInfo::default()
        };
        let format = MediaFormat {
            id: "source-1".into(),
            url: "https://cdn.example.com/media.mp4?token=private-signed-url".into(),
            extension: "mp4".into(),
            ..MediaFormat::default()
        };
        JobSpec {
            source_url: "https://example.com/watch".into(),
            selection: Selection::capture(Some("plan_ephemeral_0"), &info, &format),
            save_to_folder: false,
            folder: None,
        }
    }

    fn add(store: &JobStore, id: &str) -> JobRun {
        store
            .enqueue(id, "Clip", Some("720p"), "web", spec())
            .unwrap()
    }

    #[test]
    fn restart_recovers_active_jobs_without_replaying_or_saving_capabilities() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let queued = add(&store, "queued");
        let running = add(&store, "running");
        store.start(&running).unwrap();
        let prepared = add(&store, "prepared");
        store
            .publish(
                &prepared,
                "clip.mp4",
                None,
                Some("/v1/files/prepared?ticket=SECRET".into()),
                17,
                || Ok(()),
            )
            .unwrap();
        let disk = std::fs::read_to_string(dir.path().join("jobs.json")).unwrap();
        assert!(
            !disk.contains("private-signed-url")
                && !disk.contains("cdn.example")
                && !disk.contains("SECRET")
                && !disk.contains("plan_ephemeral")
        );
        drop((queued, running, prepared, store));
        let recovered = JobStore::load(dir.path()).unwrap();
        let jobs = recovered.list();
        assert_eq!(jobs.len(), 3);
        assert!(jobs.iter().all(|job| job.status == JobStatus::Interrupted
            && job.retryable
            && !job.cancellable
            && job.url.is_none()));
        assert!(
            recovered.lock().runtime.is_empty(),
            "recovery must never start work"
        );
        assert_eq!(
            jobs[0].error.as_ref().unwrap().code,
            "prepared_file_expired"
        );
    }

    #[test]
    fn persisted_errors_do_not_retain_signed_urls_echoed_by_extractors() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let run = add(&store, "failed");
        store
            .fail(
                &run,
                "source_unavailable",
                "Could not fetch https://cdn.example.com/clip.mp4?token=ERROR_SECRET; try again.",
            )
            .unwrap();
        let disk = std::fs::read_to_string(dir.path().join("jobs.json")).unwrap();
        assert!(!disk.contains("ERROR_SECRET") && !disk.contains("cdn.example.com"));
        assert_eq!(
            store.list()[0].error.as_ref().unwrap().message,
            "Could not fetch [link] try again."
        );
    }

    #[test]
    fn completed_local_copy_survives_restart_but_missing_file_needs_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved.mp4");
        let store = JobStore::load(dir.path()).unwrap();
        let run = add(&store, "local");
        store
            .publish(&run, "saved.mp4", Some(path.clone()), None, 5, || {
                std::fs::write(&path, b"media")
            })
            .unwrap();
        drop((run, store));
        let recovered = JobStore::load(dir.path()).unwrap();
        let job = &recovered.list()[0];
        assert_eq!(job.status, JobStatus::Done);
        assert!(job.delivered && !job.retryable && job.url.is_none());
        drop(recovered);
        std::fs::remove_file(path).unwrap();
        let recovered = JobStore::load(dir.path()).unwrap();
        assert_eq!(recovered.list()[0].status, JobStatus::Interrupted);
        assert!(recovered.list()[0].retryable);
    }

    #[test]
    fn recovery_never_confuses_an_unconfirmed_publication_with_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("already-exists.mp4");
        std::fs::write(&path, b"unrelated file").unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let run = add(&store, "publishing");
        // Simulate a crash after the publication intent was journaled but
        // before persist_noclobber could detect the colliding destination.
        let mut records = store.lock().records.clone();
        records[0].status = JobStatus::Done;
        records[0].publishing = true;
        records[0].local_path = Some(path.clone());
        store.persist(&records).unwrap();
        drop((run, store));
        let recovered = JobStore::load(dir.path()).unwrap();
        assert_eq!(recovered.list()[0].status, JobStatus::Interrupted);
        assert_eq!(
            recovered.list()[0].error.as_ref().unwrap().code,
            "save_unconfirmed"
        );
        assert_eq!(std::fs::read(path).unwrap(), b"unrelated file");
    }

    #[test]
    fn one_engine_owns_a_state_directory_and_corruption_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        assert!(JobStore::load(dir.path()).is_err());
        drop(store);
        let path = dir.path().join("jobs.json");
        std::fs::write(&path, b"{corrupt").unwrap();
        assert!(JobStore::load(dir.path()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{corrupt");
    }

    #[test]
    fn concurrent_admission_never_exceeds_the_queue_cap() {
        let store = Arc::new(JobStore::memory());
        const ASKING: usize = MAX_ACTIVE_JOBS + 20;
        let barrier = Arc::new(std::sync::Barrier::new(ASKING));
        let handles: Vec<_> = (0..ASKING)
            .map(|index| {
                let store = store.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    store
                        .enqueue(&format!("job-{index}"), "Clip", None, "web", spec())
                        .is_ok()
                })
            })
            .collect();
        let accepted = handles
            .into_iter()
            .map(|handle| usize::from(handle.join().unwrap()))
            .sum::<usize>();
        assert_eq!(accepted, MAX_ACTIVE_JOBS);
        assert_eq!(store.list().len(), MAX_ACTIVE_JOBS);
    }

    #[tokio::test]
    async fn cancel_stops_work_and_fences_late_publication_and_callbacks() {
        let store = Arc::new(JobStore::memory());
        let run = add(&store, "cancel");
        store.start(&run).unwrap();
        let signal = store.cancel("cancel").unwrap();
        assert!(run.cancelled.load(Ordering::Acquire));
        assert!(matches!(store.retry("cancel"), Err(StoreError::Stopping)));
        let called = AtomicBool::new(false);
        assert!(!store
            .publish(&run, "late.mp4", None, None, 10, || {
                called.store(true, Ordering::Relaxed);
                Ok(())
            })
            .unwrap());
        assert!(!called.load(Ordering::Relaxed));
        assert!(!store.fail(&run, "late", "late error").unwrap());
        // Simulate the old worker acknowledging cleanup while retaining its
        // token to prove attempt fencing, independently of cancellation.
        run.stopped.send_replace(true);
        wait_for_signal(signal).await;
        let (next, _) = store.retry("cancel").unwrap();
        assert_eq!(next.attempt, 2);
        assert!(!store.start(&run).unwrap());
        assert!(!store
            .publish(&run, "stale.mp4", None, None, 10, || panic!(
                "stale publish"
            ))
            .unwrap());
        assert_eq!(store.list()[0].status, JobStatus::Queued);
        drop((run, next));
    }

    #[test]
    fn cleanup_failure_is_fenced_and_preserves_the_current_failure_on_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let old = add(&store, "cleanup");
        store.cancel(&old.id).unwrap();
        // Retain the old token solely to exercise a stale cleanup callback.
        old.stopped.send_replace(true);
        let (current, _) = store.retry(&old.id).unwrap();
        store
            .fail(&current, "source_unavailable", "The source was removed.")
            .unwrap();
        assert!(!store.cleanup_failed(&old, "old failure").unwrap());
        assert_eq!(
            store.list()[0].error.as_ref().unwrap().code,
            "source_unavailable"
        );
        assert!(store
            .cleanup_failed(&current, "file is still open")
            .unwrap());
        let job = &store.list()[0];
        assert_eq!(job.status, JobStatus::Interrupted);
        assert!(!job.retryable, "cleanup is not acknowledged yet");
        assert!(job
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("The source was removed."));
        drop((old, current, store));
        let restored = JobStore::load(dir.path()).unwrap();
        let job = &restored.list()[0];
        assert_eq!(job.status, JobStatus::Interrupted);
        assert_eq!(job.error.as_ref().unwrap().code, "cleanup_failed");
        assert!(job.retryable);
    }

    /// A program started while the store is open holds a copy of its lock
    /// file for an instant, as this test does for longer.
    #[test]
    fn a_closed_store_can_be_opened_again_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        assert!(JobStore::load(dir.path()).is_err());
        let _copy = store._lock.as_ref().unwrap().try_clone().unwrap();
        drop(store);
        assert!(JobStore::load(dir.path()).is_ok());
    }

    #[test]
    fn cleanup_failure_remains_visible_when_its_journal_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let run = add(&store, "cleanup");
        store.cancel(&run.id).unwrap();
        let path = dir.path().join("jobs.json");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(path).unwrap();
        assert!(matches!(
            store.cleanup_failed(&run, "access denied"),
            Err(StoreError::Storage(_))
        ));
        let job = &store.list()[0];
        assert_eq!(job.status, JobStatus::Interrupted);
        assert_eq!(job.error.as_ref().unwrap().code, "cleanup_failed");
        assert!(!job.retryable);
    }

    #[test]
    fn failed_persistence_cannot_accept_cancel_or_publish_a_job() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let run = add(&store, "existing");
        let path = dir.path().join("jobs.json");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(
            store.enqueue("new", "Clip", None, "web", spec()),
            Err(StoreError::Storage(_))
        ));
        assert!(matches!(
            store.cancel("existing"),
            Err(StoreError::Storage(_))
        ));
        assert!(!run.cancelled.load(Ordering::Acquire));
        assert!(matches!(
            store.publish(&run, "no.mp4", None, None, 1, || panic!(
                "unrecorded publication"
            )),
            Err(StoreError::Storage(_))
        ));
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].status, JobStatus::Queued);
    }

    #[tokio::test]
    async fn shutdown_keeps_cleanup_receivers_even_when_the_journal_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let run = add(&store, "active");
        let path = dir.path().join("jobs.json");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(path).unwrap();
        let (signals, persisted) = store.interrupt_all();
        assert!(persisted.is_err());
        assert_eq!(signals.len(), 1);
        assert!(run.cancelled.load(Ordering::Acquire));
        assert!(!*signals[0].borrow());
        drop(run);
        wait_for_signal(signals.into_iter().next().unwrap()).await;
    }

    #[test]
    fn oversized_metadata_is_rejected_before_admission_or_replacing_the_journal() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::load(dir.path()).unwrap();
        let before = std::fs::read(dir.path().join("jobs.json")).unwrap();
        assert!(matches!(
            store.enqueue(
                "huge",
                &"x".repeat(MAX_FILE_BYTES as usize),
                None,
                "web",
                spec()
            ),
            Err(StoreError::Storage(_))
        ));
        assert!(store.list().is_empty());
        assert_eq!(std::fs::read(dir.path().join("jobs.json")).unwrap(), before);
    }

    #[test]
    fn publication_failure_is_recoverable_and_never_claims_done() {
        let store = JobStore::memory();
        let run = add(&store, "failed");
        assert!(store
            .publish(
                &run,
                "no.mp4",
                Some(PathBuf::from("/unavailable/no.mp4")),
                None,
                1,
                || Err(io::Error::other("disk unavailable"))
            )
            .is_err());
        assert_eq!(store.list()[0].status, JobStatus::Interrupted);
        assert_eq!(
            store.list()[0].error.as_ref().unwrap().code,
            "publish_failed"
        );
    }

    #[test]
    fn shutdown_interrupts_active_work_and_prevents_new_admission() {
        let store = JobStore::memory();
        let run = add(&store, "running");
        store.start(&run).unwrap();
        store.interrupt_all().1.unwrap();
        assert_eq!(store.list()[0].status, JobStatus::Interrupted);
        assert!(run.cancelled.load(Ordering::Acquire));
        assert!(!store
            .publish(&run, "late.mp4", None, None, 1, || panic!(
                "published during shutdown"
            ))
            .unwrap());
        assert!(matches!(
            store.enqueue("new", "Clip", None, "web", spec()),
            Err(StoreError::Stopping)
        ));
    }

    #[test]
    fn history_cap_and_clear_preserve_active_jobs() {
        let store = JobStore::memory();
        let active = add(&store, "active");
        for index in 0..MAX_JOBS + 5 {
            let run = add(&store, &format!("done-{index}"));
            store
                .publish(&run, "clip.mp4", None, Some("ticket".into()), 1, || Ok(()))
                .unwrap();
        }
        assert_eq!(store.list().len(), MAX_JOBS);
        assert!(store.list().iter().any(|job| job.id == "active"));
        store.clear_finished().unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].id, active.id);
    }
}
