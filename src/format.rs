//! Turns response bodies and source text into something readable.
use serde::de::IgnoredAny;
use std::ops::Range;

/// Longer lines are broken for display; laying out a megabyte in one row would
/// stall the window.
const MAX_LINE: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Language {
    Json,
    JavaScript,
    #[default]
    Plain,
}

/// A response body prepared for display.
#[derive(Default)]
pub(crate) struct BodyText {
    pub(crate) language: Language,
    /// As received, in lines. Empty for binary content.
    pub(crate) raw: Vec<String>,
    /// Indented, if the format is known.
    pub(crate) pretty: Option<Vec<String>>,
    pub(crate) binary: bool,
}

impl BodyText {
    pub(crate) fn new(content_type: Option<&str>, body: &[u8]) -> Self {
        let content_type = content_type.unwrap_or_default().to_ascii_lowercase();
        let latin1 = content_type.contains("charset=iso-8859-1");
        let text = match std::str::from_utf8(body) {
            Ok(text) if !text.contains('\0') => text.to_owned(),
            _ if latin1 => body.iter().map(|&byte| char::from(byte)).collect(),
            Err(_) if content_type.starts_with("text/") => {
                String::from_utf8_lossy(body).into_owned()
            }
            _ => {
                return Self {
                    binary: true,
                    ..Self::default()
                };
            }
        };
        // Many servers label JSON as plain text.
        let pretty = pretty_json(&text);
        let json = pretty.is_some() || content_type.contains("json");
        Self {
            language: if json {
                Language::Json
            } else {
                Language::Plain
            },
            raw: lines(&text),
            pretty: pretty.map(|text| lines(&text)),
            binary: false,
        }
    }
}

fn lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while rest.len() > MAX_LINE {
            let mut end = MAX_LINE;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            out.push(rest[..end].to_owned());
            rest = &rest[end..];
        }
        out.push(rest.to_owned());
    }
    out
}

/// Indent a JSON object or array. Works on the text itself so that numbers,
/// escapes and duplicate keys stay exactly as sent.
pub(crate) fn pretty_json(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('\u{feff}');
    if !text.starts_with(['{', '[']) || serde_json::from_str::<IgnoredAny>(text).is_err() {
        return None;
    }
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut characters = text.chars().peekable();
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(character) = characters.next() {
        if in_string {
            out.push(character);
            in_string = escaped || character != '"';
            escaped = !escaped && character == '\\';
            continue;
        }
        match character {
            '"' => {
                in_string = true;
                out.push('"');
            }
            '{' | '[' => {
                out.push(character);
                while characters.next_if(|next| next.is_whitespace()).is_some() {}
                if let Some(end) = characters.next_if(|next| matches!(next, '}' | ']')) {
                    out.push(end);
                } else {
                    depth += 1;
                    new_line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth -= 1;
                new_line(&mut out, depth);
                out.push(character);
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
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Plain,
    Key,
    Text,
    Number,
    Keyword,
    Comment,
    Reference,
}

const KEYWORDS: [&str; 34] = [
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "of",
    "return",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "var",
    "while",
    "yield",
];

/// Split source text into colored pieces that together cover all of it.
pub(crate) fn tokens(text: &str, language: Language) -> Vec<(Range<usize>, Token)> {
    let mut tokens: Vec<(Range<usize>, Token)> = Vec::new();
    let mut position = 0;
    while let Some(first) = text[position..].chars().next() {
        let rest = &text[position..];
        let script = language == Language::JavaScript;
        let word = |rest: &str| {
            rest.find(|next: char| !next.is_alphanumeric() && next != '_' && next != '$')
                .unwrap_or(rest.len())
        };
        let (length, token) = if let Some(end) = rest
            .starts_with("{{")
            .then(|| rest.find("}}"))
            .flatten()
            .filter(|&end| !rest[2..end].contains(['{', '}', '\n']))
        {
            (end + 2, Token::Reference)
        } else if language == Language::Plain {
            let next = rest[first.len_utf8()..].find("{{");
            (
                next.map_or(rest.len(), |at| at + first.len_utf8()),
                Token::Plain,
            )
        } else if first == '"' || (script && matches!(first, '\'' | '`')) {
            let end = string_end(rest, first);
            let key = language == Language::Json && rest[end..].trim_start().starts_with(':');
            (end, if key { Token::Key } else { Token::Text })
        } else if script && rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), Token::Comment)
        } else if script && rest.starts_with("/*") {
            let end = rest[2..].find("*/").map_or(rest.len(), |at| at + 4);
            (end, Token::Comment)
        } else if first.is_ascii_digit() {
            let number = |next: char| !next.is_ascii_alphanumeric() && next != '.';
            (rest.find(number).unwrap_or(rest.len()), Token::Number)
        } else if first.is_alphabetic() || matches!(first, '_' | '$') {
            let end = word(rest);
            let keyword = KEYWORDS.contains(&&rest[..end]);
            (
                end,
                if keyword {
                    Token::Keyword
                } else {
                    Token::Plain
                },
            )
        } else {
            (first.len_utf8(), Token::Plain)
        };
        let range = position..position + length;
        position = range.end;
        match tokens.last_mut() {
            Some((last, kind)) if *kind == token && token == Token::Plain => last.end = range.end,
            _ => tokens.push((range, token)),
        }
    }
    tokens
}

/// Length of the string literal at the start, or of its line if unterminated.
fn string_end(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (index, character) in text.char_indices().skip(1) {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\n' if quote != '`' => return index,
            _ if character == quote => return index + 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_indented_without_touching_its_values() {
        assert_eq!(
            pretty_json(
                r#" {"a":[1.0,12345678901234567890123,{}, [ ]],"b\"}":"x\\","c":{"d":null}} "#
            )
            .unwrap(),
            "{\n  \"a\": [\n    1.0,\n    12345678901234567890123,\n    {},\n    []\n  ],\n  \"b\\\"}\": \"x\\\\\",\n  \"c\": {\n    \"d\": null\n  }\n}"
        );
        assert!(pretty_json("{broken").is_none());
        assert!(pretty_json("12").is_none());
    }

    #[test]
    fn bodies_are_classified() {
        let json = BodyText::new(Some("text/plain"), b"[1]");
        assert_eq!(json.language, Language::Json);
        assert_eq!(json.pretty.unwrap().len(), 3);
        assert!(BodyText::new(Some("image/png"), b"\x89PNG\0").binary);
        assert_eq!(
            BodyText::new(Some("text/html; charset=ISO-8859-1"), b"caf\xe9").raw,
            ["café"]
        );
        let long = "é".repeat(MAX_LINE);
        let wrapped = BodyText::new(None, long.as_bytes()).raw;
        assert_eq!(wrapped.len(), 2);
        assert_eq!(wrapped.concat(), long);
    }

    #[test]
    fn tokens_cover_the_text() {
        let script = "const a = 'it\\'s'; // é\npm.test(`x\n${1}`, 0x1F); /* open";
        for language in [Language::Json, Language::JavaScript, Language::Plain] {
            for text in [
                script,
                "",
                "{{a}} {{",
                "{\"k\" : \"v\", \"n\":-1.5}",
                "\"open",
                "é\"ü",
            ] {
                let tokens = tokens(text, language);
                let joined: String = tokens
                    .iter()
                    .map(|(range, _)| &text[range.clone()])
                    .collect();
                assert_eq!(joined, text);
            }
        }
        let kinds: Vec<_> = tokens("{\"k\": \"{{v}}\", \"n\": 1}", Language::Json)
            .into_iter()
            .map(|(_, kind)| kind)
            .filter(|kind| *kind != Token::Plain)
            .collect();
        assert_eq!(kinds, [Token::Key, Token::Text, Token::Key, Token::Number]);
    }
}
