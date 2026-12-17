//! System notifications when a background save finishes, if the person
//! turned them on. Shown only while the page is out of sight: on screen, the
//! Downloads list already says so.

use super::{document, element, status, Job, Shared};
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
/// last look, then remember what is still running.
pub(super) fn after_refresh(state: &Shared, jobs: &[Job]) {
    let states: Vec<JobState<'_>> = jobs
        .iter()
        .map(|job| JobState {
            id: &job.id,
            status: &job.status,
            title: &job.title,
            filename: job.filename.as_deref(),
            error: job.error.as_ref().map(|error| error.message.as_str()),
        })
        .collect();
    let previous = std::mem::take(&mut state.borrow_mut().watched_jobs);
    let notices = notice::finished_since(&previous, &states);
    state.borrow_mut().watched_jobs = notice::active_ids(&states);
    if notices.is_empty() || !should_show() {
        return;
    }
    for item in notices {
        let options = NotificationOptions::new();
        options.set_body(&item.body);
        options.set_tag(&format!("pawket-{}", item.id));
        let _ = Notification::new_with_options(&item.heading, &options);
    }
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
        _ => ("Notify me when saves finish", "false"),
    };
    button.set_text_content(Some(label));
    let _ = button.set_attribute("aria-pressed", pressed);
}
