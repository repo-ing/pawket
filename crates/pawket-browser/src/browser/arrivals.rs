//! Links that arrive without typing: dropped onto the page, pasted anywhere
//! on it, or handed over by a share sheet or the desktop app.

use super::{clear_result, document, input, inspect, phone, status, steps, Shared};
use crate::{ask, intake};
use wasm_bindgen::{closure::Closure, prelude::*, JsCast};
use wasm_bindgen_futures::spawn_local;
use web_sys::{ClipboardEvent, DragEvent, HtmlElement};

/// Class on `<body>` while a link is held over the page.
const DROPPING: &str = "is-dropping";

/// Listen for drops and pastes on the whole page.
pub(super) fn bind(state: &Shared) -> Result<(), JsValue> {
    let document = document()?;
    let over = Closure::<dyn FnMut(DragEvent)>::new(|event: DragEvent| {
        if carries_text(&event) {
            // Without this the browser opens the link instead of dropping it.
            event.prevent_default();
            show_dropping(true);
        }
    });
    let leave = Closure::<dyn FnMut(DragEvent)>::new(|event: DragEvent| {
        // Only leaving the window ends the drop, not moving between elements.
        if event.related_target().is_none() {
            show_dropping(false);
        }
    });
    let drop = Closure::<dyn FnMut(DragEvent)>::new({
        let state = state.clone();
        move |event: DragEvent| {
            show_dropping(false);
            // Other fields, such as the pairing code, take drops as usual.
            let target = event.target();
            if is_editable(target.clone()) && !is_link_box(target) {
                return;
            }
            let Some(data) = event.data_transfer() else {
                return;
            };
            // The first kind that holds a link: a uri-list may hold only
            // another kind of address while the plain text has the link.
            let text = ["text/uri-list", "text/plain"]
                .iter()
                .filter_map(|kind| data.get_data(kind).ok())
                .find(|text| intake::link_in(text).is_some());
            // Words without a link drop as usual.
            let Some(text) = text else {
                return;
            };
            event.prevent_default();
            take(&state, &text);
        }
    });
    let paste = Closure::<dyn FnMut(ClipboardEvent)>::new({
        let state = state.clone();
        move |event: ClipboardEvent| {
            let target = event.target();
            let in_link_box = is_link_box(target.clone());
            // Other typing fields keep their own paste.
            if is_editable(target) && !in_link_box {
                return;
            }
            let Some(text) = event
                .clipboard_data()
                .and_then(|data| data.get_data("text/plain").ok())
            else {
                return;
            };
            if in_link_box {
                // A link pasted into words being typed belongs to them.
                let typing = input("url-input").is_ok_and(|field| {
                    let typed = field.value();
                    let typed = typed.trim();
                    !typed.is_empty() && only_a_link(typed).is_none()
                });
                if !typing && take_pasted(&state, &text) {
                    event.prevent_default();
                } else if !typing && phone::is_phone() && ask::read(&text).is_none() {
                    // Something else was on the clipboard.
                    event.prevent_default();
                    if let Ok(field) = input("url-input") {
                        steps::refuse(&field);
                    }
                }
                return;
            }
            if intake::link_in(&text).is_some() {
                event.prevent_default();
                take(&state, &text);
            }
        }
    });
    for (name, listener) in [
        ("dragover", over.as_ref()),
        ("dragleave", leave.as_ref()),
        ("drop", drop.as_ref()),
        ("paste", paste.as_ref()),
    ] {
        document.add_event_listener_with_callback(name, listener.unchecked_ref())?;
    }
    over.forget();
    leave.forget();
    drop.forget();
    paste.forget();
    Ok(())
}

/// Look a pasted link up at once. False when `text` says more than a link,
/// such as which folder: then it goes in the box for the person to send.
pub(super) fn take_pasted(state: &Shared, text: &str) -> bool {
    let link = only_a_link(text);
    if let Some(link) = &link {
        take(state, link);
    }
    link.is_some()
}

/// The link in `text`, if the words around it ask for nothing.
fn only_a_link(text: &str) -> Option<String> {
    let asked = ask::read(text)?;
    (asked.folder.is_none() && asked.kind.is_none() && !asked.go).then_some(asked.link)
}

/// Put the link from `text` in the box and look it up, as Find would.
pub(super) fn take(state: &Shared, text: &str) {
    let Some(link) = intake::link_in(text) else {
        status(
            "That isn’t a link. Drop or paste a link that starts with https://",
            "error",
        );
        return;
    };
    if state.borrow().busy {
        // Changing the page now would lose track of the request under way.
        status(
            "Pawket is busy. Drop or paste the link again when this finishes.",
            "idle",
        );
        return;
    }
    let Ok(field) = input("url-input") else {
        return;
    };
    field.set_value(&link);
    clear_result(state);
    let ready = !state.borrow().connection.token.is_empty();
    if ready {
        let state = state.clone();
        spawn_local(async move { inspect(state).await });
    } else {
        status("Link added. Press Find.", "idle");
    }
}

fn carries_text(event: &DragEvent) -> bool {
    event.data_transfer().is_some_and(|data| {
        data.types()
            .iter()
            .filter_map(|kind| kind.as_string())
            .any(|kind| kind == "text/uri-list" || kind == "text/plain")
    })
}

fn show_dropping(on: bool) {
    let Some(body) = document().ok().and_then(|document| document.body()) else {
        return;
    };
    let classes = body.class_list();
    let _ = if on {
        classes.add_1(DROPPING)
    } else {
        classes.remove_1(DROPPING)
    };
}

fn is_link_box(target: Option<web_sys::EventTarget>) -> bool {
    target
        .and_then(|target| target.dyn_into::<HtmlElement>().ok())
        .is_some_and(|element| element.id() == "url-input")
}

fn is_editable(target: Option<web_sys::EventTarget>) -> bool {
    let Some(element) = target.and_then(|target| target.dyn_into::<HtmlElement>().ok()) else {
        return false;
    };
    let tag = element.tag_name().to_ascii_lowercase();
    tag == "input" || tag == "textarea" || element.is_content_editable()
}
