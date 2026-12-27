//! Works out what an expression is, from the catalogue, the last response and
//! where its names were given a value.
//!
//! This only follows what is plain to see. What it does not know is
//! [`Kind::Any`], for which nothing is offered.
use super::{
    Surroundings,
    api::{self, Gives, Kind, Member},
    parts::{Part, Parts},
};
use crate::code::scan::is_closed;
use std::cell::Cell;

/// So many items of a list are looked at to know what is in them.
const ITEMS: usize = 100;
/// So many names are followed from one to the next.
const STEPS: usize = 40;
/// Expressions in each other are read down to this depth.
const DEPTH: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Type {
    Is(Kind),
    Promise(Kind),
    /// A function, and what it belongs to.
    Function(&'static Member, Box<Type>),
    /// Part of the last response: the lines it can be on.
    Json(Vec<usize>),
}

const ANY: Type = Type::Is(Kind::Any);

/// Something that a value has.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    Known(&'static Member),
    /// A field of the last response, and the line of its value.
    Field(String, usize),
}

/// Where a name got its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    /// The expression that starts here.
    Value(usize),
    /// Each of what is in the expression that starts here.
    Items(usize),
    /// This parameter of the function that starts here.
    Parameter(usize, usize),
    Unknown,
}

pub(super) struct Reader<'a> {
    pub(super) parts: &'a Parts<'a>,
    pub(super) around: &'a Surroundings<'a>,
    steps: Cell<usize>,
    depth: Cell<usize>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(parts: &'a Parts<'a>, around: &'a Surroundings<'a>) -> Self {
        Self {
            parts,
            around,
            steps: Cell::new(0),
            depth: Cell::new(0),
        }
    }

    /// What the expression is that ends with a piece.
    pub(super) fn ending(&self, last: usize) -> Type {
        self.ending_at(last, self.parts.len())
    }

    /// Names mean what they do before `limit`.
    fn ending_at(&self, last: usize, limit: usize) -> Type {
        let start = self.start(last);
        start.map_or(ANY, |start| self.value(start, last + 1, limit).0)
    }

    /// Where the expression starts that ends with a piece.
    fn start(&self, last: usize) -> Option<usize> {
        let parts = self.parts;
        let mut at = last;
        loop {
            if matches!(parts.sign(at), ")" | "]") {
                at = parts.partner(at)?;
                if at > 0 && parts.is_value(at - 1) {
                    at -= 1;
                    continue;
                }
            } else if !matches!(parts.part(at)?, Part::Word | Part::Text) {
                return None;
            }
            if !parts.dot_before(at) {
                break;
            }
            at = at.checked_sub(2)?;
        }
        if parts.word_before(at) == "new" {
            at -= 1;
        }
        Some(at)
    }

    /// What the expression is that starts at a place and ends before `end`, and
    /// where it ends.
    fn value(&self, at: usize, end: usize, limit: usize) -> (Type, usize) {
        let depth = self.depth.get();
        if depth >= DEPTH {
            return (ANY, at + 1);
        }
        self.depth.set(depth + 1);
        let value = self.value_within(at, end, limit);
        self.depth.set(depth);
        value
    }

    fn value_within(&self, at: usize, end: usize, limit: usize) -> (Type, usize) {
        let parts = self.parts;
        let (mut kind, mut at) = match parts.part(at) {
            _ if at >= end => return (ANY, at),
            Some(Part::Word) => match parts.word(at) {
                "await" => {
                    let (kind, at) = self.value(at + 1, end, limit);
                    return (awaited(kind), at);
                }
                "new" => {
                    let date = parts.word(at + 1) == "Date"
                        && !matches!(parts.part(at + 2), Some(Part::Dot));
                    let kind = Type::Is(if date { Kind::Date } else { Kind::Any });
                    let after = match parts.sign(at + 2) {
                        "(" => parts.partner(at + 2).map_or(end, |close| close + 1),
                        _ => at + 2,
                    };
                    (kind, after)
                }
                name => (self.named(name, at.min(limit)), at + 1),
            },
            Some(Part::Text) => (Type::Is(Kind::Text), at + 1),
            Some(Part::Number) => (Type::Is(Kind::Number), at + 1),
            _ => match (parts.sign(at), parts.partner(at)) {
                ("(", Some(close)) => {
                    let (kind, after) = self.value(at + 1, close, limit);
                    (if after == close { kind } else { ANY }, close + 1)
                }
                ("[", Some(close)) => (Type::Is(Kind::List), close + 1),
                _ => return (ANY, at + 1),
            },
        };
        while at < end {
            if parts.part(at) == Some(Part::Dot) {
                at += 1;
                if parts.part(at) == Some(Part::Word) && at < end {
                    kind = self.member(&kind, parts.word(at));
                    at += 1;
                }
                continue;
            }
            let Some(close) = parts.partner(at) else {
                break;
            };
            kind = match parts.sign(at) {
                "(" => self.called(&kind, at, limit),
                "[" => match (parts.part(at + 1), close == at + 2) {
                    (Some(Part::Text), true) => self.member(&kind, unquoted(parts.content(at + 1))),
                    _ => self.item(&kind),
                },
                _ => break,
            };
            at = close + 1;
        }
        (kind, at)
    }

    /// Like `value`, for what a name is set to. Anything else than one value,
    /// such as a sum, is not known.
    fn assigned(&self, at: usize, limit: usize) -> Type {
        let parts = self.parts;
        let (kind, end) = self.value(at, parts.len(), limit);
        let ends = parts.starts_line(end)
            || matches!(parts.sign(end), ";" | "," | ")" | "}" | "]" | "||" | "??");
        if ends { kind } else { ANY }
    }

    /// What there is to choose from after a dot.
    pub(super) fn members(&self, kind: &Type) -> Vec<Item> {
        let known = |kind: Kind| {
            let members = api::members(kind).filter(|member| member.exists(self.around.after));
            members.map(Item::Known)
        };
        match kind {
            Type::Is(kind) => known(*kind).collect(),
            Type::Promise(_) => known(Kind::Promise).collect(),
            Type::Function(member, _) => member.has.into_iter().flat_map(known).collect(),
            Type::Json(lines) => {
                let Some(body) = self.around.body else {
                    return Vec::new();
                };
                let mut found: Vec<Item> = Vec::new();
                for (name, line) in lines.iter().flat_map(|line| body.fields(*line)) {
                    let known =
                        |item: &Item| matches!(item, Item::Field(known, _) if *known == name);
                    if !found.iter().any(known) {
                        found.push(Item::Field(name, line));
                    }
                }
                let starts = |start: &[char]| {
                    let mut values = lines.iter().map(|line| body.value(*line));
                    values.any(|value| value.starts_with(start))
                };
                if starts(&['[']) {
                    found.extend(known(Kind::List));
                } else if starts(&['"']) {
                    found.extend(known(Kind::Text));
                } else if starts(&['-', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']) {
                    found.extend(known(Kind::Number));
                }
                found
            }
        }
    }

    fn member(&self, kind: &Type, name: &str) -> Type {
        if let (Type::Json(lines), Some(body)) = (kind, self.around.body) {
            let fields = lines.iter().flat_map(|line| body.fields(*line));
            let same: Vec<_> = fields
                .filter(|(field, _)| field == name)
                .map(|(_, line)| line)
                .collect();
            if !same.is_empty() {
                return Type::Json(same);
            }
        }
        let found = self.members(kind).into_iter().find_map(|item| match item {
            Item::Known(member) if member.name == name => Some(member),
            _ => None,
        });
        found.map_or(ANY, |member| given(member, kind))
    }

    /// One of the items in a list.
    fn item(&self, list: &Type) -> Type {
        let (Type::Json(lines), Some(body)) = (list, self.around.body) else {
            return ANY;
        };
        let items = lines.iter().filter_map(|line| body.items(*line)).flatten();
        let items: Vec<_> = items.take(ITEMS).collect();
        if items.is_empty() {
            ANY
        } else {
            Type::Json(items)
        }
    }

    /// The JSON of the last response.
    fn body(&self) -> Type {
        let root = self.around.body.and_then(|body| body.root());
        root.map_or(ANY, |root| Type::Json(vec![root]))
    }

    /// What a call returns, given its opening bracket.
    fn called(&self, function: &Type, bracket: usize, limit: usize) -> Type {
        let Type::Function(member, of) = function else {
            return ANY;
        };
        let own = **of == Type::Is(Kind::Response);
        match member.gives {
            Gives::A(kind) => Type::Is(kind),
            Gives::Promised(kind) => Type::Promise(kind),
            Gives::Same => (**of).clone(),
            Gives::Item => self.item(of),
            Gives::Body if own => self.body(),
            Gives::BodyText => Type::Is(if own { Kind::BodyText } else { Kind::Text }),
            Gives::Body | Gives::HeadersOf => ANY,
            Gives::Parsed => {
                let end = self.parts.partner(bracket).unwrap_or(self.parts.len());
                match self.value(bracket + 1, end, limit) {
                    (Type::Is(Kind::BodyText), at) if at == end => self.body(),
                    _ => ANY,
                }
            }
            Gives::Module => match unquoted(self.parts.content(bracket + 1)) {
                "crypto-js" => Type::Is(Kind::Crypto),
                _ => ANY,
            },
        }
    }

    /// What a name means before `limit`.
    fn named(&self, name: &str, limit: usize) -> Type {
        let words = (0..limit).rev().filter(|at| self.parts.word(*at) == name);
        for at in words {
            let Some((origin, field)) = self.origin(at, limit) else {
                continue;
            };
            self.steps.set(self.steps.get() + 1);
            if self.steps.get() > STEPS {
                return ANY;
            }
            // Its own value cannot use it.
            let kind = match origin {
                Origin::Value(start) => self.assigned(start, at),
                Origin::Items(start) => self.item(&self.assigned(start, at)),
                Origin::Parameter(function, index) => self.parameter(function, index),
                Origin::Unknown => ANY,
            };
            return match field {
                Some(field) => self.member(&kind, field),
                None => kind,
            };
        }
        let mut globals = api::GLOBALS.iter();
        let global = globals.find(|member| member.name == name && member.exists(self.around.after));
        global.map_or(ANY, |member| given(member, &ANY))
    }

    /// The names that the script has given to things, the latest first.
    pub(super) fn locals(&self) -> Vec<&'a str> {
        let limit = self.parts.len();
        let mut names = Vec::new();
        for at in (0..limit).rev() {
            let name = self.parts.word(at);
            if !name.is_empty() && !names.contains(&name) && self.origin(at, limit).is_some() {
                names.push(name);
            }
        }
        names
    }

    /// If a word is where a name is given that can be used at `limit`: where its
    /// value comes from, and which field of that it is.
    fn origin(&self, at: usize, limit: usize) -> Option<(Origin, Option<&'a str>)> {
        let parts = self.parts;
        if parts.dot_before(at) {
            return None;
        }
        // const { name, field: name } = …
        if let Some(open) = parts.parent(at).filter(|open| parts.sign(*open) == "{")
            && matches!(parts.sign_before(at), "{" | "," | ":")
            && parts.sign(at + 1) != ":"
            && let Some(close) = parts.partner(open)
            && let Some(origin) = self.origin_of(open, close, limit)
        {
            let field = match parts.sign_before(at) {
                ":" => parts.word_before(at - 1),
                _ => parts.word(at),
            };
            return Some((origin, Some(field)));
        }
        Some((self.origin_of(at, at, limit)?, None))
    }

    /// The same for a name, or a pattern with several.
    fn origin_of(&self, first: usize, last: usize, limit: usize) -> Option<Origin> {
        let parts = self.parts;
        let before = parts.word_before(first);
        let next = last + 1;
        let declared = matches!(before, "const" | "let" | "var");
        if parts.sign(next) == "=>" {
            return self
                .runs_at(next + 1, first, limit)
                .then_some(Origin::Parameter(first, 0));
        }
        if let Some(open) = parts.parent(first).filter(|open| parts.sign(*open) == "(")
            && let Some(close) = parts.partner(open)
        {
            if declared {
                // for (const name of …) { … }
                let inside = close < limit && self.runs_at(close + 1, open, limit);
                let origin = match (parts.word(next), parts.sign(next)) {
                    ("of", _) => Origin::Items(next + 1),
                    (_, "=") => Origin::Value(next + 1),
                    _ => Origin::Unknown,
                };
                return inside.then_some(origin);
            }
            if parts.word_before(open) == "catch" {
                return self
                    .runs_at(close + 1, open, limit)
                    .then_some(Origin::Unknown);
            }
            let alone = matches!(parts.sign_before(first), "(" | ",")
                && matches!(parts.sign(next), "," | ")" | "=");
            if alone && let Some((start, body)) = self.function(open, close) {
                let index = parts.index_in(open, first);
                let origin = Origin::Parameter(start, index);
                return self.runs_at(body, start, limit).then_some(origin);
            }
        }
        if matches!(before, "function" | "class") {
            return self.visible(first, limit).then_some(Origin::Unknown);
        }
        if parts.sign(next) == "=" {
            // Without a declaration, the name is known elsewhere as well.
            let seen = !(declared || parts.sign_before(first) == ",") || self.visible(first, limit);
            return seen.then_some(Origin::Value(next + 1));
        }
        (declared && self.visible(first, limit)).then_some(Origin::Unknown)
    }

    /// Whether the braces around a place go on until `limit`.
    fn visible(&self, at: usize, limit: usize) -> bool {
        let block = self.parts.block(at);
        block.is_none_or(|block| self.parts.is_open(block, limit))
    }

    /// Where a function starts and its body does, given the brackets around its
    /// parameters.
    fn function(&self, open: usize, close: usize) -> Option<(usize, usize)> {
        let parts = self.parts;
        if parts.sign(close + 1) == "=>" {
            let asynchronous = parts.word_before(open) == "async";
            return Some((open - usize::from(asynchronous), close + 2));
        }
        let name = usize::from(open > 1 && parts.word_before(open - 1) == "function");
        let start = open.checked_sub(1 + name)?;
        if parts.word(start) != "function" {
            return None;
        }
        let asynchronous = parts.word_before(start) == "async";
        Some((start - usize::from(asynchronous), close + 1))
    }

    /// Whether `limit` is in the body of a function or loop, given where the body
    /// starts, and a place in what is around both.
    fn runs_at(&self, body: usize, around: usize, limit: usize) -> bool {
        let parts = self.parts;
        if body > limit {
            return false;
        }
        if parts.sign(body) == "{" {
            return parts.is_open(body, limit);
        }
        let outside = parts.parent(around);
        let ended = (body..limit)
            .any(|at| matches!(parts.sign(at), "," | ";") && parts.parent(at) == outside);
        !ended && outside.is_none_or(|outside| parts.is_open(outside, limit))
    }

    /// What a function gets that is given to another one, such as `forEach`.
    fn parameter(&self, start: usize, index: usize) -> Type {
        let parts = self.parts;
        let Some(open) = parts.parent(start).filter(|open| {
            *open > 0 && parts.sign(*open) == "(" && matches!(parts.sign_before(start), "(" | ",")
        }) else {
            return ANY;
        };
        let Type::Function(member, of) = self.ending_at(open - 1, start) else {
            return ANY;
        };
        match (member.name, parts.index_in(open, start), index) {
            ("sendRequest", 1, 1) => Type::Is(Kind::Answer),
            ("then", 0, 0) => awaited(*of),
            (
                "forEach" | "map" | "filter" | "find" | "findIndex" | "some" | "every" | "flatMap",
                0,
                0,
            )
            | ("sort", 0, 0 | 1)
            | ("reduce", 0, 1) => self.item(&of),
            _ => ANY,
        }
    }

    /// The function whose arguments the end of the script is in, with its
    /// bracket and the number of the argument.
    pub(super) fn call(&self) -> Option<(&'static Member, Type, usize, usize)> {
        let open = self
            .parts
            .inside
            .filter(|open| self.parts.sign(*open) == "(")?;
        let last = open
            .checked_sub(1)
            .filter(|last| self.parts.is_value(*last))?;
        let Type::Function(member, of) = self.ending(last) else {
            return None;
        };
        let index = self.parts.index_in(open, self.parts.len());
        Some((member, *of, open, index))
    }
}

/// What a member of something is.
fn given(member: &'static Member, of: &Type) -> Type {
    if member.takes.is_some() {
        return Type::Function(member, Box::new(of.clone()));
    }
    match member.gives {
        Gives::A(kind) => Type::Is(kind),
        Gives::HeadersOf if *of == Type::Is(Kind::Response) => Type::Is(Kind::ResponseHeaders),
        Gives::HeadersOf => Type::Is(Kind::AnswerHeaders),
        _ => ANY,
    }
}

fn awaited(kind: Type) -> Type {
    match kind {
        Type::Promise(kind) => Type::Is(kind),
        other => other,
    }
}

/// A string without its quotes, if it is one.
fn unquoted(literal: &str) -> &str {
    if literal.starts_with(['"', '\'', '`']) && is_closed(literal) {
        &literal[1..literal.len() - 1]
    } else {
        ""
    }
}
