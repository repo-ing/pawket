//! Reading a link through several routes. Pawket prefers their answers in
//! a fixed order, the one it always used, so the answer for a link is the
//! one the fixed order gives. What the engine learns only decides when a
//! later route starts: at once, alongside the routes ahead of it, when they
//! usually fail here, or only after they have failed. A route started early
//! whose answer isn't needed is cancelled.

use crate::routing::{Key, Outcome, Route, Task};
use crate::{
    parse, providers, x, youtube, ytdlp, DownloadResult, Engine, MediaFormat, MediaInfo,
    PawketError, Progress, Result,
};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::{Duration, Instant};
use url::Url;

const CATALOG_TIMEOUT: Duration = Duration::from_secs(2);
/// A quick MP3 skips yt-dlp's direct-audio client when it is less likely
/// than this to work here. Both clients give the same 128 kbps MP3.
const SKIP_DIRECT_AUDIO_BELOW: f64 = 0.25;

/// What one route made of a link.
enum Answer {
    Media(MediaInfo),
    /// yt-dlp's generic page scan; Pawket's own scan beats it when it works.
    Generic(MediaInfo),
    /// The route didn't apply after all, e.g. a ".mp4" link served a page.
    Declined,
    Error(PawketError),
}

/// Work in progress that ends in a `T`.
type Running<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// One route at work, with the seconds it took once done.
type Attempt<'a> = Running<'a, (Answer, f64)>;

/// The routes worth trying for a link, in Pawket's order of preference, and
/// the site its learning is filed under.
struct Plan {
    site: String,
    routes: Vec<Route>,
    x_post: Option<String>,
}

impl Engine {
    /// Inspect with the yt-dlp backend configured. Without it each link has
    /// one route and there is nothing to learn.
    pub(crate) async fn inspect_routed(
        &self,
        source: Url,
        backend: &ytdlp::Backend,
    ) -> Result<MediaInfo> {
        let plan = plan(&source, backend.cookies().is_some());
        let key = self.routes.key(&plan.site, Task::Inspect);
        let mut generic = None;
        let mut errors: Vec<(Route, PawketError)> = Vec::new();
        let found = in_preference_order(
            self.routes.head_starts(&key, &plan.routes),
            |index| self.attempt(plan.routes[index], &source, backend, &plan),
            |index, (answer, seconds)| self.note(&key, plan.routes[index], answer, *seconds),
            |index, (answer, _)| match answer {
                Answer::Media(info) => Some(info),
                Answer::Generic(info) => {
                    generic = Some(info);
                    None
                }
                Answer::Error(error) => {
                    errors.push((plan.routes[index], error));
                    None
                }
                Answer::Declined => None,
            },
        )
        .await;
        match (found, generic) {
            (Some(info), _) | (None, Some(info)) => Ok(info),
            (None, None) => Err(best_error(errors)),
        }
    }

    fn attempt<'a>(
        &'a self,
        route: Route,
        source: &'a Url,
        backend: &'a ytdlp::Backend,
        plan: &'a Plan,
    ) -> Attempt<'a> {
        Box::pin(async move {
            let started = Instant::now();
            let answer = self.ask(route, source, backend, plan).await;
            (answer, started.elapsed().as_secs_f64())
        })
    }

    fn note(&self, key: &Key, route: Route, answer: &Answer, seconds: f64) {
        let outcome = match answer {
            Answer::Media(_) => Outcome::Ok,
            Answer::Generic(_) => Outcome::Weak,
            Answer::Declined => Outcome::Failed,
            Answer::Error(error) if counts_against_route(error) => Outcome::Failed,
            Answer::Error(_) => return,
        };
        self.routes.record(key, route, outcome, seconds);
    }

    async fn ask(
        &self,
        route: Route,
        source: &Url,
        backend: &ytdlp::Backend,
        plan: &Plan,
    ) -> Answer {
        match route {
            Route::XNative => {
                let id = plan.x_post.as_deref().unwrap_or_default();
                into_answer(x::inspect(source, id).await)
            }
            Route::YoutubeCatalog => {
                let Some(id) = youtube::video_id(source) else {
                    return Answer::Declined;
                };
                let catalog = youtube::inspect_catalog(source, &id, self.abilities());
                match tokio::time::timeout(CATALOG_TIMEOUT, catalog).await {
                    Ok(Some(info)) => Answer::Media(info),
                    _ => Answer::Declined,
                }
            }
            Route::DirectNative => match self.inspect_native(source.clone()).await {
                Ok(info) if info.provider == "direct_https" => Answer::Media(info),
                _ => Answer::Declined,
            },
            Route::PageNative => into_answer(self.inspect_native(source.clone()).await),
            Route::Ytdlp => match ytdlp::inspect(backend, source, self.abilities()).await {
                // X results from yt-dlp were never second-guessed.
                Ok((info, true)) if plan.x_post.is_none() => Answer::Generic(info),
                Ok((info, _)) => Answer::Media(info),
                Err(error) => Answer::Error(error),
            },
            Route::DirectAudio | Route::FullAudio => Answer::Declined,
        }
    }

    /// Save a quick-audio choice through yt-dlp: its quick direct-audio
    /// client first, and its full set of clients when that client can't
    /// offer the audio, as before. A quick MP3 skips the direct client where
    /// it rarely works, since both give the same MP3. Original audio never
    /// skips it: the two clients can pick different original files.
    pub(crate) async fn save_audio_routed(
        &self,
        backend: &ytdlp::Backend,
        info: &MediaInfo,
        format: &MediaFormat,
        directory: &Path,
        progress: &Progress,
    ) -> Result<DownloadResult> {
        let ffmpeg = self.ffmpeg.as_deref();
        let site = Url::parse(&format.url)
            .map(|url| site_of(&url))
            .unwrap_or_default();
        let key = &self.routes.key(&site, Task::SaveAudio);
        let save = |route: Route| async move {
            let started = Instant::now();
            let direct = route == Route::DirectAudio;
            let result = ytdlp::download_with_options(
                backend, ffmpeg, info, format, directory, progress, direct,
            )
            .await;
            let outcome = match &result {
                Ok(_) => Some(Outcome::Ok),
                Err(error) if counts_against_route(error) => Some(Outcome::Failed),
                Err(_) => None,
            };
            if let Some(outcome) = outcome {
                self.routes
                    .record(key, route, outcome, started.elapsed().as_secs_f64());
            }
            result
        };
        let rate = self.routes.success_rate(key, Route::DirectAudio);
        if !skips_direct_audio(&format.id, rate) {
            match save(Route::DirectAudio).await {
                Err(PawketError::FormatUnavailable) => {}
                other => return other,
            }
        }
        save(Route::FullAudio).await
    }
}

/// Run attempts `0..starts.len()` and hand their outputs to `take` strictly
/// in index order, stopping at the first it accepts. Attempts flagged in
/// `starts` begin at once; the others begin when their turn comes. `seen`
/// hears about every attempt that finishes, in finishing order. Attempts
/// still running when `take` accepts are dropped, which cancels them.
async fn in_preference_order<'a, T, R>(
    starts: Vec<bool>,
    start: impl Fn(usize) -> Running<'a, T>,
    mut seen: impl FnMut(usize, &T),
    mut take: impl FnMut(usize, T) -> Option<R>,
) -> Option<R> {
    let mut running: Vec<Option<Running<'a, T>>> = starts
        .iter()
        .enumerate()
        .map(|(index, &now)| now.then(|| start(index)))
        .collect();
    let mut finished: Vec<Option<T>> = starts.iter().map(|_| None).collect();
    for current in 0..starts.len() {
        while finished[current].is_none() {
            if running[current].is_none() {
                running[current] = Some(start(current));
            }
            let (index, output) = next_finished(&mut running).await;
            seen(index, &output);
            finished[index] = Some(output);
        }
        if let Some(output) = finished[current].take() {
            if let Some(accepted) = take(current, output) {
                return Some(accepted);
            }
        }
    }
    None
}

/// The next attempt to finish, by its index. At least one must be running.
async fn next_finished<T>(running: &mut [Option<Running<'_, T>>]) -> (usize, T) {
    let indices: Vec<usize> = running
        .iter()
        .enumerate()
        .filter_map(|(index, attempt)| attempt.as_ref().map(|_| index))
        .collect();
    let (output, position, rest) =
        futures_util::future::select_all(running.iter_mut().filter_map(Option::as_mut)).await;
    drop(rest);
    let index = indices[position];
    running[index] = None;
    (index, output)
}

fn skips_direct_audio(format_id: &str, direct_rate: f64) -> bool {
    format_id == "ytdlp-quick-mp3" && direct_rate < SKIP_DIRECT_AUDIO_BELOW
}

fn into_answer(result: Result<MediaInfo>) -> Answer {
    match result {
        Ok(info) => Answer::Media(info),
        Err(error) => Answer::Error(error),
    }
}

fn plan(source: &Url, signed_in: bool) -> Plan {
    if let Some(post) = x::post_id(source) {
        return Plan {
            site: "x".into(),
            routes: vec![Route::XNative, Route::Ytdlp],
            x_post: Some(post),
        };
    }
    let mut routes = Vec::new();
    // Logged-in runs go straight to yt-dlp, which carries the login.
    if !signed_in {
        if parse::direct_format(source, "", None).is_some() {
            routes.push(Route::DirectNative);
        }
        if youtube::video_id(source).is_some() {
            routes.push(Route::YoutubeCatalog);
        }
    }
    routes.extend([Route::Ytdlp, Route::PageNative]);
    Plan {
        site: site_of(source),
        routes,
        x_post: None,
    }
}

/// The name learning is filed under: one per service for the big ones,
/// otherwise the host without `www.`.
fn site_of(url: &Url) -> String {
    if youtube::video_id(url).is_some() {
        return "youtube".into();
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if providers::host_matches(&host, "x.com") || providers::host_matches(&host, "twitter.com") {
        return "x".into();
    }
    host.strip_prefix("www.").unwrap_or(&host).to_owned()
}

/// Errors that say something about the route rather than the link, the
/// user's settings or the disk. A private video fails every route equally.
fn counts_against_route(error: &PawketError) -> bool {
    !matches!(
        error,
        PawketError::InvalidUrl
            | PawketError::BlockedAddress
            | PawketError::ProxyUnsupported
            | PawketError::TooLarge { .. }
            | PawketError::ConverterUnavailable
            | PawketError::ConversionFailed
            | PawketError::Storage(_)
            | PawketError::CookiesUnavailable(_)
    )
}

/// The error to show when every route failed, by the rules Pawket always
/// used: an X post reports its own reader's reason; otherwise yt-dlp's reason
/// wins unless it simply didn't recognise the link.
fn best_error(errors: Vec<(Route, PawketError)>) -> PawketError {
    let find = |wanted: Route| errors.iter().position(|(route, _)| *route == wanted);
    let chosen = find(Route::XNative)
        .or_else(|| {
            find(Route::Ytdlp).filter(|&i| !matches!(errors[i].1, PawketError::Unsupported))
        })
        .or_else(|| find(Route::PageNative))
        .or_else(|| find(Route::Ytdlp));
    match chosen {
        Some(index) => errors.into_iter().nth(index).map(|(_, error)| error),
        None => errors.into_iter().next().map(|(_, error)| error),
    }
    .unwrap_or(PawketError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn plans_keep_the_old_order_for_each_kind_of_link() {
        let x = plan(&url("https://x.com/a/status/123"), false);
        assert_eq!(
            (x.site.as_str(), x.routes.as_slice()),
            ("x", &[Route::XNative, Route::Ytdlp][..])
        );
        let yt = plan(&url("https://www.youtube.com/watch?v=jNQXAC9IVRw"), false);
        assert_eq!(yt.site, "youtube");
        assert_eq!(
            yt.routes,
            [Route::YoutubeCatalog, Route::Ytdlp, Route::PageNative]
        );
        let file = plan(&url("https://www.cdn.example.org/a.mp4"), false);
        assert_eq!(file.site, "cdn.example.org");
        assert_eq!(
            file.routes,
            [Route::DirectNative, Route::Ytdlp, Route::PageNative]
        );
        let page = plan(&url("https://vimeo.com/22444573"), false);
        assert_eq!(page.routes, [Route::Ytdlp, Route::PageNative]);
    }

    #[test]
    fn signed_in_links_skip_the_anonymous_shortcuts() {
        let yt = plan(&url("https://www.youtube.com/watch?v=jNQXAC9IVRw"), true);
        assert_eq!(yt.routes, [Route::Ytdlp, Route::PageNative]);
        // X posts still read X's public post first, as before.
        assert_eq!(
            plan(&url("https://x.com/a/status/1"), true).routes[0],
            Route::XNative
        );
    }

    #[test]
    fn error_choice_matches_the_old_rules() {
        let gone = || PawketError::SourceUnavailable("gone".into());
        // X: its own reader's reason, even when yt-dlp was asked first.
        let x = best_error(vec![
            (Route::Ytdlp, PawketError::Unsupported),
            (Route::XNative, gone()),
        ]);
        assert!(matches!(x, PawketError::SourceUnavailable(_)));
        // Pages: yt-dlp's reason, unless it didn't recognise the link.
        let page = best_error(vec![
            (Route::Ytdlp, PawketError::RateLimited),
            (Route::PageNative, PawketError::Unsupported),
        ]);
        assert!(matches!(page, PawketError::RateLimited));
        let unknown = best_error(vec![
            (Route::Ytdlp, PawketError::Unsupported),
            (Route::PageNative, PawketError::Http(404)),
        ]);
        assert!(matches!(unknown, PawketError::Http(404)));
    }

    #[test]
    fn link_and_setup_problems_do_not_count_against_a_route() {
        assert!(!counts_against_route(&PawketError::BlockedAddress));
        assert!(!counts_against_route(&PawketError::Storage(
            "disk full".into()
        )));
        assert!(counts_against_route(&PawketError::RateLimited));
        assert!(counts_against_route(&PawketError::Network(
            "timeout".into()
        )));
    }

    /// Fake attempts: each finishes after its delay with its value, and
    /// the log records which started.
    async fn run_fake(
        starts: Vec<bool>,
        plan: &[(u64, Option<&'static str>)],
    ) -> (Option<&'static str>, Vec<usize>, Vec<usize>) {
        use std::sync::{Arc, Mutex};
        let started = Arc::new(Mutex::new(Vec::new()));
        let mut seen = Vec::new();
        let result = in_preference_order(
            starts,
            |index| {
                started.lock().unwrap().push(index);
                let (delay, value) = plan[index];
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    value
                })
            },
            |index, _| seen.push(index),
            |_, value| value,
        )
        .await;
        let started = started.lock().unwrap().clone();
        (result, started, seen)
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_head_start_later_routes_wait_and_may_never_run() {
        let (result, started, _) = run_fake(
            vec![true, false],
            &[(100, Some("first")), (10, Some("second"))],
        )
        .await;
        assert_eq!((result, started), (Some("first"), vec![0]));
        let (result, started, _) =
            run_fake(vec![true, false], &[(100, None), (10, Some("second"))]).await;
        assert_eq!((result, started), (Some("second"), vec![0, 1]));
    }

    #[tokio::test(start_paused = true)]
    async fn a_head_start_never_changes_which_answer_wins() {
        // The second route finishes first, but the first route's answer wins.
        let (result, started, seen) = run_fake(
            vec![true, true],
            &[(100, Some("first")), (10, Some("second"))],
        )
        .await;
        assert_eq!(result, Some("first"));
        assert_eq!((started, seen), (vec![0, 1], vec![1, 0]));
    }

    #[tokio::test(start_paused = true)]
    async fn a_head_start_saves_the_wait_when_the_first_route_fails() {
        let begun = tokio::time::Instant::now();
        let (result, _, _) = run_fake(vec![true, true], &[(100, None), (80, Some("second"))]).await;
        assert_eq!(result, Some("second"));
        // Both ran together: about 100 ms, not 180 ms one after the other.
        assert!(begun.elapsed() < Duration::from_millis(150));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unneeded_early_route_is_cancelled() {
        let (result, _, seen) = run_fake(
            vec![true, true],
            &[(10, Some("first")), (1_000, Some("second"))],
        )
        .await;
        assert_eq!(result, Some("first"));
        assert_eq!(seen, vec![0]);
    }

    #[test]
    fn only_a_quick_mp3_skips_a_direct_audio_client_that_rarely_works() {
        assert!(skips_direct_audio("ytdlp-quick-mp3", 0.1));
        assert!(!skips_direct_audio("ytdlp-quick-mp3", 0.8));
        // Original audio keeps the old order, whatever was learned.
        assert!(!skips_direct_audio("ytdlp-quick-original", 0.0));
    }
}
