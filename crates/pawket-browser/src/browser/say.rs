//! Puts words on the page in the language of whoever reads it. Only the
//! phone's page has more than English so far.

use super::{document, window};
use crate::languages::{piece, Language};
use std::cell::Cell;
use wasm_bindgen::{prelude::*, JsCast};
use web_sys::{Element, Node};

/// For titles and names, which are nobody's to translate.
pub(super) const AS_IT_IS: (&str, &str) = ("translate", "no");

thread_local! {
    static LANGUAGE: Cell<Language> = const { Cell::new(Language::English) };
}

pub(super) fn language() -> Language {
    LANGUAGE.get()
}

pub(super) fn say(english: &str) -> String {
    language().say(english)
}

/// Follow the phone's language, starting with what the page came with.
pub(super) fn follow_phone() -> Result<(), JsValue> {
    let tag = window()?.navigator().language().unwrap_or_default();
    let language = Language::of(&tag);
    if language == Language::English {
        return Ok(());
    }
    LANGUAGE.set(language);
    let page = document()?;
    if let Some(root) = page.document_element() {
        root.set_attribute("lang", language.tag())?;
    }
    page.body().map_or(Ok(()), |body| translate(&body))
}

/// Everything written inside `root`, and what a screen reader is told.
pub(super) fn translate(root: &Element) -> Result<(), JsValue> {
    let language = language();
    if language == Language::English
        || root.get_attribute(AS_IT_IS.0).as_deref() == Some(AS_IT_IS.1)
    {
        return Ok(());
    }
    for name in ["aria-label", "title", "placeholder"] {
        if let Some(words) = root.get_attribute(name) {
            root.set_attribute(name, &language.say(&words))?;
        }
    }
    let nodes = root.child_nodes();
    for node in (0..nodes.length()).filter_map(|index| nodes.item(index)) {
        if node.node_type() == Node::TEXT_NODE {
            let words = node.text_content().unwrap_or_default();
            let said = piece(language, &words);
            if said != words {
                node.set_text_content(Some(&said));
            }
        } else if let Some(element) = node.dyn_ref::<Element>() {
            translate(element)?;
        }
    }
    Ok(())
}
