//! The phone link, from both ends: the part of the computer's page that turns
//! it on and shows the code to scan, and what is different on the phone.

use super::{
    document, element, hidden, input, request_json, set_button_text, status, valid_token,
    watch_jobs, window, Connection, Job, Shared, State, Surface,
};
use crate::qr;
use serde::Deserialize;
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::HtmlDocument;

const PANEL: &str = "phone";
const CODE: &str = "phone-qr";
const SWITCH: &str = "phone-switch";
const COPY: &str = "phone-copy";
const FORGET: &str = "phone-forget";
const NOTE: &str = "phone-status";
const HINT: &str = "phone-hint";
const SVG: &str = "http://www.w3.org/2000/svg";

/// Said on the phone when its code is missing or no longer works.
pub(super) const SCAN: &str = "Scan the code on your computer’s Pawket page to connect this phone.";
pub(super) const UNREACHABLE: &str = "Can’t reach your computer. Check that Pawket is open on it, and that this phone is on the same Wi-Fi.";

#[derive(Clone, Default, Deserialize)]
pub(super) struct Link {
    on: bool,
    /// The address with the key, for the code.
    #[serde(default)]
    link: Option<String>,
    /// The same by this computer's name, which outlives its number.
    #[serde(default)]
    lasting: Option<String>,
    #[serde(default)]
    problem: Option<String>,
}

// ---- on the computer

pub(super) fn bind(state: &Shared) -> Result<(), JsValue> {
    if state.borrow().surface == Surface::Phone {
        bind_one_tap(state)?;
        return bind_waking(state);
    }
    if element(PANEL).is_err() {
        return Ok(());
    }
    super::bind(SWITCH, "click", {
        let state = state.clone();
        move |_| {
            let action = if state.borrow().phone.on { "off" } else { "on" };
            let state = state.clone();
            spawn_local(async move { change(state, action).await });
        }
    })?;
    super::bind(FORGET, "click", {
        let state = state.clone();
        move |_| {
            let state = state.clone();
            spawn_local(async move { change(state, "forget").await });
        }
    })?;
    super::bind(COPY, "click", {
        let state = state.clone();
        move |_| {
            let link = state.borrow().phone.link.clone();
            spawn_local(async move {
                let (Some(link), Ok(window)) = (link, window()) else {
                    return;
                };
                match JsFuture::from(window.navigator().clipboard().write_text(&link)).await {
                    Ok(_) => say("Copied. Send it to your own phone and open it there."),
                    Err(_) => say("Your browser blocked the copy."),
                }
            });
        }
    })?;
    // Another window, or the last time Pawket ran, may have turned it on.
    super::bind("more", "toggle", {
        let state = state.clone();
        move |_| {
            let state = state.clone();
            spawn_local(async move { look(&state).await });
        }
    })?;
    // It can be open already: a quick press, or a link to this part.
    if element("more")?.has_attribute("open") {
        let state = state.clone();
        spawn_local(async move { look(&state).await });
    }
    Ok(())
}

async fn look(state: &Shared) {
    let connection = state.borrow().connection.clone();
    if let Ok(value) = request_json(&connection, "/v1/phone", None, 8_000).await {
        show(state, serde_json::from_value(value).unwrap_or_default());
    }
}

async fn change(state: Shared, action: &str) {
    let connection = {
        let mut state = state.borrow_mut();
        if state.changing_phone {
            return;
        }
        state.changing_phone = true;
        state.connection.clone()
    };
    say("");
    let path = format!("/v1/phone/{action}");
    let result = request_json(&connection, &path, Some(serde_json::json!({})), 8_000).await;
    state.borrow_mut().changing_phone = false;
    match result {
        Ok(value) => {
            show(&state, serde_json::from_value(value).unwrap_or_default());
            if action == "forget" {
                say("New code. Phones need to scan it again.");
            }
        }
        Err(error) => say(&error.message),
    }
}

fn show(state: &Shared, link: Link) {
    let is_new = state.borrow().phone.link != link.link;
    let drawn = match link.link.as_deref().filter(|_| link.on) {
        Some(text) => !is_new || draw(text).is_ok(),
        None => false,
    };
    set_button_text(SWITCH, if link.on { "Turn off" } else { "Turn on" });
    hidden("phone-code", !drawn);
    hidden(COPY, !drawn);
    hidden(FORGET, !drawn);
    say(link.problem.as_deref().unwrap_or_default());
    state.borrow_mut().phone = link;
}

fn draw(text: &str) -> Result<(), JsValue> {
    let code = qr::code(text).ok_or_else(|| JsValue::from_str("This address is too long"))?;
    let document = document()?;
    let picture = document.create_element_ns(Some(SVG), "svg")?;
    picture.set_attribute("viewBox", &format!("0 0 {0} {0}", code.size))?;
    picture.set_attribute("aria-hidden", "true")?;
    let squares = document.create_element_ns(Some(SVG), "path")?;
    squares.set_attribute("d", &code.path)?;
    picture.append_child(&squares)?;
    let place = element(CODE)?;
    place.set_text_content(None);
    place.append_child(&picture)?;
    Ok(())
}

fn say(message: &str) {
    if let Ok(line) = element(NOTE) {
        line.set_text_content(Some(message));
    }
}

// ---- on the phone

/// Whether this page came through the phone link.
pub(super) fn is_phone() -> bool {
    document()
        .ok()
        .and_then(|document| document.document_element())
        .and_then(|page| page.get_attribute("data-surface"))
        .is_some_and(|surface| surface == "phone")
}

/// The key from the scanned address. It stays in the address, so that a
/// bookmark or a Home Screen icon of this page keeps working.
pub(super) fn scanned(origin: &str) -> Option<Connection> {
    let hash = window().ok()?.location().hash().ok()?;
    let token = hash.strip_prefix("#k=")?.to_owned();
    (!token.is_empty() && valid_token(&token)).then(|| Connection {
        base: origin.to_owned(),
        token,
    })
}

/// A locked phone cuts its connections, so the page would say the computer
/// is out of reach. Look again as soon as the person is back.
fn bind_waking(state: &Shared) -> Result<(), JsValue> {
    let page = document()?;
    let listener = Closure::<dyn FnMut()>::new({
        let state = state.clone();
        let page = page.clone();
        move || {
            if page.hidden() {
                return;
            }
            let is_lost = element("status")
                .is_ok_and(|line| line.text_content().as_deref() == Some(UNREACHABLE));
            if is_lost {
                status("", "idle");
            }
            watch_jobs(state.clone());
        }
    });
    page.add_event_listener_with_callback("visibilitychange", listener.as_ref().unchecked_ref())?;
    listener.forget();
    Ok(())
}

/// iPhones can have Pawket in the Share menu, through a shortcut that asks
/// for this phone's code once.
fn bind_one_tap(state: &Shared) -> Result<(), JsValue> {
    if !is_iphone() || state.borrow().connection.token.is_empty() {
        return Ok(());
    }
    super::bind("copy-phone-key", "click", |_| {
        let is_copied = input("phone-key").is_ok_and(|field| {
            let _ = field.focus();
            field.select();
            // The newer clipboard needs https, which a home network has not.
            document()
                .ok()
                .and_then(|page| page.dyn_into::<HtmlDocument>().ok())
                .is_some_and(|page| page.exec_command("copy").unwrap_or(false))
        });
        if let Ok(line) = element("one-tap-status") {
            line.set_text_content(Some(if is_copied {
                "Copied."
            } else {
                "Press and hold the code to copy it."
            }));
        }
    })?;
    let connection = state.borrow().connection.clone();
    spawn_local(async move {
        let Ok(value) = request_json(&connection, "/v1/phone", None, 8_000).await else {
            return;
        };
        let link: Link = serde_json::from_value(value).unwrap_or_default();
        if let (Some(code), Ok(field)) = (link.lasting.or(link.link), input("phone-key")) {
            field.set_value(&code);
            hidden("one-tap", false);
        }
    });
    Ok(())
}

fn is_iphone() -> bool {
    window()
        .and_then(|window| window.navigator().user_agent())
        .is_ok_and(|agent| agent.contains("iPhone") || agent.contains("iPad"))
}

/// What to do with a finished file, where the phone needs telling: iPhones
/// put every download in Files, videos too.
pub(super) fn show_hint(state: &State, jobs: &[Job]) {
    if state.surface != Surface::Phone {
        return;
    }
    let has_picture = jobs.iter().any(|job| {
        let name = job.filename.as_deref().unwrap_or_default();
        let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
        job.url.is_some() && ["mp4", "mov", "m4v", "jpg", "jpeg", "png", "gif"].contains(&kind)
    });
    hidden(HINT, !(is_iphone() && has_picture));
}
