//! The route book shared by every clone of an engine, optionally kept in a
//! JSON file so learning survives restarts, plus the network it applies to.

use super::book::{Book, Key, Outcome, Route, RouteReport, Task};
use serde::Serialize;
use std::{
    net::{IpAddr, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Public addresses used only to ask the operating system which local
/// address it would send from. Connecting a UDP socket sends nothing.
const PROBE_V6: &str = "[2606:4700:4700::1111]:443";
const PROBE_V4: &str = "1.1.1.1:443";

#[derive(Clone, Debug, Default)]
pub(crate) struct Memory {
    inner: Arc<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    book: Mutex<Book>,
    path: Option<PathBuf>,
    /// Serialises saves; each save writes the book as it is at that moment,
    /// so the last save to finish always holds the newest state.
    writer: tokio::sync::Mutex<()>,
}

/// What the engine has learned, for display.
#[derive(Clone, Debug, Serialize)]
pub struct RouteSummary {
    /// This computer's current network, as a short local hash.
    pub network: String,
    pub entries: Vec<RouteReport>,
}

impl Memory {
    /// Learning kept in `path`. A missing, oversized or unreadable file
    /// starts empty rather than failing: it only affects speed, never results.
    pub(crate) async fn load(path: PathBuf) -> Self {
        let book = read_book(&path).await.unwrap_or_default();
        Self {
            inner: Arc::new(Inner {
                book: Mutex::new(book),
                path: Some(path),
                writer: tokio::sync::Mutex::new(()),
            }),
        }
    }

    pub(crate) fn key(&self, site: &str, task: Task) -> Key {
        Key {
            network: network_key(),
            site: site.to_owned(),
            task,
        }
    }

    pub(crate) fn head_starts(&self, key: &Key, routes: &[Route]) -> Vec<bool> {
        self.book().head_starts(key, routes, now())
    }

    pub(crate) fn success_rate(&self, key: &Key, route: Route) -> f64 {
        self.book().success_rate(key, route, now())
    }

    /// Note an attempt. The file is written in the background, so a slow
    /// disk never delays an answer.
    pub(crate) fn record(&self, key: &Key, route: Route, outcome: Outcome, seconds: f64) {
        self.book().record(key, route, outcome, seconds, now());
        if self.inner.path.is_some() {
            let memory = self.clone();
            tokio::spawn(async move { memory.save().await });
        }
    }

    /// Write the book as it is now. Saves are serialised, and each one
    /// snapshots the book after taking its turn, so the last write holds
    /// the newest state.
    pub(crate) async fn save(&self) {
        let Some(path) = &self.inner.path else {
            return;
        };
        let _writing = self.inner.writer.lock().await;
        let snapshot = self.book().clone();
        // Learning is an optimisation: a failed save must not fail a download.
        let _ = write_book(path, &snapshot).await;
    }

    pub(crate) fn summary(&self) -> RouteSummary {
        RouteSummary {
            network: network_key(),
            entries: self.book().report(now()),
        }
    }

    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        // A panic while holding the lock leaves plain data; keep using it.
        self.inner
            .book
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

async fn read_book(path: &Path) -> Option<Book> {
    let metadata = tokio::fs::metadata(path).await.ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_slice::<Book>(&tokio::fs::read(path).await.ok()?)
        .ok()
        .map(Book::sanitized)
}

/// Replace the file atomically. It names sites the user visited, so only
/// the user can read it, and each process uses its own temporary file.
async fn write_book(path: &Path, book: &Book) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let data = serde_json::to_vec(book).map_err(std::io::Error::other)?;
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary).await?;
    file.write_all(&data).await?;
    file.sync_all().await?;
    drop(file);
    tokio::fs::rename(&temporary, path).await
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// A short hash of the network this computer is on: the /64 of its public
/// IPv6 address when it has one, otherwise the /24 of its IPv4 address. Home
/// and office therefore learn separately. Only the hash is kept, locally.
pub(crate) fn network_key() -> String {
    let prefix = local_address(PROBE_V6, "[::]:0")
        .and_then(|ip| match ip {
            IpAddr::V6(v6) if crate::network::is_public_ip(ip) => Some(v6.octets()[..8].to_vec()),
            _ => None,
        })
        .or_else(|| match local_address(PROBE_V4, "0.0.0.0:0")? {
            IpAddr::V4(v4) => Some(v4.octets()[..3].to_vec()),
            IpAddr::V6(_) => None,
        });
    match prefix {
        Some(bytes) => format!("{:08x}", fnv1a(&bytes) as u32),
        None => "offline".into(),
    }
}

fn local_address(target: &str, bind: &str) -> Option<IpAddr> {
    let socket = UdpSocket::bind(bind).ok()?;
    socket.connect(target).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// FNV-1a: stable across Rust versions, unlike the standard hasher.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(site: &str) -> Key {
        Key {
            network: "n1".into(),
            site: site.into(),
            task: Task::Inspect,
        }
    }

    #[tokio::test]
    async fn learning_survives_a_restart_in_a_private_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("routes.json");
        let memory = Memory::load(path.clone()).await;
        for _ in 0..3 {
            memory.record(&key("x"), Route::XNative, Outcome::Failed, 1.0);
        }
        memory.save().await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let restarted = Memory::load(path).await;
        assert_eq!(
            restarted.head_starts(&key("x"), &[Route::XNative, Route::Ytdlp]),
            [true, true]
        );
    }

    #[tokio::test]
    async fn a_corrupt_or_huge_file_starts_empty() {
        let directory = tempfile::tempdir().unwrap();
        let corrupt = directory.path().join("corrupt.json");
        tokio::fs::write(&corrupt, b"{not json").await.unwrap();
        let huge = directory.path().join("huge.json");
        tokio::fs::write(&huge, vec![b' '; MAX_FILE_BYTES as usize + 1])
            .await
            .unwrap();
        for path in [corrupt, huge] {
            let memory = Memory::load(path).await;
            assert!(memory.summary().entries.is_empty());
        }
    }

    #[tokio::test]
    async fn clones_share_what_they_learn() {
        let memory = Memory::default();
        let clone = memory.clone();
        clone.record(&key("x"), Route::Ytdlp, Outcome::Ok, 1.0);
        assert_eq!(memory.summary().entries.len(), 1);
    }

    #[test]
    fn network_key_is_a_short_stable_hash() {
        let first = network_key();
        assert_eq!(first, network_key());
        assert!(
            first == "offline"
                || (first.len() == 8 && first.bytes().all(|b| b.is_ascii_hexdigit()))
        );
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
