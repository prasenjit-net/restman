//! Help with the scripts of requests: what could come next, what the functions
//! are for, and what is wrong.
mod api;
mod parts;
mod snippets;
mod types;

use super::{
    Edit, Problem,
    complete::Choice,
    edit::{indentation, unit},
    scan::{Scan, is_closed},
};
use crate::format::{BodyText, Language, string_end};
use api::{Kind, Member, Names};
use parts::{End, Part, Parts};
use restman_collection::display_value;
use restman_engine::{Scope, Variables, check_script};
use std::ops::Range;
use types::{Item, Reader, Type};

/// So much has to be typed of a name before it is completed. One letter is
/// often all of a name, and Enter would then not start a new line.
const LETTERS: usize = 2;

/// What a script can refer to.
#[derive(Clone, Copy)]
pub(crate) struct Surroundings<'a> {
    /// Whether it runs after the response is there.
    pub(crate) after: bool,
    pub(crate) variables: &'a Variables,
    /// The names of the requests in the collection.
    pub(crate) requests: &'a [String],
    /// The last response to the request, if there is one.
    pub(crate) body: Option<&'a BodyText>,
    pub(crate) headers: &'a [(String, String)],
}

/// What fits at the cursor, and where it would start.
pub(crate) fn choices(
    text: &str,
    cursor: usize,
    around: &Surroundings,
) -> Option<(usize, Vec<Choice>)> {
    let parts = Parts::new(text, cursor);
    let reader = Reader::new(&parts, around);
    match parts.end {
        End::Text => in_text(text, cursor, &reader),
        End::Code => in_code(text, cursor, &reader),
        End::Other => None,
    }
}

/// Those whose names contain what was typed, those starting with it first.
fn fitting(mut choices: Vec<Choice>, typed: &str) -> Vec<Choice> {
    let typed = typed.to_lowercase();
    choices.retain(|choice| choice.name.to_lowercase().contains(&typed));
    choices.sort_by_key(|choice| {
        let name = choice.name.to_lowercase();
        (typed.is_empty() || name != typed, !name.starts_with(&typed))
    });
    choices
}

fn in_code(text: &str, cursor: usize, reader: &Reader) -> Option<(usize, Vec<Choice>)> {
    let parts = reader.parts;
    let last = parts.pieces.last()?;
    // The word that is being typed, or that comes next.
    let (at, start) = match last.part {
        Part::Word if last.range.end == cursor => (parts.len() - 1, last.range.start),
        Part::Number if last.range.end == cursor => return None,
        _ => (parts.len(), cursor),
    };
    let typed = &text[start..cursor];
    let in_word = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '$');
    let rest = text[cursor..].find(|letter| !in_word(letter));
    let end = cursor + rest.unwrap_or(text.len() - cursor);
    let place = Place {
        text,
        start,
        end,
        dot: None,
    };
    if parts.dot_before(at) {
        let place = Place {
            dot: Some(&parts.pieces[at - 1].range),
            ..place
        };
        let items = reader.members(&reader.ending(at.checked_sub(2)?));
        let choices = items.into_iter().filter_map(|item| match item {
            Item::Known(member) => (!member.old).then(|| place.member(member)),
            Item::Field(name, line) => Some(place.field(name, reader.around.body?.value(line))),
        });
        let choices = fitting(choices.collect(), typed);
        return Some((start, unless_done(choices, typed)));
    }
    let names_something = matches!(
        parts.word_before(at),
        "const" | "let" | "var" | "function" | "class"
    );
    if typed.chars().count() < LETTERS || names_something {
        return None;
    }
    let mut choices: Vec<Choice> = Vec::new();
    // The word itself is not a name yet.
    let locals = reader.locals().into_iter().filter(|name| *name != typed);
    for name in locals {
        choices.push(Choice {
            kind: "variable",
            ..Choice::new(name, Edit::new(start..end, name, 0))
        });
    }
    for member in api::GLOBALS {
        let known = choices.iter().any(|choice| choice.name == member.name);
        if !known && !member.old && member.exists(reader.around.after) {
            choices.push(place.member(member));
        }
    }
    let lower = typed.to_lowercase();
    choices.retain(|choice| choice.name.to_lowercase().starts_with(&lower));
    let mut choices = unless_done(choices, typed);
    if parts.starts_line(at) || matches!(parts.sign_before(at), ";" | "{" | "}") {
        for snippet in snippets::fitting(typed, reader.around.after) {
            choices.push(Choice {
                kind: "snippet",
                about: snippet.about,
                ..Choice::new(
                    snippet.name,
                    snippet.edit(start..end, &unit(text), indentation(text, start)),
                )
            });
        }
    }
    Some((start, choices))
}

/// Nothing, if what was typed is one of the choices and complete: Enter is then
/// meant for the text.
fn unless_done(choices: Vec<Choice>, typed: &str) -> Vec<Choice> {
    let mut same = choices.iter().filter(|choice| choice.name == typed);
    if same.any(|choice| choice.edit.with == typed) {
        return Vec::new();
    }
    choices
}

/// Where a name goes.
#[derive(Clone, Copy)]
struct Place<'a> {
    text: &'a str,
    start: usize,
    end: usize,
    /// The dot before it.
    dot: Option<&'a Range<usize>>,
}

impl Place<'_> {
    fn member(self, member: &Member) -> Choice {
        let range = self.start..self.end;
        let called = self.text[self.end..].starts_with('(');
        let edit = match (member.takes, member.written, member.names) {
            (None, ..) => Edit::new(range, member.name, 0),
            _ if called => Edit::new(range, member.name, 0),
            (Some([]), ..) => Edit::new(range, format!("{}()", member.name), 0),
            (_, Some(text), _) => {
                let indentation = indentation(self.text, self.start);
                snippets::written(text, range, &unit(self.text), indentation)
            }
            (.., Some(_)) => Edit::new(range, format!("{}(\"\")", member.name), 2),
            _ => Edit::new(range, format!("{}()", member.name), 1),
        };
        let kind = match (member.takes, member.gives) {
            (Some(_), _) => "function",
            _ => "property",
        };
        Choice {
            value: Some(member.parameters()),
            kind,
            about: member.about,
            ..Choice::new(member.name, edit)
        }
    }

    /// A field of the last response. One that is not a plain name goes in
    /// brackets.
    fn field(self, name: String, value: &str) -> Choice {
        let letter = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '$');
        let plain = name.chars().all(letter) && !name.starts_with(|first: char| first.is_numeric());
        let edit = match self.dot {
            Some(dot) if !plain || name.is_empty() => {
                let optional = dot.len() > 1;
                let start = if optional { dot.end } else { dot.start };
                Edit::new(start..self.end, format!("[{}]", quoted(&name, '"')), 0)
            }
            _ => Edit::new(self.start..self.end, name.as_str(), 0),
        };
        Choice {
            value: Some(value.to_owned()),
            kind: "last response",
            ..Choice::new(name, edit)
        }
    }
}

/// A string literal.
fn quoted(text: &str, quote: char) -> String {
    let mut literal = String::from(quote);
    for letter in text.chars() {
        match letter {
            '\n' => literal.push_str("\\n"),
            _ => {
                if letter == quote || letter == '\\' {
                    literal.push('\\');
                }
                literal.push(letter);
            }
        }
    }
    literal.push(quote);
    literal
}

fn in_text(text: &str, cursor: usize, reader: &Reader) -> Option<(usize, Vec<Choice>)> {
    let around = reader.around;
    let start = reader.parts.pieces.last()?.range.start;
    let quote = text[start..].chars().next()?;
    let content = start + 1;
    let literal = &text[start..start + string_end(&text[start..], quote)];
    let closed = is_closed(literal) && start + literal.len() > cursor;
    let end = if closed {
        start + literal.len()
    } else {
        cursor
    };
    let choice = |name: &str| {
        let literal = quoted(name, quote);
        Choice::new(name, Edit::new(content..end, &literal[1..], 0))
    };
    let mut choices = Vec::new();
    match named_by(reader)? {
        Named::Variable(kind) => {
            for (source, scope) in scopes(around.variables, kind) {
                let known = |name: &str| choices.iter().any(|known: &Choice| known.name == name);
                let new: Vec<_> = scope.iter().filter(|(name, _)| !known(name)).collect();
                for (name, value) in new {
                    let secret = around.variables.secret.contains(name);
                    choices.push(Choice {
                        value: (!secret).then(|| display_value(value)),
                        kind: source,
                        ..choice(name)
                    });
                }
            }
            choices.sort_by(|a, b| a.name.cmp(&b.name));
        }
        Named::Module => choices.extend(api::MODULES.iter().map(|(name, about)| Choice {
            kind: "library",
            about,
            ..choice(name)
        })),
        Named::Request => {
            for name in around.requests {
                if choices.iter().all(|known| known.name != *name) {
                    choices.push(Choice {
                        kind: "request",
                        ..choice(name)
                    });
                }
            }
        }
        Named::Header => {
            for (name, value) in around.headers {
                if choices.iter().all(|known| known.name != *name) {
                    choices.push(Choice {
                        value: Some(value.clone()),
                        kind: "last response",
                        ..choice(name)
                    });
                }
            }
        }
        Named::Type => choices.extend(api::TYPES.iter().map(|name| Choice {
            kind: "type",
            ..choice(name)
        })),
        Named::Field(kind) => {
            for item in reader.members(&kind) {
                if let (Item::Field(name, line), Some(body)) = (item, around.body) {
                    choices.push(Choice {
                        value: Some(body.value(line).to_owned()),
                        kind: "last response",
                        ..choice(&name)
                    });
                }
            }
        }
    }
    let typed = &text[content..cursor];
    let choices = fitting(choices, typed);
    let done = choices.iter().any(|choice| choice.name == typed);
    Some((content, if done { Vec::new() } else { choices }))
}

/// What a string names.
enum Named {
    Variable(Kind),
    Module,
    Request,
    Header,
    Type,
    Field(Type),
}

/// What the string names that the script ends in.
fn named_by(reader: &Reader) -> Option<Named> {
    let parts = reader.parts;
    let at = parts.len() - 1;
    let open = parts.parent(at).filter(|open| *open > 0)?;
    if parts.sign(open) == "[" && open + 1 == at && parts.is_value(open - 1) {
        return Some(Named::Field(reader.ending(open - 1)));
    }
    let (member, of, open, index) = reader.call()?;
    if index > 0 || open + 1 != at {
        return None;
    }
    let of = match of {
        Type::Is(kind) => kind,
        _ => Kind::Any,
    };
    match member.names? {
        Names::Variable => Some(Named::Variable(of)),
        Names::Module => Some(Named::Module),
        Names::Request => Some(Named::Request),
        Names::Type => Some(Named::Type),
        // Those of other headers are not known.
        Names::Header => {
            matches!(of, Kind::ResponseHeaders | Kind::ResponseHas).then_some(Named::Header)
        }
    }
}

/// The scopes that something gives access to, the strongest first.
fn scopes(variables: &Variables, kind: Kind) -> Vec<(&'static str, &Scope)> {
    let all = [
        (Kind::Any, "local", &variables.local),
        (Kind::Row, "data", &variables.data),
        (Kind::Environment, "environment", &variables.environment),
        (Kind::Collection, "collection", &variables.collection),
        (Kind::Globals, "globals", &variables.globals),
    ];
    let wanted = all
        .into_iter()
        .filter(|(scope, ..)| kind == Kind::Variables || kind == *scope);
    wanted.map(|(_, name, scope)| (name, scope)).collect()
}

/// Whether `{{references}}` in the string at the cursor get filled in. The
/// sandbox does that nowhere else.
pub(crate) fn has_references(text: &str, cursor: usize, around: &Surroundings) -> bool {
    let parts = Parts::new(text, cursor);
    let call = || Reader::new(&parts, around).call();
    parts.end == End::Text && call().is_some_and(|(member, ..)| member.name == "replaceIn")
}

/// How to call a function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hint {
    /// Where the arguments start.
    pub(crate) start: usize,
    pub(crate) name: &'static str,
    pub(crate) takes: &'static [&'static str],
    /// The one the cursor is at.
    pub(crate) current: usize,
    pub(crate) about: &'static str,
}

/// The function whose arguments the cursor is in.
pub(crate) fn hint(text: &str, cursor: usize, around: &Surroundings) -> Option<Hint> {
    let parts = Parts::new(text, cursor);
    let (member, _, open, index) = Reader::new(&parts, around).call()?;
    let takes = member.takes.filter(|takes| !takes.is_empty())?;
    let more = takes.last().is_some_and(|last| last.starts_with("..."));
    let current = if more {
        index.min(takes.len() - 1)
    } else {
        index
    };
    (current < takes.len()).then(|| Hint {
        start: parts.pieces[open].range.end,
        name: member.name,
        takes,
        current,
        about: member.about,
    })
}

/// What a word is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Explanation {
    pub(crate) range: Range<usize>,
    /// The word, with its parameters if it is a function.
    pub(crate) title: String,
    pub(crate) about: String,
}

/// What the word at a position is for.
pub(crate) fn explain(text: &str, at: usize, around: &Surroundings) -> Option<Explanation> {
    let in_word = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '$');
    let end = at
        + text[at..]
            .find(|letter| !in_word(letter))
            .unwrap_or(text.len() - at);
    let parts = Parts::new(text, end);
    let last = parts.len().checked_sub(1)?;
    if parts.end != End::Code || parts.word(last).is_empty() || parts.pieces[last].range.end != end
    {
        return None;
    }
    let reader = Reader::new(&parts, around);
    let name = parts.word(last);
    let explanation = |parameters: &str, about: &str| Explanation {
        range: parts.pieces[last].range.clone(),
        title: format!("{name}{parameters}"),
        about: about.to_owned(),
    };
    let shown = |member: &Member| explanation(&member.parameters(), member.about);
    if !parts.dot_before(last) {
        if reader.locals().contains(&name) {
            return None;
        }
        let mut globals = api::GLOBALS.iter();
        return globals.find(|member| member.name == name).map(shown);
    }
    let items = reader.members(&reader.ending(last.checked_sub(2)?));
    items.into_iter().find_map(|item| match item {
        Item::Known(member) => (member.name == name).then(|| shown(member)),
        Item::Field(field, line) if field == name => {
            let value = crate::format::shortened(around.body?.value(line), 80);
            Some(explanation("", &format!("{value} in the last response")))
        }
        Item::Field(..) => None,
    })
}

/// The first syntax error in a script.
pub(super) fn problem(text: &str) -> Option<Problem> {
    let error = check_script(text)?;
    if text[error.at..].trim().is_empty() {
        let scan = Scan::new(text, Language::Script);
        if let Some(&open) = scan.unclosed.last() {
            let message = format!("This {} is not closed", &text[open..=open]);
            return Some(Problem::new(open..open + 1, message));
        }
    }
    // The second brace is the one that JavaScript does not understand.
    let braces = error.at.saturating_sub(1);
    if text[..error.at].ends_with('{')
        && let Some(length) = super::reference(&text[braces..])
    {
        let name = text[braces + 2..braces + length - 2].trim();
        let message = format!("Scripts get variables with pm.variables.get(\"{name}\")");
        return Some(Problem::new(braces..braces + length, message));
    }
    let rest = &text[error.at..];
    let in_word = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '$');
    let word = rest.find(|letter| !in_word(letter)).unwrap_or(rest.len());
    let first = rest.chars().next().map_or(0, char::len_utf8);
    let line = rest.find('\n').unwrap_or(rest.len());
    let (length, message): (usize, String) = match error.message.as_str() {
        "unexpected end of string" => (line, "This text has no closing quote".into()),
        "unexpected end of comment" => (line, "This comment is not closed".into()),
        "expecting field name" => (word.max(first), "Expected a name after the dot".into()),
        message => {
            let message = message.replace(" token in expression:", "");
            let message = message
                .replace(" token", "")
                .replace("expecting", "expected");
            let mut letters = message.chars();
            let capital = letters.next().map(|letter| letter.to_ascii_uppercase());
            (
                word.max(first),
                capital.into_iter().chain(letters).collect(),
            )
        }
    };
    Some(Problem::new(error.at..error.at + length, message))
}

#[cfg(test)]
mod tests;
