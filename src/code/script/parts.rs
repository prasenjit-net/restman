//! A script up to some position, in words, signs and brackets.
use crate::{
    code::scan::{closer, is_closed, is_closed_pattern},
    format::{Language, Token, tokens},
};
use std::ops::Range;

/// The signs with more than one letter that could be mistaken for others.
const SIGNS: [&str; 13] = [
    "...", "===", "!==", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "++", "--",
];

/// Words that a bracket after them does not belong to.
const STATEMENTS: [&str; 18] = [
    "await", "case", "catch", "delete", "do", "else", "for", "if", "in", "new", "of", "return",
    "switch", "throw", "typeof", "void", "while", "yield",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Word,
    Text,
    Number,
    Pattern,
    /// `.` or `?.`
    Dot,
    Sign,
}

#[derive(Clone, Debug)]
pub(super) struct Piece {
    pub(super) range: Range<usize>,
    pub(super) part: Part,
}

/// What the script ends in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    Code,
    /// A string, which is the last piece.
    Text,
    /// A comment or a regular expression.
    Other,
}

pub(super) struct Parts<'a> {
    pub(super) text: &'a str,
    pub(super) pieces: Vec<Piece>,
    /// The innermost bracket around each piece.
    parents: Vec<Option<usize>>,
    /// The bracket that belongs to each bracket.
    partners: Vec<Option<usize>>,
    /// The innermost bracket around the end.
    pub(super) inside: Option<usize>,
    pub(super) end: End,
}

impl<'a> Parts<'a> {
    pub(super) fn new(text: &'a str, end: usize) -> Self {
        let mut parts = Self {
            text: &text[..end],
            pieces: Vec::new(),
            parents: Vec::new(),
            partners: Vec::new(),
            inside: None,
            end: End::Code,
        };
        let mut start = Some(0);
        while let Some(from) = start {
            start = parts.read(from);
        }
        parts.match_brackets();
        parts
    }

    /// Read on from a position. If that ends in a `${` of a template, returns
    /// where the code in it starts.
    fn read(&mut self, from: usize) -> Option<usize> {
        let text = &self.text[from..];
        for (range, token) in tokens(text, Language::Script) {
            let content = &text[range.clone()];
            let last = range.end == text.len();
            let range = from + range.start..from + range.end;
            let part = match token {
                Token::Plain => {
                    self.read_plain(range);
                    continue;
                }
                Token::Comment => {
                    if last && !(content.starts_with("/*") && closes_comment(content)) {
                        self.end = End::Other;
                    }
                    continue;
                }
                Token::Text | Token::Key | Token::Reference => {
                    if last && !is_closed(content) {
                        let code = content.starts_with('`').then(|| hole(content)).flatten();
                        if let Some(code) = code {
                            self.pieces.push(Piece {
                                range: range.start..range.start + code,
                                part: Part::Text,
                            });
                            return Some(range.start + code);
                        }
                        self.end = End::Text;
                    }
                    Part::Text
                }
                Token::Pattern => {
                    if last && !is_closed_pattern(content) {
                        self.end = End::Other;
                    }
                    Part::Pattern
                }
                Token::Number => Part::Number,
                Token::Keyword => Part::Word,
            };
            self.pieces.push(Piece { range, part });
        }
        None
    }

    fn read_plain(&mut self, range: Range<usize>) {
        let mut at = range.start;
        while let Some(first) = self.text[at..range.end].chars().next() {
            let rest = &self.text[at..range.end];
            let in_word = |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '$');
            let (length, part) = if first.is_whitespace() {
                at += first.len_utf8();
                continue;
            } else if in_word(first) {
                let end = rest.find(|letter| !in_word(letter));
                (end.unwrap_or(rest.len()), Part::Word)
            } else if let Some(sign) = SIGNS.iter().find(|sign| rest.starts_with(**sign)) {
                (sign.len(), Part::Sign)
            } else if rest.starts_with("?.") {
                (2, Part::Dot)
            } else if first == '.' {
                (1, Part::Dot)
            } else {
                (first.len_utf8(), Part::Sign)
            };
            let range = at..at + length;
            at = range.end;
            self.pieces.push(Piece { range, part });
        }
    }

    fn match_brackets(&mut self) {
        let mut open: Vec<usize> = Vec::new();
        self.partners = vec![None; self.pieces.len()];
        for at in 0..self.pieces.len() {
            let sign = self.sign(at);
            if matches!(sign, "}" | "]" | ")") {
                let fits = |opener: &usize| {
                    let opener = self.sign(*opener).chars().next();
                    opener.and_then(closer) == sign.chars().next()
                };
                // What was left open in between ends as well.
                if let Some(depth) = open.iter().rposition(fits) {
                    self.partners[at] = Some(open[depth]);
                    self.partners[open[depth]] = Some(at);
                    open.truncate(depth);
                }
            }
            self.parents.push(open.last().copied());
            if matches!(sign, "{" | "[" | "(") {
                open.push(at);
            }
        }
        self.inside = open.last().copied();
    }

    pub(super) fn len(&self) -> usize {
        self.pieces.len()
    }

    pub(super) fn part(&self, at: usize) -> Option<Part> {
        self.pieces.get(at).map(|piece| piece.part)
    }

    pub(super) fn content(&self, at: usize) -> &'a str {
        let piece = self.pieces.get(at);
        piece.map_or("", |piece| &self.text[piece.range.clone()])
    }

    fn content_of(&self, at: usize, part: Part) -> &'a str {
        if self.part(at) == Some(part) {
            self.content(at)
        } else {
            ""
        }
    }

    /// The sign at a place, or nothing if it is something else.
    pub(super) fn sign(&self, at: usize) -> &'a str {
        self.content_of(at, Part::Sign)
    }

    /// The word at a place, or nothing if it is something else.
    pub(super) fn word(&self, at: usize) -> &'a str {
        self.content_of(at, Part::Word)
    }

    pub(super) fn sign_before(&self, at: usize) -> &'a str {
        at.checked_sub(1).map_or("", |at| self.sign(at))
    }

    pub(super) fn word_before(&self, at: usize) -> &'a str {
        at.checked_sub(1).map_or("", |at| self.word(at))
    }

    pub(super) fn dot_before(&self, at: usize) -> bool {
        at > 0 && self.part(at - 1) == Some(Part::Dot)
    }

    pub(super) fn parent(&self, at: usize) -> Option<usize> {
        self.parents.get(at).copied().flatten()
    }

    pub(super) fn partner(&self, at: usize) -> Option<usize> {
        self.partners.get(at).copied().flatten()
    }

    /// Whether what a bracket opens goes on until `limit`.
    pub(super) fn is_open(&self, bracket: usize, limit: usize) -> bool {
        bracket < limit && self.partner(bracket).is_none_or(|end| end >= limit)
    }

    /// The braces around a place.
    pub(super) fn block(&self, at: usize) -> Option<usize> {
        let around = std::iter::successors(self.parent(at), |at| self.parent(*at));
        around.into_iter().find(|at| self.sign(*at) == "{")
    }

    /// How many commas are between a bracket and a place directly in it.
    pub(super) fn index_in(&self, bracket: usize, at: usize) -> usize {
        let between = bracket + 1..at;
        let commas = between
            .filter(|place| self.sign(*place) == "," && self.parent(*place) == Some(bracket));
        commas.count()
    }

    /// Whether a bracket after this calls or indexes it.
    pub(super) fn is_value(&self, at: usize) -> bool {
        match self.part(at) {
            Some(Part::Word) => self.dot_before(at) || !STATEMENTS.contains(&self.word(at)),
            _ => matches!(self.sign(at), ")" | "]"),
        }
    }

    /// Whether there is a line break before a place.
    pub(super) fn starts_line(&self, at: usize) -> bool {
        let Some(piece) = self.pieces.get(at) else {
            return true;
        };
        let before = at.checked_sub(1).map_or(0, |at| self.pieces[at].range.end);
        before == 0 || self.text[before..piece.range.start].contains('\n')
    }
}

fn closes_comment(comment: &str) -> bool {
    comment.len() > 3 && comment.ends_with("*/")
}

/// Where the code starts in an unfinished template that ends in `${…`.
fn hole(template: &str) -> Option<usize> {
    let mut start = None;
    let (mut depth, mut escaped) = (0, false);
    for (at, letter) in template.char_indices() {
        match (start, letter) {
            (None, _) if escaped => escaped = false,
            (None, '\\') => escaped = true,
            (None, '{') if template[..at].ends_with('$') => (start, depth) = (Some(at + 1), 0),
            (Some(_), '{') => depth += 1,
            (Some(_), '}') if depth == 0 => start = None,
            (Some(_), '}') => depth -= 1,
            _ => {}
        }
    }
    start
}
