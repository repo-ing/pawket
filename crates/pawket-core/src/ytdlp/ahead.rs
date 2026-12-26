//! Starts on a YouTube video while the person is still choosing what to save.
//!
//! Reading a video's details takes yt-dlp a few seconds, and YouTube can have
//! it wait some more before a file may be fetched. Both begin with the
//! look-up here, so by the save most of that time has passed. A save that
//! finds nothing here, or can't use it, reads the video itself as before.

use super::{read_capped, Backend, GuardProxy, Run, EXIT_TIMEOUT, INSPECT_TIMEOUT};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{sync::watch, task::JoinHandle, time::timeout};

/// The addresses in the details work for hours; a choice takes less.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// Videos remembered at once: a few pages and phones can be choosing.
const KEPT: usize = 4;
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// What `yt-dlp -J` said about one video.
type Details = Arc<Vec<u8>>;

#[derive(Debug)]
struct Reading {
    id: String,
    started: Instant,
    /// Closes without a value when the video couldn't be read.
    details: watch::Receiver<Option<Details>>,
    task: JoinHandle<()>,
}

impl Reading {
    fn has_failed(&self) -> bool {
        self.details.has_changed().is_err() && self.details.borrow().is_none()
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Debug, Default)]
pub(super) struct Ahead {
    readings: Mutex<Vec<Reading>>,
}

impl Ahead {
    fn readings(&self) -> MutexGuard<'_, Vec<Reading>> {
        let mut readings = self
            .readings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        readings.retain(|reading| reading.started.elapsed() < FRESH);
        readings
    }

    /// Begin reading a video, unless that is under way or done.
    pub(super) fn start(&self, backend: &Backend, id: &str) {
        let mut readings = self.readings();
        if readings.iter().any(|it| it.id == id && !it.has_failed()) {
            return;
        }
        readings.retain(|it| it.id != id);
        if readings.len() >= KEPT {
            readings.remove(0);
        }
        let (found, details) = watch::channel(None);
        let task = tokio::spawn({
            let (backend, id) = (backend.clone(), id.to_owned());
            async move {
                if let Some(json) = read(&backend, &id).await {
                    found.send_replace(Some(Arc::new(json)));
                }
            }
        });
        readings.push(Reading {
            id: id.to_owned(),
            started: Instant::now(),
            details,
            task,
        });
    }

    /// The details of a video that was started on, once they are there.
    pub(super) async fn details(&self, id: &str) -> Option<Details> {
        let mut details = self
            .readings()
            .iter()
            .find(|it| it.id == id)?
            .details
            .clone();
        let found = details.wait_for(Option::is_some).await.ok()?;
        found.clone()
    }

    /// Details that didn't lead to a file are no use to the next save.
    pub(super) fn forget(&self, id: &str) {
        self.readings().retain(|it| it.id != id);
    }
}

async fn read(backend: &Backend, id: &str) -> Option<Vec<u8>> {
    let proxy = GuardProxy::start().await.ok()?;
    let mut command = backend.command(&proxy);
    command
        .args(["-J", "--"])
        .arg(format!("https://www.youtube.com/watch?v={id}"));
    let mut run = Run::spawn(command).ok()?;
    let (stdout, stderr) = (run.stdout().ok()?, run.stderr().ok()?);
    let output = async {
        tokio::join!(
            read_capped(stdout, MAX_BYTES),
            read_capped(stderr, super::MAX_STDERR_BYTES)
        )
    };
    let ((json, is_cut), _) = timeout(INSPECT_TIMEOUT, output).await.ok()?;
    let is_done = run.finish(EXIT_TIMEOUT).await.ok()?.success();
    (is_done && !is_cut).then_some(json)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::{download_with_options, tests_support::*, Progress};
    use super::*;
    use std::path::Path;

    const ID: &str = "jNQXAC9IVRw";

    fn asked(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("asked"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[tokio::test]
    async fn a_video_is_read_once_and_handed_to_every_save() {
        let dir = tempfile::tempdir().unwrap();
        let backend = scripted(dir.path(), "").await;
        backend.read_ahead(ID);
        backend.read_ahead(ID);
        assert!(backend.ahead.details(ID).await.is_some());
        backend.read_ahead(ID);
        assert!(backend.ahead.details(ID).await.is_some());
        assert_eq!(asked(dir.path()), ["read"]);
        assert!(backend.ahead.details("aaaaaaaaaaa").await.is_none());
    }

    #[tokio::test]
    async fn a_video_that_could_not_be_read_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let backend = scripted(dir.path(), "read").await;
        for _ in 0..2 {
            backend.read_ahead(ID);
            assert!(backend.ahead.details(ID).await.is_none());
        }
        assert_eq!(asked(dir.path()), ["read", "read"]);
    }

    #[tokio::test]
    async fn only_the_latest_videos_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let backend = scripted(dir.path(), "").await;
        for n in 0..=KEPT {
            backend.read_ahead(&format!("aaaaaaaaaa{n}"));
        }
        assert!(backend.ahead.details("aaaaaaaaaa0").await.is_none());
        assert!(backend.ahead.details("aaaaaaaaaa1").await.is_some());
        assert_eq!(backend.ahead.readings().len(), KEPT);
    }

    #[tokio::test]
    #[ignore = "looks youtube.com's address up, so it needs a network"]
    async fn a_save_uses_the_details_and_falls_back_to_the_link() {
        for (broken, runs) in [
            ("", vec!["read", "early"]),
            ("early", vec!["read", "early", "link"]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let backend = scripted(dir.path(), broken).await;
            backend.read_ahead(ID);
            let (info, format) = a_choice(ID);
            let saved = download_with_options(
                &backend,
                None,
                &info,
                &format,
                &dir.path().join("saves"),
                &Progress::default(),
                false,
            )
            .await
            .unwrap();
            assert_eq!(asked(dir.path()), runs);
            assert_eq!(saved.filename, "Clip.m4a");
            // Details that failed are gone; good ones serve the next save.
            assert_eq!(backend.ahead.details(ID).await.is_some(), broken.is_empty());
        }
    }
}
