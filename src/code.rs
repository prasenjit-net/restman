//! What the editors know about the languages they show: how to indent and close
//! things, what could come next, and what is wrong. Nothing here draws.
//!
//! Positions are byte offsets. `{{references}}` may stand for anything, so they
//! are never a mistake.
mod complete;
mod edit;
mod json;
mod scan;
pub(crate) mod script;
mod xml;

pub(crate) use complete::choices;
pub(crate) use edit::{Edit, backspace, enter, indent, typed};
pub(crate) use json::indent as indent_json;
pub(crate) use scan::matching;
pub(crate) use xml::tokens as xml_tokens;

use crate::format::Language;
use std::ops::Range;

/// The first thing that is wrong in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Problem {
    pub(crate) range: Range<usize>,
    pub(crate) message: String,
}

impl Problem {
    fn new(range: Range<usize>, message: impl Into<String>) -> Self {
        let message = message.into();
        Self { range, message }
    }
}

pub(crate) fn problem(text: &str, language: Language) -> Option<Problem> {
    if text.trim().is_empty() {
        return None;
    }
    match language {
        Language::Json => json::problem(text),
        Language::Xml => xml::problem(text),
        Language::Script => script::problem(text),
        _ => None,
    }
}

/// The text indented anew, if it can be and nothing is wrong in it.
pub(crate) fn format(text: &str, language: Language) -> Option<String> {
    if text.trim().is_empty() || problem(text, language).is_some() {
        return None;
    }
    match language {
        Language::Json => Some(json::indent(text)),
        Language::Xml => Some(xml::indent(text)),
        _ => None,
    }
}

/// Length of the `{{reference}}` at the start, if there is one.
pub(crate) fn reference(text: &str) -> Option<usize> {
    let end = text.strip_prefix("{{")?.find("}}")? + 2;
    (!text[2..end].contains(['{', '}', '\n'])).then_some(end + 2)
}
