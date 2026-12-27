//! The phone link, from both ends: the part of the computer's page that turns
//! it on and shows the code to scan, and what is different on the phone.

use super::{
    document, element, hidden, input, request_json,
    say::{self, follow_phone},
    set_button_text, steps, valid_token, window, Connection, Shared, Surface,
};
use crate::qr;
use serde::Deserialize;
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{HtmlDocument, HtmlElement, HtmlInputElement};

const PANEL: &str = "phone";
const CODE: &str = "phone-qr";
const SWITCH: &str = "phone-switch";
const COPY: &str = "phone-copy";
const FORGET: &str = "phone-forget";
const NOTE: &str = "phone-status";
const ALWAYS: &str = "always";
const ALWAYS_SWITCH: &str = "always-switch";
/// Where the phone remembers that it was given the shortcut.
const SHORTCUT: &str = "pawket.shortcut.v1";
const SVG: &str = "http://www.w3.org/2000/svg";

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

/// Whether Pawket opens by itself to be ready for phones, and whether it can
/// on this computer.
#[derive(Default, Deserialize)]
struct Always {
    can: bool,
    on: bool,
}

// ---- on the computer

pub(super) fn bind(state: &Shared) -> Result<(), JsValue> {
    if state.borrow().surface == Surface::Phone {
        follow_phone()?;
        if is_iphone() {
            fit_text()?;
            // It may have been changed while the page was away.
            let again = Closure::<dyn FnMut()>::new(|| {
                let _ = fit_text();
            });
            document()?.add_event_listener_with_callback(
                "visibilitychange",
                again.as_ref().unchecked_ref(),
            )?;
            again.forget();
        }
        steps::bind(state)?;
        return bind_one_tap(state);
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
    super::bind(ALWAYS_SWITCH, "change", {
        let state = state.clone();
        move |_| {
            let state = state.clone();
            spawn_local(async move { change_always(&state).await });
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
        look_always(state).await;
    }
}

/// Only worth offering once a phone can use it.
async fn look_always(state: &Shared) {
    let (connection, on) = {
        let state = state.borrow();
        (state.connection.clone(), state.phone.on)
    };
    let always = match on {
        true => request_json(&connection, "/v1/always", None, 8_000)
            .await
            .ok()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default(),
        false => Always::default(),
    };
    show_always(&always);
}

fn show_always(always: &Always) {
    hidden(ALWAYS, !always.can);
    if let Ok(input) = always_switch() {
        input.set_checked(always.on);
        input.set_disabled(false);
    }
}

fn always_switch() -> Result<HtmlInputElement, JsValue> {
    Ok(element(ALWAYS_SWITCH)?.dyn_into()?)
}

async fn change_always(state: &Shared) {
    let Ok(input) = always_switch() else {
        return;
    };
    let wanted = input.checked();
    input.set_disabled(true);
    say("");
    let connection = state.borrow().connection.clone();
    let path = format!("/v1/always/{}", if wanted { "on" } else { "off" });
    match request_json(&connection, &path, Some(serde_json::json!({})), 8_000).await {
        Ok(value) => show_always(&serde_json::from_value(value).unwrap_or_default()),
        Err(error) => {
            input.set_checked(!wanted);
            input.set_disabled(false);
            say(&error.message);
        }
    }
    let _ = input.focus();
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
            look_always(&state).await;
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

/// iPhones can have Pawket in the Share menu, through a shortcut that asks
/// for this phone's code once.
fn bind_one_tap(state: &Shared) -> Result<(), JsValue> {
    if !is_iphone() || state.borrow().connection.token.is_empty() {
        return Ok(());
    }
    // The tap that gets the shortcut also copies the code it asks for.
    super::bind("copy-phone-key", "click", |_| copy_key())?;
    super::bind("get-shortcut", "click", |_| {
        copy_key();
        if let Some(storage) = storage() {
            let _ = storage.set_item(SHORTCUT, "taken");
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

/// The code itself only shows when the phone won't copy it.
fn copy_key() {
    hidden("phone-key-box", false);
    let is_copied = input("phone-key").is_ok_and(|field| {
        let _ = field.focus();
        field.select();
        // Some iPhones select nothing in a box that can't be changed.
        let _ = field.set_selection_range(0, field.value().encode_utf16().count() as u32);
        // The newer clipboard needs https, which a home network has not.
        let is_copied = document()
            .ok()
            .and_then(|page| page.dyn_into::<HtmlDocument>().ok())
            .is_some_and(|page| page.exec_command("copy").unwrap_or(false));
        if is_copied {
            let _ = field.blur();
        }
        is_copied
    });
    hidden("phone-key-box", is_copied);
    if let Ok(line) = element("one-tap-status") {
        line.set_text_content(Some(&say::say(if is_copied {
            "Your code is copied."
        } else {
            "Press and hold the code to copy it."
        })));
    }
}

fn storage() -> Option<web_sys::Storage> {
    window().ok()?.local_storage().ok()?
}

/// Whether this phone was given the shortcut before.
pub(super) fn took_shortcut() -> bool {
    storage().is_some_and(|it| it.get_item(SHORTCUT).ok().flatten().is_some())
}

/// Make the page's text as big as the person made the phone's. Safari only
/// tells through a font of its own, which is 17 px high until it is changed.
fn fit_text() -> Result<(), JsValue> {
    const USUAL: f64 = 17.0;
    let page = document()?;
    let Some(root) = page.document_element() else {
        return Ok(());
    };
    let root: HtmlElement = root.dyn_into()?;
    let probe: HtmlElement = page.create_element("span")?.dyn_into()?;
    probe.set_id("text-size");
    probe.style().set_property("font", "-apple-system-body")?;
    root.append_child(&probe)?;
    let size = window()?
        .get_computed_style(&probe)?
        .and_then(|style| style.get_property_value("font-size").ok())
        .and_then(|size| size.trim_end_matches("px").parse::<f64>().ok());
    probe.remove();
    // Smaller than usual, Safari would zoom in on the box for the link; more
    // than double, a button's words no longer fit across.
    let scale = (size.unwrap_or(USUAL) / USUAL).clamp(1.0, 2.0);
    // The header has no room for every word then.
    root.set_attribute("data-text", if scale > 1.3 { "big" } else { "usual" })?;
    root.style()
        .set_property("font-size", &format!("{}%", (scale * 100.0).round()))
}

pub(super) fn is_iphone() -> bool {
    window()
        .and_then(|window| window.navigator().user_agent())
        .is_ok_and(|agent| agent.contains("iPhone") || agent.contains("iPad"))
}
