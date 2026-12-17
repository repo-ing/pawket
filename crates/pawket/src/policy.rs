//! Limits the person running `pawket mcp` puts on an agent.
//!
//! The agent can read the limits through `pawket_capabilities` but can't
//! change them: they come from the command line, never from a tool call.

use serde::Serialize;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use url::Url;

/// Links in one batch when the operator doesn't say.
pub const DEFAULT_MAX_BATCH: usize = 10;
/// The most links a batch can ever hold.
pub const MAX_BATCH_LIMIT: usize = 50;
const BYTES_PER_MB: u64 = 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Policy {
    /// Sites the agent may use, each with its subdomains. Empty means any
    /// public site.
    pub allowed_sites: Vec<String>,
    /// Inspect only: every save is refused.
    pub read_only: bool,
    /// Saves allowed in this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_saves: Option<u32>,
    /// Megabytes the session may save in all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_session_mb: Option<u64>,
    pub max_batch: usize,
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
    /// The policy from command-line values, cleaned: site names lowercased
    /// without a leading `*.` or `www.`, and the batch size capped.
    pub fn new(
        allowed_sites: &[String],
        read_only: bool,
        max_saves: Option<u32>,
        max_session_mb: Option<u64>,
        max_batch: Option<usize>,
    ) -> Self {
        let allowed_sites = allowed_sites
            .iter()
            .map(|site| {
                let site = site.trim().trim_end_matches('.').to_ascii_lowercase();
                let site = site.strip_prefix("*.").unwrap_or(&site);
                site.strip_prefix("www.").unwrap_or(site).to_string()
            })
            .filter(|site| !site.is_empty())
            .collect();
        Self {
            allowed_sites,
            read_only,
            max_saves,
            max_session_mb,
            max_batch: max_batch
                .unwrap_or(DEFAULT_MAX_BATCH)
                .clamp(1, MAX_BATCH_LIMIT),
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
            .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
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
}

/// What this session has used of its limits. Clones share the counts.
#[derive(Clone, Debug, Default)]
pub struct Budget {
    saves: Arc<AtomicU32>,
    bytes: Arc<AtomicU64>,
}

/// A save that has been allowed to start. Its count is returned if the save
/// fails, so failures don't use up the session's saves.
pub struct Reservation {
    budget: Budget,
    kept: bool,
}

impl Reservation {
    /// The save finished: keep its count and add its size.
    pub fn keep(mut self, bytes: u64) {
        self.budget.bytes.fetch_add(bytes, Ordering::SeqCst);
        self.kept = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.kept {
            self.budget.saves.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Budget {
    /// Allow one save to start, if the policy has room. `stated_bytes` is the
    /// size the site gave, when it gave one. A save that starts within the
    /// limit is kept even if it ends past it; the next one is refused.
    pub fn reserve(
        &self,
        policy: &Policy,
        stated_bytes: Option<u64>,
    ) -> Result<Reservation, Refusal> {
        if policy.read_only {
            return Err(Refusal::new(
                "read_only",
                "This Pawket can inspect links but not save them. The person running it chose that.",
            ));
        }
        if let Some(limit) = policy
            .max_session_mb
            .map(|mb| mb.saturating_mul(BYTES_PER_MB))
        {
            let used = self.bytes.load(Ordering::SeqCst);
            let needed = used.saturating_add(stated_bytes.unwrap_or(0));
            if used >= limit || needed > limit {
                return Err(Refusal::new(
                    "budget_exhausted",
                    format!(
                        "This session may save {} MB in all and has {} MB left.",
                        policy.max_session_mb.unwrap_or(0),
                        limit.saturating_sub(used) / BYTES_PER_MB
                    ),
                ));
            }
        }
        let limit = policy.max_saves.unwrap_or(u32::MAX);
        self.saves
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |saves| {
                (saves < limit).then_some(saves + 1)
            })
            .map_err(|_| {
                Refusal::new(
                    "budget_exhausted",
                    format!("This session may save {limit} files and has saved them all."),
                )
            })?;
        Ok(Reservation {
            budget: self.clone(),
            kept: false,
        })
    }

    /// What the session has used, for capabilities.
    pub fn used(&self) -> (u32, u64) {
        (
            self.saves.load(Ordering::SeqCst),
            self.bytes.load(Ordering::SeqCst),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sites(names: &[&str]) -> Policy {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        Policy::new(&names, false, None, None, None)
    }

    #[test]
    fn allowed_sites_include_their_subdomains_and_nothing_else() {
        let policy = sites(&["YouTube.com", "*.vimeo.com", "www.x.com"]);
        assert_eq!(policy.allowed_sites, ["youtube.com", "vimeo.com", "x.com"]);
        for allowed in [
            "https://www.youtube.com/watch?v=a",
            "https://m.youtube.com/a",
            "https://vimeo.com/1",
            "https://player.vimeo.com/1",
            "https://x.com/a/status/1",
            "https://YOUTUBE.COM./a",
        ] {
            assert_eq!(policy.check_site(allowed), Ok(()), "{allowed}");
        }
        for refused in [
            "https://youtu.be/a",
            "https://notyoutube.com/a",
            "https://youtube.com.evil.example/a",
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
    fn no_list_means_any_site_and_bad_links_are_left_to_the_engine() {
        assert_eq!(sites(&[]).check_site("https://example.com/a.mp4"), Ok(()));
        assert_eq!(sites(&["x.com"]).check_site("not a link"), Ok(()));
    }

    #[test]
    fn batch_size_is_bounded() {
        assert_eq!(
            Policy::new(&[], false, None, None, None).max_batch,
            DEFAULT_MAX_BATCH
        );
        assert_eq!(Policy::new(&[], false, None, None, Some(0)).max_batch, 1);
        assert_eq!(
            Policy::new(&[], false, None, None, Some(999)).max_batch,
            MAX_BATCH_LIMIT
        );
    }

    #[test]
    fn read_only_refuses_every_save() {
        let policy = Policy::new(&[], true, None, None, None);
        assert_eq!(
            Budget::default().reserve(&policy, None).err().unwrap().code,
            "read_only"
        );
    }

    #[test]
    fn save_count_is_used_by_kept_saves_only() {
        let policy = Policy::new(&[], false, Some(2), None, None);
        let budget = Budget::default();
        // A failed save gives its place back.
        drop(budget.reserve(&policy, None).unwrap());
        budget.reserve(&policy, None).unwrap().keep(10);
        let second = budget.reserve(&policy, None).unwrap();
        assert_eq!(
            budget.reserve(&policy, None).err().unwrap().code,
            "budget_exhausted"
        );
        second.keep(10);
        assert_eq!(budget.used(), (2, 20));
    }

    #[test]
    fn megabytes_are_checked_against_stated_and_saved_sizes() {
        let policy = Policy::new(&[], false, None, Some(10), None);
        let budget = Budget::default();
        let too_big = 11 * BYTES_PER_MB;
        assert_eq!(
            budget.reserve(&policy, Some(too_big)).err().unwrap().code,
            "budget_exhausted"
        );
        budget
            .reserve(&policy, None)
            .unwrap()
            .keep(9 * BYTES_PER_MB);
        assert!(budget.reserve(&policy, Some(BYTES_PER_MB)).is_ok());
        // A save of unstated size that ran past the limit stops the next one.
        budget
            .reserve(&policy, None)
            .unwrap()
            .keep(5 * BYTES_PER_MB);
        let refusal = budget.reserve(&policy, None).err().unwrap();
        assert_eq!(refusal.code, "budget_exhausted");
        assert!(refusal.message.contains("0 MB left"), "{}", refusal.message);
    }
}
