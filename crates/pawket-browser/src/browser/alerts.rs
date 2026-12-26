//! System notifications when a background save finishes, if the person
//! turned them on. Shown only while the page is out of sight: on screen, the
//! Downloads list already says so.

use super::{document, element, say, status, Job, Shared, Surface};
use crate::notice::{self, JobState};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{Notification, NotificationOptions, NotificationPermission};

const BUTTON: &str = "notify-button";

/// Show the switch, if this page has one and the browser can notify.
pub(super) fn bind() -> Result<(), JsValue> {
    let Ok(button) = element(BUTTON) else {
        return Ok(());
    };
    if !can_notify() {
        return Ok(());
    }
    button.remove_attribute("hidden")?;
    show_permission(Notification::permission());
    super::bind(BUTTON, "click", |_| {
        spawn_local(async {
            let asked = Notification::request_permission().map(JsFuture::from);
            let Ok(asked) = asked else {
                return;
            };
            let _ = asked.await;
            let permission = Notification::permission();
            show_permission(permission);
            if permission == NotificationPermission::Denied {
                status(
                    "Your browser blocks notifications from this page. Allow them in the site settings to turn them on.",
                    "error",
                );
            }
        });
    })
}

/// After each look at the queue: notify about saves that finished since the
/// last look, then remember what is still running. Screen readers hear the
/// news in one quiet line, not from the list, which changes all the time.
/// Returns true when something finished.
pub(super) fn after_refresh(state: &Shared, jobs: &[Job]) -> bool {
    let reasons: Vec<Option<String>> = jobs
        .iter()
        .map(|job| job.error.as_ref().map(|error| say::say(&error.message)))
        .collect();
    let states: Vec<JobState<'_>> = jobs
        .iter()
        .zip(&reasons)
        .map(|(job, reason)| JobState {
            id: &job.id,
            status: &job.status,
            title: &job.title,
            filename: job.filename.as_deref(),
            error: reason.as_deref(),
        })
        .collect();
    let previous = std::mem::take(&mut state.borrow_mut().watched_jobs);
    let mut notices = notice::finished_since(&previous, &states);
    if state.borrow().surface == Surface::Phone {
        // It is on the computer still; the phone's own save comes next.
        for ready in notices.iter_mut().filter(|notice| !notice.is_problem) {
            ready.heading = "Ready to save to this phone".to_owned();
        }
    }
    let progress = {
        let mut state = state.borrow_mut();
        state.watched_jobs = notice::active_ids(&states);
        let progress = notice::follow(&mut state.batch, &states);
        if progress.active == 0 {
            state.batch.clear();
        }
        progress
    };
    if let Some(news) = notice::news(&notices, &progress, say::language()) {
        if let Ok(line) = element("jobs-news") {
            line.set_text_content(Some(&news));
        }
    }
    if let Ok(count) = element("jobs-count") {
        let label = progress.label().unwrap_or_default();
        if count.text_content().as_deref() != Some(label.as_str()) {
            count.set_text_content(Some(&label));
        }
    }
    super::hidden("cancel-jobs", state.borrow().watched_jobs.len() < 2);
    if notices.is_empty() {
        return false;
    }
    if !should_show() {
        return true;
    }
    for item in notices {
        let options = NotificationOptions::new();
        options.set_body(&item.body);
        options.set_tag(&format!("pawket-{}", item.id));
        let _ = Notification::new_with_options(&item.heading, &options);
    }
    true
}

fn can_notify() -> bool {
    let present = js_sys::Reflect::has(&js_sys::global(), &JsValue::from_str("Notification"))
        .unwrap_or(false);
    // Android browsers only notify through a service worker; `new
    // Notification` throws there, so the switch would do nothing.
    let android = web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .is_some_and(|agent| agent.contains("Android"));
    present && !android
}

fn should_show() -> bool {
    let hidden = document()
        .map(|document| document.hidden())
        .unwrap_or(false);
    hidden && can_notify() && Notification::permission() == NotificationPermission::Granted
}

fn show_permission(permission: NotificationPermission) {
    let Ok(button) = element(BUTTON) else {
        return;
    };
    let (label, pressed) = match permission {
        NotificationPermission::Granted => ("Notifications on", "true"),
        _ => ("Notify me", "false"),
    };
    button.set_text_content(Some(label));
    let _ = button.set_attribute("aria-pressed", pressed);
}
