//! Unit tests only: a scripted HTTP/1.1 server on 127.0.0.1.
//!
//! Each test says how every request is answered, including the ways real
//! servers misbehave: slow or stalled bodies, wrong lengths, refused ranges
//! and redirects. The server counts connections, requests and body bytes so
//! a test can tell what Pawket actually did on the wire.

// Some helpers serve only the transfer tests that follow in later changes.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub path: String,
    pub headers: Vec<(String, String)>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// `(first, last)` from `Range: bytes=first-last` or `bytes=first-`.
    pub fn range(&self, length: u64) -> Option<(u64, u64)> {
        let spec = self.header("range")?.strip_prefix("bytes=")?;
        let (first, last) = spec.split_once('-')?;
        let first: u64 = first.parse().ok()?;
        let last = if last.is_empty() {
            length.checked_sub(1)?
        } else {
            last.parse::<u64>().ok()?.min(length.checked_sub(1)?)
        };
        (first <= last).then_some((first, last))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Content-Length to state, when it should differ from the body.
    pub stated_length: Option<u64>,
    /// No Content-Length: the body ends when the connection closes.
    pub unstated_length: bool,
    /// Bytes per write and the pause after each.
    pub chunk: Option<(usize, Duration)>,
    /// Send this many body bytes, then go quiet for the duration.
    pub stall: Option<(usize, Duration)>,
    /// Close the connection after this many body bytes.
    pub cut_after: Option<usize>,
    /// Read the request, then say nothing for this long.
    pub silence: Option<Duration>,
}

impl Reply {
    pub fn ok(body: Vec<u8>) -> Self {
        Self {
            status: 200,
            body,
            ..Self::default()
        }
    }

    pub fn status(status: u16) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    pub fn redirect(location: &str) -> Self {
        Self::status(302).with("Location", location)
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// A file that honours `Range` (and `If-Range` against `etag`).
    pub fn file(request: &Request, data: &[u8], etag: &str) -> Self {
        let length = data.len() as u64;
        let fresh = request.header("if-range").is_none_or(|tag| tag == etag);
        match request.range(length).filter(|_| fresh) {
            Some((first, last)) => Self {
                status: 206,
                body: data[first as usize..=last as usize].to_vec(),
                ..Self::default()
            }
            .with("Content-Range", &format!("bytes {first}-{last}/{length}")),
            None => Self::ok(data.to_vec()),
        }
        .with("Accept-Ranges", "bytes")
        .with("ETag", etag)
        .with("Content-Type", "video/mp4")
    }
}

type Handler = dyn Fn(&Request) -> Reply + Send + Sync;

pub(crate) struct TestServer {
    pub port: u16,
    connections: Arc<AtomicUsize>,
    body_bytes: Arc<AtomicU64>,
    requests: Arc<Mutex<Vec<Request>>>,
    task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    /// Starts serving, and lets Pawket's network rules reach this port.
    pub async fn start(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        crate::fixture::test_origins::allow(port);
        Self::serve(listener, Arc::new(handler))
    }

    /// Serves without being allowed: Pawket must never connect here.
    pub async fn forbidden() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        Self::serve(
            listener,
            Arc::new(|_: &Request| Reply::ok(b"secret".to_vec())),
        )
    }

    fn serve(listener: TcpListener, handler: Arc<Handler>) -> Self {
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(AtomicUsize::new(0));
        let body_bytes = Arc::new(AtomicU64::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shared = (connections.clone(), body_bytes.clone(), requests.clone());
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                shared.0.fetch_add(1, Ordering::SeqCst);
                let (handler, bytes, log) = (handler.clone(), shared.1.clone(), shared.2.clone());
                tokio::spawn(connection(stream, handler, bytes, log));
            }
        });
        Self {
            port,
            connections,
            body_bytes,
            requests,
            task,
        }
    }

    pub fn url(&self, path: &str) -> url::Url {
        url::Url::parse(&format!("http://127.0.0.1:{}{path}", self.port)).unwrap()
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    pub fn body_bytes(&self) -> u64 {
        self.body_bytes.load(Ordering::SeqCst)
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// The `Range` header of every request, in arrival order.
    pub fn ranges(&self) -> Vec<Option<String>> {
        self.requests()
            .iter()
            .map(|request| request.header("range").map(str::to_owned))
            .collect()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn connection(
    mut stream: TcpStream,
    handler: Arc<Handler>,
    bytes: Arc<AtomicU64>,
    log: Arc<Mutex<Vec<Request>>>,
) {
    let mut buffer = Vec::new();
    loop {
        let Some(request) = read_request(&mut stream, &mut buffer).await else {
            return;
        };
        log.lock().unwrap().push(request.clone());
        let reply = handler(&request);
        let keep_alive = !request
            .header("connection")
            .is_some_and(|value| value.eq_ignore_ascii_case("close"));
        if !write_reply(&mut stream, &reply, &bytes).await || !keep_alive {
            return;
        }
    }
}

async fn read_request(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> Option<Request> {
    loop {
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
            buffer.drain(..end + 4);
            let mut lines = head.split("\r\n");
            let path = lines.next()?.split(' ').nth(1)?.to_owned();
            let headers = lines
                .filter_map(|line| line.split_once(':'))
                .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
                .collect();
            return Some(Request { path, headers });
        }
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
    }
}

/// Whether the connection can carry another request.
async fn write_reply(stream: &mut TcpStream, reply: &Reply, bytes: &AtomicU64) -> bool {
    if let Some(quiet) = reply.silence {
        tokio::time::sleep(quiet).await;
        return false;
    }
    let mut head = format!("HTTP/1.1 {} Test\r\n", reply.status);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if reply.unstated_length {
        head.push_str("Connection: close\r\n");
    } else {
        let length = reply.stated_length.unwrap_or(reply.body.len() as u64);
        head.push_str(&format!("Content-Length: {length}\r\n"));
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).await.is_err() {
        return false;
    }
    let (size, pause) = reply.chunk.unwrap_or((64 * 1024, Duration::ZERO));
    let limit = reply.cut_after.unwrap_or(usize::MAX).min(reply.body.len());
    let stall_at = reply.stall.map(|(at, quiet)| (at.min(limit), quiet));
    let mut sent = 0;
    loop {
        if let Some((_, quiet)) = stall_at.filter(|(at, _)| *at == sent) {
            tokio::time::sleep(quiet).await;
            return false;
        }
        if sent == limit {
            break;
        }
        let mut end = (sent + size).min(limit);
        if let Some((at, _)) = stall_at.filter(|(at, _)| *at > sent) {
            end = end.min(at);
        }
        if stream.write_all(&reply.body[sent..end]).await.is_err() {
            return false;
        }
        bytes.fetch_add((end - sent) as u64, Ordering::SeqCst);
        sent = end;
        if !pause.is_zero() {
            tokio::time::sleep(pause).await;
        }
    }
    let complete = sent as u64 == reply.stated_length.unwrap_or(reply.body.len() as u64);
    stream.flush().await.is_ok() && complete && !reply.unstated_length
}

/// Bytes that differ at every offset, so a part written in the wrong place shows.
pub(crate) fn pattern(length: usize) -> Vec<u8> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}
