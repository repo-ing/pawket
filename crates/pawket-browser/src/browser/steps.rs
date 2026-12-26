//! The phone's page: puts one step at a time on it, and remembers which
//! files this phone asked for, so a locked phone comes back to its save.

use super::{
    busy, change_job, clear_result, document, element, file_url, hidden, input, inspect,
    picker_view,
    say::{say, AS_IT_IS},
    sleep_ms, watch_jobs, window, ApiError, Job, Shared, State, Surface,
};
use crate::{
    guide::{self, Found, Go, Save, Screen, Shortcut, Situation, Step},
    picker::{self, Mode},
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{prelude::*, JsCast};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlDocument, HtmlElement, HtmlInputElement};

const STORE: &str = "pawket.saves.v1";
const TAKE: &str = "take";
const FILES: &str = "step-files";
const EARLIER: &str = "earlier-files";
const SUBJECT: &str = "step-subject";
const EARLIER_SHOWN: usize = 20;
/// Which file a link or button on the page is about.
const FILE: &str = "data-file";
/// Long enough for the phone to start on a link before the page changes it.
const HAND_OVER_MS: i32 = 500;
/// A phone that wakes up drops its first question to the computer.
const PATIENCE: u32 = 2;
/// How long after the shortcut got a video this page still asks about it.
const JUST_SENT_MS: f64 = 10.0 * 60.0 * 1_000.0;

/// A file this phone asked for and isn't done with.
#[derive(Clone, Serialize, Deserialize)]
struct Mine {
    id: String,
    title: String,
    #[serde(default)]
    is_taken: bool,
    /// When the shortcut got it. The phone may drop this page meanwhile.
    #[serde(default)]
    sent_at: f64,
}

#[derive(Default)]
pub(super) struct Steps {
    mine: Vec<Mine>,
    /// The computer's list, as last heard.
    jobs: Vec<Job>,
    is_looking: bool,
    is_stranger: bool,
    can_paste: bool,
    shortcut: Shortcut,
    /// This phone's address and key, which the shortcut has to know.
    code: Option<String>,
    /// Something was pressed here since the page opened. A phone may not take
    /// a file from a page nobody has touched.
    is_touched: bool,
    trouble: Option<Trouble>,
    misses: u32,
    shown: Option<Screen>,
}

struct Trouble {
    message: String,
    is_away: bool,
    /// Found while following the saves, so it ends when that works again.
    is_passing: bool,
}

pub(super) fn bind(state: &Shared) -> Result<(), JsValue> {
    {
        let mut state = state.borrow_mut();
        state.steps.is_stranger = state.connection.token.is_empty();
        state.steps.mine = remembered();
        state.steps.shortcut = super::phone::shortcut();
    }
    let can_paste = page().is_some_and(|page| page.query_command_supported("paste"));
    state.borrow_mut().steps.can_paste = can_paste;
    if can_paste {
        if let Some(root) = document()?.document_element() {
            root.set_attribute("data-can-paste", "")?;
        }
    }
    input("url-input")?.set_placeholder(&say(if can_paste {
        "Your link goes here"
    } else {
        "Hold here, then tap Paste"
    }));
    super::bind("step-go", "click", {
        let state = state.clone();
        move |_| go(&state)
    })?;
    super::bind("step-back", "click", {
        let state = state.clone();
        move |_| start_over(&state)
    })?;
    for id in [TAKE, FILES, EARLIER] {
        super::bind(id, "click", {
            let state = state.clone();
            move |event| pressed(&state, &event)
        })?;
    }
    show(state);
    Ok(())
}

fn is_phone(state: &Shared) -> bool {
    state.borrow().surface == Surface::Phone
}

// ---- what happened, as the rest of the page reports it

pub(super) fn looking(state: &Shared, is_looking: bool) {
    let mut now = state.borrow_mut();
    now.steps.is_looking = is_looking;
    if is_looking {
        now.steps.trouble = None;
    }
    drop(now);
    show(state);
}

/// Saves began: the link has done its work.
pub(super) fn began(state: &Shared, ids: Vec<String>) {
    if !is_phone(state) || ids.is_empty() {
        return;
    }
    {
        let mut now = state.borrow_mut();
        let title = now.media.as_ref().map(|media| media.title.clone());
        let title = title.unwrap_or_default();
        now.steps.is_touched = true;
        now.steps.mine = ids
            .into_iter()
            .map(|id| Mine {
                id,
                title: title.clone(),
                is_taken: false,
                sent_at: 0.0,
            })
            .collect();
        remember(&now.steps.mine);
    }
    forget_link(state);
    show(state);
}

pub(super) fn heard(state: &Shared, jobs: Vec<Job>) {
    {
        let mut now = state.borrow_mut();
        let steps = &mut now.steps;
        steps.misses = 0;
        if steps.trouble.as_ref().is_some_and(|it| it.is_passing) {
            steps.trouble = None;
        }
        let before = steps.mine.len();
        // Pawket may have started again, with an empty list.
        steps
            .mine
            .retain(|mine| jobs.iter().any(|job| job.id == mine.id));
        if steps.mine.len() != before {
            remember(&steps.mine);
        }
        steps.jobs = jobs;
    }
    show(state);
}

pub(super) fn failed(state: &Shared, error: ApiError) {
    trouble(state, error, false);
}

fn trouble(state: &Shared, error: ApiError, is_passing: bool) {
    {
        let steps = &mut state.borrow_mut().steps;
        steps.is_looking = false;
        steps.is_stranger |= error.pairing;
        steps.trouble = Some(Trouble {
            is_away: error.message == super::phone::UNREACHABLE,
            message: error.message,
            is_passing,
        });
    }
    show(state);
}

/// The list of saves didn't come. Keeps asking while the computer is out of
/// reach, and says so when it wasn't only this once.
pub(super) async fn lost(state: &Shared, error: ApiError) -> bool {
    let is_away = error.message == super::phone::UNREACHABLE;
    let misses = {
        let steps = &mut state.borrow_mut().steps;
        steps.misses += 1;
        steps.misses
    };
    if !is_away || misses >= PATIENCE {
        trouble(state, error, true);
    }
    if is_away {
        sleep_ms(1_000).await;
    }
    is_away
}

// ---- what the person presses

fn go(state: &Shared) {
    let Some(go) = state.borrow().steps.shown.as_ref().and_then(|it| it.go) else {
        return;
    };
    match go {
        Go::Paste => return paste(),
        Go::Another => return start_over(state),
        Go::TryAgain => {}
    }
    state.borrow_mut().steps.is_touched = true;
    let was_trouble = state.borrow_mut().steps.trouble.take();
    if was_trouble.is_none() {
        // The save itself failed.
        let id = state.borrow().steps.mine.first().map(|it| it.id.clone());
        if let Some(id) = id {
            spawn_local(change_job(state.clone(), id, "retry".to_owned()));
        }
        return;
    }
    show(state);
    let has_link = input("url-input").is_ok_and(|field| !field.value().is_empty());
    if has_link && state.borrow().media.is_none() {
        spawn_local(inspect(state.clone()));
    } else {
        watch_jobs(state.clone());
    }
}

/// Ask the phone for what was copied. It asks the person, and what comes back
/// arrives as any other paste. The newer way to do this needs https, which a
/// home network has not.
fn paste() {
    const KEYBOARD: &str = "inputmode";
    let (Some(page), Ok(field)) = (page(), input("url-input")) else {
        return;
    };
    // Only a box with the cursor in it takes a paste, and this one needs no
    // keyboard over the button.
    let _ = field.set_attribute(KEYBOARD, "none");
    let _ = field.focus();
    field.select();
    let is_pasted = page.exec_command("paste").unwrap_or(false);
    let _ = field.blur();
    let _ = field.remove_attribute(KEYBOARD);
    if !is_pasted {
        super::status(guide::NOT_PASTED, "error");
    }
}

fn page() -> Option<HtmlDocument> {
    document().ok()?.dyn_into().ok()
}

/// The phone's own address came from the computer.
pub(super) fn knows_code(state: &Shared, code: String) {
    state.borrow_mut().steps.code = Some(code);
    show(state);
}

/// What became of the shortcut. The page can't look into Shortcuts.
pub(super) fn has_shortcut(state: &Shared, shortcut: Shortcut) {
    super::phone::remember_shortcut(shortcut);
    {
        let steps = &mut state.borrow_mut().steps;
        steps.shortcut = shortcut;
        // The video that led here can go to Photos now.
        if shortcut == Shortcut::Taken {
            if let [mine] = steps.mine.as_mut_slice() {
                mine.is_taken = false;
            }
            remember(&steps.mine);
        }
    }
    show(state);
}

/// Back to an empty box. Whatever is still being saved stops.
fn start_over(state: &Shared) {
    let running: Vec<String> = {
        let mut now = state.borrow_mut();
        now.busy = false;
        now.steps.trouble = None;
        now.steps.is_looking = false;
        let mine = std::mem::take(&mut now.steps.mine);
        remember(&[]);
        now.steps
            .jobs
            .iter()
            .filter(|job| job.is_active() && mine.iter().any(|it| it.id == job.id))
            .map(|job| job.id.clone())
            .collect()
    };
    forget_link(state);
    busy(false, "Find");
    super::status("", "idle");
    show(state);
    for id in running {
        spawn_local(change_job(state.clone(), id, "cancel".to_owned()));
    }
}

fn forget_link(state: &Shared) {
    clear_result(state);
    if let Ok(field) = input("url-input") {
        field.set_value("");
    }
}

/// A file's link or its "Try again" was pressed, here or in a list.
fn pressed(state: &Shared, event: &web_sys::Event) {
    let target = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
        .and_then(|target| target.closest(&format!("[{FILE}]")).ok().flatten());
    let Some((target, id)) = target.and_then(|it| Some((it.clone(), it.get_attribute(FILE)?)))
    else {
        return;
    };
    let state = state.clone();
    if target.tag_name().eq_ignore_ascii_case("button") {
        return spawn_local(change_job(state, id, "retry".to_owned()));
    }
    let shortcut = {
        let now = state.borrow();
        let shown = now.steps.shown.as_ref().filter(|_| target.id() == TAKE);
        match shown {
            Some(screen) if screen.is_for_photos => Some(Shortcut::Used),
            // "Not there?": it didn't work, so start again without it.
            Some(screen) if screen.step == Step::Find => Some(Shortcut::None),
            _ => None,
        }
    };
    spawn_local(async move {
        sleep_ms(HAND_OVER_MS).await;
        if let Some(shortcut) = shortcut {
            has_shortcut(&state, shortcut);
        }
        {
            let mut now = state.borrow_mut();
            for mine in now.steps.mine.iter_mut().filter(|mine| mine.id == id) {
                mine.is_taken = true;
                mine.sent_at = match shortcut {
                    Some(Shortcut::Used) => js_sys::Date::now(),
                    _ => 0.0,
                };
            }
            // Next time, the page starts fresh.
            let left: Vec<Mine> = now.steps.mine.clone();
            let is_done = left.iter().all(|mine| mine.is_taken && mine.sent_at == 0.0);
            remember(if is_done { &[] } else { &left });
        }
        show(&state);
    });
}

// ---- the page

fn situation(state: &State) -> Situation {
    let steps = &state.steps;
    Situation {
        is_stranger: steps.is_stranger,
        trouble: steps
            .trouble
            .as_ref()
            .map(|it| (it.message.clone(), it.is_away)),
        is_looking: steps.is_looking,
        found: state.media.as_ref().map(|media| {
            let buttons = if picker_view::supports(media) {
                picker::easy_saves(&picker_view::entries(media), &state.checked)
            } else {
                Vec::new()
            };
            let has = |mode| buttons.iter().any(|button| button.mode == mode);
            Found {
                title: media.title.clone(),
                has_video: has(Mode::Video),
                has_song: has(Mode::Audio),
                buttons: buttons.len(),
                note: super::shortened(media).unwrap_or_default(),
            }
        }),
        saves: steps
            .mine
            .iter()
            .map(|mine| {
                let job = steps.jobs.iter().find(|job| job.id == mine.id);
                job.map_or_else(
                    || Save {
                        title: mine.title.clone(),
                        status: "running".to_owned(),
                        ..Save::default()
                    },
                    |job| save_of(job, mine.is_taken),
                )
            })
            .collect(),
        is_iphone: super::phone::is_iphone(),
        can_paste: steps.can_paste,
        // Without the code it couldn't reach the computer.
        shortcut: match steps.code {
            Some(_) => steps.shortcut,
            None if steps.mine.iter().any(|mine| mine.sent_at > 0.0) => steps.shortcut,
            None => Shortcut::None,
        },
    }
}

fn save_of(job: &Job, is_taken: bool) -> Save {
    Save {
        title: job.title.clone(),
        status: job.status.clone(),
        bytes_done: job.bytes_done,
        bytes_total: job.bytes_total,
        filename: job.filename.clone(),
        error: job.error.as_ref().map(|error| error.message.clone()),
        can_retry: job.retryable == Some(true),
        is_ready: job.url.is_some(),
        is_taken,
    }
}

/// Bring the page in line with what is going on.
pub(super) fn show(state: &Shared) {
    if !is_phone(state) {
        return;
    }
    let now = situation(&state.borrow());
    let screen = guide::screen(&now);
    let _ = show_files(state, &now, &screen);
    let before = state.borrow_mut().steps.shown.replace(screen.clone());
    if before.as_ref() == Some(&screen) {
        return;
    }
    let step_before = before.as_ref().map(|it| it.step);
    let is_new = step_before != Some(screen.step);
    let _ = draw(state, &screen);
    if step_before == Some(Step::Getting)
        && screen.step == Step::Ready
        && state.borrow().steps.is_touched
        && !screen.is_for_photos
    {
        hand_over();
    }
    // The first look at the page is not a change.
    if is_new && before.is_some() {
        if let Ok(window) = window() {
            window.scroll_to_with_x_and_y(0.0, 0.0);
        }
        if let Ok(heading) = element("headline").and_then(|it| Ok(it.dyn_into::<HtmlElement>()?)) {
            let _ = heading.focus();
        }
    }
}

/// The file came while the person was watching: start it as their tap would.
/// A phone that was put away keeps the button for when it is back.
fn hand_over() {
    if document().is_ok_and(|page| page.hidden()) {
        return;
    }
    if let Ok(link) = element(TAKE).and_then(|it| Ok(it.dyn_into::<HtmlElement>()?)) {
        link.click();
    }
}

fn draw(state: &Shared, screen: &Screen) -> Result<(), JsValue> {
    if let Some(page) = document()?.document_element() {
        page.set_attribute("data-step", screen.step.name())?;
        page.toggle_attribute_with_force("data-offer", screen.is_offering)?;
    }
    for (id, words) in [
        ("step-count", screen.step.count()),
        ("step-title", &screen.title),
        ("step-progress", &screen.progress),
        (SUBJECT, &screen.subject),
        ("step-help", &screen.help),
        (
            "one-tap-title",
            if screen.is_offering {
                "Skip these steps next time"
            } else {
                "Add Pawket to your Share button"
            },
        ),
        ("step-note", screen.note),
        ("step-back", screen.back),
        (
            "step-go",
            match screen.go {
                Some(Go::Paste) => "Paste",
                Some(Go::TryAgain) => "Try again",
                Some(Go::Another) => "Save something else",
                None => "",
            },
        ),
    ] {
        // The name of what is saved is nobody's to translate.
        let said = if id == SUBJECT {
            words.to_owned()
        } else {
            say(words)
        };
        element(id)?.set_text_content(Some(&said));
        hidden(id, words.is_empty());
    }
    // Left in place when it is empty: a screen reader has to know it by then.
    element("step-spoken")?.set_text_content(Some(&say(&screen.spoken)));
    let places = element("step-places")?;
    places.set_text_content(None);
    for place in &screen.places {
        let line = document()?.create_element("li")?;
        line.set_text_content(Some(&say(place)));
        places.append_child(&line)?;
    }
    hidden("step-places", screen.places.is_empty());
    show_take(state, screen)?;

    // Choosing between files needs the list; choosing how good, a phone
    // doesn't: the big buttons take the best version that plays on it.
    let needs_list = state.borrow().media.as_ref().is_some_and(|media| {
        !picker_view::supports(media) || !picker::items(&picker_view::entries(media)).is_empty()
    });
    hidden("more-choices", !needs_list);

    let cat = element("repo-cat")?;
    let mood = match screen.step {
        Step::Looking | Step::Getting => "busy",
        Step::Ready => "success",
        Step::Trouble => "error",
        _ => "idle",
    };
    cat.set_attribute("data-mood", mood)?;
    cat.dyn_into::<HtmlElement>()?
        .style()
        .set_property("--level", &format!("{}%", screen.level))
}

fn show_take(state: &Shared, screen: &Screen) -> Result<(), JsValue> {
    let link = element(TAKE)?;
    let file = {
        let now = state.borrow();
        let mine = now.steps.mine.first().filter(|_| !screen.take.is_empty());
        mine.and_then(|mine| now.steps.jobs.iter().find(|job| job.id == mine.id))
            .and_then(|job| {
                let (id, href, name) = address(&now, job)?;
                if !screen.is_for_photos {
                    return Some((id, href, Some(name)));
                }
                let code = now.steps.code.as_deref()?;
                Some((id, Shortcut::run(code, job.url.as_deref()), None))
            })
    };
    if let Some((id, href, name)) = &file {
        point(&link, id, href, name.as_deref())?;
        link.set_text_content(Some(&say(screen.take)));
    }
    hidden(TAKE, file.is_none());
    Ok(())
}

/// Which file, where it is, and what to call it.
fn address(state: &State, job: &Job) -> Option<(String, String, String)> {
    let href = file_url(job.url.as_deref()?, &state.connection.base).ok()?;
    Some((job.id.clone(), href, job.filename.clone()?))
}

/// Without a name, the link opens another app instead of saving a file.
fn point(link: &Element, id: &str, href: &str, name: Option<&str>) -> Result<(), JsValue> {
    link.set_attribute(FILE, id)?;
    link.set_attribute("href", href)?;
    match name {
        Some(name) => link.set_attribute("download", name)?,
        None => link.remove_attribute("download")?,
    }
    link.set_attribute("rel", "noopener noreferrer")
}

/// The two lists: a playlist being saved, and what this phone could still
/// take from before.
fn show_files(state: &Shared, now: &Situation, screen: &Screen) -> Result<(), JsValue> {
    let state = state.borrow();
    let steps = &state.steps;
    let is_many = screen.step == Step::Many;
    let rows: Vec<(&Job, &Save)> = steps
        .mine
        .iter()
        .zip(&now.saves)
        .filter(|_| is_many)
        .filter_map(|(mine, save)| Some((steps.jobs.iter().find(|job| job.id == mine.id)?, save)))
        .collect();
    draw_files(&state, FILES, &rows)?;
    hidden(FILES, rows.is_empty());

    let earlier: Vec<(&Job, Save)> = steps
        .jobs
        .iter()
        .filter(|job| job.url.is_some() && !steps.mine.iter().any(|mine| mine.id == job.id))
        .take(EARLIER_SHOWN)
        .map(|job| (job, save_of(job, false)))
        .collect();
    let rows: Vec<(&Job, &Save)> = earlier.iter().map(|(job, save)| (*job, save)).collect();
    draw_files(&state, EARLIER, &rows)?;
    hidden("earlier", rows.is_empty());
    Ok(())
}

/// Redraws only when a row changes its kind: a button must not go away under
/// a finger because a number went up.
fn draw_files(state: &State, list: &str, rows: &[(&Job, &Save)]) -> Result<(), JsValue> {
    const SHAPE: &str = "data-shape";
    let list = element(list)?;
    let shape: String = rows
        .iter()
        .map(|(job, save)| {
            format!(
                "{} {} {} {}|",
                job.id, save.is_ready, save.is_taken, save.can_retry
            )
        })
        .collect();
    let is_same = list.get_attribute(SHAPE).as_deref() == Some(shape.as_str());
    if !is_same {
        list.set_text_content(None);
        list.set_attribute(SHAPE, &shape)?;
    }
    let drawn = list.children();
    for (index, (job, save)) in rows.iter().enumerate() {
        let words = say(&if save.is_ready || save.is_active() {
            if save.is_ready {
                String::new()
            } else {
                save.progress()
            }
        } else {
            save.problem()
        });
        if let Some(line) = drawn.item(index as u32).filter(|_| is_same) {
            if let Some(line) = line.query_selector("span")? {
                line.set_text_content(Some(&words));
            }
            continue;
        }
        let document = document()?;
        let row = document.create_element("li")?;
        let title = document.create_element("strong")?;
        title.set_text_content(Some(&save.title));
        title.set_attribute(AS_IT_IS.0, AS_IT_IS.1)?;
        row.append_child(&title)?;
        if let Some((id, href, name)) = address(state, job) {
            let link = document.create_element("a")?;
            point(&link, &id, &href, Some(&name))?;
            link.set_text_content(Some(&say(if save.is_taken { "Saved" } else { "Save" })));
            link.set_attribute(
                "aria-label",
                &say(&format!("Save to this phone: {}", save.title)),
            )?;
            if save.is_taken {
                link.set_class_name("is-taken");
            }
            row.append_child(&link)?;
        } else {
            if save.can_retry {
                let again = document.create_element("button")?;
                again.set_attribute("type", "button")?;
                again.set_attribute(FILE, &job.id)?;
                again.set_attribute("aria-label", &say(&format!("Try again: {}", save.title)))?;
                again.set_text_content(Some(&say("Try again")));
                row.append_child(&again)?;
            }
            let line = document.create_element("span")?;
            line.set_text_content(Some(&words));
            row.append_child(&line)?;
        }
        list.append_child(&row)?;
    }
    Ok(())
}

/// Words without a link would only be in the way of the next paste.
pub(super) fn refuse(field: &HtmlInputElement) {
    field.set_value("");
    super::status(guide::NOT_A_LINK, "error");
}

// ---- memory, so that a phone that dropped the page finds its save again

fn remembered() -> Vec<Mine> {
    let mut mine: Vec<Mine> = window()
        .ok()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(STORE).ok().flatten())
        .and_then(|saved| serde_json::from_str(&saved).ok())
        .unwrap_or_default();
    let now = js_sys::Date::now();
    mine.retain(|mine| mine.sent_at == 0.0 || now - mine.sent_at < JUST_SENT_MS);
    mine
}

fn remember(mine: &[Mine]) {
    let storage = window()
        .ok()
        .and_then(|window| window.local_storage().ok().flatten());
    if let (Some(storage), Ok(text)) = (storage, serde_json::to_string(mine)) {
        let _ = storage.set_item(STORE, &text);
    }
}
