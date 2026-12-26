//! The folders of saves on the page: which ones there are, opening one, and
//! adding its songs to Apple Music when the person presses the button.

use super::{document, element, hidden, human_bytes, request_json, Shared, Surface};
use serde::Deserialize;
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Document, Element, HtmlButtonElement};

/// The box for the folder's name, next to Save.
pub(super) const BOX: &str = "into-folder";
const LIST: &str = "folders-list";
const NAMES: &str = "folder-names";
const STATUS: &str = "folders-status";
/// Apple Music copies every song, so a big folder takes a while.
const MUSIC_TIMEOUT_MS: i32 = 1_800_000;

#[derive(Deserialize)]
struct Folders {
    folders: Vec<Folder>,
    #[serde(default)]
    apple_music: bool,
}

#[derive(Deserialize)]
struct Folder {
    name: String,
    files: u64,
    bytes: u64,
}

#[derive(Deserialize)]
struct Added {
    added: u64,
    already: u64,
    unplayable: u64,
    refused: u64,
}

pub(super) fn bind(state: &Shared) -> Result<(), JsValue> {
    if element(LIST).is_err() {
        return Ok(());
    }
    super::bind(LIST, "click", {
        let state = state.clone();
        move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.closest("button[data-folder-action]").ok().flatten())
            else {
                return;
            };
            let (Some(name), Some(action)) = (
                button.get_attribute("data-folder"),
                button.get_attribute("data-folder-action"),
            ) else {
                return;
            };
            let state = state.clone();
            spawn_local(async move {
                match action.as_str() {
                    "open" => open(&state, &name).await,
                    "music" => add_to_music(&state, &name).await,
                    _ => {}
                }
            });
        }
    })?;
    // The folder button says so when the Pawket folder itself changes.
    let changed = Closure::<dyn FnMut()>::new({
        let state = state.clone();
        move || {
            let state = state.clone();
            spawn_local(async move { load(&state).await });
        }
    });
    document()?
        .add_event_listener_with_callback("pawket-folder", changed.as_ref().unchecked_ref())?;
    changed.forget();
    Ok(())
}

/// Fetch and draw the folders. An engine without them leaves the list out.
pub(super) async fn load(state: &Shared) {
    if element(LIST).is_err() || state.borrow().surface == Surface::Phone {
        return;
    }
    let connection = state.borrow().connection.clone();
    if connection.token.is_empty() {
        return;
    }
    let found = request_json(&connection, "/v1/folders", None, 8_000)
        .await
        .ok()
        .and_then(|value| serde_json::from_value::<Folders>(value).ok());
    let drawn = match &found {
        Some(found) => draw(state, found).is_ok() && !found.folders.is_empty(),
        None => false,
    };
    hidden("folders", !drawn);
}

fn draw(state: &Shared, found: &Folders) -> Result<(), JsValue> {
    let document = document()?;
    let adding = state.borrow().adding_music.clone();
    if let Ok(names) = element(NAMES) {
        names.set_text_content(None);
        for folder in &found.folders {
            let option = document.create_element("option")?;
            option.set_attribute("value", &folder.name)?;
            names.append_child(&option)?;
        }
    }
    let list = element(LIST)?;
    let focused = document.active_element().and_then(|active| {
        Some((
            active.get_attribute("data-folder")?,
            active.get_attribute("data-folder-action")?,
        ))
    });
    list.set_text_content(None);
    for folder in &found.folders {
        let row = document.create_element("li")?;
        row.set_class_name("folder");
        let name = document.create_element("strong")?;
        name.set_text_content(Some(&folder.name));
        row.append_child(&name)?;
        let detail = document.create_element("span")?;
        detail.set_text_content(Some(&format!(
            "{} · {}",
            count(folder.files, "file"),
            human_bytes(folder.bytes)
        )));
        row.append_child(&detail)?;
        let actions = document.create_element("div")?;
        actions.set_class_name("job-actions");
        let open = button(&document, &folder.name, "open", "Open", "Open {}")?;
        actions.append_child(&open)?;
        let mut buttons = vec![open];
        if found.apple_music {
            let is_adding = adding.as_deref() == Some(folder.name.as_str());
            let label = if is_adding {
                "Adding…"
            } else {
                "Add to Apple Music"
            };
            let music = button(
                &document,
                &folder.name,
                "music",
                label,
                &format!("{label}: {{}}"),
            )?;
            if is_adding {
                music.set_attribute("aria-disabled", "true")?;
            }
            actions.append_child(&music)?;
            buttons.push(music);
        }
        row.append_child(&actions)?;
        list.append_child(&row)?;
        if let Some((name, action)) = &focused {
            if name == &folder.name {
                for button in &buttons {
                    if button.get_attribute("data-folder-action").as_ref() == Some(action) {
                        button.focus()?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn button(
    document: &Document,
    folder: &str,
    action: &str,
    label: &str,
    spoken: &str,
) -> Result<HtmlButtonElement, JsValue> {
    let button: HtmlButtonElement = document.create_element("button")?.dyn_into()?;
    button.set_type("button");
    button.set_class_name("job-action");
    button.set_attribute("data-folder", folder)?;
    button.set_attribute("data-folder-action", action)?;
    button.set_attribute("aria-label", &spoken.replace("{}", folder))?;
    button.set_text_content(Some(label));
    Ok(button)
}

async fn open(state: &Shared, name: &str) {
    let connection = state.borrow().connection.clone();
    let body = serde_json::json!({ "name": name });
    match request_json(&connection, "/v1/folders/open", Some(body), 35_000).await {
        Ok(_) => say("", false),
        Err(error) => say(&error.message, true),
    }
}

async fn add_to_music(state: &Shared, name: &str) {
    if state.borrow().adding_music.is_some() {
        say("Pawket is still adding songs. Wait a moment.", false);
        return;
    }
    let connection = {
        let mut state = state.borrow_mut();
        state.adding_music = Some(name.to_owned());
        state.connection.clone()
    };
    say(&format!("Adding “{name}” to Apple Music…"), false);
    load(state).await;
    let body = serde_json::json!({ "name": name });
    let result = request_json(
        &connection,
        "/v1/folders/music",
        Some(body),
        MUSIC_TIMEOUT_MS,
    )
    .await;
    state.borrow_mut().adding_music = None;
    load(state).await;
    match result.map(serde_json::from_value::<Added>) {
        Ok(Ok(added)) => say(&summary(name, &added), false),
        Ok(Err(_)) => say("The songs were sent to Apple Music.", false),
        Err(error) => say(&error.message, true),
    }
}

/// "Added 12 songs to the “gym” playlist in Apple Music. 3 were already there."
fn summary(name: &str, result: &Added) -> String {
    // Only on a Mac does Music take a playlist's name; Windows gets songs.
    let is_mac = web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .is_some_and(|agent| agent.contains("Mac"));
    let place = if is_mac {
        format!("the “{name}” playlist in Apple Music")
    } else {
        "Apple Music".to_owned()
    };
    let mut lines = vec![match result.added {
        0 => format!("Nothing new. Every song is already in {place}."),
        n => format!("Added {} to {place}.", count(n, "song")),
    }];
    if result.added > 0 && result.already > 0 {
        lines.push(format!("{} already there.", were(result.already)));
    }
    if result.unplayable > 0 {
        lines.push(format!(
            "Apple Music can’t play {}.",
            count(result.unplayable, "other file")
        ));
    }
    if result.refused > 0 {
        lines.push(format!("It didn’t take {}.", count(result.refused, "song")));
    }
    lines.join(" ")
}

fn were(n: u64) -> String {
    if n == 1 {
        "1 was".into()
    } else {
        format!("{n} were")
    }
}

fn count(n: u64, thing: &str) -> String {
    if n == 1 {
        format!("1 {thing}")
    } else {
        format!("{n} {thing}s")
    }
}

fn say(message: &str, is_error: bool) {
    if let Ok(line) = element(STATUS) {
        line.set_text_content(Some(message));
        let _ = line.set_attribute("data-state", if is_error { "error" } else { "idle" });
    }
}
