//! Names that are used elsewhere in the text and could be meant again.
use super::{
    edit::Edit,
    scan::{Place, Scan},
    xml::{self, Kind},
};
use crate::format::{Language, Token};

/// Something that could be completed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) name: String,
    /// What to show next to it. None for secrets, which stay hidden.
    pub(crate) value: Option<String>,
    pub(crate) kind: &'static str,
    /// What it is for, where the name does not tell.
    pub(crate) about: &'static str,
    pub(crate) edit: Edit,
}

impl Choice {
    pub(crate) fn new(name: impl Into<String>, edit: Edit) -> Self {
        Self {
            name: name.into(),
            value: Some(String::new()),
            kind: "",
            about: "",
            edit,
        }
    }
}

/// What fits at the cursor, and where it would start.
pub(crate) fn choices(
    text: &str,
    cursor: usize,
    language: Language,
) -> Option<(usize, Vec<Choice>)> {
    match language {
        Language::Json => json(text, cursor),
        Language::Xml => xml(text, cursor),
        _ => None,
    }
}

/// The names that contain what was typed, those starting with it first. None
/// if one of them is there already: Enter is then meant for the text.
fn fitting<'a>(names: impl Iterator<Item = &'a str>, typed: &str) -> Vec<&'a str> {
    let typed = typed.to_lowercase();
    let mut found: Vec<&str> = Vec::new();
    for name in names {
        if !found.contains(&name) && name.to_lowercase().contains(&typed) {
            found.push(name);
        }
    }
    if found.iter().any(|name| name.to_lowercase() == typed) {
        return Vec::new();
    }
    found.sort_by_key(|name| !name.to_lowercase().starts_with(&typed));
    found
}

fn json(text: &str, cursor: usize) -> Option<(usize, Vec<Choice>)> {
    let scan = Scan::new(text, Language::Json);
    let before = |at: usize| text[..at].trim_end().chars().next_back();
    let in_object = |at: usize| {
        let opener = scan.opener(at);
        opener.filter(|&opener| text[opener..].starts_with('{'))
    };
    match scan.place(cursor) {
        Place::Text(range) => {
            let object = in_object(range.start)?;
            if !matches!(before(range.start), Some('{' | ',')) {
                return None;
            }
            let start = range.start + 1;
            let keys = scan.tokens.iter().filter(|(key, token)| {
                *token == Token::Key && *key != range && in_object(key.start) != Some(object)
            });
            // What the object has already is not meant again.
            let siblings: Vec<&str> = scan
                .tokens
                .iter()
                .filter(|(key, token)| {
                    *token == Token::Key && *key != range && in_object(key.start) == Some(object)
                })
                .map(|(key, _)| &text[key.clone()])
                .collect();
            let names = keys
                .map(|(key, _)| &text[key.clone()])
                .filter(|key| !siblings.contains(key))
                .map(|key| &key[1..key.len() - 1]);
            let closed = super::scan::is_closed(&text[range.clone()]);
            let end = if closed { range.end } else { cursor };
            let colon = text[end..].trim_start().starts_with(':');
            let rest = if colon { "\"" } else { "\": " };
            let choices = fitting(names, &text[start..cursor]).into_iter();
            let choices = choices.map(|name| Choice {
                kind: "property",
                ..Choice::new(name, Edit::new(start..end, format!("{name}{rest}"), 0))
            });
            Some((start, choices.collect()))
        }
        Place::Code => {
            let word = text[..cursor].trim_end_matches(|last: char| last.is_ascii_alphabetic());
            let start = word.len();
            let value = match before(start) {
                Some(':' | '[') => true,
                Some(',') => in_object(start).is_none(),
                _ => false,
            };
            let more = text[cursor..].starts_with(|next: char| next.is_alphanumeric());
            if start == cursor || !value || more {
                return None;
            }
            let typed = &text[start..cursor];
            let words = ["true", "false", "null"].into_iter();
            let words = words.filter(|word| word.starts_with(typed));
            let choices = fitting(words, typed).into_iter().map(|name| Choice {
                kind: "value",
                ..Choice::new(name, Edit::new(start..cursor, name, 0))
            });
            Some((start, choices.collect()))
        }
        _ => None,
    }
}

fn xml(text: &str, cursor: usize) -> Option<(usize, Vec<Choice>)> {
    let pieces = xml::scan(text);
    let here = pieces.iter().position(|piece| {
        piece.range.start < cursor
            && (cursor < piece.range.end || (!piece.complete && cursor == piece.range.end))
    })?;
    let Kind::Open {
        name, attributes, ..
    } = &pieces[here].kind
    else {
        return None;
    };
    // The other tags, those with the same name first.
    let others = |same: bool| {
        let others = pieces.iter().enumerate().filter(move |(at, _)| *at != here);
        others.filter_map(move |(_, piece)| match &piece.kind {
            Kind::Open {
                name: other,
                attributes,
                ..
            } => {
                ((text[other.clone()] == text[name.clone()]) == same).then_some((other, attributes))
            }
            _ => None,
        })
    };
    if name.start <= cursor && cursor <= name.end {
        let names = others(true).chain(others(false));
        let names = names.map(|(name, _)| &text[name.clone()]);
        let names = names.filter(|name| !name.is_empty());
        let choices = fitting(names, &text[name.start..cursor]).into_iter();
        let choices = choices.map(|found| Choice {
            kind: "tag",
            ..Choice::new(found, Edit::new(name.clone(), found, 0))
        });
        return Some((name.start, choices.collect()));
    }
    let attribute = attributes
        .iter()
        .find(|attribute| attribute.name.start < cursor && cursor <= attribute.name.end)?;
    let there = |name: &str| {
        let mut rest = attributes
            .iter()
            .filter(|other| other.name != attribute.name);
        rest.any(|other| text[other.name.clone()] == *name)
    };
    let names = others(true).chain(others(false));
    let names = names
        .flat_map(|(_, attributes)| attributes)
        .map(|attribute| &text[attribute.name.clone()])
        .filter(|name| !there(name));
    let start = attribute.name.start;
    let choices = fitting(names, &text[start..cursor]).into_iter();
    let choices = choices.map(|found| {
        let edit = match attribute.value {
            Some(_) => Edit::new(attribute.name.clone(), found, 0),
            None => Edit::new(attribute.name.clone(), format!("{found}=\"\""), 1),
        };
        Choice {
            kind: "attribute",
            ..Choice::new(found, edit)
        }
    });
    Some((start, choices.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names offered at `|`, and the text after taking the first.
    fn offered(marked: &str, language: Language) -> (Vec<String>, String) {
        let cursor = marked.find('|').unwrap();
        let text = marked.replacen('|', "", 1);
        let choices = choices(&text, cursor, language).map_or(Vec::new(), |(_, choices)| choices);
        let after = choices.first().map_or(String::new(), |choice| {
            let mut after = choice.edit.apply(&text);
            after.insert(choice.edit.selection.start, '|');
            after
        });
        (
            choices.into_iter().map(|choice| choice.name).collect(),
            after,
        )
    }

    #[test]
    fn properties_and_words_are_offered() {
        let json = Language::Json;
        let (names, after) = offered("[{\"id\": 1, \"name\": 2}, {\"id\": 3, \"|\"}]", json);
        assert_eq!(names, ["name"], "id is there already");
        assert_eq!(
            after,
            "[{\"id\": 1, \"name\": 2}, {\"id\": 3, \"name\": |}]"
        );
        let (names, after) = offered("[{\"rename\": 1, \"Name\": 2}, {\"na|x\": 3}]", json);
        assert_eq!(names, ["Name", "rename"]);
        assert_eq!(after, "[{\"rename\": 1, \"Name\": 2}, {\"Name\"|: 3}]");
        for none in [
            "[{\"id\": 1}, {\"x\": \"i|\"}]",
            "[{\"id\": 1}, {\"id|\"}]",
            "[{\"id\": 1}, \"i|\"]",
            "[true|]",
            "{\"a\": 1, t|}",
            "{\"a\": |}",
        ] {
            assert_eq!(offered(none, json).0, [""; 0], "{none}");
        }
        assert_eq!(offered("{\"a\": t|}", json).1, "{\"a\": true|}");
        assert_eq!(offered("[1, n|]", json).1, "[1, null|]");
    }

    #[test]
    fn tags_and_attributes_are_offered() {
        let xml = Language::Xml;
        let (names, after) = offered("<list><item id=\"1\" sku=\"2\"/><|</list>", xml);
        assert_eq!(names, ["list", "item"]);
        assert_eq!(after, "<list><item id=\"1\" sku=\"2\"/><list|</list>");
        let (names, after) = offered("<l x=\"\"><i sku=\"1\" s=\"\" /><i id=\"2\" sk|/></l>", xml);
        assert_eq!(names, ["sku"]);
        assert_eq!(
            after,
            "<l x=\"\"><i sku=\"1\" s=\"\" /><i id=\"2\" sku=\"|\"/></l>"
        );
        assert_eq!(offered("<a b=\"c|\"/>", xml).0, [""; 0]);
        assert_eq!(offered("<item/><item|", xml).0, [""; 0]);
    }
}
