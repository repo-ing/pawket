//! Fetching a track's pieces and handing them, in order, to its store.
//!
//! Several pieces download at once, each over its own connection to the
//! pinned host. How many adapts: it starts at `START`, grows by half while
//! that keeps raising the rate by a tenth or more, and halves when the
//! server says to slow down (429, 503).
//!
//! What can go wrong with a piece, and what happens then:
//! - It fails, is cut short or goes quiet: tried again, at first almost at
//!   once and then after longer and longer pauses.
//! - It crawls while others don't: asked for once more over a new
//!   connection, and whichever answer completes first is used.
//! - It is refused (401, 403, 404, 410, or a web page instead of media): its
//!   link has likely run out, so the playlist is read again for new ones.
//!
//! Pieces finish in any order. Those that finish early wait in memory, and
//! no new piece starts while `AHEAD` bytes are waiting.

use super::source::{Links, Piece, Renewed};
use super::store::{Kept, Store};
use super::{lock, sniff, Key, Part, Trouble};
use crate::network::Connections;
use crate::{PawketError, Progress, Result};
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use reqwest::StatusCode;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc::unbounded_channel, mpsc::UnboundedSender, watch};
use url::Url;

/// Pieces at once: to start with, and at most. Separate sound is a fraction
/// of the bytes and gets half as many.
const START: usize = 8;
const MOST: usize = 16;
const RETRIES: u32 = 5;
/// The longest pause between tries, and the shortest after a server says it
/// is too busy.
const LONGEST_PAUSE: Duration = Duration::from_secs(4);
const BUSY_PAUSE: Duration = Duration::from_millis(500);
/// Tries for a piece that is refused though its link is current: a server
/// that means it says so every time.
const REFUSALS: u32 = 2;
/// Times one piece may be refused with a link that has just been renewed.
const RENEWALS: u32 = 3;
const AHEAD: usize = 48 * 1024 * 1024;
const PIECE_LIMIT: u64 = 1024 * 1024 * 1024;
const KEY_LIMIT: u64 = 1024;
/// A piece this many times slower than usual is asked for again.
const CRAWL: f64 = 4.0;

/// How long to wait for what.
#[derive(Clone, Copy, Debug)]
pub(super) struct Waits {
    /// Without a byte, before a request is given up.
    pub idle: Duration,
    /// Before the first retry; each later one waits three times as long. The
    /// first is quick, as a dropped connection often says nothing about the
    /// next one.
    pub backoff: Duration,
    /// Before a piece may be called slow.
    pub slow: Duration,
}

pub(super) const WAITS: Waits = Waits {
    idle: Duration::from_secs(10),
    backoff: Duration::from_millis(50),
    slow: Duration::from_secs(1),
};

/// What every track of one save shares.
pub(super) struct Fetcher<'a> {
    connections: &'a Connections,
    links: &'a Links<'a>,
    progress: &'a Progress,
    waits: Waits,
    /// Keys by URL. Held while one is fetched, so each is fetched once.
    keys: tokio::sync::Mutex<HashMap<Url, [u8; 16]>>,
    /// Bytes a second of recent pieces, each over its one connection.
    rates: Mutex<VecDeque<f64>>,
    /// Seconds of media in every track, and how much of it is saved.
    seconds: f64,
    saved: Mutex<(f64, u64)>,
}

/// A piece on its way to the store.
struct Delivery {
    piece: Piece,
    data: Vec<u8>,
}

impl<'a> Fetcher<'a> {
    pub(super) fn new(
        connections: &'a Connections,
        links: &'a Links<'a>,
        progress: &'a Progress,
        seconds: f64,
        waits: Waits,
    ) -> Self {
        Self {
            connections,
            links,
            progress,
            waits,
            keys: tokio::sync::Mutex::default(),
            rates: Mutex::default(),
            seconds,
            saved: Mutex::default(),
        }
    }

    /// Fetch what `store` still needs of a track. Always gives the store
    /// back, so the caller can keep or remove its file; `stop` ends it early.
    pub(super) async fn track(
        &self,
        track: usize,
        pieces: &[Piece],
        store: Store,
        contents: watch::Sender<Option<sniff::Contents>>,
        mut stop: watch::Receiver<bool>,
    ) -> (Option<Store>, std::result::Result<(), Trouble>) {
        let first = store.next();
        self.keep_count(&pieces[..first], store.length());
        let (deliveries, inbox) = mpsc::channel();
        let (notes, mut news) = unbounded_channel();
        let writer = tokio::task::spawn_blocking(move || write(store, &inbox, &notes, &contents));
        let fetched = tokio::select! {
            fetched = self.deliver(track, pieces, first, &deliveries, &mut news) => fetched,
            // Whoever stopped the save has already said why.
            _ = stop.wait_for(|stop| *stop) => Err(PawketError::Unsupported),
        };
        drop(deliveries);
        match writer.await {
            // The writer's trouble (a full disk, say) explains the fetcher's.
            Ok((store, written)) => (Some(store), written.and(fetched.map_err(Trouble::Failed))),
            Err(error) => {
                let error = PawketError::Storage(error.to_string());
                (None, Err(Trouble::Failed(error)))
            }
        }
    }

    async fn deliver(
        &self,
        track: usize,
        pieces: &[Piece],
        first: usize,
        deliveries: &mpsc::Sender<Delivery>,
        news: &mut tokio::sync::mpsc::UnboundedReceiver<usize>,
    ) -> Result<()> {
        let limiter = Mutex::new(Limiter::new(if track == 0 { 1 } else { 2 }));
        let flow = AtomicU64::new(0);
        let held = AtomicUsize::new(0);
        let (mut next, mut due, mut kept) = (first, first, first);
        let mut early: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut running = FuturesUnordered::new();
        while kept < pieces.len() {
            let allowed = lock(&limiter).current;
            while running.len() < allowed
                && next < pieces.len()
                && held.load(Ordering::Relaxed) < AHEAD
            {
                let (at, limiter, flow) = (next, &limiter, &flow);
                running.push(async move { (at, self.piece(track, at, flow, limiter).await) });
                next += 1;
            }
            tokio::select! {
                Some((at, data)) = running.next() => {
                    let data = data?;
                    held.fetch_add(data.len(), Ordering::Relaxed);
                    early.insert(at, data);
                    while let Some(data) = early.remove(&due) {
                        let delivery = Delivery { piece: pieces[due].clone(), data };
                        // A writer that has stopped says why itself.
                        if deliveries.send(delivery).is_err() {
                            return Ok(());
                        }
                        due += 1;
                    }
                }
                note = news.recv() => {
                    let Some(bytes) = note else {
                        return Ok(());
                    };
                    held.fetch_sub(bytes, Ordering::Relaxed);
                    self.count(&pieces[kept], bytes as u64);
                    kept += 1;
                }
            }
            lock(&limiter).observe(flow.load(Ordering::Relaxed));
        }
        Ok(())
    }

    /// Count a piece as saved, and guess the whole size from its share.
    fn count(&self, piece: &Piece, bytes: u64) {
        let mut saved = lock(&self.saved);
        saved.0 += piece.seconds;
        saved.1 += bytes;
        self.report(*saved);
    }

    fn keep_count(&self, pieces: &[Piece], bytes: u64) {
        let mut saved = lock(&self.saved);
        saved.0 += pieces.iter().map(|p| p.seconds).sum::<f64>();
        saved.1 += bytes;
        self.report(*saved);
    }

    fn report(&self, (seconds, bytes): (f64, u64)) {
        self.progress.set_written(bytes);
        let share = seconds / self.seconds;
        self.progress.set_total(
            (share > 0.0 && share <= 1.0).then(|| (bytes as f64 / share).round() as u64),
        );
    }

    /// One piece, decrypted, however many tries it takes within reason.
    async fn piece(
        &self,
        track: usize,
        at: usize,
        flow: &AtomicU64,
        limiter: &Mutex<Limiter>,
    ) -> Result<Vec<u8>> {
        let (mut tries, mut refusals, mut renewals) = (0, 0, 0);
        loop {
            let (part, age) = self.links.part(track, at);
            let error = match self.part(&part, flow).await {
                Ok(data) => return Ok(data),
                Err(error) => error,
            };
            if is_refusal(&error) {
                refusals += 1;
                if renewals < RENEWALS && self.links.renew(age).await? == Renewed::Fresh {
                    renewals += 1;
                    continue;
                }
                if refusals >= REFUSALS {
                    return Err(error);
                }
            } else if tries >= RETRIES || !is_passing(&error) {
                return Err(error);
            }
            let mut pause = self.waits.backoff * 3u32.pow(tries);
            if matches!(error, PawketError::RateLimited | PawketError::Http(503)) {
                lock(limiter).slow_down();
                pause = pause.max(BUSY_PAUSE);
            }
            tokio::time::sleep(pause.min(LONGEST_PAUSE)).await;
            tries += 1;
        }
    }

    async fn part(&self, part: &Part, flow: &AtomicU64) -> Result<Vec<u8>> {
        let mut data = self.read_once_or_twice(part, flow).await?;
        // Some sites list a key ahead of an init section they never encrypt.
        let plain = part.key.is_none() || sniff::container(&data) == Some(sniff::Container::Mp4);
        if let Some(key) = part.key.as_ref().filter(|_| !plain) {
            decrypt(&self.key(key).await?, &key.iv, &mut data)?;
        }
        if sniff::container(&data).is_none() {
            return Err(PawketError::NotMedia);
        }
        Ok(data)
    }

    async fn key(&self, key: &Key) -> Result<[u8; 16]> {
        let mut keys = self.keys.lock().await;
        if let Some(known) = keys.get(&key.url) {
            return Ok(*known);
        }
        let fetched = self.connections.fetch(key.url.clone(), |_| true).await?;
        let bytes = crate::network::read_limited(fetched.response, KEY_LIMIT).await?;
        // Anything else, a sign-in page for one, isn't a key.
        let secret = <[u8; 16]>::try_from(bytes).map_err(|_| PawketError::NotMedia)?;
        keys.insert(key.url.clone(), secret);
        Ok(secret)
    }

    /// Read a part, and if it crawls, read it again beside the first.
    async fn read_once_or_twice(&self, part: &Part, flow: &AtomicU64) -> Result<Vec<u8>> {
        let (started, received) = (Instant::now(), AtomicU64::new(0));
        let mut first = std::pin::pin!(self.read(part, flow, &received));
        tokio::select! {
            done = &mut first => return done,
            () = self.crawls(started, &received) => {}
        }
        let again = AtomicU64::new(0);
        let mut second = std::pin::pin!(self.read(part, flow, &again));
        tokio::select! {
            done = &mut first => if done.is_ok() { done } else { second.await },
            done = &mut second => if done.is_ok() { done } else { first.await },
        }
    }

    /// Resolves once a request is far slower than recent pieces were.
    async fn crawls(&self, started: Instant, received: &AtomicU64) {
        loop {
            tokio::time::sleep(self.waits.slow / 4).await;
            let elapsed = started.elapsed();
            if elapsed < self.waits.slow {
                continue;
            }
            let rate = received.load(Ordering::Relaxed) as f64 / elapsed.as_secs_f64();
            if self.usual_rate().is_some_and(|usual| rate * CRAWL < usual) {
                return;
            }
        }
    }

    /// The middle one of the recent rates, once there are a few.
    fn usual_rate(&self) -> Option<f64> {
        let mut rates: Vec<f64> = lock(&self.rates).iter().copied().collect();
        rates.sort_unstable_by(f64::total_cmp);
        (rates.len() >= 3).then(|| rates[rates.len() / 2])
    }

    /// One request. A server that ignores the range and sends the whole
    /// file has the wanted bytes cut out of it.
    async fn read(&self, part: &Part, flow: &AtomicU64, received: &AtomicU64) -> Result<Vec<u8>> {
        let started = Instant::now();
        let fetched = self
            .connections
            .get(part.url.clone(), |_| true, part.range, true)
            .await?;
        let response = fetched.response;
        let (mut skip, wanted) = match part.range {
            None => (0, None),
            Some((first, last)) => {
                let sent_from = if response.status() == StatusCode::PARTIAL_CONTENT {
                    range_start(&response).ok_or_else(|| {
                        PawketError::Network("the server sent other bytes than asked".into())
                    })?
                } else {
                    0
                };
                let skip = first.checked_sub(sent_from).ok_or_else(|| {
                    PawketError::Network("the server sent other bytes than asked".into())
                })?;
                (skip, Some(last - first + 1))
            }
        };
        let stated = response.content_length();
        if wanted.or(stated).is_some_and(|bytes| bytes > PIECE_LIMIT) {
            return Err(PawketError::TooLarge { limit: PIECE_LIMIT });
        }
        // The length is the server's word, so it only sizes the first guess.
        let guess = wanted.or(stated).unwrap_or(0).min(AHEAD as u64) as usize;
        let mut data: Vec<u8> = Vec::with_capacity(guess);
        let mut total = 0u64;
        let mut body = response.bytes_stream();
        loop {
            let left = wanted.map_or(u64::MAX, |wanted| wanted - data.len() as u64);
            if left == 0 {
                break;
            }
            let next = tokio::time::timeout(self.waits.idle, body.next())
                .await
                .map_err(|_| PawketError::Network("the server stopped sending".into()))?;
            let Some(chunk) = next.transpose()? else {
                break;
            };
            total += chunk.len() as u64;
            flow.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            received.store(total, Ordering::Relaxed);
            let dropped = skip.min(chunk.len() as u64);
            skip -= dropped;
            let piece = &chunk[dropped as usize..];
            data.extend_from_slice(&piece[..left.min(piece.len() as u64) as usize]);
            if data.len() as u64 > PIECE_LIMIT {
                return Err(PawketError::TooLarge { limit: PIECE_LIMIT });
            }
        }
        let whole = match wanted {
            Some(wanted) => data.len() as u64 == wanted,
            None => stated.is_none_or(|stated| total == stated),
        };
        if !whole || data.is_empty() {
            return Err(PawketError::Network("a segment ended early".into()));
        }
        let mut rates = lock(&self.rates);
        rates.push_back(total as f64 / started.elapsed().as_secs_f64().max(0.001));
        if rates.len() > 16 {
            rates.pop_front();
        }
        Ok(data)
    }
}

/// The thread that owns a track's store while its pieces arrive. It notes
/// the size of each piece it has added.
fn write(
    mut store: Store,
    inbox: &mpsc::Receiver<Delivery>,
    notes: &UnboundedSender<usize>,
    contents: &watch::Sender<Option<sniff::Contents>>,
) -> (Store, std::result::Result<(), Trouble>) {
    while let Ok(delivery) = inbox.recv() {
        let bytes = delivery.data.len();
        match store.add(delivery.data, delivery.piece.is_init, delivery.piece.run) {
            Ok(Kept::Written) => {}
            Ok(Kept::Changed) => return (store, Err(Trouble::Changed)),
            Err(error) => return (store, Err(Trouble::Failed(error))),
        }
        if store.contents().is_some() && contents.borrow().is_none() {
            contents.send_replace(store.contents());
        }
        if notes.send(bytes).is_err() {
            break;
        }
    }
    (store, Ok(()))
}

/// The first byte a `Content-Range` says was sent.
fn range_start(response: &reqwest::Response) -> Option<u64> {
    let value = response.headers().get(reqwest::header::CONTENT_RANGE)?;
    let range = value.to_str().ok()?.trim().strip_prefix("bytes")?;
    range.trim_start().split('-').next()?.parse().ok()
}

/// How many pieces download at once (see the module notes).
struct Limiter {
    current: usize,
    best: f64,
    growing: bool,
    since: Instant,
    seen: u64,
    most: usize,
}

impl Limiter {
    /// For a track that gets one part in `share` of the usual connections.
    fn new(share: usize) -> Self {
        Self {
            current: START / share,
            most: MOST / share,
            best: 0.0,
            growing: true,
            since: Instant::now(),
            seen: 0,
        }
    }

    /// `total` bytes have arrived so far.
    fn observe(&mut self, total: u64) {
        let elapsed = self.since.elapsed().as_secs_f64();
        if elapsed < 0.5 {
            return;
        }
        let rate = total.saturating_sub(self.seen) as f64 / elapsed;
        if self.growing {
            self.growing = rate > self.best * 1.1 && self.current < self.most;
            if self.growing {
                self.current = (self.current + self.current / 2).min(self.most);
            }
        }
        self.best = self.best.max(rate);
        self.since = Instant::now();
        self.seen = total;
    }

    fn slow_down(&mut self) {
        self.current = (self.current / 2).max(1);
        self.growing = false;
    }
}

/// Failures that pass: the network's, and a server too busy to answer.
pub(super) fn is_passing(error: &PawketError) -> bool {
    match error {
        PawketError::Network(_) | PawketError::RateLimited => true,
        PawketError::Http(status) => *status == 408 || *status == 425 || *status >= 500,
        _ => false,
    }
}

/// Answers a server gives to a link that has run out.
pub(super) fn is_refusal(error: &PawketError) -> bool {
    matches!(
        error,
        PawketError::Http(400 | 401 | 403 | 404 | 410) | PawketError::NotMedia
    )
}

/// AES-128-CBC with PKCS#7 padding, as HLS encrypts whole segments.
fn decrypt(key: &[u8; 16], iv: &[u8; 16], data: &mut Vec<u8>) -> Result<()> {
    use aes::cipher::{BlockCipherDecrypt, KeyInit};
    /// Blocks per call, enough for the processor's AES units to overlap.
    const BATCH: usize = 64;
    let (blocks, []) = data.as_chunks_mut::<16>() else {
        return Err(PawketError::NotMedia);
    };
    let cipher = aes::Aes128::new(key.into());
    let mut previous = *iv;
    for batch in blocks.chunks_mut(BATCH) {
        let mut plain = [aes::Block::default(); BATCH];
        let plain = &mut plain[..batch.len()];
        for (block, encrypted) in plain.iter_mut().zip(batch.iter()) {
            *block = (*encrypted).into();
        }
        cipher.decrypt_blocks(plain);
        for (block, plain) in batch.iter_mut().zip(plain.iter()) {
            let encrypted = *block;
            for (byte, (plain, chained)) in block.iter_mut().zip(plain.iter().zip(previous)) {
                *byte = plain ^ chained;
            }
            previous = encrypted;
        }
    }
    let padding = usize::from(data.last().copied().unwrap_or(0));
    let valid = (1..=16).contains(&padding)
        && data[data.len() - padding..]
            .iter()
            .all(|byte| usize::from(*byte) == padding);
    if !valid {
        return Err(PawketError::NotMedia);
    }
    data.truncate(data.len() - padding);
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// AES-128-CBC with PKCS#7 padding, the other way.
    pub(in crate::hls) fn encrypt(key: &[u8; 16], iv: &[u8; 16], plain: &[u8]) -> Vec<u8> {
        use aes::cipher::{BlockCipherEncrypt, KeyInit};
        let cipher = aes::Aes128::new(key.into());
        let padding = 16 - plain.len() % 16;
        let mut data = plain.to_vec();
        data.extend(std::iter::repeat_n(padding as u8, padding));
        let mut previous = *iv;
        for block in data.as_chunks_mut::<16>().0 {
            for (byte, chained) in block.iter_mut().zip(previous) {
                *byte ^= chained;
            }
            let mut encrypted: aes::Block = (*block).into();
            cipher.encrypt_block(&mut encrypted);
            *block = encrypted.into();
            previous = *block;
        }
        data
    }

    fn hex<const N: usize>(text: &str) -> [u8; N] {
        std::array::from_fn(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).unwrap())
    }

    #[test]
    fn aes_128_cbc_matches_a_known_answer() {
        // NIST SP 800-38A F.2.1 and F.2.2, the first two blocks.
        let key = hex("2b7e151628aed2a6abf7158809cf4f3c");
        let iv = hex("000102030405060708090a0b0c0d0e0f");
        let plain: [u8; 32] =
            hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        let mut data = encrypt(&key, &iv, &plain);
        let expected: [u8; 32] =
            hex("7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2");
        assert_eq!(data[..32], expected);
        decrypt(&key, &iv, &mut data).unwrap();
        assert_eq!(data, plain);
    }

    #[test]
    fn long_segments_decrypt_and_bad_ones_are_refused() {
        let (key, iv) = ([7; 16], [9; 16]);
        for length in [0, 1, 15, 16, 1023, 1024, 5000] {
            let plain = crate::testserver::pattern(length);
            let mut data = encrypt(&key, &iv, &plain);
            decrypt(&key, &iv, &mut data).unwrap();
            assert_eq!(data, plain, "{length}");
        }
        for mut broken in [vec![], vec![0; 15], encrypt(&[8; 16], &iv, b"other key")] {
            assert!(decrypt(&key, &iv, &mut broken).is_err());
        }
    }

    #[test]
    fn concurrency_grows_while_it_helps_and_halves_when_told() {
        let mut limiter = Limiter::new(1);
        let after = |limiter: &mut Limiter, total| {
            limiter.since -= Duration::from_secs(1);
            limiter.observe(total);
            limiter.current
        };
        assert_eq!(after(&mut limiter, 10_000_000), 12);
        assert_eq!(after(&mut limiter, 30_000_000), 16);
        assert_eq!(after(&mut limiter, 70_000_000), 16);
        limiter.slow_down();
        assert_eq!((limiter.current, after(&mut limiter, 170_000_000)), (8, 8));
        for _ in 0..5 {
            limiter.slow_down();
        }
        assert_eq!(limiter.current, 1);
    }
}
