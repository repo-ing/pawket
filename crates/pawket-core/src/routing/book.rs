//! Learns how often each way of reading a link works here, and how long it
//! takes.
//!
//! Several routes can answer one link: Pawket's own X reader or yt-dlp,
//! YouTube's public catalog or a full yt-dlp run, a direct fetch or yt-dlp.
//! Pawket prefers their answers in a fixed order, and that never changes, so
//! learning never changes a result. What the book changes is when the next
//! route starts. When the routes ahead of it usually fail on this network
//! and site, it starts at once, alongside them, instead of after them. Its
//! answer is used only if theirs fail, exactly as before, but nobody waits
//! for them to fail first. Evidence fades (half-life `HALF_LIFE_SECS`), so a
//! site that recovers is soon asked one route at a time again.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Evidence loses half its weight in this time.
pub const HALF_LIFE_SECS: f64 = 3.0 * 24.0 * 3600.0;
/// Keys kept; the least recently used are dropped first.
pub const MAX_KEYS: usize = 256;
/// Pseudo-attempts behind each prior, so a few real attempts outweigh it.
const PRIOR_WEIGHT: f64 = 2.0;
/// Start a route at once when the routes ahead of it are at least this
/// likely to all fail. At one half, the early start is more likely needed
/// than not.
pub const HEAD_START_CHANCE: f64 = 0.5;
/// The longest attempt counted, so one hang cannot dominate the average.
const MAX_ATTEMPT_SECS: f64 = 600.0;

/// A way to answer a request. The names are stored and shown in the API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Pawket's own reader for X posts.
    XNative,
    /// Format details from YouTube's public player, without yt-dlp.
    YoutubeCatalog,
    /// A plain fetch of a link that looks like a media file.
    DirectNative,
    /// Pawket's own fetch: a direct file or a scan of the page's media.
    PageNative,
    /// yt-dlp's full extraction.
    Ytdlp,
    /// yt-dlp's quick direct-audio client for a YouTube audio save.
    DirectAudio,
    /// yt-dlp's default clients for a YouTube audio save.
    FullAudio,
}

impl Route {
    /// Expected chance of success before any evidence.
    fn prior(self) -> f64 {
        match self {
            Self::XNative | Self::DirectNative | Self::FullAudio => 0.95,
            Self::YoutubeCatalog => 0.8,
            Self::PageNative => 0.6,
            Self::Ytdlp => 0.9,
            Self::DirectAudio => 0.85,
        }
    }
}

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Inspect,
    SaveAudio,
}

/// How one attempt went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The route gave the answer.
    Ok,
    /// It answered with something Pawket ranks below the next route's
    /// answer, such as yt-dlp's generic page scan. Counts as a failure.
    Weak,
    Failed,
}

/// Decayed evidence for one route under one key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub ok: f64,
    pub failed: f64,
    /// Weighted seconds spent across attempts, successful or not.
    pub seconds: f64,
    /// Unix seconds of the last update.
    pub at: u64,
}

impl Stats {
    fn decayed(self, now: u64) -> Self {
        // A clock that went backwards counts as no time passing, and the
        // stamp moves back with it so the entry keeps ageing from now on.
        let age = now.saturating_sub(self.at) as f64;
        let keep = 0.5_f64.powf(age / HALF_LIFE_SECS);
        Self {
            ok: self.ok * keep,
            failed: self.failed * keep,
            seconds: self.seconds * keep,
            at: now,
        }
    }

    fn recorded(self, outcome: Outcome, seconds: f64, now: u64) -> Self {
        let base = self.decayed(now);
        let ok = outcome == Outcome::Ok;
        let seconds = if seconds.is_finite() {
            seconds.clamp(0.0, MAX_ATTEMPT_SECS)
        } else {
            0.0
        };
        Self {
            ok: base.ok + f64::from(u8::from(ok)),
            failed: base.failed + f64::from(u8::from(!ok)),
            seconds: base.seconds + seconds,
            at: now,
        }
    }

    /// The chance this route answers, priors included.
    fn success_rate(self, route: Route, now: u64) -> f64 {
        let stats = self.decayed(now);
        (stats.ok + route.prior() * PRIOR_WEIGHT) / (stats.ok + stats.failed + PRIOR_WEIGHT)
    }

    /// Average seconds per attempt, or None before any attempt.
    fn mean_seconds(self, now: u64) -> Option<f64> {
        let stats = self.decayed(now);
        let attempts = stats.ok + stats.failed;
        (attempts > 0.0).then_some(stats.seconds / attempts)
    }

    /// Values read from a file can be anything; keep them meaningful.
    fn sanitized(self) -> Self {
        let clean = |value: f64| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };
        Self {
            ok: clean(self.ok),
            failed: clean(self.failed),
            seconds: clean(self.seconds),
            at: self.at,
        }
    }
}

/// Where and what: the learning is kept separate for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub network: String,
    pub site: String,
    pub task: Task,
}

impl Key {
    fn encoded(&self) -> String {
        let task = match self.task {
            Task::Inspect => "inspect",
            Task::SaveAudio => "save_audio",
        };
        format!("{}|{}|{}", self.network, self.site, task)
    }
}

/// Everything learned so far, as stored in `routes.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    #[serde(default)]
    entries: BTreeMap<String, BTreeMap<Route, Stats>>,
}

impl Book {
    fn stats(&self, key: &Key, route: Route, now: u64) -> Stats {
        self.entries
            .get(&key.encoded())
            .and_then(|routes| routes.get(&route))
            .copied()
            .unwrap_or(Stats {
                at: now,
                ..Stats::default()
            })
    }

    /// The chance `route` answers for `key`.
    pub fn success_rate(&self, key: &Key, route: Route, now: u64) -> f64 {
        self.stats(key, route, now).success_rate(route, now)
    }

    /// For routes in Pawket's order of preference, which to start at once.
    /// The first always starts; a later one starts at once when every route
    /// ahead of it is at least `HEAD_START_CHANCE` likely to fail.
    pub fn head_starts(&self, key: &Key, routes: &[Route], now: u64) -> Vec<bool> {
        let mut all_fail = 1.0;
        routes
            .iter()
            .enumerate()
            .map(|(position, &route)| {
                let start = position == 0 || all_fail >= HEAD_START_CHANCE;
                all_fail *= 1.0 - self.success_rate(key, route, now);
                start
            })
            .collect()
    }

    /// Note how an attempt went. Drops the least recently used key when full.
    pub fn record(&mut self, key: &Key, route: Route, outcome: Outcome, seconds: f64, now: u64) {
        let previous = self.stats(key, route, now);
        self.entries
            .entry(key.encoded())
            .or_default()
            .insert(route, previous.recorded(outcome, seconds, now));
        self.trim();
    }

    /// A book read from a file, with its values cleaned and its size capped.
    pub fn sanitized(mut self) -> Self {
        for routes in self.entries.values_mut() {
            for stats in routes.values_mut() {
                *stats = stats.sanitized();
            }
        }
        self.trim();
        self
    }

    fn trim(&mut self) {
        while self.entries.len() > MAX_KEYS {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, routes)| routes.values().map(|s| s.at).max().unwrap_or(0))
                .map(|(key, _)| key.clone());
            match oldest {
                Some(oldest) => self.entries.remove(&oldest),
                None => break,
            };
        }
    }

    /// The learned table, for display.
    pub fn report(&self, now: u64) -> Vec<RouteReport> {
        self.entries
            .iter()
            .map(|(key, routes)| RouteReport {
                key: key.clone(),
                routes: routes
                    .iter()
                    .map(|(&route, &stats)| {
                        let current = stats.decayed(now);
                        RouteStanding {
                            route,
                            success_rate: round(stats.success_rate(route, now)),
                            mean_seconds: stats.mean_seconds(now).map(round),
                            successes: round(current.ok),
                            failures: round(current.failed),
                        }
                    })
                    .collect(),
            })
            .collect()
    }
}

fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RouteReport {
    /// `network|site|task`.
    pub key: String,
    pub routes: Vec<RouteStanding>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RouteStanding {
    pub route: Route,
    /// Chance of answering, starting from Pawket's built-in expectation.
    pub success_rate: f64,
    pub mean_seconds: Option<f64>,
    /// Decayed counts, so recent attempts weigh more.
    pub successes: f64,
    pub failures: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 3600;
    const T0: u64 = 1_800_000_000;

    fn key(site: &str) -> Key {
        Key {
            network: "n1".into(),
            site: site.into(),
            task: Task::Inspect,
        }
    }

    fn record_n(book: &mut Book, key: &Key, route: Route, outcome: Outcome, n: usize, now: u64) {
        for _ in 0..n {
            book.record(key, route, outcome, 1.0, now);
        }
    }

    #[test]
    fn without_evidence_routes_run_one_at_a_time_as_before() {
        let book = Book::default();
        for routes in [
            &[Route::XNative, Route::Ytdlp][..],
            &[Route::YoutubeCatalog, Route::Ytdlp, Route::PageNative],
            &[Route::DirectNative, Route::Ytdlp, Route::PageNative],
            &[Route::Ytdlp, Route::PageNative],
            &[Route::DirectAudio, Route::FullAudio],
        ] {
            let starts = book.head_starts(&key("site"), routes, T0);
            assert!(starts[0]);
            assert!(starts[1..].iter().all(|start| !start), "{routes:?}");
        }
    }

    #[test]
    fn a_failing_first_route_gives_the_next_a_head_start() {
        let mut book = Book::default();
        let x = key("x");
        record_n(&mut book, &x, Route::XNative, Outcome::Failed, 2, T0);
        assert_eq!(
            book.head_starts(&x, &[Route::XNative, Route::Ytdlp], T0),
            [true, true]
        );
    }

    #[test]
    fn one_failure_is_not_enough_and_a_good_record_holds() {
        let mut book = Book::default();
        let x = key("x");
        book.record(&x, Route::XNative, Outcome::Failed, 1.0, T0);
        assert_eq!(
            book.head_starts(&x, &[Route::XNative, Route::Ytdlp], T0),
            [true, false]
        );
        record_n(&mut book, &x, Route::XNative, Outcome::Ok, 10, T0);
        book.record(&x, Route::XNative, Outcome::Failed, 1.0, T0);
        assert_eq!(
            book.head_starts(&x, &[Route::XNative, Route::Ytdlp], T0),
            [true, false]
        );
    }

    #[test]
    fn a_late_route_starts_early_only_when_everything_ahead_usually_fails() {
        let mut book = Book::default();
        let blog = key("blog.example");
        // The direct fetch always declines here; yt-dlp usually answers.
        record_n(
            &mut book,
            &blog,
            Route::DirectNative,
            Outcome::Failed,
            4,
            T0,
        );
        record_n(&mut book, &blog, Route::Ytdlp, Outcome::Ok, 4, T0);
        let routes = [Route::DirectNative, Route::Ytdlp, Route::PageNative];
        assert_eq!(book.head_starts(&blog, &routes, T0), [true, true, false]);
        // A page where yt-dlp only ever finds its generic scan: Pawket's own
        // scan starts alongside it.
        let page = key("shop.example");
        record_n(&mut book, &page, Route::Ytdlp, Outcome::Weak, 3, T0);
        let routes = [Route::Ytdlp, Route::PageNative];
        assert_eq!(book.head_starts(&page, &routes, T0), [true, true]);
    }

    #[test]
    fn evidence_fades_so_a_recovered_site_runs_one_at_a_time_again() {
        let mut book = Book::default();
        let x = key("x");
        record_n(&mut book, &x, Route::XNative, Outcome::Failed, 4, T0);
        let routes = [Route::XNative, Route::Ytdlp];
        assert_eq!(book.head_starts(&x, &routes, T0 + DAY), [true, true]);
        assert_eq!(book.head_starts(&x, &routes, T0 + 14 * DAY), [true, false]);
    }

    #[test]
    fn networks_and_sites_learn_separately() {
        let mut book = Book::default();
        let home = key("youtube");
        let office = Key {
            network: "n2".into(),
            ..home.clone()
        };
        record_n(
            &mut book,
            &office,
            Route::YoutubeCatalog,
            Outcome::Failed,
            4,
            T0,
        );
        let routes = [Route::YoutubeCatalog, Route::Ytdlp];
        assert_eq!(book.head_starts(&office, &routes, T0), [true, true]);
        assert_eq!(book.head_starts(&home, &routes, T0), [true, false]);
        assert_eq!(book.head_starts(&key("vimeo"), &routes, T0), [true, false]);
    }

    #[test]
    fn the_book_stays_bounded_and_drops_the_least_recent_key() {
        let mut book = Book::default();
        for n in 0..(MAX_KEYS + 5) {
            book.record(
                &key(&format!("site{n}")),
                Route::Ytdlp,
                Outcome::Ok,
                1.0,
                T0 + n as u64,
            );
        }
        assert_eq!(book.entries.len(), MAX_KEYS);
        assert!(!book.entries.contains_key(&key("site0").encoded()));
        assert!(book
            .entries
            .contains_key(&key(&format!("site{}", MAX_KEYS + 4)).encoded()));
    }

    #[test]
    fn survives_a_round_trip_and_reports_rates() {
        let mut book = Book::default();
        let x = key("x");
        record_n(&mut book, &x, Route::XNative, Outcome::Failed, 3, T0);
        let restored: Book = serde_json::from_str(&serde_json::to_string(&book).unwrap()).unwrap();
        assert_eq!(restored, book);
        let report = restored.report(T0);
        assert_eq!(report[0].key, "n1|x|inspect");
        let native = &report[0].routes[0];
        assert_eq!(
            (native.route, native.failures, native.mean_seconds),
            (Route::XNative, 3.0, Some(1.0))
        );
        assert_eq!(native.success_rate, 0.38);
    }

    #[test]
    fn bad_numbers_from_a_file_or_a_clock_cannot_poison_the_book() {
        let mut book = Book::default();
        let x = key("x");
        book.record(&x, Route::XNative, Outcome::Ok, f64::NAN, T0);
        book.record(&x, Route::XNative, Outcome::Ok, f64::MAX, T0);
        book.record(&x, Route::XNative, Outcome::Ok, -5.0, T0);
        let stats = book.entries[&x.encoded()][&Route::XNative];
        assert!((0.0..=MAX_ATTEMPT_SECS).contains(&stats.seconds));
        let edited: Book = serde_json::from_str(
            r#"{"entries":{"n1|x|inspect":{"x_native":{"ok":-50,"failed":-1,"seconds":-3,"at":0}}}}"#,
        )
        .unwrap();
        let rate = edited.sanitized().success_rate(&x, Route::XNative, T0);
        assert!((0.0..=1.0).contains(&rate));
        // A stamp from the future decays from now on instead of never.
        let future = Stats {
            ok: 4.0,
            failed: 0.0,
            seconds: 4.0,
            at: T0 + 100 * DAY,
        };
        assert_eq!(future.decayed(T0).at, T0);
    }
}
