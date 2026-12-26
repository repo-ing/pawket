//! The big buttons under a link's title: Save video, Save song, Save photo.
//! They always save the version that plays anywhere. Everything else is
//! under "More choices".

use super::{
    chosen_folder, element, folders, hidden, input, picker_view, set_button_text, start_jobs,
    MediaInfo, Shared,
};
use crate::picker::{self, Mode};
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlButtonElement;

pub(super) const IDS: [&str; 3] = ["save-video", "save-song", "save-photo"];
const PLACE: &str = "save-where";

fn id_of(mode: Mode) -> &'static str {
    match mode {
        Mode::Video => IDS[0],
        Mode::Audio => IDS[1],
        Mode::Image => IDS[2],
    }
}

pub(super) fn bind(state: &Shared) -> Result<(), JsValue> {
    for mode in Mode::ALL {
        super::bind(id_of(mode), "click", {
            let state = state.clone();
            move |_| {
                let state = state.clone();
                spawn_local(async move { save(state, mode).await });
            }
        })?;
    }
    if input(folders::BOX).is_ok() {
        super::bind(folders::BOX, "input", {
            let state = state.clone();
            move |_| show_place(&state)
        })?;
    }
    Ok(())
}

async fn save(state: Shared, mode: Mode) {
    let plan = {
        let state = state.borrow();
        if state.busy {
            return;
        }
        state.media.as_ref().map(|media| {
            let selection = picker::easy_selection(mode);
            (
                media.source_url.clone(),
                picker_view::chosen_ids(media, &selection, &state.checked),
            )
        })
    };
    if let Some((source, ids)) = plan.filter(|(_, ids)| !ids.is_empty()) {
        start_jobs(state, source, ids, id_of(mode)).await;
    }
}

/// Show the buttons this link has something for; none without a link, or
/// from an engine too old to describe its files.
pub(super) fn show(media: Option<&MediaInfo>, checked: &[u32], is_busy: bool) {
    let entries = media
        .filter(|media| picker_view::supports(media))
        .map(picker_view::entries)
        .unwrap_or_default();
    let buttons = picker::easy_saves(&entries, checked);
    let is_empty = !picker::items(&entries).is_empty() && checked.is_empty();
    for mode in Mode::ALL {
        let button = buttons.iter().find(|button| button.mode == mode);
        let id = id_of(mode);
        hidden(id, button.is_none());
        if let Some(button) = button {
            set_button_text(id, &button.label);
        }
        if let Ok(button) = element(id).and_then(|e| e.dyn_into().map_err(Into::into)) {
            let button: HtmlButtonElement = button;
            button.set_disabled(is_busy || is_empty);
        }
    }
    hidden("easy", buttons.is_empty());
}

/// Say which folder the next save goes in. The box for it is folded away,
/// and it keeps its name from one link to the next.
pub(super) fn show_place(state: &Shared) {
    let Ok(line) = element(PLACE) else {
        return;
    };
    let folder = chosen_folder(state);
    if let Some(folder) = &folder {
        line.set_text_content(Some(&format!("Goes in your “{folder}” folder.")));
    }
    hidden(PLACE, folder.is_none());
}
