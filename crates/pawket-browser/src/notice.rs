//! When to tell someone a background save finished, and what to say. Pure
//! rules, tested natively; the browser module shows the notification.

/// What a job looks like to the notice rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobState<'a> {
    pub id: &'a str,
    pub status: &'a str,
    pub title: &'a str,
    pub filename: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// A notification to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// Also the notification's tag, so one job never shows twice.
    pub id: String,
    pub heading: String,
    pub body: String,
}

/// Longest line of a notification body.
const MAX_BODY_CHARS: usize = 160;

/// Whether a job is still waiting or working.
pub fn is_active(status: &str) -> bool {
    matches!(status, "queued" | "running")
}

/// Jobs that were active at the last look and have now finished. A job the
/// person cancelled needs no notice; one that was already finished when the
/// page opened isn't news.
pub fn finished_since(previously_active: &[String], jobs: &[JobState<'_>]) -> Vec<Notice> {
    jobs.iter()
        .filter(|job| previously_active.iter().any(|id| id == job.id))
        .filter_map(notice_for)
        .collect()
}

/// The ids to remember for the next look.
pub fn active_ids(jobs: &[JobState<'_>]) -> Vec<String> {
    jobs.iter()
        .filter(|job| is_active(job.status))
        .map(|job| job.id.to_string())
        .collect()
}

fn notice_for(job: &JobState<'_>) -> Option<Notice> {
    let (heading, body) = match job.status {
        "done" => ("Saved", job.filename.unwrap_or(job.title).to_string()),
        "failed" => (
            "Couldn’t save",
            match job.error {
                Some(reason) => format!("{}: {reason}", job.title),
                None => job.title.to_string(),
            },
        ),
        _ => return None,
    };
    Some(Notice {
        id: job.id.to_string(),
        heading: heading.to_string(),
        body: shorten(&body),
    })
}

fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_BODY_CHARS {
        return text.to_string();
    }
    let cut: String = text.chars().take(MAX_BODY_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job<'a>(id: &'a str, status: &'a str) -> JobState<'a> {
        JobState {
            id,
            status,
            title: "Me at the zoo",
            filename: None,
            error: None,
        }
    }

    #[test]
    fn a_save_that_finishes_while_watched_gets_one_notice() {
        let before = active_ids(&[job("a", "running"), job("b", "queued"), job("c", "done")]);
        assert_eq!(before, ["a", "b"]);
        let done = JobState {
            filename: Some("Me-at-the-zoo.mp4"),
            ..job("a", "done")
        };
        let notices = finished_since(&before, &[done, job("b", "running"), job("c", "done")]);
        assert_eq!(
            notices,
            [Notice {
                id: "a".into(),
                heading: "Saved".into(),
                body: "Me-at-the-zoo.mp4".into()
            }]
        );
        // The next look starts from what is active now, so "a" isn't repeated.
        let after = active_ids(&[job("a", "done"), job("b", "running")]);
        assert!(finished_since(&after, &[job("a", "done")]).is_empty());
    }

    #[test]
    fn failures_say_why_and_cancellations_say_nothing() {
        let before = vec!["f".to_string(), "x".to_string()];
        let failed = JobState {
            error: Some("The site refused the download."),
            ..job("f", "failed")
        };
        let notices = finished_since(&before, &[failed, job("x", "cancelled")]);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].heading, "Couldn’t save");
        assert_eq!(
            notices[0].body,
            "Me at the zoo: The site refused the download."
        );
    }

    #[test]
    fn jobs_already_finished_when_the_page_opened_are_not_news() {
        assert!(finished_since(&[], &[job("old", "done"), job("bad", "failed")]).is_empty());
    }

    #[test]
    fn long_text_is_shortened() {
        let title = "word ".repeat(100);
        let long = JobState {
            title: &title,
            ..job("a", "done")
        };
        let notice = &finished_since(&["a".into()], &[long])[0];
        assert!(notice.body.chars().count() <= MAX_BODY_CHARS);
        assert!(notice.body.ends_with('…'));
    }
}
