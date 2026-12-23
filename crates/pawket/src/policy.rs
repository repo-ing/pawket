//! Limits the person running `pawket mcp` puts on an agent.
//!
//! The agent can read the limits through `pawket_capabilities` but can't
//! change them: they come from the command line, never from a tool call.

use pawket_core::Progress;
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use url::{Host, Url};

/// Links in one batch when the operator doesn't say.
pub const DEFAULT_MAX_BATCH: usize = 10;
/// The most links a batch can ever hold.
pub const MAX_BATCH_LIMIT: usize = 50;
/// Minutes of speech transcribed when the operator doesn't say. An agent's
/// client gives up on a call that takes much longer.
pub const DEFAULT_MAX_SPEECH_MINUTES: u32 = 30;
pub const BYTES_PER_MB: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Policy {
    /// Sites the agent may use, each with its subdomains, in ASCII form.
    /// Empty means any public site.
    pub allowed_sites: Vec<String>,
    /// Inspect only: every save is refused.
    pub read_only: bool,
    /// Files this session may save.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_saves: Option<u32>,
    /// Megabytes this session may download or create in all, failed
    /// downloads included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_session_mb: Option<u64>,
    pub max_batch: usize,
    /// How much of one link's speech pawket_ingest transcribes.
    pub max_speech_minutes: u32,
}

/// No limits beyond the default batch size and speech length.
impl Default for Policy {
    fn default() -> Self {
        Self {
            allowed_sites: Vec::new(),
            read_only: false,
            max_saves: None,
            max_session_mb: None,
            max_batch: DEFAULT_MAX_BATCH,
            max_speech_minutes: DEFAULT_MAX_SPEECH_MINUTES,
        }
    }
}

/// Why a request was refused, with an error code for agents.
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl Policy {
    /// The policy from command-line values. Fails on a site that isn't a
    /// plain domain name, so a typo can never quietly allow every site.
    pub fn new(
        allowed_sites: &[String],
        read_only: bool,
        max_saves: Option<u32>,
        max_session_mb: Option<u64>,
        max_batch: Option<usize>,
    ) -> Result<Self, String> {
        let allowed_sites = allowed_sites
            .iter()
            .map(|site| site_name(site))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            allowed_sites,
            read_only,
            max_saves,
            max_session_mb,
            max_batch: max_batch
                .unwrap_or(DEFAULT_MAX_BATCH)
                .clamp(1, MAX_BATCH_LIMIT),
            max_speech_minutes: DEFAULT_MAX_SPEECH_MINUTES,
        })
    }

    /// The same policy with another limit on speech, at least a minute.
    pub fn with_max_speech_minutes(self, minutes: u32) -> Self {
        Self {
            max_speech_minutes: minutes.max(1),
            ..self
        }
    }

    /// Refuse a link outside the allowed sites. Links that don't parse are
    /// left for the engine, which explains what is wrong with them.
    pub fn check_site(&self, link: &str) -> Result<(), Refusal> {
        if self.allowed_sites.is_empty() {
            return Ok(());
        }
        let Some(host) = Url::parse(link.trim())
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
        else {
            return Ok(());
        };
        let host = host.trim_end_matches('.');
        let allowed = self
            .allowed_sites
            .iter()
            .any(|site| host == site || host.ends_with(&format!(".{site}")));
        if allowed {
            Ok(())
        } else {
            Err(Refusal::new(
                "site_not_allowed",
                format!(
                    "This Pawket only works with {}. The person running it chooses the sites.",
                    self.allowed_sites.join(", ")
                ),
            ))
        }
    }

    pub fn session_byte_limit(&self) -> Option<u64> {
        self.max_session_mb
            .map(|mb| mb.saturating_mul(BYTES_PER_MB))
    }
}

/// A site as the URL parser writes hosts: lowercase ASCII, Unicode names in
/// punycode, without a leading `*.` or `www.`.
fn site_name(input: &str) -> Result<String, String> {
    let trimmed = input.trim().trim_end_matches('.');
    let trimmed = trimmed.strip_prefix("*.").unwrap_or(trimmed);
    let refuse = || format!("--allow-site {input:?} is not a site name such as youtube.com.");
    if trimmed.is_empty() || trimmed.contains(['/', ':', '@', '?', '#', '*', ' ']) {
        return Err(refuse());
    }
    match Host::parse(trimmed).map_err(|_| refuse())? {
        Host::Domain(domain) if domain.contains('.') => {
            Ok(domain.strip_prefix("www.").unwrap_or(&domain).to_string())
        }
        _ => Err(refuse()),
    }
}

/// What this session has used of its limits. Clones share the counts.
#[derive(Clone, Debug, Default)]
pub struct Budget {
    counts: Arc<Mutex<Counts>>,
}

/// One lock over all three, so every check sees them as one moment.
#[derive(Debug, Default)]
struct Counts {
    /// Files saved, plus saves under way.
    saves: u32,
    /// Bytes downloaded, failed saves included.
    bytes: u64,
    /// Bytes that saves under way said they would download.
    pending: u64,
}

impl Counts {
    /// Bytes downloaded plus bytes that saves under way expect.
    fn committed(&self) -> u64 {
        self.bytes.saturating_add(self.pending)
    }
}

/// A save allowed to start. Dropped without `finish`, because it failed or
/// its call was cancelled, it gives back its place and its claimed bytes, and
/// charges what the download it watches had fetched.
pub struct Reservation {
    budget: Budget,
    /// Places held among the saves: one, or none for a temporary file.
    places: u32,
    claimed: u64,
    download: Option<Arc<Progress>>,
    finished: bool,
}

impl Budget {
    /// The counts. The lock is never held across an await, and a panic while
    /// holding it can't leave them half-updated, so a poisoned lock is safe.
    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Allow one save to start, if the policy has room. Checked before any
    /// network request.
    pub fn reserve(&self, policy: &Policy) -> Result<Reservation, Refusal> {
        if policy.read_only {
            return Err(Refusal::new(
                "read_only",
                "This Pawket can inspect links but not save them. The person running it chose that.",
            ));
        }
        let mut counts = self.counts();
        if let Some(limit) = policy.session_byte_limit() {
            if counts.committed() >= limit {
                return Err(mb_refusal(policy, limit, counts.committed()));
            }
        }
        let limit = policy.max_saves.unwrap_or(u32::MAX);
        if counts.saves >= limit {
            return Err(Refusal::new(
                "budget_exhausted",
                format!("This session may save {limit} files and has used them all."),
            ));
        }
        counts.saves += 1;
        drop(counts);
        Ok(self.reservation(1))
    }

    /// Room for a download that is deleted after use. It takes no save, but
    /// its bytes count and it needs megabytes left.
    pub fn reserve_temporary(&self, policy: &Policy) -> Result<Reservation, Refusal> {
        let committed = self.counts().committed();
        match policy.session_byte_limit() {
            Some(limit) if committed >= limit => Err(mb_refusal(policy, limit, committed)),
            _ => Ok(self.reservation(0)),
        }
    }

    fn reservation(&self, places: u32) -> Reservation {
        Reservation {
            budget: self.clone(),
            places,
            claimed: 0,
            download: None,
            finished: false,
        }
    }

    /// Count bytes downloaded outside a save, such as captions.
    pub fn charge(&self, bytes: u64) {
        let mut counts = self.counts();
        counts.bytes = counts.bytes.saturating_add(bytes);
    }

    /// How many more files this session may save right now.
    pub fn saves_left(&self, policy: &Policy) -> u32 {
        let limit = policy.max_saves.unwrap_or(u32::MAX);
        limit.saturating_sub(self.counts().saves)
    }

    /// What the session has used, for capabilities.
    pub fn used(&self) -> (u32, u64) {
        let counts = self.counts();
        (counts.saves, counts.bytes)
    }
}

fn mb_refusal(policy: &Policy, limit: u64, committed: u64) -> Refusal {
    Refusal::new(
        "budget_exhausted",
        format!(
            "This session may download or create {} MB in all and has {} MB left.",
            policy.max_session_mb.unwrap_or(0),
            limit.saturating_sub(committed) / BYTES_PER_MB
        ),
    )
}

impl Reservation {
    /// Claim the size the site states for this save, so saves running at
    /// the same time can't together pass the megabyte limit.
    pub fn claim(&mut self, policy: &Policy, stated_bytes: Option<u64>) -> Result<(), Refusal> {
        let (Some(limit), Some(stated)) = (policy.session_byte_limit(), stated_bytes) else {
            return Ok(());
        };
        let mut counts = self.budget.counts();
        if counts.committed().saturating_add(stated) > limit {
            return Err(mb_refusal(policy, limit, counts.committed()));
        }
        counts.pending += stated;
        self.claimed += stated;
        Ok(())
    }

    /// The progress to report this save's download in. However the download
    /// ends, what it fetched is charged.
    pub fn watch(&mut self) -> Arc<Progress> {
        self.download.get_or_insert_default().clone()
    }

    /// The save ended: charge the bytes received, and keep the save's
    /// place only if a file was kept.
    pub fn finish(mut self, kept_file: bool, received: u64) {
        let mut counts = self.budget.counts();
        counts.bytes = counts.bytes.saturating_add(received);
        if !kept_file {
            counts.saves -= self.places;
        }
        drop(counts);
        self.finished = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut counts = self.budget.counts();
        counts.pending -= self.claimed;
        if !self.finished {
            counts.saves -= self.places;
            let fetched = self.download.as_ref().map_or(0, |it| it.written());
            counts.bytes = counts.bytes.saturating_add(fetched);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sites(names: &[&str]) -> Policy {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        Policy::new(&names, false, None, None, None).unwrap()
    }

    fn limits(max_saves: Option<u32>, max_session_mb: Option<u64>) -> Policy {
        Policy::new(&[], false, max_saves, max_session_mb, None).unwrap()
    }

    #[test]
    fn allowed_sites_include_their_subdomains_and_nothing_else() {
        let policy = sites(&["YouTube.com", "*.vimeo.com", "www.x.com", "münchen.de"]);
        assert_eq!(
            policy.allowed_sites,
            ["youtube.com", "vimeo.com", "x.com", "xn--mnchen-3ya.de"]
        );
        for allowed in [
            "https://www.youtube.com/watch?v=a",
            "https://m.youtube.com/a",
            "https://vimeo.com/1",
            "https://player.vimeo.com/1",
            "https://x.com/a/status/1",
            "https://YOUTUBE.COM./a",
            "https://münchen.de/video",
        ] {
            assert_eq!(policy.check_site(allowed), Ok(()), "{allowed}");
        }
        for refused in [
            "https://youtu.be/a",
            "https://notyoutube.com/a",
            "https://youtube.com.evil.example/a",
            "https://x.com@evil.example/a",
            "https://twitter.com/a",
        ] {
            assert_eq!(
                policy.check_site(refused).unwrap_err().code,
                "site_not_allowed",
                "{refused}"
            );
        }
    }

    #[test]
    fn a_site_that_is_not_a_plain_domain_stops_startup_instead_of_allowing_everything() {
        for bad in [
            "",
            "www.",
            "*.",
            ".",
            "https://x.com",
            "x.com/path",
            "x.com:443",
            "1.2.3.4",
            "localhost",
            "a b.com",
        ] {
            let result = Policy::new(&[bad.to_string()], false, None, None, None);
            assert!(result.is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn no_list_means_any_site_and_bad_links_are_left_to_the_engine() {
        assert_eq!(sites(&[]).check_site("https://example.com/a.mp4"), Ok(()));
        assert_eq!(sites(&["x.com"]).check_site("not a link"), Ok(()));
    }

    #[test]
    fn the_default_policy_limits_nothing_but_batch_size() {
        assert_eq!(
            Policy::default(),
            Policy::new(&[], false, None, None, None).unwrap()
        );
    }

    #[test]
    fn batch_size_is_bounded() {
        let batch = |n| Policy::new(&[], false, None, None, n).unwrap().max_batch;
        assert_eq!(
            (batch(None), batch(Some(0)), batch(Some(999))),
            (DEFAULT_MAX_BATCH, 1, MAX_BATCH_LIMIT)
        );
    }

    #[test]
    fn read_only_refuses_every_save() {
        let policy = Policy::new(&[], true, None, None, None).unwrap();
        assert_eq!(
            Budget::default().reserve(&policy).err().unwrap().code,
            "read_only"
        );
    }

    #[test]
    fn only_kept_files_use_up_saves() {
        let policy = limits(Some(2), None);
        let budget = Budget::default();
        drop(budget.reserve(&policy).unwrap());
        budget.reserve(&policy).unwrap().finish(false, 0);
        budget.reserve(&policy).unwrap().finish(true, 10);
        let second = budget.reserve(&policy).unwrap();
        assert_eq!(
            budget.reserve(&policy).err().unwrap().code,
            "budget_exhausted"
        );
        second.finish(true, 10);
        assert_eq!(budget.used(), (2, 20));
    }

    #[test]
    fn failed_downloads_still_cost_their_bytes() {
        let policy = limits(None, Some(10));
        let budget = Budget::default();
        for _ in 0..2 {
            budget
                .reserve(&policy)
                .unwrap()
                .finish(false, 5 * BYTES_PER_MB);
        }
        assert_eq!(budget.used(), (0, 10 * BYTES_PER_MB));
        assert_eq!(
            budget.reserve(&policy).err().unwrap().code,
            "budget_exhausted"
        );
    }

    #[test]
    fn saves_running_at_once_cannot_together_pass_the_megabyte_limit() {
        let policy = limits(None, Some(10));
        let budget = Budget::default();
        let mut first = budget.reserve(&policy).unwrap();
        let mut second = budget.reserve(&policy).unwrap();
        first.claim(&policy, Some(6 * BYTES_PER_MB)).unwrap();
        let refusal = second.claim(&policy, Some(6 * BYTES_PER_MB)).unwrap_err();
        assert!(refusal.message.contains("4 MB left"), "{}", refusal.message);
        drop(second);
        // A claim is released when its save ends, and replaced by what arrived.
        first.finish(true, 2 * BYTES_PER_MB);
        let mut third = budget.reserve(&policy).unwrap();
        assert!(third.claim(&policy, Some(8 * BYTES_PER_MB)).is_ok());
        // A save under way holds its place until it ends.
        assert_eq!(budget.used(), (2, 2 * BYTES_PER_MB));
        drop(third);
        assert_eq!(budget.used(), (1, 2 * BYTES_PER_MB));
    }

    #[test]
    fn a_temporary_download_costs_its_bytes_but_no_save() {
        let policy = limits(Some(1), Some(10));
        let budget = Budget::default();
        let kept = budget.reserve(&policy).unwrap();
        assert_eq!(budget.saves_left(&policy), 0);
        let mut temporary = budget.reserve_temporary(&policy).unwrap();
        temporary.claim(&policy, Some(6 * BYTES_PER_MB)).unwrap();
        temporary.finish(false, 6 * BYTES_PER_MB);
        budget.charge(4 * BYTES_PER_MB);
        assert_eq!(budget.used(), (1, 10 * BYTES_PER_MB));
        let refusal = budget.reserve_temporary(&policy).err().unwrap();
        assert_eq!(refusal.code, "budget_exhausted");
        drop(kept);
        assert_eq!(budget.saves_left(&policy), 1);
        assert_eq!(budget.saves_left(&Policy::default()), u32::MAX);
    }

    #[test]
    fn an_unstated_size_that_runs_past_the_limit_stops_the_next_save() {
        let policy = limits(None, Some(10));
        let budget = Budget::default();
        let mut save = budget.reserve(&policy).unwrap();
        save.claim(&policy, None).unwrap();
        save.finish(true, 14 * BYTES_PER_MB);
        let refusal = budget.reserve(&policy).err().unwrap();
        assert!(refusal.message.contains("0 MB left"), "{}", refusal.message);
    }
}
