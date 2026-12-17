//! Saving a download to a temporary file in the output folder.
//!
//! A file over one part long, from a server that offers byte ranges and
//! states the file's length, is fetched as parts of `Plan::part_size`, up to
//! `Plan::parallel` at once, each written at its own offset in one file sized
//! up front. The first part comes from the response already open; the rest
//! are range requests to the same address on their own connections. A part
//! that fails is tried again on its own, from where it stopped.
//!
//! When the server names the file's version (ETag or Last-Modified), the
//! file has a fixed name and a small record of finished parts beside it, so
//! a save that is interrupted, by the process being stopped or by a part
//! failing after every retry, fetches only the missing parts next time. A
//! different version, length or part size starts again from zero.
//!
//! Anything else is one stream, as before: no `Accept-Ranges`, no length, a
//! file of one part or less, or a server that answers a range request with
//! the whole file, a range other than the one asked for, or a different
//! version of the file. The parts are then dropped and the file fetched
//! again from the start, with every redirect checked again.

use crate::network::{redirect_target, Connections, Fetched};
use crate::{storage, PawketError, Progress, Result};
use futures_util::StreamExt;
use reqwest::header::{
    HeaderMap, ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tempfile::TempPath;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use url::Url;

pub(crate) struct Plan {
    pub part_size: u64,
    pub parallel: usize,
    /// Further tries for a part that fails, each `backoff` times 1, 2, 4…
    pub retries: u32,
    pub backoff: Duration,
}

pub(crate) const PLAN: Plan = Plan {
    part_size: 8 * 1024 * 1024,
    parallel: 8,
    retries: 3,
    backoff: Duration::from_millis(500),
};

/// Resume files untouched for this long belong to saves nobody finished.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const RESUME_PREFIX: &str = ".pawket-resume-";

/// Where a download goes and how it is reported.
pub(crate) struct Job<'a> {
    pub connections: &'a Connections,
    /// The provider's rule for every address, redirects included.
    pub allowed: fn(&Url) -> bool,
    pub directory: &'a Path,
    pub progress: &'a Progress,
    /// Bytes already counted in `progress` by earlier files of the same save.
    pub already: u64,
    pub plan: &'a Plan,
}

/// Saves `fetched`'s body. Returns the temporary file and its size.
pub(crate) async fn save(job: &Job<'_>, fetched: Fetched) -> Result<(TempPath, u64)> {
    let Some(offer) = Offer::of(&fetched.response, job.plan) else {
        let (file, path) = storage::create_temporary(job.directory).await?;
        let written = one_stream(job, fetched.response, file).await?;
        return Ok((path, written));
    };
    let url = fetched.url.clone();
    let mut store = Store::open(job.directory, &url, &offer, job.plan).await?;
    match in_parts(job, fetched, &store, &offer).await {
        Ok(Parts::Done) => Ok((store.finish()?, offer.length)),
        Ok(Parts::Refused) => {
            drop(store);
            job.progress.set_written(job.already);
            let again = job.connections.fetch(url, job.allowed).await?;
            let (file, path) = storage::create_temporary(job.directory).await?;
            let written = one_stream(job, again.response, file).await?;
            Ok((path, written))
        }
        Err(error) => {
            // Kept only when trying again later can help.
            store.keep = store.resumable() && worth_retrying(&error);
            Err(error)
        }
    }
}

async fn one_stream(
    job: &Job<'_>,
    response: reqwest::Response,
    mut file: tokio::fs::File,
) -> Result<u64> {
    let mut written: u64 = 0;
    let mut stream = response.bytes_stream();
    while let Some(next) = stream.next().await {
        let chunk = next?;
        written = written.saturating_add(chunk.len() as u64);
        file.write_all(&chunk).await?;
        job.progress.set_written(job.already + written);
    }
    if written == 0 {
        return Err(PawketError::NotMedia);
    }
    file.sync_all().await?;
    Ok(written)
}

fn worth_retrying(error: &PawketError) -> bool {
    match error {
        PawketError::Network(_) | PawketError::RateLimited => true,
        PawketError::Http(status) => *status == 408 || *status >= 500,
        _ => false,
    }
}

/// What the first response says about fetching the file in parts.
struct Offer {
    length: u64,
    etag: Option<String>,
    last_modified: Option<String>,
}

impl Offer {
    fn of(response: &reqwest::Response, plan: &Plan) -> Option<Self> {
        let headers = response.headers();
        let ranges = text(headers, ACCEPT_RANGES)?
            .split(',')
            .any(|unit| unit.trim().eq_ignore_ascii_case("bytes"));
        // Ranges of a compressed body are ranges of the compressed bytes.
        let encoded = text(headers, CONTENT_ENCODING)
            .is_some_and(|coding| !coding.trim().eq_ignore_ascii_case("identity"));
        let length = response.content_length()?;
        (response.status() == StatusCode::OK && ranges && !encoded && length > plan.part_size).then(
            || Self {
                length,
                etag: text(headers, ETAG).map(str::to_owned),
                last_modified: text(headers, LAST_MODIFIED).map(str::to_owned),
            },
        )
    }

    /// `If-Range` needs a strong validator: a weak ETag can't be used.
    fn if_range(&self) -> Option<&str> {
        self.etag
            .as_deref()
            .filter(|tag| !tag.starts_with("W/"))
            .or(self.last_modified.as_deref())
    }

    /// Whether a part came from the same version of the file.
    fn same_version(&self, headers: &HeaderMap) -> bool {
        let same = |mine: &Option<String>, name| match (mine, text(headers, name)) {
            (Some(mine), Some(theirs)) => mine == theirs,
            _ => true,
        };
        same(&self.etag, ETAG) && same(&self.last_modified, LAST_MODIFIED)
    }
}

fn text(headers: &HeaderMap, name: reqwest::header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// What the resume record says. A save resumes only when all but `done`
/// match the file being saved now.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Record {
    version: u32,
    length: u64,
    part_size: u64,
    etag: Option<String>,
    last_modified: Option<String>,
    done: BTreeSet<u64>,
}

impl Record {
    fn same_file(&self, other: &Record) -> bool {
        (
            self.version,
            self.length,
            self.part_size,
            &self.etag,
            &self.last_modified,
        ) == (
            other.version,
            other.length,
            other.part_size,
            &other.etag,
            &other.last_modified,
        )
    }
}

/// The file the parts go into, removed when dropped unless `keep` is set.
struct Store {
    path: PathBuf,
    /// The locked resume record, when this save can be resumed.
    record: Option<Mutex<(std::fs::File, PathBuf, Record)>>,
    /// Parts already in the file from an earlier try.
    done: BTreeSet<u64>,
    keep: bool,
}

impl Store {
    async fn open(directory: &Path, url: &Url, offer: &Offer, plan: &Plan) -> Result<Self> {
        if offer.etag.is_none() && offer.last_modified.is_none() {
            return Self::plain(directory, offer).await;
        }
        tokio::fs::create_dir_all(directory).await?;
        sweep_abandoned(directory);
        let key = resume_key(url, offer.length);
        let part = directory.join(format!("{RESUME_PREFIX}{key:016x}.part"));
        let sidecar_path = directory.join(format!("{RESUME_PREFIX}{key:016x}.json"));
        let mut sidecar = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&sidecar_path)?;
        if sidecar.try_lock().is_err() {
            // The same file is being saved here already; save this copy
            // on its own, without a record.
            return Self::plain(directory, offer).await;
        }
        let wanted = Record {
            version: 1,
            length: offer.length,
            part_size: plan.part_size,
            etag: offer.etag.clone(),
            last_modified: offer.last_modified.clone(),
            done: BTreeSet::new(),
        };
        let mut text = String::new();
        let earlier: Option<Record> = sidecar
            .read_to_string(&mut text)
            .ok()
            .and_then(|_| serde_json::from_str(&text).ok());
        let intact = std::fs::metadata(&part).is_ok_and(|meta| meta.len() == offer.length);
        let done = match earlier {
            Some(earlier) if intact && earlier.same_file(&wanted) => earlier.done,
            _ => {
                // Start from zero in a fresh file of the full size.
                let (file, temp) = storage::create_temporary(directory).await?;
                file.set_len(offer.length).await?;
                drop(file);
                temp.persist(&part)
                    .map_err(|error| PawketError::Storage(error.to_string()))?;
                BTreeSet::new()
            }
        };
        let record = Record {
            done: done.clone(),
            ..wanted
        };
        write_record(&mut sidecar, &record)?;
        Ok(Self {
            path: part,
            record: Some(Mutex::new((sidecar, sidecar_path, record))),
            done,
            keep: false,
        })
    }

    /// An ordinary temporary file of the full size, with no record.
    async fn plain(directory: &Path, offer: &Offer) -> Result<Self> {
        let (file, temp) = storage::create_temporary(directory).await?;
        file.set_len(offer.length).await?;
        Ok(Self {
            path: temp
                .keep()
                .map_err(|error| PawketError::Storage(error.to_string()))?,
            record: None,
            done: BTreeSet::new(),
            keep: false,
        })
    }

    fn resumable(&self) -> bool {
        self.record.is_some()
    }

    /// Notes a part as finished. Its bytes must already be on disk.
    fn mark_done(&self, index: u64) -> Result<()> {
        let Some(record) = &self.record else {
            return Ok(());
        };
        let mut guard = record
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (file, _, record) = &mut *guard;
        record.done.insert(index);
        let snapshot = record.clone();
        write_record(file, &snapshot)
    }

    /// The finished file, removed once the caller is done with it.
    fn finish(&mut self) -> Result<TempPath> {
        if let Some(record) = self.record.take() {
            let (file, path, _) = record
                .into_inner()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            drop(file);
            std::fs::remove_file(path)?;
        }
        self.keep = true;
        Ok(TempPath::try_from_path(std::mem::take(&mut self.path))?)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        let _ = std::fs::remove_file(&self.path);
        if let Some(record) = self.record.take() {
            let (file, path, _) = record
                .into_inner()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    }
}

fn write_record(file: &mut std::fs::File, record: &Record) -> Result<()> {
    let text =
        serde_json::to_vec(record).map_err(|error| PawketError::Storage(error.to_string()))?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&text)?;
    file.set_len(text.len() as u64)?;
    Ok(())
}

/// Names the resume files for a link and length without writing the link
/// itself, which can hold signed tokens, into the folder.
fn resume_key(url: &Url, length: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    (url.as_str(), length).hash(&mut hasher);
    hasher.finish()
}

/// Removes resume files that nothing has touched for a day.
fn sweep_abandoned(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let abandoned = entry
            .file_name()
            .to_string_lossy()
            .starts_with(RESUME_PREFIX)
            && entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| {
                    now.duration_since(modified)
                        .is_ok_and(|age| age > ABANDONED_AFTER)
                });
        if abandoned {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Part {
    index: u64,
    first: u64,
    last: u64,
}

impl Part {
    fn length(self) -> u64 {
        self.last - self.first + 1
    }
}

enum Parts {
    Done,
    /// The server can't be trusted with ranges for this file: start over.
    Refused,
}

struct Shared<'a> {
    job: &'a Job<'a>,
    url: &'a Url,
    client: reqwest::Client,
    store: &'a Store,
    offer: &'a Offer,
    written: AtomicU64,
}

async fn in_parts(job: &Job<'_>, fetched: Fetched, store: &Store, offer: &Offer) -> Result<Parts> {
    let size = job.plan.part_size;
    let parts: Vec<Part> = (0..offer.length.div_ceil(size))
        .map(|index| Part {
            index,
            first: index * size,
            last: ((index + 1) * size).min(offer.length) - 1,
        })
        .collect();
    let already: u64 = parts
        .iter()
        .filter(|part| store.done.contains(&part.index))
        .map(|part| part.length())
        .sum();
    job.progress.set_written(job.already + already);
    let shared = Shared {
        job,
        url: &fetched.url,
        client: fetched.pinned.parts_client()?,
        store,
        offer,
        written: AtomicU64::new(already),
    };
    let mut opening = (!store.done.contains(&0)).then_some(fetched.response);
    let missing = parts
        .into_iter()
        .filter(|part| !store.done.contains(&part.index));
    let mut running = futures_util::stream::iter(missing.map(|part| {
        let response = if part.index == 0 {
            opening.take()
        } else {
            None
        };
        fetch_part(&shared, part, response)
    }))
    .buffer_unordered(job.plan.parallel.max(1));
    while let Some(outcome) = running.next().await {
        if !outcome? {
            return Ok(Parts::Refused);
        }
    }
    drop(running);
    tokio::fs::OpenOptions::new()
        .write(true)
        .open(&store.path)
        .await?
        .sync_all()
        .await?;
    Ok(Parts::Done)
}

/// Fetches and writes one part, trying again from where a failed try
/// stopped. `false` means the server refused ranges.
async fn fetch_part(
    shared: &Shared<'_>,
    part: Part,
    mut opening: Option<reqwest::Response>,
) -> Result<bool> {
    let plan = shared.job.plan;
    let mut done: u64 = 0;
    let mut tries: u32 = 0;
    loop {
        let attempt = async {
            let response = match opening.take() {
                Some(response) => response,
                None => match request_part(shared, part, done).await? {
                    Some(response) => response,
                    None => return Ok(false),
                },
            };
            write_part(shared, part, &mut done, response).await?;
            Ok(true)
        };
        match attempt.await {
            Ok(true) => {
                shared.store.mark_done(part.index)?;
                return Ok(true);
            }
            Ok(false) => return Ok(false),
            Err(error) if tries < plan.retries && worth_retrying(&error) => {
                tokio::time::sleep(plan.backoff * 2u32.pow(tries)).await;
                tries += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// The part's 206 response from byte `done` on, or `None` when ranges can't
/// be used after all.
async fn request_part(
    shared: &Shared<'_>,
    part: Part,
    done: u64,
) -> Result<Option<reqwest::Response>> {
    let first = part.first + done;
    let mut request = shared
        .client
        .get(shared.url.clone())
        .header(RANGE, format!("bytes={first}-{}", part.last));
    if let Some(validator) = shared.offer.if_range() {
        request = request.header(IF_RANGE, validator);
    }
    let response = request.send().await?;
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let exact =
                content_range(response.headers()) == Some((first, part.last, shared.offer.length));
            let length_matches = response
                .content_length()
                .is_none_or(|length| length == part.last - first + 1);
            Ok(
                (exact && length_matches && shared.offer.same_version(response.headers()))
                    .then_some(response),
            )
        }
        StatusCode::OK => Ok(None),
        status if status.is_redirection() => {
            // Parts follow no redirects. One to a place Pawket may not go
            // is refused here; any other sends the save back to one stream,
            // whose fetch checks every hop again.
            let target = redirect_target(shared.url, &response)?;
            if !(shared.job.allowed)(&target) {
                return Err(PawketError::BlockedAddress);
            }
            Ok(None)
        }
        StatusCode::TOO_MANY_REQUESTS => Err(PawketError::RateLimited),
        status => Err(PawketError::Http(status.as_u16())),
    }
}

/// `(first, last, length)` from `Content-Range: bytes first-last/length`.
fn content_range(headers: &HeaderMap) -> Option<(u64, u64, u64)> {
    let spec = text(headers, CONTENT_RANGE)?
        .trim()
        .strip_prefix("bytes ")?;
    let (range, length) = spec.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((
        first.trim().parse().ok()?,
        last.trim().parse().ok()?,
        length.trim().parse().ok()?,
    ))
}

/// Writes `response` into the part from byte `done` on, advancing `done`
/// only past bytes that reached the file.
async fn write_part(
    shared: &Shared<'_>,
    part: Part,
    done: &mut u64,
    response: reqwest::Response,
) -> Result<()> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(&shared.store.path)
        .await?;
    file.seek(SeekFrom::Start(part.first + *done)).await?;
    // The opening response is the whole file: only this part of it is kept.
    // A range response must not run past its part into the next one.
    let whole_file = response.status() == StatusCode::OK;
    let mut stream = response.bytes_stream();
    let mut pending: u64 = 0;
    let received = async {
        while *done + pending < part.length() {
            let Some(next) = stream.next().await else {
                break;
            };
            let chunk = next?;
            let room = part.length() - *done - pending;
            if chunk.len() as u64 > room && !whole_file {
                return Err(PawketError::Network(
                    "the site sent more than the part of the file it was asked for".into(),
                ));
            }
            let take = (chunk.len() as u64).min(room) as usize;
            file.write_all(&chunk[..take]).await?;
            pending += take as u64;
            let total = shared.written.fetch_add(take as u64, Ordering::Relaxed) + take as u64;
            shared.job.progress.set_written(shared.job.already + total);
        }
        if *done + pending < part.length() {
            return Err(PawketError::Network(
                "the site stopped sending part of the file".into(),
            ));
        }
        Ok(())
    }
    .await;
    // Whatever happened, the bytes handed to the file must be in it before
    // they count: a retry carries on after them.
    file.flush().await?;
    if shared.store.resumable() && received.is_ok() {
        file.sync_data().await?;
    }
    *done += pending;
    received
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::Timeouts;
    use crate::testserver::{pattern, Reply, Request, TestServer};
    use std::time::Duration;

    const PART: u64 = 64 * 1024;
    const SMALL: Plan = Plan {
        part_size: PART,
        parallel: 4,
        retries: 3,
        backoff: Duration::from_millis(5),
    };

    fn connections() -> Connections {
        let quick = Timeouts {
            connect: Duration::from_secs(2),
            idle: Duration::from_secs(2),
        };
        Connections::new(quick, Duration::from_secs(60))
    }

    struct Run {
        folder: tempfile::TempDir,
        connections: Connections,
    }

    impl Run {
        fn new() -> Self {
            Self {
                folder: tempfile::tempdir().unwrap(),
                connections: connections(),
            }
        }

        async fn save(&self, url: Url) -> Result<Vec<u8>> {
            let progress = Progress::default();
            let job = Job {
                connections: &self.connections,
                allowed: |_| true,
                directory: self.folder.path(),
                progress: &progress,
                already: 0,
                plan: &SMALL,
            };
            let fetched = self.connections.fetch(url, job.allowed).await?;
            let (path, written) = save(&job, fetched).await?;
            let data = std::fs::read(&path).unwrap();
            assert_eq!(written, data.len() as u64);
            assert_eq!(progress.written(), written);
            Ok(data)
        }

        /// Files left in the output folder.
        fn leftovers(&self) -> Vec<String> {
            std::fs::read_dir(self.folder.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        }
    }

    fn range_requests(server: &TestServer) -> Vec<String> {
        let mut ranges: Vec<String> = server.ranges().into_iter().flatten().collect();
        ranges.sort();
        ranges
    }

    #[tokio::test]
    async fn a_large_file_comes_in_parts_each_written_at_its_offset() {
        let data = pattern((PART * 5 + 1234) as usize);
        let served = data.clone();
        let server =
            TestServer::start(move |request| Reply::file(request, &served, "\"v1\"")).await;
        let run = Run::new();
        assert_eq!(run.save(server.url("/big.mp4")).await.unwrap(), data);
        let mut expected: Vec<String> = (1..6)
            .map(|part| {
                let first = part * PART;
                let last = (first + PART).min(data.len() as u64) - 1;
                format!("bytes={first}-{last}")
            })
            .collect();
        expected.sort();
        assert_eq!(range_requests(&server), expected);
        // The opening request has no range; each part gets its own connection.
        assert_eq!(server.ranges()[0], None);
        assert!(
            server.connections() > 2,
            "{} connections",
            server.connections()
        );
        assert!(server
            .requests()
            .iter()
            .skip(1)
            .all(|request| request.header("if-range") == Some("\"v1\"")));
    }

    #[tokio::test]
    async fn a_file_of_one_part_or_less_is_one_stream() {
        let data = pattern(PART as usize);
        let served = data.clone();
        let server =
            TestServer::start(move |request| Reply::file(request, &served, "\"v1\"")).await;
        assert_eq!(Run::new().save(server.url("/one.mp4")).await.unwrap(), data);
        assert_eq!(server.ranges(), vec![None]);
    }

    #[tokio::test]
    async fn no_accept_ranges_means_one_stream() {
        let data = pattern((PART * 3) as usize);
        let served = data.clone();
        let server = TestServer::start(move |_| Reply::ok(served.clone())).await;
        assert_eq!(
            Run::new().save(server.url("/plain.mp4")).await.unwrap(),
            data
        );
        assert_eq!(server.ranges(), vec![None]);
    }

    #[tokio::test]
    async fn an_unknown_length_means_one_stream() {
        let data = pattern((PART * 3) as usize);
        let served = data.clone();
        let server = TestServer::start(move |_| Reply {
            unstated_length: true,
            ..Reply::ok(served.clone()).with("Accept-Ranges", "bytes")
        })
        .await;
        assert_eq!(
            Run::new().save(server.url("/live.mp4")).await.unwrap(),
            data
        );
        assert_eq!(server.ranges(), vec![None]);
    }

    #[tokio::test]
    async fn a_part_answered_with_the_whole_file_falls_back_to_one_stream() {
        let data = pattern((PART * 4) as usize);
        let served = data.clone();
        // Says it takes ranges, then answers every range with a plain 200.
        let server =
            TestServer::start(move |_| Reply::ok(served.clone()).with("Accept-Ranges", "bytes"))
                .await;
        let run = Run::new();
        assert_eq!(run.save(server.url("/liar.mp4")).await.unwrap(), data);
        let requests = server.ranges();
        assert_eq!(requests.last().unwrap(), &None, "{requests:?}");
    }

    #[tokio::test]
    async fn a_file_that_changes_mid_download_is_fetched_again_whole() {
        let old = pattern((PART * 4) as usize);
        let new: Vec<u8> = old.iter().map(|byte| byte ^ 0x5a).collect();
        let (first, second) = (old.clone(), new.clone());
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let server = TestServer::start(move |request| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Reply::file(request, &first, "\"v1\"")
            } else {
                Reply::file(request, &second, "\"v2\"")
            }
        })
        .await;
        let saved = Run::new().save(server.url("/edited.mp4")).await.unwrap();
        assert_eq!(saved, new, "parts of two versions were mixed");
    }

    #[tokio::test]
    async fn a_redirect_to_a_private_address_during_a_range_request_is_blocked() {
        let forbidden = TestServer::forbidden().await;
        let data = pattern((PART * 4) as usize);
        for target in [
            format!("http://127.0.0.1:{}/secret", forbidden.port),
            format!("https://127.0.0.1:{}/secret", forbidden.port),
            "https://10.0.0.1/secret".to_owned(),
            "https://169.254.169.254/latest/meta-data".to_owned(),
        ] {
            let served = data.clone();
            let server =
                TestServer::start(move |request: &Request| match request.header("range") {
                    Some(_) => Reply::redirect(&target),
                    None => Reply::file(request, &served, "\"v1\""),
                })
                .await;
            let run = Run::new();
            let error = run.save(server.url("/clip.mp4")).await.unwrap_err();
            assert!(
                matches!(error, PawketError::BlockedAddress | PawketError::InvalidUrl),
                "{error:?}"
            );
            assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
        }
        assert_eq!(forbidden.connections(), 0);
    }

    #[tokio::test]
    async fn a_stated_length_longer_than_the_body_fails_one_stream() {
        let data = pattern(50_000);
        let served = data.clone();
        let server = TestServer::start(move |_| Reply {
            stated_length: Some(served.len() as u64 + 5_000),
            ..Reply::ok(served.clone())
        })
        .await;
        let run = Run::new();
        let error = run.save(server.url("/short.mp4")).await.unwrap_err();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }

    #[tokio::test]
    async fn a_stated_length_the_parts_contradict_never_leaves_a_padded_file() {
        // Claims 1 MiB more than it has. Its ranges tell the truth, so the
        // parts don't match the claim and the save falls back to one
        // stream, which then ends short.
        let data = pattern((PART * 4) as usize);
        let served = data.clone();
        let server = TestServer::start(move |request: &Request| match request.header("range") {
            Some(_) => Reply::file(request, &served, "\"v1\""),
            None => Reply {
                stated_length: Some(served.len() as u64 + 1024 * 1024),
                ..Reply::file(request, &served, "\"v1\"")
            },
        })
        .await;
        let run = Run::new();
        let error = run.save(server.url("/padded.mp4")).await.unwrap_err();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }

    /// Serves `data` with `etag`, except that the part starting at byte
    /// `broken` is cut short while `failures` is above zero.
    fn flaky(
        data: std::sync::Arc<std::sync::Mutex<(Vec<u8>, String)>>,
        broken: u64,
        failures: std::sync::Arc<std::sync::atomic::AtomicI64>,
    ) -> impl Fn(&Request) -> Reply + Send + Sync + 'static {
        move |request| {
            let (bytes, etag) = data.lock().unwrap().clone();
            let reply = Reply::file(request, &bytes, &etag);
            let first = request
                .range(bytes.len() as u64)
                .map(|(first, _)| first)
                .unwrap_or(u64::MAX);
            let hit = (broken..broken + PART).contains(&first);
            if hit && failures.fetch_sub(1, Ordering::SeqCst) > 0 {
                Reply {
                    cut_after: Some(1000),
                    ..reply
                }
            } else {
                reply
            }
        }
    }

    fn resume_files(run: &Run) -> Vec<String> {
        let mut names: Vec<String> = run
            .leftovers()
            .into_iter()
            .filter(|name| name.starts_with(".pawket-resume-"))
            .collect();
        names.sort();
        names
    }

    fn done_parts(run: &Run) -> Vec<u64> {
        let sidecar = resume_files(run)
            .into_iter()
            .find(|name| name.ends_with(".json"))
            .expect("a resume record");
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(run.folder.path().join(sidecar)).unwrap())
                .unwrap();
        record["done"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| part.as_u64().unwrap())
            .collect()
    }

    fn shared_file(
        data: Vec<u8>,
        etag: &str,
    ) -> std::sync::Arc<std::sync::Mutex<(Vec<u8>, String)>> {
        std::sync::Arc::new(std::sync::Mutex::new((data, etag.to_owned())))
    }

    #[tokio::test]
    async fn a_part_that_ends_early_fails_instead_of_leaving_a_hole() {
        let data = pattern((PART * 4) as usize);
        let failures = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(i64::MAX));
        let server =
            TestServer::start(flaky(shared_file(data, "\"v1\""), 2 * PART, failures)).await;
        let run = Run::new();
        let error = run.save(server.url("/cut.mp4")).await.unwrap_err();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        // Only the resume record and its unfinished file stay, and the
        // record doesn't count the part that never arrived.
        assert_eq!(run.leftovers().len(), 2, "{:?}", run.leftovers());
        assert_eq!(resume_files(&run).len(), 2);
        assert!(!done_parts(&run).contains(&2));
    }

    #[tokio::test]
    async fn a_failed_part_is_retried_alone_from_where_it_stopped() {
        let data = pattern((PART * 5) as usize);
        let failures = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1));
        let server = TestServer::start(flaky(
            shared_file(data.clone(), "\"v1\""),
            2 * PART,
            failures,
        ))
        .await;
        let run = Run::new();
        assert_eq!(run.save(server.url("/flaky.mp4")).await.unwrap(), data);
        let ranges = range_requests(&server);
        // Parts 1, 3 and 4 once; part 2 twice, the second time from byte
        // 1000 of the part, where the cut connection stopped.
        assert_eq!(ranges.len(), 5, "{ranges:?}");
        assert!(ranges.contains(&format!("bytes={}-{}", 2 * PART, 3 * PART - 1)));
        assert!(ranges.contains(&format!("bytes={}-{}", 2 * PART + 1000, 3 * PART - 1)));
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }

    #[tokio::test]
    async fn a_part_that_keeps_failing_gives_up_after_three_retries() {
        let data = pattern((PART * 4) as usize);
        let failures = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(i64::MAX));
        let server =
            TestServer::start(flaky(shared_file(data, "\"v1\""), 2 * PART, failures)).await;
        let run = Run::new();
        let error = run.save(server.url("/broken.mp4")).await.unwrap_err();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        let tries = range_requests(&server)
            .iter()
            .filter_map(|range| {
                range
                    .strip_prefix("bytes=")?
                    .split('-')
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .filter(|first| (2 * PART..3 * PART).contains(first))
            .count();
        // The first try and three more, each carrying on where the last stopped.
        assert_eq!(tries, 4, "{:?}", range_requests(&server));
    }

    #[tokio::test]
    async fn server_errors_are_retried_and_a_missing_part_is_not() {
        let data = pattern((PART * 4) as usize);
        for (status, retried) in [(503, true), (404, false)] {
            let served = data.clone();
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = calls.clone();
            let server = TestServer::start(move |request: &Request| {
                let part_three = request
                    .header("range")
                    .is_some_and(|range| range.starts_with(&format!("bytes={}", 3 * PART)));
                if part_three && counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    Reply::status(status)
                } else {
                    Reply::file(request, &served, "\"v1\"")
                }
            })
            .await;
            let run = Run::new();
            let result = run.save(server.url("/status.mp4")).await;
            if retried {
                assert_eq!(result.unwrap(), data);
                assert_eq!(calls.load(Ordering::SeqCst), 2);
            } else {
                assert!(matches!(result, Err(PawketError::Http(404))), "{result:?}");
                assert_eq!(calls.load(Ordering::SeqCst), 1);
                assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
            }
        }
    }

    #[tokio::test]
    async fn an_interrupted_download_resumes_with_only_the_missing_part() {
        let data = pattern((PART * 6) as usize);
        let file = shared_file(data.clone(), "\"v1\"");
        let failures = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(i64::MAX));
        let server = TestServer::start(flaky(file, 4 * PART, failures.clone())).await;
        let run = Run::new();
        assert!(run.save(server.url("/resume.mp4")).await.is_err());
        assert_eq!(done_parts(&run), vec![0, 1, 2, 3, 5]);
        failures.store(0, Ordering::SeqCst);
        let before = server.requests().len();
        assert_eq!(run.save(server.url("/resume.mp4")).await.unwrap(), data);
        let again: Vec<Option<String>> = server.ranges()[before..].to_vec();
        assert_eq!(
            again,
            vec![None, Some(format!("bytes={}-{}", 4 * PART, 5 * PART - 1))]
        );
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }

    #[tokio::test]
    async fn resume_starts_over_when_the_etag_or_last_modified_changed() {
        let old = pattern((PART * 4) as usize);
        let new: Vec<u8> = old.iter().map(|byte| byte.wrapping_add(1)).collect();
        for header in ["ETag", "Last-Modified"] {
            let file = shared_file(old.clone(), "first");
            let failures = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(i64::MAX));
            let serving = (file.clone(), failures.clone());
            let server = TestServer::start(move |request: &Request| {
                let mut reply = flaky(serving.0.clone(), 2 * PART, serving.1.clone())(request);
                let version = serving.0.lock().unwrap().1.clone();
                reply.headers.retain(|(name, _)| name != "ETag");
                reply.with(header, &version)
            })
            .await;
            let run = Run::new();
            assert!(run.save(server.url("/edited.mp4")).await.is_err());
            assert_eq!(done_parts(&run), vec![0, 1, 3], "{header}");
            *file.lock().unwrap() = (new.clone(), "second".into());
            failures.store(0, Ordering::SeqCst);
            let before = server.requests().len();
            assert_eq!(
                run.save(server.url("/edited.mp4")).await.unwrap(),
                new,
                "{header}"
            );
            let again = server.ranges()[before..].iter().flatten().count();
            assert_eq!(again, 3, "{header}: every part fetched again");
            assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
        }
    }

    #[tokio::test]
    async fn without_a_validator_nothing_is_kept_for_resuming() {
        let data = pattern((PART * 4) as usize);
        let failures = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(i64::MAX));
        let cut = flaky(shared_file(data, "unused"), 2 * PART, failures);
        let server = TestServer::start(move |request: &Request| {
            let mut reply = cut(request);
            reply.headers.retain(|(name, _)| name != "ETag");
            reply
        })
        .await;
        let run = Run::new();
        assert!(run.save(server.url("/anonymous.mp4")).await.is_err());
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }

    #[tokio::test]
    async fn two_saves_of_one_file_at_once_both_finish() {
        let data = pattern((PART * 6) as usize);
        let served = data.clone();
        let server = TestServer::start(move |request: &Request| Reply {
            chunk: Some((16 * 1024, Duration::from_millis(2))),
            ..Reply::file(request, &served, "\"v1\"")
        })
        .await;
        let run = Run::new();
        let (first, second) = tokio::join!(
            run.save(server.url("/twice.mp4")),
            run.save(server.url("/twice.mp4"))
        );
        assert_eq!(first.unwrap(), data);
        assert_eq!(second.unwrap(), data);
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }
}
