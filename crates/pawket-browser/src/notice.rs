//! When to tell someone a background save finished, and what to say. Pure
//! rules, tested natively; the browser module shows the notification.

use crate::languages::Language;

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
    pub is_problem: bool,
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

/// How far a group of saves is: everything started since the queue was last
/// empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub total: usize,
    pub active: usize,
    pub saved: usize,
    pub failed: usize,
}

impl Progress {
    /// "12 of 48 saved", while more than one save is under way.
    pub fn label(&self) -> Option<String> {
        (self.active > 0 && self.total > 1)
            .then(|| format!("{} of {} saved", self.saved, self.total))
    }
}

/// The group after another look: it gains what is active now.
pub fn follow(batch: &mut Vec<String>, jobs: &[JobState<'_>]) -> Progress {
    for id in active_ids(jobs) {
        if !batch.contains(&id) {
            batch.push(id);
        }
    }
    let mut progress = Progress::default();
    for job in jobs
        .iter()
        .filter(|job| batch.iter().any(|id| id == job.id))
    {
        progress.total += 1;
        match job.status {
            "done" => progress.saved += 1,
            "failed" => progress.failed += 1,
            status if is_active(status) => progress.active += 1,
            _ => {}
        }
    }
    progress
}

/// Groups up to this size are read out one file at a time.
const FEW: usize = 3;

/// What a screen reader should say about the queue, if anything: each file
/// of a small group, and for a playlist only problems and the end.
pub fn news(finished: &[Notice], progress: &Progress, language: Language) -> Option<String> {
    if finished.is_empty() {
        return None;
    }
    let is_few = progress.total <= FEW;
    let mut lines: Vec<String> = finished
        .iter()
        .filter(|notice| is_few || notice.is_problem)
        .map(|notice| {
            let heading = language.say(&notice.heading);
            format!("{heading}: {}.", notice.body.trim_end_matches('.'))
        })
        .collect();
    if progress.active == 0 && progress.total > 1 {
        lines.push(language.say(&match progress.failed {
            0 => format!("All {} files saved.", progress.saved),
            failed => format!("Finished. {} saved, {failed} didn’t work.", progress.saved),
        }));
    }
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// Most rows drawn, and most waiting ones among them.
const MAX_SHOWN: usize = 30;
const MAX_WAITING_SHOWN: usize = 5;

/// Which rows to draw, in order, and how many waiting ones are left out.
/// Jobs come newest first. What is running goes on top, then what is next
/// in line, then what is finished.
pub fn arrange(statuses: &[&str]) -> (Vec<usize>, usize) {
    let having = |wanted: fn(&str) -> bool| {
        statuses
            .iter()
            .enumerate()
            .filter(move |(_, status)| wanted(status))
            .map(|(index, _)| index)
    };
    let waiting: Vec<usize> = having(|status| status == "queued").rev().collect();
    // One left out would take the same room as its row.
    let shown = if waiting.len() <= MAX_WAITING_SHOWN + 1 {
        waiting.len()
    } else {
        MAX_WAITING_SHOWN
    };
    let mut rows: Vec<usize> = having(|status| status == "running").rev().collect();
    rows.extend(&waiting[..shown]);
    rows.extend(having(|status| !is_active(status)));
    rows.truncate(MAX_SHOWN);
    (rows, waiting.len() - shown)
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
        is_problem: job.status != "done",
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
                body: "Me-at-the-zoo.mp4".into(),
                is_problem: false,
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
    fn a_playlist_is_followed_to_its_end_without_reading_out_every_song() {
        let ids: Vec<String> = (0..5).map(|n| format!("j{n}")).collect();
        let at = |statuses: [&'static str; 5]| -> Vec<JobState<'_>> {
            ids.iter().zip(statuses).map(|(id, s)| job(id, s)).collect()
        };
        let mut batch = Vec::new();
        let start = at(["queued", "queued", "queued", "queued", "running"]);
        let progress = follow(&mut batch, &start);
        assert_eq!(progress.label().as_deref(), Some("0 of 5 saved"));
        let watched = active_ids(&start);

        let middle = at(["queued", "queued", "running", "failed", "done"]);
        let progress = follow(&mut batch, &middle);
        assert_eq!(progress.label().as_deref(), Some("1 of 5 saved"));
        let said = news(
            &finished_since(&watched, &middle),
            &progress,
            Language::English,
        )
        .unwrap();
        assert_eq!(said, "Couldn’t save: Me at the zoo.");
        let watched = active_ids(&middle);

        let end = at(["done", "done", "done", "failed", "done"]);
        let progress = follow(&mut batch, &end);
        assert_eq!(progress.label(), None);
        let said = news(
            &finished_since(&watched, &end),
            &progress,
            Language::English,
        )
        .unwrap();
        assert_eq!(said, "Finished. 4 saved, 1 didn’t work.");
        assert_eq!(news(&[], &progress, Language::English), None);
    }

    #[test]
    fn one_save_is_read_out_by_name() {
        let mut batch = vec!["a".to_string()];
        let done = [JobState {
            filename: Some("horse.mp3"),
            ..job("a", "done")
        }];
        let progress = follow(&mut batch, &done);
        let finished = finished_since(&["a".into()], &done);
        let spanish = news(&finished, &progress, Language::Spanish);
        assert_eq!(spanish.as_deref(), Some("Guardado: horse.mp3."));
        let said = news(&finished, &progress, Language::English);
        assert_eq!(said.as_deref(), Some("Saved: horse.mp3."));
    }

    #[test]
    fn running_rows_come_first_and_a_long_queue_is_shortened() {
        assert_eq!(
            arrange(&["queued", "done", "queued", "running", "failed"]),
            (vec![3, 2, 0, 1, 4], 0)
        );
        let mut long = vec!["queued"; 48];
        long.extend(["running", "running", "done"]);
        let (rows, hidden) = arrange(&long);
        assert_eq!(rows, [49, 48, 47, 46, 45, 44, 43, 50]);
        assert_eq!(hidden, 43);
        assert_eq!(arrange(&["done"; 80]).0.len(), MAX_SHOWN);
        assert_eq!(arrange(&["queued"; 6]), (vec![5, 4, 3, 2, 1, 0], 0));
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
