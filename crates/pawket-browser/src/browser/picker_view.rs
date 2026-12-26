//! Draws the format picker: Video / Audio / Photo, a quality dropdown, Sound
//! and "Plays everywhere" switches, audio format and bitrate dropdowns,
//! playlist items, and the size of what Save will produce.
//!
//! Every control is a native radio, checkbox or select, so keyboard and
//! screen-reader behaviour come from the browser. Changes reach the page
//! through one delegated `change` listener on the container.

use super::{
    document, human_bytes,
    say::{say, AS_IT_IS},
    MediaFormat, MediaInfo,
};
use crate::picker::{self, AudioKind, Change, Entry, Mode, Selection};
use wasm_bindgen::{prelude::*, JsCast};
use web_sys::{Document, Element, EventTarget, HtmlElement, HtmlInputElement, HtmlSelectElement};

/// Attribute that keeps an input disabled even when the page stops being
/// busy, for switches with no alternative.
pub(super) const LOCKED: &str = "data-locked";

/// True when every format describes itself, so the picker can be used.
pub(super) fn supports(media: &MediaInfo) -> bool {
    !media.formats.is_empty() && media.formats.iter().all(|f| f.choice.is_some())
}

pub(super) fn entries(media: &MediaInfo) -> Vec<Entry> {
    media
        .formats
        .iter()
        .map(|format| Entry {
            choice: format.choice.clone().unwrap_or_default(),
            item: format.item,
            slow: format.conversion.as_deref() == Some("mp4"),
        })
        .collect()
}

/// The format IDs Save should start, in item order.
pub(super) fn chosen_ids(media: &MediaInfo, selection: &Selection, checked: &[u32]) -> Vec<String> {
    let entries = entries(media);
    let selection = picker::normalize(selection, &entries);
    let items = picker::items(&entries);
    let wanted: Vec<Option<u32>> = if items.is_empty() {
        vec![None]
    } else {
        items
            .into_iter()
            .filter(|item| checked.contains(item))
            .map(Some)
            .collect()
    };
    wanted
        .into_iter()
        .filter_map(|item| picker::pick(&selection, &entries, item))
        .map(|index| media.formats[index].id.clone())
        .collect()
}

/// What the Save button should say, and whether it can be pressed.
pub(super) struct SaveButton {
    pub(super) label: String,
    pub(super) enabled: bool,
    /// The size when it is known, or the whole description of a file that
    /// came with nothing to choose. May be empty.
    pub(super) summary: String,
}

pub(super) fn render(
    container: &Element,
    media: &MediaInfo,
    wanted: &Selection,
    checked: &[u32],
) -> Result<SaveButton, JsValue> {
    let document = document()?;
    let entries = entries(media);
    let selection = picker::normalize(wanted, &entries);
    let focused = focused_control(&document, container);
    container.set_text_content(None);
    container.set_class_name("formats pk");
    container.set_attribute("role", "group")?;
    container.set_attribute("aria-label", "What to save")?;

    let modes = picker::modes(&entries);
    if modes.len() > 1 {
        container.append_child(&*mode_tabs(&document, &modes, selection.mode)?)?;
    }
    let body = div(&document, "pk-body")?;
    match selection.mode {
        Mode::Video => video_controls(&document, &body, &entries, &selection)?,
        Mode::Audio => audio_controls(&document, &body, &entries, &selection)?,
        Mode::Image => {}
    }
    let items = picker::items(&entries);
    let single = picker::pick(&selection, &entries, None).map(|i| &media.formats[i]);
    if let Some(text) = hint(&selection, single) {
        let hint = document.create_element("p")?;
        hint.set_class_name("pk-hint");
        hint.set_text_content(Some(&text));
        body.append_child(&hint)?;
    }
    if body.child_element_count() > 0 {
        container.append_child(&body)?;
    }
    if items.len() > 1 {
        container.append_child(&*item_list(&document, media, &items, checked)?)?;
    }
    let save = if items.len() > 1 {
        let count = items.iter().filter(|i| checked.contains(i)).count();
        SaveButton {
            label: match count {
                0 => "Select something to save".into(),
                1 => "Save 1 file".into(),
                n => format!("Save {n} files"),
            },
            enabled: count > 0,
            summary: String::new(),
        }
    } else {
        let format = single.or_else(|| media.formats.first());
        SaveButton {
            label: "Save".into(),
            enabled: format.is_some(),
            summary: match format {
                Some(format) if container.child_element_count() > 0 => {
                    format.size_bytes.map(human_bytes).unwrap_or_default()
                }
                Some(format) => format_summary(format),
                None => String::new(),
            },
        }
    };
    super::say::translate(container)?;
    restore_focus(container, focused);
    Ok(save)
}

fn div(document: &Document, class: &str) -> Result<Element, JsValue> {
    let element = document.create_element("div")?;
    element.set_class_name(class);
    Ok(element)
}

/// A labelled native radio or checkbox with visible text.
fn control(
    document: &Document,
    class: &str,
    kind: &str,
    name: &str,
    value: &str,
    checked: bool,
) -> Result<(Element, HtmlInputElement), JsValue> {
    let label = document.create_element("label")?;
    label.set_class_name(class);
    let input: HtmlInputElement = document.create_element("input")?.dyn_into()?;
    input.set_type(kind);
    input.set_name(name);
    input.set_value(value);
    input.set_checked(checked);
    label.append_child(&input)?;
    Ok((label, input))
}

fn text(document: &Document, class: &str, value: &str) -> Result<Element, JsValue> {
    let span = document.create_element("span")?;
    span.set_class_name(class);
    span.set_text_content(Some(value));
    Ok(span)
}

fn mode_tabs(document: &Document, modes: &[Mode], current: Mode) -> Result<Element, JsValue> {
    let group = div(document, "pk-modes")?;
    group.set_attribute("role", "radiogroup")?;
    group.set_attribute("aria-label", "Save as")?;
    for mode in modes {
        let (label, _) = control(
            document,
            "pk-mode",
            "radio",
            picker::MODE,
            mode.key(),
            *mode == current,
        )?;
        label.append_child(&*text(document, "pk-mode-text", mode.label())?)?;
        group.append_child(&label)?;
    }
    Ok(group)
}

/// A dropdown for one setting. The title is for screen readers: "4K" and
/// "320 kbps" already say what they are.
fn dropdown(
    document: &Document,
    title: &str,
    name: &str,
    options: &[(String, String, bool)],
) -> Result<Element, JsValue> {
    let field: HtmlSelectElement = document.create_element("select")?.dyn_into()?;
    field.set_class_name("pk-select");
    field.set_name(name);
    field.set_attribute("aria-label", title)?;
    for (value, caption, selected) in options {
        let option = document.create_element("option")?;
        option.set_attribute("value", value)?;
        option.set_text_content(Some(caption));
        if *selected {
            option.set_attribute("selected", "")?;
        }
        field.append_child(&option)?;
    }
    Ok(field.into())
}

/// Read what the person changed from the control that fired the event.
pub(super) fn read_change(target: EventTarget) -> Option<Change> {
    match target.dyn_into::<HtmlSelectElement>() {
        Ok(field) => picker::parse_change(&field.name(), &field.value(), true),
        Err(target) => {
            let input: HtmlInputElement = target.dyn_into().ok()?;
            picker::parse_change(&input.name(), &input.value(), input.checked())
        }
    }
}

fn switch(
    document: &Document,
    name: &str,
    caption: &str,
    on: bool,
    can_change: bool,
) -> Result<Element, JsValue> {
    let (label, input) = control(document, "pk-switch", "checkbox", name, "on", on)?;
    input.set_attribute("role", "switch")?;
    if name == picker::COMPATIBLE && !on {
        label.set_attribute("title", "Some players can’t open this version.")?;
    }
    if !can_change {
        input.set_disabled(true);
        input.set_attribute(LOCKED, "")?;
        let reason = match (name, on) {
            (picker::COMPATIBLE, true) => "This quality already plays everywhere.",
            (picker::SOUND, false) => "This quality has no sound.",
            _ => "No other version at this quality.",
        };
        label.set_attribute("title", reason)?;
    }
    label.append_child(&*text(document, "pk-track", "")?)?;
    label.append_child(&*text(document, "pk-switch-text", caption)?)?;
    Ok(label)
}

fn video_controls(
    document: &Document,
    body: &Element,
    entries: &[Entry],
    selection: &Selection,
) -> Result<(), JsValue> {
    let heights = picker::heights(entries);
    if heights.len() > 1 || heights.first().is_some_and(Option::is_some) {
        let options: Vec<(String, String, bool)> = heights
            .iter()
            .map(|h| {
                (
                    picker::height_value(*h),
                    picker::height_label(*h),
                    *h == selection.height,
                )
            })
            .collect();
        body.append_child(&*dropdown(document, "Quality", picker::HEIGHT, &options)?)?;
    }
    let can_sound = picker::can_change_sound(selection, entries);
    let can_compatible = picker::can_change_compatible(selection, entries);
    if !can_sound && !can_compatible && !selection.compatible {
        return Ok(());
    }
    let switches = div(document, "pk-switches")?;
    switches.append_child(&*switch(
        document,
        picker::SOUND,
        "Sound",
        selection.sound,
        can_sound,
    )?)?;
    if can_compatible || selection.compatible {
        switches.append_child(&*switch(
            document,
            picker::COMPATIBLE,
            "Plays everywhere",
            selection.compatible,
            can_compatible,
        )?)?;
    }
    body.append_child(&switches)?;
    Ok(())
}

fn audio_controls(
    document: &Document,
    body: &Element,
    entries: &[Entry],
    selection: &Selection,
) -> Result<(), JsValue> {
    let kinds = picker::audio_kinds(entries);
    if kinds.len() > 1 {
        let options: Vec<(String, String, bool)> = kinds
            .iter()
            .map(|kind| {
                (
                    kind.key().into(),
                    kind.label().into(),
                    *kind == selection.audio,
                )
            })
            .collect();
        body.append_child(&*dropdown(document, "Format", picker::AUDIO, &options)?)?;
    }
    let rates = picker::bitrates(entries);
    if selection.audio == AudioKind::Mp3 && rates.len() > 1 {
        let options: Vec<(String, String, bool)> = rates
            .iter()
            .map(|kbps| {
                (
                    kbps.to_string(),
                    format!("{kbps} kbps"),
                    Some(*kbps) == selection.kbps,
                )
            })
            .collect();
        body.append_child(&*dropdown(document, "Quality", picker::KBPS, &options)?)?;
    }
    Ok(())
}

/// A short note on what the current choice means, when it helps.
fn hint(selection: &Selection, picked: Option<&MediaFormat>) -> Option<String> {
    let re_encodes = picked.is_some_and(|f| f.conversion.as_deref() == Some("mp4"));
    match selection.mode {
        Mode::Video if selection.compatible && re_encodes => Some("Takes a bit longer.".into()),
        Mode::Audio => match selection.audio {
            AudioKind::Wav | AudioKind::Flac => Some("Much bigger file.".into()),
            AudioKind::Original | AudioKind::Mp3 | AudioKind::Opus => None,
        },
        _ => None,
    }
}

/// "MP4 · 1080p · with sound · 23.4 MB".
fn format_summary(format: &MediaFormat) -> String {
    let extension = format.extension.to_uppercase();
    let mut parts = Vec::new();
    match format.label.as_deref() {
        Some(label) if label.to_uppercase().starts_with(&extension) => {
            parts.push(label.to_string())
        }
        Some(label) => {
            parts.push(extension);
            parts.push(label.to_string());
        }
        None => parts.push(extension),
    }
    if let Some(bytes) = format.size_bytes {
        parts.push(human_bytes(bytes));
    }
    parts.join(" · ")
}

/// The item's name: a playlist entry's title, or "Video 2" / "Photo 3".
fn item_title(media: &MediaInfo, item: u32) -> String {
    let first = media.formats.iter().find(|f| f.item == Some(item));
    let prefix = format!("{item}. ");
    if let Some(title) = first
        .and_then(|f| f.label.as_deref())
        .and_then(|label| label.strip_prefix(&prefix))
    {
        return title.to_string();
    }
    let kind = match first.map(|f| f.kind.as_str()) {
        Some("image") => "Photo",
        Some("audio") => "Audio",
        _ => "Video",
    };
    say(&format!("{kind} {item}"))
}

fn item_list(
    document: &Document,
    media: &MediaInfo,
    items: &[u32],
    checked: &[u32],
) -> Result<Element, JsValue> {
    let list = div(document, "pk-items")?;
    let all = items.iter().all(|item| checked.contains(item));
    let (head, toggle) = control(
        document,
        "pk-items-head",
        "checkbox",
        picker::ALL_ITEMS,
        "on",
        all,
    )?;
    toggle.set_indeterminate(!all && items.iter().any(|item| checked.contains(item)));
    head.append_child(&*text(document, "pk-item-title", "Select all")?)?;
    head.append_child(&*text(
        document,
        "pk-item-count",
        &format!("{} items", items.len()),
    )?)?;
    list.append_child(&head)?;
    let rows = document.create_element("ul")?;
    rows.set_class_name("pk-item-rows");
    for item in items {
        let row = document.create_element("li")?;
        let (label, _) = control(
            document,
            "pk-item",
            "checkbox",
            picker::ITEM,
            &item.to_string(),
            checked.contains(item),
        )?;
        label.append_child(&*text(document, "pk-item-number", &item.to_string())?)?;
        let title = text(document, "pk-item-title", &item_title(media, *item))?;
        title.set_attribute(AS_IT_IS.0, AS_IT_IS.1)?;
        label.append_child(&title)?;
        row.append_child(&label)?;
        rows.append_child(&row)?;
    }
    list.append_child(&rows)?;
    Ok(list)
}

/// The name and value of the focused picker control, so focus survives a
/// re-render (arrow keys keep working). A dropdown is known by name alone,
/// because its value is what just changed.
fn focused_control(document: &Document, container: &Element) -> Option<(String, Option<String>)> {
    let active = document.active_element()?;
    if !container.contains(Some(&active)) {
        return None;
    }
    match active.dyn_into::<HtmlSelectElement>() {
        Ok(field) => Some((field.name(), None)),
        Err(active) => {
            let input: HtmlInputElement = active.dyn_into().ok()?;
            Some((input.name(), Some(input.value())))
        }
    }
}

fn restore_focus(container: &Element, focused: Option<(String, Option<String>)>) {
    let Some((name, value)) = focused else { return };
    let selector = match value {
        Some(value) => format!("input[name=\"{name}\"][value=\"{value}\"]"),
        None => format!("select[name=\"{name}\"]"),
    };
    if let Ok(Some(control)) = container.query_selector(&selector) {
        if let Ok(control) = control.dyn_into::<HtmlElement>() {
            let _ = control.focus();
        }
    }
}
