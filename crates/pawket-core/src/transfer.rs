//! Saving a download to a temporary file in the output folder.
//!
//! A file over one part long, from a server that offers byte ranges and
//! states the file's length, is fetched as parts of `Plan::part_size`, up to
//! `Plan::parallel` at once, each written at its own offset in one file sized
//! up front. The first part comes from the response already open; the rest
//! are range requests to the same address on their own connections.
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
use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::TempPath;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use url::Url;

pub(crate) struct Plan {
    pub part_size: u64,
    pub parallel: usize,
}

pub(crate) const PLAN: Plan = Plan {
    part_size: 8 * 1024 * 1024,
    parallel: 8,
};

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
    let (file, path) = storage::create_temporary(job.directory).await?;
    let Some(offer) = Offer::of(&fetched.response, job.plan) else {
        let written = one_stream(job, fetched.response, file).await?;
        return Ok((path, written));
    };
    let url = fetched.url.clone();
    match in_parts(job, fetched, &path, file, &offer).await? {
        Parts::Done => Ok((path, offer.length)),
        Parts::Refused => {
            job.progress.set_written(job.already);
            let again = job.connections.fetch(url, job.allowed).await?;
            let file = tokio::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&path)
                .await?;
            let written = one_stream(job, again.response, file).await?;
            Ok((path, written))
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

#[derive(Clone, Copy, Debug)]
struct Part {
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
    path: &'a Path,
    offer: &'a Offer,
    written: AtomicU64,
}

async fn in_parts(
    job: &Job<'_>,
    fetched: Fetched,
    path: &Path,
    file: tokio::fs::File,
    offer: &Offer,
) -> Result<Parts> {
    file.set_len(offer.length).await?;
    let shared = Shared {
        job,
        url: &fetched.url,
        client: fetched.pinned.parts_client()?,
        path,
        offer,
        written: AtomicU64::new(0),
    };
    let parts: Vec<Part> = (0..offer.length)
        .step_by(job.plan.part_size as usize)
        .map(|first| Part {
            first,
            last: (first + job.plan.part_size).min(offer.length) - 1,
        })
        .collect();
    let mut opening = Some(fetched.response);
    let mut running = futures_util::stream::iter(parts.into_iter().map(|part| {
        let response = if part.first == 0 {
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
    file.sync_all().await?;
    Ok(Parts::Done)
}

/// Fetches and writes one part. `false` means the server refused ranges.
async fn fetch_part(
    shared: &Shared<'_>,
    part: Part,
    opening: Option<reqwest::Response>,
) -> Result<bool> {
    let response = match opening {
        Some(response) => response,
        None => match request_part(shared, part).await? {
            Some(response) => response,
            None => return Ok(false),
        },
    };
    write_part(shared, part, response).await?;
    Ok(true)
}

/// The part's 206 response, or `None` when ranges can't be used after all.
async fn request_part(shared: &Shared<'_>, part: Part) -> Result<Option<reqwest::Response>> {
    let mut request = shared
        .client
        .get(shared.url.clone())
        .header(RANGE, format!("bytes={}-{}", part.first, part.last));
    if let Some(validator) = shared.offer.if_range() {
        request = request.header(IF_RANGE, validator);
    }
    let response = request.send().await?;
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let exact = content_range(response.headers())
                == Some((part.first, part.last, shared.offer.length));
            let length_matches = response
                .content_length()
                .is_none_or(|length| length == part.length());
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

async fn write_part(shared: &Shared<'_>, part: Part, response: reqwest::Response) -> Result<()> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(shared.path)
        .await?;
    file.seek(SeekFrom::Start(part.first)).await?;
    let whole_file = response.status() == StatusCode::OK;
    let mut stream = response.bytes_stream();
    let mut done: u64 = 0;
    while done < part.length() {
        let Some(next) = stream.next().await else {
            break;
        };
        let chunk = next?;
        let room = part.length() - done;
        // The opening response is the whole file: keep only this part of it.
        // A range response must not run past its part into the next one.
        if chunk.len() as u64 > room && !whole_file {
            return Err(PawketError::Network(
                "the site sent more than the part of the file it was asked for".into(),
            ));
        }
        let take = (chunk.len() as u64).min(room) as usize;
        file.write_all(&chunk[..take]).await?;
        done += take as u64;
        let total = shared.written.fetch_add(take as u64, Ordering::Relaxed) + take as u64;
        shared.job.progress.set_written(shared.job.already + total);
    }
    if done < part.length() {
        return Err(PawketError::Network(
            "the site stopped sending part of the file".into(),
        ));
    }
    file.flush().await?;
    Ok(())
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
        progress: Progress,
    }

    impl Run {
        fn new() -> Self {
            Self {
                folder: tempfile::tempdir().unwrap(),
                connections: connections(),
                progress: Progress::default(),
            }
        }

        async fn save(&self, url: Url) -> Result<Vec<u8>> {
            let job = Job {
                connections: &self.connections,
                allowed: |_| true,
                directory: self.folder.path(),
                progress: &self.progress,
                already: 0,
                plan: &SMALL,
            };
            let fetched = self.connections.fetch(url, job.allowed).await?;
            let (path, written) = save(&job, fetched).await?;
            let data = std::fs::read(&path).unwrap();
            assert_eq!(written, data.len() as u64);
            assert_eq!(self.progress.written(), written);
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

    #[tokio::test]
    async fn a_part_that_ends_early_fails_instead_of_leaving_a_hole() {
        let data = pattern((PART * 4) as usize);
        let served = data.clone();
        let server = TestServer::start(move |request: &Request| {
            let reply = Reply::file(request, &served, "\"v1\"");
            match request.header("range") {
                Some(range) if range.starts_with("bytes=131072-") => Reply {
                    cut_after: Some(1000),
                    ..reply
                },
                _ => reply,
            }
        })
        .await;
        let run = Run::new();
        let error = run.save(server.url("/cut.mp4")).await.unwrap_err();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        assert!(run.leftovers().is_empty(), "{:?}", run.leftovers());
    }
}
