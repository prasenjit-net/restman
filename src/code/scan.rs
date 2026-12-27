//! Where strings, comments and brackets are.
use super::xml::{self, Kind};
use crate::format::{Language, Token, tokens};
use std::ops::Range;

/// What a position is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Code,
    /// A string, given with its quotes.
    Text(Range<usize>),
    /// Or a regular expression.
    Comment,
    Reference,
}

/// Source text of a language with brackets.
pub(super) struct Scan<'a> {
    text: &'a str,
    pub(super) tokens: Vec<(Range<usize>, Token)>,
    pub(super) pairs: Vec<(usize, usize)>,
    /// Opening brackets that nothing closes, the innermost last.
    pub(super) unclosed: Vec<usize>,
}

impl<'a> Scan<'a> {
    pub(super) fn new(text: &'a str, language: Language) -> Self {
        let tokens = tokens(text, language);
        let mut pairs = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        for (range, _) in tokens.iter().filter(|(_, token)| *token == Token::Plain) {
            for (at, letter) in text[range.clone()].char_indices() {
                let at = range.start + at;
                match letter {
                    '{' | '[' | '(' => open.push(at),
                    '}' | ']' | ')' => {
                        let fits = open.last().copied().filter(|&opener| {
                            closer(text[opener..].chars().next().unwrap_or_default())
                                == Some(letter)
                        });
                        if let Some(opener) = fits {
                            open.pop();
                            pairs.push((opener, at));
                        }
                    }
                    _ => {}
                }
            }
        }
        Self {
            text,
            tokens,
            pairs,
            unclosed: open,
        }
    }

    pub(super) fn place(&self, at: usize) -> Place {
        let index = self.tokens.partition_point(|(range, _)| range.end < at);
        for (range, token) in self.tokens[index..].iter().take(2) {
            let inside = range.start < at && at < range.end;
            let at_end = at == range.end;
            let content = &self.text[range.clone()];
            match token {
                Token::Text | Token::Key if inside || (at_end && !is_closed(content)) => {
                    return Place::Text(range.clone());
                }
                Token::Comment if inside || (at_end && !content.ends_with("*/")) => {
                    return Place::Comment;
                }
                Token::Pattern if inside || (at_end && !is_closed_pattern(content)) => {
                    return Place::Comment;
                }
                Token::Reference if inside => return Place::Reference,
                _ => {}
            }
        }
        Place::Code
    }

    /// The innermost bracket that is open at a position.
    pub(super) fn opener(&self, at: usize) -> Option<usize> {
        let around = self
            .pairs
            .iter()
            .filter(|(open, close)| *open < at && at <= *close);
        let unclosed = self.unclosed.iter().filter(|open| **open < at);
        around.map(|(open, _)| *open).chain(unclosed.copied()).max()
    }
}

pub(super) fn closer(opener: char) -> Option<char> {
    match opener {
        '{' => Some('}'),
        '[' => Some(']'),
        '(' => Some(')'),
        _ => None,
    }
}

/// Whether a string literal has its closing quote.
pub(super) fn is_closed(literal: &str) -> bool {
    if literal.starts_with("\"\"\"") {
        return literal.len() > 5 && literal.ends_with("\"\"\"");
    }
    let mut letters = literal.chars();
    let quote = letters.next();
    let mut escaped = false;
    let mut closed = false;
    for letter in letters {
        closed = !escaped && Some(letter) == quote;
        escaped = !escaped && letter == '\\';
    }
    closed
}

/// Whether a regular expression has its closing slash.
pub(super) fn is_closed_pattern(literal: &str) -> bool {
    let end = literal.trim_end_matches(|flag: char| flag.is_ascii_alphabetic());
    let end = end.strip_suffix('/').filter(|content| content.len() > 1);
    // An odd number of backslashes makes the last slash part of it.
    end.is_some_and(|content| {
        let content = content.as_bytes().iter().rev();
        content.take_while(|&&byte| byte == b'\\').count() % 2 == 0
    })
}

/// The brackets or tag names that belong together, if the cursor is at one.
pub(crate) fn matching(text: &str, cursor: usize, language: Language) -> Option<[Range<usize>; 2]> {
    match language {
        Language::Json | Language::JavaScript | Language::Script | Language::GraphQl => {
            let next = text[cursor..].starts_with(['{', '}', '[', ']', '(', ')']);
            let last = text[..cursor].ends_with(['{', '}', '[', ']', '(', ')']);
            if !next && !last {
                return None;
            }
            let scan = Scan::new(text, language);
            let pair = |at: usize| {
                let found = |(open, close): &&(usize, usize)| *open == at || *close == at;
                scan.pairs.iter().find(found).copied()
            };
            let pair = next.then(|| pair(cursor)).flatten();
            let (open, close) = pair.or_else(|| {
                let last = last.then(|| cursor - 1)?;
                let found = |(open, close): &&(usize, usize)| *open == last || *close == last;
                scan.pairs.iter().find(found).copied()
            })?;
            Some([open..open + 1, close..close + 1])
        }
        Language::Xml => {
            let pieces = xml::scan(text);
            let pairs = xml::pairs(text, &pieces).pairs;
            let name = |index: usize| match &pieces[index].kind {
                Kind::Open { name, .. } | Kind::Close { name } => name.clone(),
                _ => 0..0,
            };
            let touches = |index: usize| {
                let range = &pieces[index].range;
                range.start <= cursor && cursor <= range.end
            };
            // Between two tags, the one that starts there.
            let (open, close) = pairs
                .into_iter()
                .filter(|(open, close)| touches(*open) || touches(*close))
                .max_by_key(|(open, close)| {
                    let start = |index: usize| pieces[index].range.start;
                    [*close, *open]
                        .into_iter()
                        .filter(|index| touches(*index))
                        .map(start)
                        .max()
                })?;
            Some([name(open), name(close)])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The matching parts, with the cursor at `|`.
    fn matched(marked: &str, language: Language) -> Option<[usize; 2]> {
        let cursor = marked.find('|').unwrap();
        let text = marked.replacen('|', "", 1);
        matching(&text, cursor, language).map(|ranges| ranges.map(|range| range.start))
    }

    #[test]
    fn brackets_match_outside_strings() {
        let json = Language::Json;
        assert_eq!(matched("|{\"a}\": [1]}", json), Some([0, 10]));
        assert_eq!(matched("{\"a}\": [1]|}", json), Some([0, 10]));
        assert_eq!(matched("{\"a}\": [1]}|", json), Some([0, 10]));
        assert_eq!(matched("{\"a}|\": [1]}", json), None);
        assert_eq!(matched("{\"a}\": |[1}", json), None);
        assert_eq!(matched("{\"a\": {|{b}}}", json), None, "a reference");
        assert_eq!(matched("f(|) // )", Language::JavaScript), Some([1, 2]));
    }

    #[test]
    fn tags_match_by_nesting() {
        let xml = Language::Xml;
        assert_eq!(matched("<a><|a/><a></a></a>", xml), None, "closes itself");
        assert_eq!(matched("<|a><a/><a></a></a>", xml), Some([1, 16]));
        assert_eq!(matched("<a><a/><a>|</a></a>", xml), Some([8, 12]));
        assert_eq!(matched("<a><a/><a></a>|</a>", xml), Some([1, 16]));
        assert_eq!(matched("<a>te|xt</a>", xml), None);
    }
}
