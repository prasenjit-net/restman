//! Checking and indenting JSON with references in it.
use super::{Problem, reference};
use std::ops::Range;

/// What may come next.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Value,
    /// After `[`.
    ValueOrEnd,
    /// After a comma in an object.
    Key,
    /// After `{`.
    KeyOrEnd,
    Colon,
    CommaOrEnd,
}

/// The first mistake, if any.
pub(super) fn problem(text: &str) -> Option<Problem> {
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut next = Next::Value;
    let mut comma = 0;
    let mut at = 0;
    loop {
        let rest = &text[at..];
        let space = rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
        at += space;
        let rest = &text[at..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        let here = at..at + first.len_utf8();
        let wrong = |message: &str| Some(Problem::new(here.clone(), message));
        if rest.starts_with("//") || rest.starts_with("/*") {
            return wrong("JSON has no comments");
        }
        if next == Next::CommaOrEnd {
            let Some((opener, _)) = open.last() else {
                return wrong("Nothing may follow the end of the JSON");
            };
            let object = *opener == '{';
            match (first, object) {
                (',', _) => {
                    comma = at;
                    next = if object { Next::Key } else { Next::Value };
                }
                ('}', true) | (']', false) => {
                    open.pop();
                }
                (_, true) => return wrong("Expected a comma or }"),
                (_, false) => return wrong("Expected a comma or ]"),
            }
            at += 1;
            continue;
        }
        if next == Next::Colon {
            if first != ':' {
                return wrong("Expected a colon after the property name");
            }
            next = Next::Value;
            at += 1;
            continue;
        }
        let closes = matches!(
            (first, next, open.last()),
            ('}', Next::KeyOrEnd, _) | (']', Next::ValueOrEnd, _)
        );
        if closes {
            open.pop();
            next = Next::CommaOrEnd;
            at += 1;
            continue;
        }
        if matches!(first, '}' | ']') && text[comma..].starts_with(',') && {
            let between = &text[comma + 1..at];
            between.trim().is_empty()
        } {
            return Some(Problem::new(comma..comma + 1, "Remove this comma"));
        }
        if matches!(next, Next::Key | Next::KeyOrEnd) {
            if first == '"' {
                at += match string(rest) {
                    Ok(length) => length,
                    Err((range, message)) => return Some(shifted(range, message, at)),
                };
                next = Next::Colon;
            } else if let Some(length) = reference(rest) {
                at += length;
                // It may stand for a name, or for whole properties.
                let named = text[at..].trim_start().starts_with(':');
                next = if named { Next::Colon } else { Next::CommaOrEnd };
            } else {
                return wrong("Expected a property name in quotes");
            }
            continue;
        }
        match first {
            '"' => {
                at += match string(rest) {
                    Ok(length) => length,
                    Err((range, message)) => return Some(shifted(range, message, at)),
                };
                next = Next::CommaOrEnd;
            }
            '{' | '[' if reference(rest).is_none() => {
                open.push((first, at));
                next = if first == '{' {
                    Next::KeyOrEnd
                } else {
                    Next::ValueOrEnd
                };
                at += 1;
            }
            _ => {
                let (length, referring) = word(rest);
                if length == 0 {
                    return wrong("Expected a value");
                }
                let word = &rest[..length];
                if !referring && !matches!(word, "true" | "false" | "null") && !is_number(word) {
                    let message = if word.starts_with(|first: char| first.is_alphabetic()) {
                        "Text has to be in quotes"
                    } else {
                        "This is not a number"
                    };
                    return Some(Problem::new(at..at + length, message));
                }
                at += length;
                next = Next::CommaOrEnd;
            }
        }
    }
    if let Some((opener, at)) = open.last() {
        let message = format!("This {opener} is not closed");
        return Some(Problem::new(*at..at + 1, message));
    }
    (next == Next::Value).then(|| Problem::new(at..at, "Expected a value"))
}

fn shifted(range: Range<usize>, message: &str, by: usize) -> Problem {
    Problem::new(range.start + by..range.end + by, message)
}

/// Length of the string at the start, or what is wrong with it.
fn string(text: &str) -> Result<usize, (Range<usize>, &'static str)> {
    let mut letters = text.char_indices().skip(1);
    while let Some((at, letter)) = letters.next() {
        match letter {
            '"' => return Ok(at + 1),
            '\n' => return Err((0..at, "This text has no closing quote")),
            '\\' => match letters.next() {
                Some((_, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't')) => {}
                Some((_, 'u')) => {
                    for _ in 0..4 {
                        if !letters
                            .next()
                            .is_some_and(|(_, hex)| hex.is_ascii_hexdigit())
                        {
                            return Err((at..at + 2, "\\u needs four hexadecimal digits"));
                        }
                    }
                }
                _ => return Err((at..at + 1, "A backslash is written as \\\\")),
            },
            control if control < ' ' => {
                let message = "Tabs and other control characters have to be escaped, as in \\t";
                return Err((at..at + 1, message));
            }
            _ => {}
        }
    }
    Err((0..text.len(), "This text has no closing quote"))
}

/// Length of the run of letters, digits and references at the start, and
/// whether it has any references.
fn word(text: &str) -> (usize, bool) {
    let mut at = 0;
    let mut referring = false;
    while let Some(next) = text[at..].chars().next() {
        if let Some(length) = reference(&text[at..]) {
            at += length;
            referring = true;
        } else if next.is_alphanumeric() || matches!(next, '+' | '-' | '.' | '_' | '$') {
            at += next.len_utf8();
        } else {
            break;
        }
    }
    (at, referring)
}

fn is_number(text: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|digit| digit.is_ascii_digit());
    let text = text.strip_prefix('-').unwrap_or(text);
    let (text, exponent) = match text.split_once(['e', 'E']) {
        Some((text, exponent)) => (text, exponent.strip_prefix(['+', '-']).unwrap_or(exponent)),
        None => (text, "0"),
    };
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let zero = whole.len() > 1 && whole.starts_with('0');
    digits(whole) && !zero && digits(fraction) && digits(exponent)
}

/// Indent JSON that has no mistakes. Works on the text itself so that numbers,
/// escapes and duplicate keys stay exactly as they are.
pub(crate) fn indent(text: &str) -> String {
    let text = text.trim();
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0_usize;
    let mut at = 0;
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(first) = text[at..].chars().next() {
        let rest = &text[at..];
        if let Some(length) = reference(rest) {
            out.push_str(&rest[..length]);
            at += length;
            continue;
        }
        at += first.len_utf8();
        match first {
            '"' => {
                let length = string(rest).unwrap_or(rest.len());
                out.push_str(&rest[..length]);
                at += length - 1;
            }
            '{' | '[' => {
                out.push(first);
                at += text[at..].len() - text[at..].trim_start().len();
                if let Some(end @ ('}' | ']')) = text[at..].chars().next() {
                    out.push(end);
                    at += 1;
                } else {
                    depth += 1;
                    new_line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                new_line(&mut out, depth);
                out.push(first);
            }
            ',' => {
                out.push(',');
                new_line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            space if space.is_whitespace() => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> Option<(String, String)> {
        let problem = problem(text)?;
        Some((text[problem.range].to_owned(), problem.message))
    }

    #[test]
    fn agrees_with_serde_about_what_is_json() {
        let pieces = [
            "{",
            "}",
            "[",
            "]",
            ",",
            ":",
            "\"a\"",
            "1",
            "-0.5e+3",
            "01",
            "1.",
            "true",
            "nul",
            "\"\\u00e9\"",
            "\"\\x\"",
            " ",
            "\n",
            "\"",
        ];
        // Every text of up to four of these.
        let mut texts = vec![String::new()];
        let mut from = 0;
        for _ in 0..4 {
            let until = texts.len();
            for index in from..until {
                for piece in pieces {
                    texts.push(format!("{}{piece}", texts[index]));
                }
            }
            from = until;
        }
        for text in [
            "{\"a\":[1,{\"b\":null}],\"c\":{}}",
            "[[],{},\"\\\"\"]",
            "[1,2,]",
        ] {
            texts.push(text.into());
        }
        for text in &texts {
            // `{{}}` is a reference that still needs its name.
            if text.trim().is_empty() || text.contains("{{") {
                continue;
            }
            let valid = serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok();
            assert_eq!(problem(text).is_none(), valid, "{text:?}");
        }
    }

    #[test]
    fn references_are_never_mistakes() {
        for text in [
            "{{body}}",
            "{\"id\": {{id}}, \"n\": -{{n}}.5, \"list\": [{{a}}, {{b}}{{c}}]}",
            "{{{members}}}",
            "{{{name}}: 1, \"x\": \"{{y}}\", {{more}}}",
            "{\"a\":{{b}}}",
        ] {
            assert_eq!(problem(text), None, "{text}");
        }
    }

    #[test]
    fn mistakes_are_explained_where_they_are() {
        for (text, place, says) in [
            ("{\"a\": 1,\n}", ",", "Remove this comma"),
            ("{\"a\" 1}", "1", "Expected a colon"),
            ("{\"a\": 1 \"b\": 2}", "\"", "Expected a comma or }"),
            ("[1 2]", "2", "Expected a comma or ]"),
            ("{a: 1}", "a", "Expected a property name in quotes"),
            ("{\"a\": yes}", "yes", "Text has to be in quotes"),
            ("{\"a\": \"b\n}", "\"b", "no closing quote"),
            ("{\"a\": [1}", "}", "Expected a comma or ]"),
            ("{\"a\": {\"b\": 1}", "{", "This { is not closed"),
            ("{} {}", "{", "Nothing may follow"),
            ("{} // x", "/", "no comments"),
            ("[007]", "007", "not a number"),
        ] {
            let (found, message) = message(text).unwrap();
            assert_eq!(found, place, "{text}");
            assert!(message.contains(says), "{text}: {message}");
        }
    }

    #[test]
    fn references_survive_indenting() {
        assert_eq!(
            indent("{\"a\":{{b}},\"c\":[{{d}},\"{{e}}\"],{{more}}}"),
            "{\n  \"a\": {{b}},\n  \"c\": [\n    {{d}},\n    \"{{e}}\"\n  ],\n  {{more}}\n}"
        );
    }
}
