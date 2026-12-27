mod alerts;
mod arrivals;
mod easy;
mod folders;
mod phone;
mod picker_view;
mod say;
mod steps;

use std::{cell::RefCell, rc::Rc};

use crate::{ask, intake, notice, picker};

use js_sys::{Function, Object, Reflect};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{closure::Closure, prelude::*, JsCast};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    AbortController, Document, Element, Event, HtmlAnchorElement, HtmlButtonElement,
    HtmlInputElement, Request, RequestInit, RequestMode, Response, ScrollIntoViewOptions,
    ScrollLogicalPosition, Url,
};

const CONNECTION_KEY: &str = "pawket.connection.v1";
const DEFAULT_ENGINE: &str = "http://127.0.0.1:3987";
const MIN_ITEMS_FOR_SAVE_ALL: usize = 2;
const MAX_HISTORY_SHOWN: usize = 8;
const JOB_POLL_MS: i32 = 600;
/// A phone shows one save, big, and waits for it.
const PHONE_POLL_MS: i32 = 300;

type Shared = Rc<RefCell<State>>;

#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Web,
    Extension,
    /// The website, opened on a phone through this computer.
    Phone,
}

impl Surface {
    /// Tag sent with background jobs so each surface collects only its own.
    fn client_tag(self) -> &'static str {
        match self {
            Surface::Web => "web",
            Surface::Extension => "extension",
            Surface::Phone => "phone",
        }
    }
}

struct State {
    surface: Surface,
    origin: String,
    connection: Connection,
    connection_revision: u64,
    request_revision: u64,
    busy: bool,
    media: Option<MediaInfo>,
    selected: Option<String>,
    /// The person's picks; kept across links so preferences stick.
    selection: picker::Selection,
    /// Checked items of a multi-item source (playlist entries, post media).
    checked: Vec<u32>,
    format_listeners: Vec<Closure<dyn FnMut(Event)>>,
    history_listeners: Vec<Closure<dyn FnMut(Event)>>,
    /// True while the job list is being refreshed on a timer.
    is_polling: bool,
    /// Ignore an old poll when a newer user action has changed the queue.
    jobs_revision: u64,
    /// Prevent repeated clicks while an action is being acknowledged.
    job_actions: Vec<String>,
    /// Jobs that were queued or running at the last look, for notices.
    watched_jobs: Vec<String>,
    /// Everything started since the queue was last empty, for "12 of 48".
    batch: Vec<String>,
    /// What to say once everything being saved is done; `None` while the
    /// status line is about something else.
    after_saving: Option<String>,
    /// Bring the Downloads list into view the next time it is drawn.
    show_jobs: bool,
    /// The folder a sentence named, where the page has no folder box.
    folder: Option<String>,
    /// The folder whose songs are being added to Apple Music.
    adding_music: Option<String>,
    /// The phone link, as last heard from the engine.
    phone: phone::Link,
    changing_phone: bool,
    steps: steps::Steps,
}

#[derive(Clone, Serialize, Deserialize)]
struct Connection {
    base: String,
    token: String,
}

#[derive(Clone, Deserialize)]
struct MediaInfo {
    source_url: String,
    title: String,
    formats: Vec<MediaFormat>,
    #[serde(default)]
    unsupported: Vec<LeftOut>,
}

/// Something at the link that Pawket didn't take, and why.
#[derive(Clone, Deserialize)]
struct LeftOut {
    kind: String,
    reason: String,
}

#[derive(Clone, Deserialize)]
struct MediaFormat {
    id: String,
    extension: String,
    kind: String,
    size_bytes: Option<u64>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    has_audio: Option<bool>,
    #[serde(default)]
    item: Option<u32>,
    #[serde(default)]
    choice: Option<picker::Choice>,
    #[serde(default)]
    conversion: Option<String>,
}

#[derive(Deserialize)]
struct JobList {
    jobs: Vec<Job>,
}

#[derive(Clone, Deserialize)]
struct Job {
    id: String,
    title: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    client: String,
    status: String,
    bytes_done: u64,
    bytes_total: Option<u64>,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    error: Option<JobFailure>,
    /// What the engine wants said about a finished save.
    #[serde(default)]
    note: Option<String>,
    delivered: bool,
    /// The file is in a folder on this computer and can be opened from here.
    #[serde(default)]
    openable: bool,
    /// The folder inside the Pawket folder it was saved into.
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    cancellable: bool,
    #[serde(default)]
    retryable: Option<bool>,
}

#[derive(Clone, Deserialize)]
struct JobFailure {
    message: String,
}

#[derive(Deserialize)]
struct Claim {
    claimed: bool,
}

impl Job {
    fn is_active(&self) -> bool {
        self.status == "queued" || self.status == "running"
    }

    fn needs_polling(&self) -> bool {
        self.is_active()
            || (self.retryable == Some(false)
                && matches!(self.status.as_str(), "failed" | "cancelled" | "interrupted"))
    }
}

#[derive(Deserialize)]
struct HistoryList {
    entries: Vec<HistoryEntry>,
}

#[derive(Deserialize)]
struct HistoryEntry {
    title: String,
    source_url: String,
    filename: String,
    bytes: u64,
    saved_at: u64,
}

#[derive(Debug)]
struct ApiError {
    message: String,
    pairing: bool,
}

pub fn start(surface: &str, current_url: &str, auto_inspect: bool) -> Result<(), JsValue> {
    let surface = match surface {
        "extension" => Surface::Extension,
        "phone" => Surface::Phone,
        _ => Surface::Web,
    };
    let document = document()?;
    let origin = window()?.location().origin()?;
    let default_base = if surface == Surface::Extension {
        DEFAULT_ENGINE.to_owned()
    } else {
        origin.clone()
    };
    let saved = read_connection().and_then(|mut connection| {
        connection.base = normalize_base(&connection.base, surface, &origin).ok()?;
        valid_token(&connection.token).then_some(connection)
    });
    let mut connection = saved.unwrap_or(Connection {
        base: default_base,
        token: String::new(),
    });

    // A newly started engine has a new session token. Its own page must not
    // silently keep the previous engine session's saved credential.
    if surface == Surface::Web {
        if let Some(meta) = document.query_selector("meta[name='pawket-token']")? {
            if let Some(token) = meta.get_attribute("content").filter(|v| !v.is_empty()) {
                connection = Connection {
                    base: origin.clone(),
                    token,
                };
            }
        }
    }

    if surface == Surface::Phone {
        if let Some(scanned) = phone::scanned(&origin) {
            write_connection(&scanned);
            connection = scanned;
        }
    }

    let state = Rc::new(RefCell::new(State {
        surface,
        origin,
        connection,
        connection_revision: 0,
        request_revision: 0,
        busy: false,
        media: None,
        selected: None,
        selection: picker::Selection::default(),
        checked: Vec::new(),
        format_listeners: Vec::new(),
        history_listeners: Vec::new(),
        is_polling: false,
        jobs_revision: 0,
        job_actions: Vec::new(),
        watched_jobs: Vec::new(),
        batch: Vec::new(),
        after_saving: None,
        show_jobs: false,
        folder: None,
        adding_music: None,
        phone: phone::Link::default(),
        changing_phone: false,
        steps: steps::Steps::default(),
    }));

    input("api-base")?.set_value(&state.borrow().connection.base);
    input("api-token")?.set_value(&state.borrow().connection.token);
    if let Ok(token_field) = input("pairing-token") {
        // Reveal the token only after the user opens the connection panel.
        token_field.set_value("");
    }
    // The extension passes the tab's address; the page gets whatever a
    // share sheet or the desktop app sent, with the link somewhere in it.
    let arrived = match surface {
        Surface::Extension => Some(current_url.to_owned()),
        Surface::Web | Surface::Phone => intake::link_in(current_url),
    }
    .filter(|link| valid_source(link).is_ok());
    // Something was shared, but no web link was in it.
    let shared_nothing =
        surface != Surface::Extension && !current_url.trim().is_empty() && arrived.is_none();
    if let Some(link) = &arrived {
        input("url-input")?.set_value(link);
    }
    arrivals::bind(&state)?;
    alerts::bind()?;
    folders::bind(&state)?;
    easy::bind(&state)?;
    phone::bind(&state)?;

    bind("inspect-form", "submit", {
        let state = state.clone();
        move |event| {
            event.prevent_default();
            let state = state.clone();
            spawn_local(async move { inspect(state).await });
        }
    })?;

    bind("url-input", "input", {
        let state = state.clone();
        move |_| {
            clear_result(&state);
            status("", "idle");
        }
    })?;

    bind("paste-button", "click", {
        let state = state.clone();
        move |_| {
            let state = state.clone();
            spawn_local(async move {
                let Ok(window) = window() else { return };
                match JsFuture::from(window.navigator().clipboard().read_text()).await {
                    Ok(value) => {
                        let text = value.as_string().unwrap_or_default();
                        if arrivals::take_pasted(&state, &text) {
                            return;
                        }
                        if let Ok(field) = input("url-input") {
                            field.set_value(text.trim());
                            clear_result(&state);
                            status("", "idle");
                            let _ = field.focus();
                        }
                    }
                    Err(_) => status(
                        "Your browser blocked the paste. Paste the link into the box yourself.",
                        "error",
                    ),
                }
            });
        }
    })?;

    bind("formats", "change", {
        let state = state.clone();
        move |event| {
            let Some(change) = event.target().and_then(picker_view::read_change) else {
                return;
            };
            let next = {
                let state = state.borrow();
                state.media.as_ref().map(|media| {
                    let entries = picker_view::entries(media);
                    let current = picker::shown(&state.selection, &entries);
                    let all = picker::items(&entries);
                    picker::apply(&current, &state.checked, &all, change)
                })
            };
            let Some((selection, checked)) = next else {
                return;
            };
            {
                let mut state = state.borrow_mut();
                state.selection = selection;
                state.checked = checked;
            }
            if show_media(&state).is_err() {
                status("Couldn’t update the choices. Reload the page.", "error");
            }
        }
    })?;

    bind("save-button", "click", {
        let state = state.clone();
        move |_| {
            let state = state.clone();
            spawn_local(async move { save_file(state).await });
        }
    })?;

    // Optional controls: present on surfaces that offer them.
    if element("save-all-button").is_ok() {
        bind("save-all-button", "click", {
            let state = state.clone();
            move |_| {
                let state = state.clone();
                spawn_local(async move { save_all(state).await });
            }
        })?;
    }
    if element("jobs-list").is_ok() {
        // One delegated listener survives the periodic redraws and serves
        // both the website and the Chrome popup.
        bind("jobs-list", "click", {
            let state = state.clone();
            move |event| {
                let Some(target) = event
                    .target()
                    .and_then(|value| value.dyn_into::<Element>().ok())
                else {
                    return;
                };
                let Ok(Some(button)) = target.closest("button[data-job-action]") else {
                    return;
                };
                let Some(id) = button.get_attribute("data-job-id") else {
                    return;
                };
                let Some(action) = button.get_attribute("data-job-action") else {
                    return;
                };
                if !matches!(action.as_str(), "cancel" | "retry" | "play" | "show")
                    || id.is_empty()
                    || !id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                {
                    return;
                }
                event.prevent_default();
                let state = state.clone();
                spawn_local(async move {
                    if matches!(action.as_str(), "play" | "show") {
                        open_saved(state, &id, &action).await;
                    } else {
                        change_job(state, id, action).await;
                    }
                });
            }
        })?;
    }
    if element("cancel-jobs").is_ok() {
        bind("cancel-jobs", "click", {
            let state = state.clone();
            move |_| {
                let state = state.clone();
                spawn_local(async move { cancel_all(state).await });
            }
        })?;
    }
    if element("clear-jobs").is_ok() {
        bind("clear-jobs", "click", {
            let state = state.clone();
            move |_| {
                let state = state.clone();
                spawn_local(async move {
                    let connection = {
                        let mut current = state.borrow_mut();
                        current.jobs_revision += 1;
                        current.connection.clone()
                    };
                    let body = serde_json::json!({});
                    if let Err(error) =
                        request_json(&connection, "/v1/jobs/clear", Some(body), 8_000).await
                    {
                        show_error(&state, error);
                    }
                    state.borrow_mut().jobs_revision += 1;
                    refresh_jobs(&state).await;
                });
            }
        })?;
    }
    if element("clear-history").is_ok() {
        bind("clear-history", "click", {
            let state = state.clone();
            move |_| {
                let state = state.clone();
                spawn_local(async move { clear_history(state).await });
            }
        })?;
    }

    bind("connection-toggle", "click", {
        let state = state.clone();
        move |_| {
            let is_hidden = element("connection-panel")
                .map(|panel| panel.has_attribute("hidden"))
                .unwrap_or(true);
            show_connection(&state, is_hidden);
            if state.borrow().surface == Surface::Web {
                let label = if is_hidden { "Hide" } else { "Show" };
                set_button_text("connection-toggle", &format!("{label} pairing code"));
            }
            if is_hidden {
                if let Ok(field) = input("pairing-token") {
                    field.set_value(&state.borrow().connection.token);
                }
            }
        }
    })?;

    bind("save-connection", "click", {
        let state = state.clone();
        move |_| {
            let (surface, origin, busy) = {
                let state = state.borrow();
                (state.surface, state.origin.clone(), state.busy)
            };
            if busy {
                status("Hang on, Pawket is busy. Try again in a moment.", "idle");
                return;
            }
            let base = input("api-base")
                .map(|field| field.value())
                .unwrap_or_default();
            let token = input("api-token")
                .map(|field| field.value().trim().to_owned())
                .unwrap_or_default();
            let base = match normalize_base(&base, surface, &origin) {
                Ok(base) => base,
                Err(message) => {
                    status(&message, "error");
                    return;
                }
            };
            if !valid_token(&token) || token.is_empty() {
                status("Paste the pairing code from the Pawket website.", "error");
                return;
            }
            let connection = Connection { base, token };
            let saved = write_connection(&connection);
            {
                let mut state = state.borrow_mut();
                state.connection = connection;
                state.connection_revision = state.connection_revision.wrapping_add(1);
                state.jobs_revision = state.jobs_revision.wrapping_add(1);
            }
            clear_result(&state);
            show_connection(&state, false);
            status(
                if saved {
                    "Saved. Checking the connection…"
                } else {
                    "Connected for now. Your browser couldn’t save it, so pair again next time."
                },
                "idle",
            );
            let state = state.clone();
            spawn_local(async move { check_health(state).await });
        }
    })?;

    if element("copy-token").is_ok() {
        bind("copy-token", "click", {
            let state = state.clone();
            move |_| {
                let token = state.borrow().connection.token.clone();
                spawn_local(async move {
                    if token.is_empty() {
                        status("There’s no pairing code to copy yet.", "error");
                        return;
                    }
                    let Ok(window) = window() else { return };
                    match JsFuture::from(window.navigator().clipboard().write_text(&token)).await {
                        Ok(_) => {
                            // Said on the button too: the status line is far
                            // up the page from here.
                            set_button_text("copy-token", "Copied");
                            status(
                                "Code copied. Paste it into the extension, under Connection.",
                                "success",
                            );
                        }
                        Err(_) => status(
                            "Your browser blocked the copy. Select the code and copy it yourself.",
                            "error",
                        ),
                    }
                });
            }
        })?;
    }

    // Browsers that restore a back/forward page do not need another mount.
    if let Some(body) = document.body() {
        body.set_attribute("data-pawket-ready", "true")?;
    }
    if surface != Surface::Phone && state.borrow().connection.token.is_empty() {
        status(
            "Almost there. Open Connection below and paste your pairing code.",
            "idle",
        );
    }
    // A right-click "Save with Pawket" opens the popup with a link to look up.
    let should_inspect =
        auto_inspect && arrived.is_some() && !state.borrow().connection.token.is_empty();
    spawn_local(async move {
        check_health(state.clone()).await;
        load_history(state.clone()).await;
        folders::load(&state).await;
        // Pick up downloads that kept running while this window was closed.
        watch_jobs(state.clone());
        if shared_nothing {
            status(
                "No link found in what was shared. Paste or drop a link that starts with https://",
                "error",
            );
        }
        if should_inspect {
            inspect(state).await;
        }
    });
    Ok(())
}

async fn inspect(state: Shared) {
    if state.borrow().busy {
        return;
    }
    let asked = input("url-input")
        .ok()
        .and_then(|field| take_ask(&state, &field));
    let source = match &asked {
        Some(asked) => asked.link.clone(),
        None => input("url-input")
            .map(|field| field.value().trim().to_owned())
            .unwrap_or_default(),
    };
    if let Err(message) = valid_source(&source) {
        let Ok(field) = input("url-input") else {
            return;
        };
        if phone::is_phone() {
            steps::refuse(&field);
            return;
        }
        status(&message, "error");
        let _ = field.focus();
        return;
    }
    if state.borrow().connection.token.is_empty() {
        show_connection(&state, true);
        status(
            "Pair with Pawket first. Open Connection and paste your pairing code.",
            "error",
        );
        return;
    }
    clear_result(&state);
    let (connection, revision) = begin_request(&state);
    busy(true, "Looking…");
    status("Looking for files…", "busy");
    steps::looking(&state, true);
    let body = serde_json::json!({ "url": source });
    let result = request_json(&connection, "/v1/inspect", Some(body), 45_000).await;
    if !finish_request(&state, revision) {
        return;
    }
    match result.and_then(|value| {
        serde_json::from_value::<MediaInfo>(value).map_err(|_| ApiError {
            message: "Something went wrong reading that link. Please try again.".to_owned(),
            pairing: false,
        })
    }) {
        Ok(media) if media.formats.is_empty() => {
            let error = ApiError {
                message: "No files found at that link.".to_owned(),
                pairing: false,
            };
            show_error(&state, error);
            refocus("url-input");
        }
        Ok(media) => {
            let formats = media.formats.len();
            let uses_picker = picker_view::supports(&media);
            {
                let mut state = state.borrow_mut();
                state.selected = media.formats.first().map(|format| format.id.clone());
                state.checked = picker::items(&picker_view::entries(&media));
                state.media = Some(media);
            }
            if show_media(&state).is_err() {
                status(
                    "Couldn’t show the files. Reload the page and try again.",
                    "error",
                );
                return;
            }
            set_badge("online", "Ready");
            steps::looking(&state, false);
            // Looking up locks the link box, which drops the keyboard's
            // place. The results are what comes next.
            refocus("media-title");
            if let Some(asked) = asked.filter(|asked| asked.go) {
                if save_asked(&state, asked.kind).await {
                    return;
                }
            }
            if let Some(shortened) = only_part_of_playlist(&state) {
                status(&shortened, "idle");
                return;
            }
            match (uses_picker, formats) {
                (true, _) => status("Ready to save.", "ready"),
                (false, 1) => status("Found 1 file.", "success"),
                (false, n) => status(&format!("Found {n} files. Pick one to save."), "success"),
            }
        }
        Err(error) => {
            show_error(&state, error);
            refocus("url-input");
        }
    }
}

/// Read the box as a sentence: leave just the link in it, fill in the
/// folder, and switch to music or video when the sentence says so.
fn take_ask(state: &Shared, field: &HtmlInputElement) -> Option<ask::Ask> {
    let asked = ask::read(&field.value())?;
    if field.value() != asked.link {
        field.set_value(&asked.link);
    }
    if let Some(kind) = asked.kind {
        let mut state = state.borrow_mut();
        state.selection = kind.applied_to(&state.selection);
    }
    match (input(folders::BOX), &asked.folder) {
        (Ok(folder_box), Some(folder)) => folder_box.set_value(folder),
        (Ok(_), None) => {}
        // Without a folder box to look at, a folder counts only for the
        // sentence that named it.
        (Err(_), folder) => {
            state.borrow_mut().folder = folder.clone().filter(|name| !name.is_empty());
        }
    }
    easy::show_place(state);
    Some(asked)
}

/// Save what a sentence asked for without another press. Returns false when
/// the link has nothing of that kind, so the person picks.
async fn save_asked(state: &Shared, kind: Option<ask::Kind>) -> bool {
    let (has_kind, is_set) = {
        let state = state.borrow();
        let Some(media) = state.media.as_ref() else {
            return false;
        };
        let supports = picker_view::supports(media);
        let entries = picker_view::entries(media);
        let mode = picker::normalize(&state.selection, &entries).mode;
        let has_kind = match kind {
            None => true,
            Some(_) if !supports => false,
            Some(ask::Kind::Audio(_)) => mode == picker::Mode::Audio,
            Some(ask::Kind::Video(_)) => mode == picker::Mode::Video,
        };
        let is_set = !supports && first_format_per_item(media).len() >= MIN_ITEMS_FOR_SAVE_ALL;
        (has_kind, is_set)
    };
    if !has_kind {
        return false;
    }
    if is_set {
        save_all(state.clone()).await;
    } else {
        save_file(state.clone()).await;
    }
    true
}

/// What to say when a playlist is longer than Pawket lists.
fn only_part_of_playlist(state: &Shared) -> Option<String> {
    shortened(state.borrow().media.as_ref()?)
}

fn shortened(media: &MediaInfo) -> Option<String> {
    media
        .unsupported
        .iter()
        .find(|part| part.kind == "playlist")
        .map(|part| part.reason.clone())
}

/// The folder to save into, inside the Pawket folder.
fn chosen_folder(state: &Shared) -> Option<String> {
    // What a phone saves goes to the phone, not into a folder here.
    if state.borrow().surface == Surface::Phone {
        return None;
    }
    match input(folders::BOX) {
        Ok(folder_box) => Some(folder_box.value().trim().to_owned()),
        Err(_) => state.borrow().folder.clone(),
    }
    .filter(|name| !name.is_empty())
}

async fn save_file(state: Shared) {
    if state.borrow().busy {
        return;
    }
    let selection = {
        let state = state.borrow();
        state.media.as_ref().and_then(|media| {
            if picker_view::supports(media) {
                let ids = picker_view::chosen_ids(media, &state.selection, &state.checked);
                return (!ids.is_empty()).then(|| (media.source_url.clone(), ids));
            }
            state.selected.as_ref().and_then(|id| {
                media
                    .formats
                    .iter()
                    .any(|format| &format.id == id)
                    .then(|| (media.source_url.clone(), vec![id.clone()]))
            })
        })
    };
    let Some((source, format_ids)) = selection else {
        status(
            "Find a link’s files first, then pick what to save.",
            "error",
        );
        return;
    };
    start_jobs(state, source, format_ids, "save-button").await;
}

/// "MP3 files", "videos" or just "files": what a set about to be saved is.
fn kind_of_files(state: &Shared, format_ids: &[String]) -> String {
    let state = state.borrow();
    let chosen: Vec<_> = state
        .media
        .iter()
        .flat_map(|media| &media.formats)
        .filter(|format| format_ids.contains(&format.id))
        .collect();
    let Some(first) = chosen.first() else {
        return "files".into();
    };
    let same = |kind: &str| chosen.iter().all(|format| format.kind == kind);
    if same("video") {
        "videos".into()
    } else if same("audio")
        && chosen
            .iter()
            .all(|format| format.extension == first.extension)
    {
        format!("{} files", first.extension.to_uppercase())
    } else {
        "files".into()
    }
}

/// Ask the engine to download each format in the background, then follow
/// their progress. The engine keeps going if this window closes. `button` is
/// the one that asked, which counts along and keeps the keyboard's place.
async fn start_jobs(state: Shared, source: String, format_ids: Vec<String>, button: &'static str) {
    state.borrow_mut().jobs_revision += 1;
    let surface = state.borrow().surface;
    let folder = chosen_folder(&state);
    let (connection, revision) = begin_request(&state);
    busy(true, "Find");
    status("Starting…", "busy");
    let mut started = 0usize;
    let mut failure: Option<ApiError> = None;
    let mut saved_into = None;
    let mut ids = Vec::new();
    for format_id in &format_ids {
        if format_ids.len() > 1 {
            // On the button, so screen readers don't hear every number.
            let label = format!("Adding {} of {}…", started + 1, format_ids.len());
            set_button_text(button, &label);
        }
        let mut body = serde_json::json!({
            "url": source,
            "format_id": format_id,
            "client": surface.client_tag(),
            "save_to_folder": surface == Surface::Web || folder.is_some(),
        });
        if let Some(folder) = &folder {
            body["folder"] = folder.as_str().into();
        }
        match request_json(&connection, "/v1/jobs", Some(body), 60_000).await {
            Ok(value) => {
                started += 1;
                // Followed from the start, so a save that ends before the
                // first look at the queue is still news.
                if let Some(id) = value.get("id").and_then(|id| id.as_str()) {
                    let mut state = state.borrow_mut();
                    state.watched_jobs.push(id.to_owned());
                    state.batch.push(id.to_owned());
                    ids.push(id.to_owned());
                    saved_into = saved_into.or_else(|| folder_of(&value, id));
                }
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    if !finish_request(&state, revision) {
        return;
    }
    state.borrow_mut().jobs_revision += 1;
    steps::began(&state, ids);
    match failure {
        Some(error) if started == 0 || surface == Surface::Phone => show_error(&state, error),
        Some(error) => status(
            &format!(
                "Started {started} of {} downloads. Then this happened: {}",
                format_ids.len(),
                error.message
            ),
            "error",
        ),
        None => {
            let files = match started {
                1 => String::new(),
                n => format!(" {n} {}", kind_of_files(&state, &format_ids)),
            };
            let place = saved_into
                .map(|folder| format!(" to “{folder}”"))
                .unwrap_or_default();
            let mut message = if surface == Surface::Phone {
                format!("Saving{files}. Keep this page open.")
            } else {
                format!("Saving{files}{place}. You can close this window.")
            };
            let shortened = only_part_of_playlist(&state).unwrap_or_default();
            if !shortened.is_empty() {
                message = format!("{message} {shortened}");
            }
            status(&message, "success");
            let mut state = state.borrow_mut();
            state.after_saving = Some(shortened);
            state.show_jobs = true;
        }
    }
    // Restore the Save button's label and any switches that stay locked.
    let _ = show_media(&state);
    refocus(button);
    watch_jobs(state);
}

/// The folder's name as the engine wrote it, from its answer to a new job.
fn folder_of(answer: &serde_json::Value, id: &str) -> Option<String> {
    answer
        .get("jobs")?
        .as_array()?
        .iter()
        .find(|job| job.get("id").and_then(|value| value.as_str()) == Some(id))?
        .get("folder")?
        .as_str()
        .map(str::to_owned)
}

/// Take "Saving…" down once nothing is being saved: the list says the rest.
fn finish_saving_note(state: &Shared) {
    let note = {
        let mut state = state.borrow_mut();
        if !state.watched_jobs.is_empty() {
            return;
        }
        state.after_saving.take()
    };
    let is_saving = element("status")
        .ok()
        .and_then(|line| line.text_content())
        .is_some_and(|text| text.starts_with("Saving"));
    if let Some(note) = note.filter(|_| is_saving) {
        status(&note, if note.is_empty() { "idle" } else { "success" });
    }
}

/// Scroll just far enough to see the Downloads list, if at all.
fn bring_jobs_into_view() {
    if let Ok(jobs) = element("jobs") {
        let options = ScrollIntoViewOptions::new();
        options.set_block(ScrollLogicalPosition::Nearest);
        jobs.scroll_into_view_with_scroll_into_view_options(&options);
    }
}

/// Put the keyboard back on `id` when locking a control dropped it. Someone
/// who moved on by themselves stays where they are.
fn refocus(id: &str) {
    let is_lost = document()
        .ok()
        .and_then(|document| document.active_element())
        .is_none_or(|active| {
            active.tag_name().eq_ignore_ascii_case("body")
                || ["url-input", "inspect-button", "paste-button"].contains(&active.id().as_str())
        });
    if !is_lost {
        return;
    }
    if let Some(target) = element(id)
        .ok()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = target.focus();
    }
}

/// Stop everything that is waiting or running, last in line first so that
/// nothing new starts meanwhile.
async fn cancel_all(state: Shared) {
    let (connection, ids) = {
        let mut current = state.borrow_mut();
        current.jobs_revision += 1;
        (current.connection.clone(), current.watched_jobs.clone())
    };
    if ids.is_empty() {
        return;
    }
    if let Ok(button) = element("cancel-jobs") {
        let _ = button.set_attribute("disabled", "");
    }
    status("Stopping…", "busy");
    let mut stopped = 0usize;
    for id in &ids {
        let path = format!("/v1/jobs/{id}/cancel");
        // One that finished meanwhile can't be stopped, which is fine.
        if request_json(&connection, &path, Some(serde_json::json!({})), 15_000)
            .await
            .is_ok()
        {
            stopped += 1;
        }
    }
    state.borrow_mut().jobs_revision += 1;
    if let Ok(button) = element("cancel-jobs") {
        let _ = button.remove_attribute("disabled");
    }
    refresh_jobs(&state).await;
    match stopped {
        0 => status("Nothing was left to stop.", "idle"),
        1 => status("Download cancelled.", "idle"),
        n => status(&format!("{n} downloads cancelled."), "idle"),
    }
    refocus("url-input");
    watch_jobs(state);
}

/// Draw the picker (or the plain list for engines without choices) and
/// match the Save buttons to it.
fn show_media(state: &Shared) -> Result<(), JsValue> {
    let (media, selection, checked, is_busy) = {
        let state = state.borrow();
        (
            state.media.clone(),
            state.selection.clone(),
            state.checked.clone(),
            state.busy,
        )
    };
    let Some(media) = media else {
        return Ok(());
    };
    easy::show(Some(&media), &checked, is_busy);
    easy::show_place(state);
    if !picker_view::supports(&media) {
        hidden("save-summary", true);
        // The plain list is all there is to choose from.
        if let Ok(choices) = element("more-choices") {
            choices.set_attribute("open", "")?;
        }
        render_formats(state, &media)?;
        return say::translate(&element("formats")?);
    }
    element("media-title")?.set_text_content(Some(&media.title));
    let save = picker_view::render(&element("formats")?, &media, &selection, &checked)?;
    hidden("results", false);
    hidden("save-button", false);
    hidden("save-all-button", true);
    set_button_text("save-button", &save.label);
    if let Ok(summary) = element("save-summary") {
        summary.set_text_content(Some(&save.summary));
    }
    hidden("save-summary", save.summary.is_empty());
    if let Ok(button) = element("save-button")
        .and_then(|element| element.dyn_into::<HtmlButtonElement>().map_err(Into::into))
    {
        button.set_disabled(!save.enabled || is_busy);
    }
    Ok(())
}

fn render_formats(state: &Shared, media: &MediaInfo) -> Result<(), JsValue> {
    let document = document()?;
    element("media-title")?.set_text_content(Some(&media.title));
    let container = element("formats")?;
    container.set_text_content(None);
    container.set_class_name("formats");
    container.set_attribute("role", "radiogroup")?;
    state.borrow_mut().format_listeners.clear();
    for (index, format) in media.formats.iter().enumerate() {
        let label = document.create_element("label")?;
        label.set_class_name("format-option");
        let radio: HtmlInputElement = document.create_element("input")?.dyn_into()?;
        radio.set_type("radio");
        radio.set_name("pawket-format");
        radio.set_value(&format.id);
        radio.set_checked(index == 0);
        radio.set_class_name("format-radio");

        let details = document.create_element("span")?;
        details.set_class_name("format-info");
        let name = document.create_element("strong")?;
        name.set_class_name("format-name");
        let kind = match format.kind.as_str() {
            "audio" => "audio",
            "image" => "image",
            "video" => "video",
            _ => "file",
        };
        let heading = format
            .label
            .clone()
            .unwrap_or_else(|| format!("{} {kind}", format.extension.to_uppercase()));
        name.set_text_content(Some(&heading));
        let meta = document.create_element("span")?;
        meta.set_class_name("format-meta");
        let size = format
            .size_bytes
            .map(human_bytes)
            .unwrap_or_else(|| "Original quality".to_owned());
        let file_type = format!("{} {kind}", format.extension.to_uppercase());
        let mut description = match (format.label.is_some(), format.size_bytes) {
            // A labelled file still says what kind of file it is.
            (true, Some(bytes)) => format!("{file_type} · {}", human_bytes(bytes)),
            (true, None) => file_type,
            (false, _) => size,
        };
        if format.has_audio == Some(false) && !heading.contains("no sound") {
            description.push_str(" · No sound");
        }
        meta.set_text_content(Some(&description));
        details.append_child(&name)?;
        details.append_child(&meta)?;

        let listener = Closure::<dyn FnMut(Event)>::new({
            let state = state.clone();
            let id = format.id.clone();
            move |_| {
                if state.borrow().busy {
                    return;
                }
                state.borrow_mut().selected = Some(id.clone());
                hidden("save-button", false);
                status("Ready to save.", "idle");
            }
        });
        radio.add_event_listener_with_callback("change", listener.as_ref().unchecked_ref())?;
        state.borrow_mut().format_listeners.push(listener);
        label.append_child(&radio)?;
        label.append_child(&details)?;
        container.append_child(&label)?;
    }
    hidden("results", false);
    hidden("save-button", false);
    set_button_text("save-button", "Save");
    let items = first_format_per_item(media).len();
    if items >= MIN_ITEMS_FOR_SAVE_ALL {
        set_button_text("save-all-button", &format!("Save all {items} files"));
    }
    hidden("save-all-button", items < MIN_ITEMS_FOR_SAVE_ALL);
    Ok(())
}

/// The best (first-listed) format of each media item in a multi-item post.
/// Formats without an item number are alternatives of one file, not a set.
fn first_format_per_item(media: &MediaInfo) -> Vec<String> {
    let mut seen: Vec<u32> = Vec::new();
    let mut ids = Vec::new();
    for format in &media.formats {
        let Some(item) = format.item else { continue };
        if !seen.contains(&item) {
            seen.push(item);
            ids.push(format.id.clone());
        }
    }
    ids
}

/// Download the best quality of every media item in the inspected post.
async fn save_all(state: Shared) {
    if state.borrow().busy {
        return;
    }
    let plan = {
        let state = state.borrow();
        state
            .media
            .as_ref()
            .map(|media| (media.source_url.clone(), first_format_per_item(media)))
    };
    let Some((source, format_ids)) = plan.filter(|(_, ids)| ids.len() >= MIN_ITEMS_FOR_SAVE_ALL)
    else {
        status("Find a post with more than one file first.", "error");
        return;
    };
    start_jobs(state, source, format_ids, "save-all-button").await;
}

/// Play a saved file, or show it in its folder, on this computer.
async fn open_saved(state: Shared, id: &str, action: &str) {
    let connection = state.borrow().connection.clone();
    let path = format!("/v1/jobs/{id}/{action}");
    if let Err(error) = request_json(&connection, &path, Some(serde_json::json!({})), 35_000).await
    {
        show_error(&state, error);
    }
}

/// Cancel or retry the engine job, not merely the browser's progress display.
async fn change_job(state: Shared, id: String, action: String) {
    let (connection, revision) = {
        let mut current = state.borrow_mut();
        if current.job_actions.contains(&id) {
            return;
        }
        current.job_actions.push(id.clone());
        current.jobs_revision += 1;
        (current.connection.clone(), current.connection_revision)
    };
    if let Ok(list) = element("jobs-list") {
        if let Ok(buttons) = list.query_selector_all("button[data-job-action]") {
            for index in 0..buttons.length() {
                if let Some(button) = buttons
                    .item(index)
                    .and_then(|node| node.dyn_into::<HtmlButtonElement>().ok())
                {
                    if button.get_attribute("data-job-id").as_deref() == Some(id.as_str()) {
                        button.set_disabled(true);
                        button.set_text_content(Some(if action == "cancel" {
                            "Stopping…"
                        } else {
                            "Retrying…"
                        }));
                    }
                }
            }
        }
    }
    let path = format!("/v1/jobs/{id}/{action}");
    let result = request_json(&connection, &path, Some(serde_json::json!({})), 15_000).await;
    {
        let mut current = state.borrow_mut();
        current.job_actions.retain(|pending| pending != &id);
        current.jobs_revision += 1;
        if current.connection_revision != revision {
            return;
        }
    }
    match result {
        Ok(value) => {
            let status_code = value
                .get("jobs")
                .and_then(|jobs| jobs.as_array())
                .and_then(|jobs| {
                    jobs.iter().find(|job| {
                        job.get("id").and_then(|value| value.as_str()) == Some(id.as_str())
                    })
                })
                .and_then(|job| job.get("status"))
                .and_then(|value| value.as_str());
            if action == "cancel" && status_code == Some("cancelled") {
                status("Download cancelled.", "idle");
            } else if action == "retry" {
                status(
                    "Retrying from the beginning. Checking the selected format again.",
                    "busy",
                );
            }
        }
        Err(error) => show_error(&state, error),
    }
    refresh_jobs(&state).await;
    watch_jobs(state);
}

/// Refresh the job list on a timer until nothing is downloading. Safe to
/// call repeatedly: only one watcher runs at a time.
fn watch_jobs(state: Shared) {
    if element("jobs-list").is_err() || state.borrow().is_polling {
        return;
    }
    if state.borrow().connection.token.is_empty() {
        return;
    }
    state.borrow_mut().is_polling = true;
    let pause = match state.borrow().surface {
        Surface::Phone => PHONE_POLL_MS,
        _ => JOB_POLL_MS,
    };
    spawn_local(async move {
        loop {
            let has_active = refresh_jobs(&state).await;
            if !has_active && state.borrow().job_actions.is_empty() {
                break;
            }
            sleep_ms(pause).await;
        }
        state.borrow_mut().is_polling = false;
    });
}

/// Fetch this surface's jobs, draw them, and collect any finished file.
/// Returns true while something is still queued or downloading.
async fn refresh_jobs(state: &Shared) -> bool {
    let (connection, surface, revision) = {
        let state = state.borrow();
        (state.connection.clone(), state.surface, state.jobs_revision)
    };
    let response = request_json(&connection, "/v1/jobs", None, 8_000).await;
    if state.borrow().jobs_revision != revision {
        return true;
    }
    let jobs = match response {
        Ok(value) => match serde_json::from_value::<JobList>(value) {
            Ok(list) => list.jobs,
            Err(_) => {
                status(
                    "Couldn’t read the download queue. Reload this page to reconnect.",
                    "error",
                );
                return false;
            }
        },
        Err(error) if surface == Surface::Phone => return steps::lost(state, error).await,
        Err(error) => {
            show_error(state, error);
            return false;
        }
    };
    let mine: Vec<Job> = jobs
        .into_iter()
        .filter(|job| job.client == surface.client_tag())
        .collect();
    let has_finished = alerts::after_refresh(state, &mine);
    finish_saving_note(state);
    let mut collected = false;
    for job in mine
        .iter()
        // A phone asks before it takes a file, so there the person presses.
        .filter(|job| surface != Surface::Phone && job.status == "done" && !job.delivered)
    {
        collected |= collect_file(&connection, surface, job).await;
    }
    if state.borrow().jobs_revision != revision {
        return true;
    }
    // A terminal row can still be cleaning up its previous attempt. Keep
    // watching until Retry becomes available, including in a reopened popup.
    // None identifies an older engine that does not expose action flags.
    let needs_polling = mine.iter().any(Job::needs_polling);
    if surface == Surface::Phone {
        steps::heard(state, mine);
        return needs_polling;
    }
    let pending = state.borrow().job_actions.clone();
    if render_jobs(&connection, &mine, &pending).is_err() {
        hidden("jobs", true);
    }
    if std::mem::take(&mut state.borrow_mut().show_jobs) {
        bring_jobs_into_view();
    }
    if collected || has_finished {
        load_history(state.clone()).await;
        folders::load(state).await;
    }
    needs_polling
}

/// Hand a finished file to the browser, once. The engine lets only the
/// first caller claim it, so two open windows do not both download it.
async fn collect_file(connection: &Connection, surface: Surface, job: &Job) -> bool {
    let (Some(url), Some(filename)) = (job.url.as_deref(), job.filename.as_deref()) else {
        return false;
    };
    let Ok(url) = file_url(url, &connection.base) else {
        return false;
    };
    let claim_path = format!("/v1/jobs/{}/delivered", job.id);
    let body = serde_json::json!({});
    let is_ours = request_json(connection, &claim_path, Some(body), 8_000)
        .await
        .ok()
        .and_then(|value| serde_json::from_value::<Claim>(value).ok())
        .is_some_and(|claim| claim.claimed);
    if !is_ours {
        return false;
    }
    if surface == Surface::Extension {
        chrome_download(&url, filename, false).await.is_ok()
    } else {
        page_download(&url, filename).is_ok()
    }
}

/// Everything about the list except how far each download is. While this
/// stays the same the rows stay too, so a screen reader or a mouse on them
/// isn't thrown off by every update.
fn jobs_shape(jobs: &[Job], rows: &[usize], waiting: usize, pending: &[String]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|&index| {
            let job = &jobs[index];
            format!(
                "{} {} {} {} {:?} {} {}",
                job.id,
                job.status,
                job.openable,
                job.cancellable,
                job.retryable,
                job.url.is_some(),
                pending.contains(&job.id)
            )
        })
        .collect();
    format!("{waiting}|{}", rows.join("|"))
}

fn show_job_progress(row: &Element, job: &Job) -> Result<(), JsValue> {
    if let Some(bar) = row.query_selector("progress")? {
        // Without a value the bar shows as "working, size unknown".
        if let Some(total) = job
            .bytes_total
            .filter(|total| *total > 0 && job.status == "running")
        {
            bar.set_attribute("max", &total.to_string())?;
            bar.set_attribute("value", &job.bytes_done.min(total).to_string())?;
        }
    }
    if let Some(detail) = row.query_selector("span")? {
        let text = job_detail(job);
        if detail.text_content().as_deref() != Some(text.as_str()) {
            detail.set_text_content(Some(&text));
        }
    }
    Ok(())
}

fn render_jobs(connection: &Connection, jobs: &[Job], pending: &[String]) -> Result<(), JsValue> {
    const SHAPE: &str = "data-shape";
    let document = document()?;
    let list = element("jobs-list")?;
    let statuses: Vec<&str> = jobs.iter().map(|job| job.status.as_str()).collect();
    let (rows, waiting) = notice::arrange(&statuses);
    let shape = jobs_shape(jobs, &rows, waiting, pending);
    if list.get_attribute(SHAPE).as_deref() == Some(shape.as_str()) {
        let drawn = list.children();
        for (position, &index) in rows.iter().enumerate() {
            if let Some(row) = drawn.item(position as u32) {
                show_job_progress(&row, &jobs[index])?;
            }
        }
        return Ok(());
    }
    let scroll_top = list.scroll_top();
    let focused = document.active_element().and_then(|element| {
        Some((
            element.get_attribute("data-job-id")?,
            element.get_attribute("data-job-action")?,
        ))
    });
    let mut restore_focus: Option<HtmlButtonElement> = None;
    list.set_text_content(None);
    for job in rows.iter().map(|&index| &jobs[index]) {
        let row = document.create_element("li")?;
        row.set_class_name("job");
        row.set_attribute("data-status", &job.status)?;
        let title = document.create_element("strong")?;
        let heading = match job.label.as_deref() {
            Some(label) => format!("{} · {label}", job.title),
            None => job.title.clone(),
        };
        title.set_text_content(Some(&heading));
        row.append_child(&title)?;
        if job.is_active() {
            let bar = document.create_element("progress")?;
            bar.set_attribute("aria-label", &format!("Download progress for {heading}"))?;
            row.append_child(&bar)?;
        }
        row.append_child(&*document.create_element("span")?)?;
        show_job_progress(&row, job)?;
        let actions = document.create_element("div")?;
        actions.set_class_name("job-actions");
        for (action, label) in job_actions(job) {
            let button: HtmlButtonElement = document.create_element("button")?.dyn_into()?;
            button.set_type("button");
            button.set_class_name("job-action");
            button.set_attribute("data-job-id", &job.id)?;
            button.set_attribute("data-job-action", action)?;
            button.set_attribute("aria-label", &format!("{label}: {heading}"))?;
            let waiting = pending.contains(&job.id);
            button.set_disabled(waiting);
            button.set_text_content(Some(if waiting { "Please wait…" } else { label }));
            actions.append_child(&button)?;
            if focused
                .as_ref()
                .is_some_and(|(id, previous)| id == &job.id && previous == action)
                && !waiting
            {
                restore_focus = Some(button);
            }
        }
        if let (Some(url), Some(filename)) = (job.url.as_deref(), job.filename.as_deref()) {
            if let Ok(href) = file_url(url, &connection.base) {
                let again: HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
                again.set_href(&href);
                again.set_download(filename);
                again.set_text_content(Some("Download again"));
                again.set_attribute("rel", "noopener noreferrer")?;
                actions.append_child(&again)?;
            }
        }
        row.append_child(&actions)?;
        list.append_child(&row)?;
    }
    if waiting > 0 {
        let more = document.create_element("li")?;
        more.set_class_name("job job-more");
        let text = document.create_element("span")?;
        text.set_text_content(Some(&format!("{waiting} more waiting")));
        more.append_child(&text)?;
        list.append_child(&more)?;
    }
    list.set_attribute(SHAPE, &shape)?;
    hidden("jobs", jobs.is_empty());
    if let Some(button) = restore_focus {
        let _ = button.focus();
    } else if focused.is_some() {
        // Its button is gone, because that download finished.
        refocus("jobs-list");
    }
    // Redrawing or restoring focus must not pull users away from lower rows
    // while they are choosing a queued download to cancel or retry.
    list.set_scroll_top(scroll_top);
    Ok(())
}

/// The buttons a row has, as (what the engine calls it, what it says).
fn job_actions(job: &Job) -> Vec<(&'static str, &'static str)> {
    if job.is_active() {
        return if job.cancellable {
            vec![("cancel", "Cancel")]
        } else {
            Vec::new()
        };
    }
    if job.status == "done" {
        return if job.openable {
            let is_picture = job
                .filename
                .as_deref()
                .and_then(|name| name.rsplit_once('.'))
                .is_some_and(|(_, kind)| PICTURES.contains(&kind.to_ascii_lowercase().as_str()));
            vec![
                ("play", if is_picture { "Open" } else { "Play" }),
                ("show", "Show me"),
            ]
        } else {
            Vec::new()
        };
    }
    if job.retryable == Some(true) {
        vec![("retry", "Retry")]
    } else {
        Vec::new()
    }
}

const PICTURES: [&str; 9] = [
    "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "bmp", "tiff",
];

/// One line describing where a job stands, and the engine's note about it.
fn job_detail(job: &Job) -> String {
    let status = job_status(job);
    match job.note.as_deref().filter(|_| job.status == "done") {
        Some(note) => format!("{status} · {note}"),
        None => status,
    }
}

fn job_status(job: &Job) -> String {
    match job.status.as_str() {
        "queued" => "Waiting its turn".to_owned(),
        // Sites like YouTube take a few seconds before the first byte arrives.
        "running" if job.bytes_done == 0 => "Getting ready…".to_owned(),
        "running" => match job.bytes_total.filter(|total| *total > 0) {
            Some(total) => format!(
                "{}% · {} of {}",
                job.bytes_done.min(total) * 100 / total,
                human_bytes(job.bytes_done),
                human_bytes(total)
            ),
            None => format!("{} so far", human_bytes(job.bytes_done)),
        },
        "done" if job.delivered && job.url.is_none() => format!(
            "Saved to {} · {}",
            job.folder.as_deref().unwrap_or("Pawket"),
            job.filename.as_deref().unwrap_or("File")
        ),
        "done" => format!("Saved · {}", human_bytes(job.bytes_done)),
        "cancelled" => "Cancelled".to_owned(),
        "interrupted" => job
            .error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_else(|| "Interrupted when Pawket stopped. Retry to download again.".into()),
        _ => job
            .error
            .as_ref()
            .map(|error| error.message.clone())
            .unwrap_or_else(|| "That download didn’t work. Please try again.".to_owned()),
    }
}

async fn sleep_ms(milliseconds: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Ok(window) = window() {
            let _ = window
                .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, milliseconds);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Start a normal browser download of a prepared file from the web page.
fn page_download(url: &str, filename: &str) -> Result<(), JsValue> {
    let document = document()?;
    let anchor: HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    anchor.set_href(url);
    anchor.set_download(filename);
    anchor.set_attribute("rel", "noopener noreferrer")?;
    let body = document
        .body()
        .ok_or_else(|| JsValue::from_str("Pawket needs a page body"))?;
    body.append_child(&anchor)?;
    anchor.click();
    anchor.remove();
    Ok(())
}

/// Fetch and show recent downloads. Surfaces without a history list skip it.
async fn load_history(state: Shared) {
    // What this computer saved is not the phone's business.
    if element("history-list").is_err() || state.borrow().surface == Surface::Phone {
        return;
    }
    let connection = state.borrow().connection.clone();
    if connection.token.is_empty() {
        return;
    }
    let entries = request_json(&connection, "/v1/history", None, 8_000)
        .await
        .ok()
        .and_then(|value| serde_json::from_value::<HistoryList>(value).ok())
        .map(|list| list.entries)
        .unwrap_or_default();
    // History is a convenience: a failed render leaves the section hidden.
    if render_history(&state, &entries).is_err() {
        hidden("history", true);
    }
}

fn render_history(state: &Shared, entries: &[HistoryEntry]) -> Result<(), JsValue> {
    let document = document()?;
    let list = element("history-list")?;
    list.set_text_content(None);
    state.borrow_mut().history_listeners.clear();
    for entry in entries.iter().take(MAX_HISTORY_SHOWN) {
        let row = document.create_element("li")?;
        let button: HtmlButtonElement = document.create_element("button")?.dyn_into()?;
        button.set_type("button");
        button.set_class_name("history-item");
        let title = document.create_element("strong")?;
        title.set_text_content(Some(&entry.title));
        let meta = document.create_element("span")?;
        meta.set_text_content(Some(&format!(
            "{} · {}",
            human_bytes(entry.bytes),
            saved_date(entry.saved_at)
        )));
        button.set_title(&entry.filename);
        button.append_child(&title)?;
        button.append_child(&meta)?;
        let listener = Closure::<dyn FnMut(Event)>::new({
            let state = state.clone();
            let source = entry.source_url.clone();
            move |_| {
                if state.borrow().busy {
                    return;
                }
                let Ok(field) = input("url-input") else {
                    return;
                };
                field.set_value(&source);
                clear_result(&state);
                field.scroll_into_view();
                let state = state.clone();
                spawn_local(async move { inspect(state).await });
            }
        });
        button.add_event_listener_with_callback("click", listener.as_ref().unchecked_ref())?;
        state.borrow_mut().history_listeners.push(listener);
        row.append_child(&button)?;
        list.append_child(&row)?;
    }
    hidden("history", entries.is_empty());
    Ok(())
}

async fn clear_history(state: Shared) {
    let connection = state.borrow().connection.clone();
    let body = serde_json::json!({});
    match request_json(&connection, "/v1/history/clear", Some(body), 8_000).await {
        Ok(_) => load_history(state).await,
        Err(error) => status(&error.message, "error"),
    }
}

/// A short local date such as "Nov 10" for a Unix timestamp in seconds.
fn saved_date(seconds: u64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(seconds as f64 * 1000.0));
    let options = Object::new();
    let _ = Reflect::set(&options, &"month".into(), &"short".into());
    let _ = Reflect::set(&options, &"day".into(), &"numeric".into());
    date.to_locale_date_string("en-US", &options).into()
}

async fn check_health(state: Shared) {
    let (connection, revision) = {
        let state = state.borrow();
        (state.connection.clone(), state.connection_revision)
    };
    set_badge("checking", "Checking…");
    let result = request_json(&connection, "/health", None, 8_000).await;
    if state.borrow().connection_revision != revision {
        return;
    }
    match result {
        Ok(value) if value.get("status").and_then(|value| value.as_str()) == Some("ok") => {
            if connection.token.is_empty() {
                set_badge("pairing", "Not paired");
            } else {
                // Health proves reachability; only authenticated API calls prove pairing.
                set_badge("online", "Ready");
            }
        }
        _ => {
            set_badge("offline", "Not running");
            if !state.borrow().busy && state.borrow().media.is_none() && !phone::is_phone() {
                status("Pawket isn’t running. Start it, then try again.", "error");
            }
        }
    }
}

async fn request_json(
    connection: &Connection,
    path: &str,
    body: Option<serde_json::Value>,
    timeout_ms: i32,
) -> Result<serde_json::Value, ApiError> {
    let controller = AbortController::new().map_err(|_| network_error())?;
    let options = RequestInit::new();
    options.set_method(if body.is_some() { "POST" } else { "GET" });
    options.set_mode(RequestMode::Cors);
    options.set_signal(Some(&controller.signal()));
    if let Some(body) = body {
        options.set_body(&JsValue::from_str(&body.to_string()));
    }
    let request = Request::new_with_str_and_init(&format!("{}{path}", connection.base), &options)
        .map_err(|_| network_error())?;
    request
        .headers()
        .set("Accept", "application/json")
        .map_err(|_| network_error())?;
    let is_post = options.get_method().as_deref() == Some("POST");
    if is_post {
        request
            .headers()
            .set("Content-Type", "application/json")
            .map_err(|_| network_error())?;
    }
    // Plain GETs such as /health stay header-free; history needs pairing.
    if is_post
        || [
            "/v1/history",
            "/v1/jobs",
            "/v1/folders",
            "/v1/phone",
            "/v1/always",
        ]
        .iter()
        .any(|private| path.starts_with(private))
    {
        request
            .headers()
            .set("X-Pawket-Token", &connection.token)
            .map_err(|_| ApiError {
                message:
                    "That pairing code doesn’t look right. Copy it again from the Pawket website."
                        .to_owned(),
                pairing: true,
            })?;
    }
    let timeout = Closure::<dyn FnMut()>::new({
        let controller = controller.clone();
        move || controller.abort()
    });
    let window = window().map_err(|_| network_error())?;
    let timer = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            timeout.as_ref().unchecked_ref(),
            timeout_ms,
        )
        .map_err(|_| network_error())?;
    let result = async {
        let response: Response = JsFuture::from(window.fetch_with_request(&request))
            .await
            .map_err(|_| network_error())?
            .dyn_into()
            .map_err(|_| network_error())?;
        let status_code = response.status();
        let ok = response.ok();
        let text = JsFuture::from(response.text().map_err(|_| network_error())?)
            .await
            .map_err(|_| network_error())?
            .as_string()
            .unwrap_or_default();
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| ApiError {
            message: "Pawket sent back something unexpected. Check the address under Connection."
                .to_owned(),
            pairing: false,
        })?;
        if !ok {
            let pairing = status_code == 401 || status_code == 403;
            let message = value
                .pointer("/error/message")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if pairing {
                        "That pairing code is out of date. Copy the new one from the Pawket website."
                            .to_owned()
                    } else {
                        format!("Something went wrong (error {status_code}). Please try again.")
                    }
                });
            return Err(ApiError { message, pairing });
        }
        Ok(value)
    }
    .await;
    window.clear_timeout_with_handle(timer);
    if controller.signal().aborted() {
        return Err(ApiError {
            message: "Pawket took too long to answer. Check it’s running, then try again."
                .to_owned(),
            pairing: false,
        });
    }
    result
}

/// Platform binding only: Chrome handles the actual browser download lifecycle.
async fn chrome_download(url: &str, filename: &str, ask_where: bool) -> Result<(), JsValue> {
    let chrome = Reflect::get(&js_sys::global(), &JsValue::from_str("chrome"))?;
    let downloads = Reflect::get(&chrome, &JsValue::from_str("downloads"))?;
    let download: Function =
        Reflect::get(&downloads, &JsValue::from_str("download"))?.dyn_into()?;
    let options = Object::new();
    Reflect::set(&options, &JsValue::from_str("url"), &JsValue::from_str(url))?;
    // The engine sanitizes filenames; avoid path components in the Chrome API too.
    let filename = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("pawket-download");
    Reflect::set(
        &options,
        &JsValue::from_str("filename"),
        &JsValue::from_str(filename),
    )?;
    Reflect::set(
        &options,
        &JsValue::from_str("saveAs"),
        &JsValue::from_bool(ask_where),
    )?;
    let promise = js_sys::Promise::resolve(&download.call1(&downloads, &options)?);
    JsFuture::from(promise).await?;
    Ok(())
}

fn normalize_base(value: &str, surface: Surface, origin: &str) -> Result<String, String> {
    let url = Url::new(value.trim())
        .map_err(|_| "Enter the full Pawket address, like http://127.0.0.1:3987.".to_owned())?;
    if !url.username().is_empty()
        || !url.password().is_empty()
        || !url.search().is_empty()
        || !url.hash().is_empty()
        || url.pathname() != "/"
    {
        return Err("Use just the address, with nothing after the port number.".to_owned());
    }
    let base = url.origin();
    let local = base == "http://127.0.0.1:3987" || base == "http://localhost:3987";
    if (surface != Surface::Phone && local) || (surface != Surface::Extension && base == origin) {
        Ok(base)
    } else {
        Err("Pawket only connects to this computer, on port 3987.".to_owned())
    }
}

fn valid_source(value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err("Paste a link first.".to_owned());
    }
    let url = Url::new(value).map_err(|_| {
        "There’s no link in that. Paste one like https://example.com/video".to_owned()
    })?;
    if !matches!(url.protocol().as_str(), "http:" | "https:")
        || url.hostname().is_empty()
        || !url.username().is_empty()
        || !url.password().is_empty()
    {
        return Err("Use a normal web link, without a username or password in it.".to_owned());
    }
    Ok(())
}

fn valid_token(token: &str) -> bool {
    token.len() <= 512 && token.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

fn file_url(value: &str, base: &str) -> Result<String, String> {
    let url = Url::new_with_base(value, &format!("{base}/"))
        .map_err(|_| "Something went wrong getting your file. Please try again.".to_owned())?;
    if url.origin() != base || !url.pathname().starts_with("/v1/files/") {
        return Err("Something went wrong getting your file. Please try again.".to_owned());
    }
    Ok(url.href())
}

fn read_connection() -> Option<Connection> {
    let storage = window().ok()?.local_storage().ok()??;
    serde_json::from_str(&storage.get_item(CONNECTION_KEY).ok()??).ok()
}

fn write_connection(connection: &Connection) -> bool {
    window()
        .ok()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| {
            serde_json::to_string(connection)
                .ok()
                .and_then(|value| storage.set_item(CONNECTION_KEY, &value).ok())
        })
        .is_some()
}

fn show_connection(state: &Shared, show: bool) {
    hidden("connection-panel", !show);
    if let Ok(button) = element("connection-toggle") {
        let _ = button.set_attribute("aria-expanded", if show { "true" } else { "false" });
    }
    if let Ok(field) = input("pairing-token") {
        // The explicit toggle handler is the only place that reveals this value.
        field.set_value("");
    }
    if show {
        if let Ok(field) = input("api-base") {
            field.set_value(&state.borrow().connection.base);
        }
        if let Ok(field) = input("api-token") {
            field.set_value(&state.borrow().connection.token);
        }
    }
}

fn begin_request(state: &Shared) -> (Connection, u64) {
    let mut state = state.borrow_mut();
    state.request_revision = state.request_revision.wrapping_add(1);
    state.busy = true;
    (state.connection.clone(), state.request_revision)
}

fn finish_request(state: &Shared, revision: u64) -> bool {
    let mut state = state.borrow_mut();
    state.busy = false;
    busy(false, "Find");
    set_button_text("save-button", "Save");
    state.request_revision == revision
}

fn clear_result(state: &Shared) {
    if let Ok(container) = element("formats") {
        container.set_text_content(None);
    }
    {
        let mut state = state.borrow_mut();
        state.request_revision = state.request_revision.wrapping_add(1);
        state.media = None;
        state.selected = None;
        state.checked.clear();
        state.format_listeners.clear();
    }
    hidden("results", true);
    easy::show(None, &[], false);
    hidden("save-button", true);
    hidden("save-all-button", true);
    hidden("save-summary", true);
}

fn busy(value: bool, inspect_label: &str) {
    if let Ok(field) = input("url-input") {
        // A focused field shows the end of a long link, and stays there when
        // it is disabled: show the start again.
        if value {
            field.set_scroll_left(0);
        }
        field.set_disabled(value);
    }
    for id in [
        "inspect-button",
        "paste-button",
        "save-button",
        "save-all-button",
        "save-connection",
        "save-video",
        "save-song",
        "save-photo",
    ] {
        if let Ok(button) = element(id)
            .and_then(|element| element.dyn_into::<HtmlButtonElement>().map_err(Into::into))
        {
            button.set_disabled(value);
        }
    }
    if let Ok(container) = element("formats") {
        if let Ok(controls) = container.query_selector_all("input, select") {
            for index in 0..controls.length() {
                let Some(control) = controls
                    .item(index)
                    .and_then(|node| node.dyn_into::<Element>().ok())
                else {
                    continue;
                };
                if value {
                    let _ = control.set_attribute("disabled", "");
                } else if !control.has_attribute(picker_view::LOCKED) {
                    // Switches with no alternative stay disabled.
                    let _ = control.remove_attribute("disabled");
                }
            }
        }
    }
    if let Ok(form) = element("inspect-form") {
        let _ = form.set_attribute("aria-busy", if value { "true" } else { "false" });
    }
    set_button_text("inspect-button", inspect_label);
}

fn show_error(state: &Shared, error: ApiError) {
    if state.borrow().surface == Surface::Phone {
        steps::failed(state, error);
        return;
    }
    if error.pairing && state.borrow().surface == Surface::Web {
        // The page gets its code from Pawket itself; a new one takes a reload.
        status(
            "Pawket restarted. Reload this page, then try again.",
            "error",
        );
        return;
    }
    if error.pairing {
        show_connection(state, true);
        set_badge("pairing", "Not paired");
    }
    status(&error.message, "error");
}

fn network_error() -> ApiError {
    ApiError {
        message: if phone::is_phone() {
            phone::UNREACHABLE
        } else {
            "Can’t reach Pawket. Make sure it’s running, then try again."
        }
        .to_owned(),
        pairing: false,
    }
}

fn status(message: &str, kind: &str) {
    if let Ok(element) = element("status") {
        element.set_text_content(Some(&say::say(message)));
        let _ = element.set_attribute("data-state", kind);
    }
    // Repo Cat reacts to the same states: idle, busy, success, error. On a
    // phone it goes by the step instead.
    if let Some(cat) = element("repo-cat").ok().filter(|_| !phone::is_phone()) {
        let mood = if kind == "ready" { "success" } else { kind };
        let _ = cat.set_attribute("data-mood", mood);
    }
}

fn set_badge(kind: &str, label: &str) {
    if let Ok(element) = element("engine-badge") {
        element.set_text_content(Some(label));
        let _ = element.set_attribute("data-state", kind);
    }
}

fn set_button_text(id: &str, label: &str) {
    let label = &say::say(label);
    if let Ok(element) = element(id) {
        // Preserve an optional SVG icon supplied by the HTML shell.
        if let Ok(Some(text)) = element.query_selector("[data-button-label]") {
            text.set_text_content(Some(label));
        } else {
            element.set_text_content(Some(label));
        }
    }
}

fn hidden(id: &str, hidden: bool) {
    if let Ok(element) = element(id) {
        if hidden {
            let _ = element.set_attribute("hidden", "");
        } else {
            let _ = element.remove_attribute("hidden");
        }
    }
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1_000.0 && unit + 1 < UNITS.len() {
        value /= 1_000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn window() -> Result<web_sys::Window, JsValue> {
    web_sys::window().ok_or_else(|| JsValue::from_str("Pawket needs a browser window"))
}

fn document() -> Result<Document, JsValue> {
    window()?
        .document()
        .ok_or_else(|| JsValue::from_str("Pawket needs an HTML document"))
}

fn element(id: &str) -> Result<Element, JsValue> {
    document()?
        .get_element_by_id(id)
        .ok_or_else(|| JsValue::from_str(&format!("Missing #{id}")))
}

fn input(id: &str) -> Result<HtmlInputElement, JsValue> {
    element(id)?.dyn_into().map_err(Into::into)
}

fn bind(id: &str, event: &str, handler: impl FnMut(Event) + 'static) -> Result<(), JsValue> {
    let listener = Closure::<dyn FnMut(Event)>::new(handler);
    element(id)?.add_event_listener_with_callback(event, listener.as_ref().unchecked_ref())?;
    listener.forget();
    Ok(())
}
