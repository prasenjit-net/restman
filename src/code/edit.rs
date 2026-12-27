//! What typing does beyond adding the letter: closing, skipping and indenting.
use super::{
    scan::{Place, Scan, closer},
    xml::{self, Attribute, Kind, Piece},
};
use crate::format::Language;
use std::ops::Range;

/// A change to a text, and what is selected after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub(crate) replace: Range<usize>,
    pub(crate) with: String,
    /// In the changed text.
    pub(crate) selection: Range<usize>,
}

impl Edit {
    /// Replace a range and put the cursor `back` bytes before the end of what
    /// was inserted.
    pub(crate) fn new(replace: Range<usize>, with: impl Into<String>, back: usize) -> Self {
        let with = with.into();
        let cursor = replace.start + with.len() - back;
        Self {
            replace,
            with,
            selection: cursor..cursor,
        }
    }

    /// Only move the cursor.
    fn skip(to: usize) -> Self {
        Self::new(to..to, "", 0)
    }

    pub(crate) fn apply(&self, text: &str) -> String {
        let (before, after) = (&text[..self.replace.start], &text[self.replace.end..]);
        [before, &self.with, after].concat()
    }
}

fn has_brackets(language: Language) -> bool {
    matches!(
        language,
        Language::Json | Language::JavaScript | Language::Script | Language::GraphQl
    )
}

/// What typing a letter does, unless it is just added.
pub(crate) fn typed(
    text: &str,
    selection: Range<usize>,
    letter: char,
    language: Language,
) -> Option<Edit> {
    if !has_brackets(language) && language != Language::Xml {
        return None;
    }
    let cursor = selection.start;
    if selection.is_empty() {
        if letter == '}' && in_reference(text, cursor) {
            return Some(Edit::skip(cursor + 1));
        }
        // The second brace of a reference, where braces mean nothing else.
        let (before, after) = (&text[..cursor], &text[cursor..]);
        let second = letter == '{' && before.ends_with('{') && !before.ends_with("{{");
        let free = !after.starts_with(['{', '}']) && !starts_word(after);
        if second && free && (language == Language::Xml || !is_code(text, cursor, language)) {
            return Some(Edit::new(selection, "{}}", 2));
        }
    }
    if language == Language::Xml {
        typed_in_xml(text, selection, letter)
    } else {
        typed_in_code(text, selection, letter, language)
    }
}

fn is_code(text: &str, at: usize, language: Language) -> bool {
    Scan::new(text, language).place(at) == Place::Code
}

fn starts_word(text: &str) -> bool {
    text.starts_with(|next: char| next.is_alphanumeric() || next == '_' || next == '$')
}

/// Whether the next letter is one of the braces closing a reference.
fn in_reference(text: &str, cursor: usize) -> bool {
    let (before, after) = (&text[..cursor], &text[cursor..]);
    let Some(start) = before.rfind("{{") else {
        return false;
    };
    let name = &before[start + 2..];
    let (name, needed) = match name.strip_suffix('}') {
        Some(name) => (name, "}"),
        None => (name, "}}"),
    };
    !name.contains(['{', '}', '\n']) && after.starts_with(needed)
}

fn typed_in_code(
    text: &str,
    selection: Range<usize>,
    letter: char,
    language: Language,
) -> Option<Edit> {
    let quote = match language {
        Language::JavaScript | Language::Script => matches!(letter, '"' | '\'' | '`'),
        _ => letter == '"',
    };
    let pair = closer(letter).or_else(|| quote.then_some(letter));
    let closing = matches!(letter, '}' | ']' | ')');
    if pair.is_none() && !closing {
        return None;
    }
    let cursor = selection.start;
    let (before, after) = (&text[..cursor], &text[selection.end..]);
    let scan = Scan::new(text, language);
    let place = scan.place(cursor);
    if let (Place::Text(range), true) = (&place, quote && selection.is_empty()) {
        let last = cursor + 1 == range.end && super::scan::is_closed(&text[range.clone()]);
        return (last && after.starts_with(letter)).then(|| Edit::skip(cursor + 1));
    }
    if place != Place::Code {
        return None;
    }
    if closing {
        if !selection.is_empty() {
            return None;
        }
        // One that is missing elsewhere is added rather than skipped.
        if after.starts_with(letter) && scan.unclosed.is_empty() {
            return Some(Edit::skip(cursor + 1));
        }
        let start = line_start(text, cursor);
        let opener = scan.opener(cursor)?;
        let fits = closer(text[opener..].chars().next()?) == Some(letter);
        if !fits || !text[start..cursor].trim().is_empty() || start <= opener {
            return None;
        }
        let with = format!("{}{letter}", indentation(text, opener));
        return Some(Edit::new(start..cursor, with, 0));
    }
    let pair = pair?;
    if !selection.is_empty() {
        let inner = &text[selection.clone()];
        let mut edit = Edit::new(selection.clone(), format!("{letter}{inner}{pair}"), 0);
        edit.selection = selection.start + 1..selection.end + 1;
        return Some(edit);
    }
    // An apostrophe in a word opens nothing.
    if quote && before.ends_with(|last: char| last.is_alphanumeric() || last == '_') {
        return None;
    }
    let free = after.chars().next().is_none_or(|next| {
        next.is_whitespace() || matches!(next, '}' | ']' | ')' | ',' | ';' | ':')
    });
    free.then(|| Edit::new(selection, format!("{letter}{pair}"), pair.len_utf8()))
}

fn typed_in_xml(text: &str, selection: Range<usize>, letter: char) -> Option<Edit> {
    if !selection.is_empty() {
        return None;
    }
    let cursor = selection.start;
    let after = &text[cursor..];
    let pieces = xml::scan(text);
    let inside = pieces.iter().enumerate().find(|(_, piece)| {
        let ends = cursor < piece.range.end || (cursor == piece.range.end && !piece.complete);
        piece.range.start < cursor && ends
    });
    let (index, piece) = inside?;
    match &piece.kind {
        // Typing the closing tag that is already there.
        Kind::Close { name } if piece.complete && after.starts_with(letter) => {
            let paired = |(_, close): &(usize, usize)| *close == index;
            let known = xml::pairs(text, &pieces).pairs.iter().any(paired);
            let expected = name.contains(&cursor) || letter == '>';
            (known && expected).then(|| Edit::skip(cursor + letter.len_utf8()))
        }
        Kind::Open {
            name, attributes, ..
        } => typed_in_tag(text, cursor, letter, piece, name, attributes),
        _ => None,
    }
}

fn typed_in_tag(
    text: &str,
    cursor: usize,
    letter: char,
    piece: &Piece,
    name: &Range<usize>,
    attributes: &[Attribute],
) -> Option<Edit> {
    let (before, after) = (&text[..cursor], &text[cursor..]);
    let value = attributes.iter().find_map(|attribute| {
        let value = attribute.value.clone()?;
        let inside = value.start < cursor && (cursor < value.end || !attribute.closed);
        (inside && cursor <= value.end).then_some((value, attribute.closed))
    });
    if let Some((value, closed)) = value {
        let quote = text[value.clone()].starts_with(letter) && matches!(letter, '"' | '\'');
        return (quote && closed && cursor + 1 == value.end).then(|| Edit::skip(cursor + 1));
    }
    match letter {
        '"' | '\'' if before.ends_with('=') => {
            let free = after.starts_with(['>', '/', ' ', '\n', '\r', '<']) || after.is_empty();
            free.then(|| Edit::new(cursor..cursor, format!("{letter}{letter}"), 1))
        }
        '>' if piece.complete => (after.starts_with('>')).then(|| Edit::skip(cursor + 1)),
        '>' if !name.is_empty() && !before.ends_with('/') => {
            let name = &text[name.clone()];
            let closed = format!("{before}>{after}");
            let pieces = xml::scan(&closed);
            let mut unclosed = xml::pairs(&closed, &pieces).unclosed.into_iter();
            let missing = unclosed.any(|index| match &pieces[index].kind {
                Kind::Open { name: open, .. } => closed[open.clone()] == *name,
                _ => false,
            });
            let end = format!("></{name}>");
            missing.then(|| Edit::new(cursor..cursor, end.as_str(), end.len() - 1))
        }
        '/' if before.ends_with('<') => {
            // Look at the text as it was before the `<`.
            let start = cursor - 1;
            let old = [&text[..start], after].concat();
            let pieces = xml::scan(&old);
            let pairs = xml::pairs(&old, &pieces);
            let close = pairs.pairs.iter().map(|(_, close)| &pieces[*close]);
            if close.clone().any(|close| close.range.start == start) {
                // Go into the closing tag that is there.
                let mut edit = Edit::new(start..cursor, "", 0);
                edit.selection = start + 2..start + 2;
                return Some(edit);
            }
            let open = xml::scan(&text[..start]);
            let innermost = *xml::pairs(&text[..start], &open).unclosed.last()?;
            let missing = pairs
                .unclosed
                .iter()
                .any(|&index| pieces[index].range.start == open[innermost].range.start);
            let Kind::Open { name, .. } = &open[innermost].kind else {
                return None;
            };
            let name = &text[name.clone()];
            missing.then(|| Edit::new(cursor..cursor, format!("/{name}>"), name.len() + 1))
        }
        _ => None,
    }
}

/// What Backspace does, unless it just removes a letter.
pub(crate) fn backspace(text: &str, selection: Range<usize>, language: Language) -> Option<Edit> {
    if !selection.is_empty() || (!has_brackets(language) && language != Language::Xml) {
        return None;
    }
    let cursor = selection.start;
    let last = text[..cursor].chars().next_back()?;
    let next = text[cursor..].chars().next();
    let around = cursor - last.len_utf8()..cursor + next.map_or(0, char::len_utf8);
    let empty = match (last, next) {
        ('{', Some('}')) => language != Language::Xml || in_reference(text, cursor),
        ('[', Some(']')) | ('(', Some(')')) => {
            has_brackets(language) && is_code(text, cursor, language)
        }
        ('"' | '\'' | '`', Some(next)) if next == last => match language {
            Language::Xml => xml::scan(text).iter().any(|piece| match &piece.kind {
                Kind::Open { attributes, .. } => attributes
                    .iter()
                    .any(|attribute| attribute.value.as_ref() == Some(&around)),
                _ => false,
            }),
            _ => Scan::new(text, language).place(cursor) == Place::Text(around.clone()),
        },
        _ => false,
    };
    if empty {
        return Some(Edit::new(around, "", 0));
    }
    // Indentation goes a level at a time.
    let line = &text[line_start(text, cursor)..cursor];
    let unit = unit(text).len();
    let deep = line.len() > 1 && line.bytes().all(|byte| byte == b' ');
    let extra = (line.len().max(1) - 1) % unit + 1;
    (deep && unit > 1).then(|| Edit::new(cursor - extra..cursor, "", 0))
}

/// A new line, indented to where its text belongs.
pub(crate) fn enter(text: &str, selection: Range<usize>, language: Language) -> Option<Edit> {
    if !has_brackets(language) && language != Language::Xml {
        return None;
    }
    let start = line_start(text, selection.start);
    let space = |text: &str| text.len() - text.trim_start_matches([' ', '\t']).len();
    // Leave no spaces around the break.
    let end = selection.end + space(&text[selection.end..]);
    let line = &text[start..selection.start];
    let before = start + line.trim_end().len();
    let begin = if before == start {
        selection.start
    } else {
        before
    };
    let current = &text[start..start + space(line)];
    let deeper = || format!("\n{current}{}", unit(text));
    let same = || Edit::new(begin..end, format!("\n{current}"), 0);
    let split = || {
        let (inner, outer) = (deeper(), format!("\n{current}"));
        Edit::new(begin..end, format!("{inner}{outer}"), outer.len())
    };
    let level = |opener: usize| {
        let with = format!("\n{}", indentation(text, opener));
        Edit::new(begin..end, with, 0)
    };
    if language != Language::Xml {
        let scan = Scan::new(text, language);
        if scan.place(selection.start) != Place::Code {
            return Some(same());
        }
        let close = text[start..before].chars().next_back().and_then(closer);
        let next = text[end..].chars().next();
        return Some(match close {
            Some(close) if next == Some(close) => split(),
            Some(_) => Edit::new(begin..end, deeper(), 0),
            None if matches!(next, Some('}' | ']' | ')')) => match scan.opener(selection.start) {
                Some(opener) => level(opener),
                None => same(),
            },
            None => same(),
        });
    }
    let pieces = xml::scan(text);
    let pairs = xml::pairs(text, &pieces).pairs;
    let opens = |piece: &Piece| {
        let open = matches!(&piece.kind, Kind::Open { empty: false, name, .. } if !name.is_empty());
        open && piece.complete
    };
    let last = pieces.iter().position(|piece| piece.range.end == before);
    let last = last.filter(|&index| before > start && opens(&pieces[index]));
    let next = pieces.iter().position(|piece| piece.range.start == end);
    let next = next.and_then(|index| pairs.iter().find(|(_, close)| *close == index));
    if let Some(&(open, _)) = next {
        return Some(if last == Some(open) {
            split()
        } else {
            level(pieces[open].range.start)
        });
    }
    let in_tag = pieces.iter().any(|piece| {
        let tag = matches!(piece.kind, Kind::Open { .. });
        let first = piece.range.start >= start && piece.range.start < selection.start;
        tag && first
            && (selection.start < piece.range.end || !piece.complete)
            && selection.start <= piece.range.end
    });
    Some(if last.is_some() || in_tag {
        Edit::new(begin..end, deeper(), 0)
    } else {
        same()
    })
}

/// Tab and Shift+Tab: move the selected lines, or add indentation at the
/// cursor.
pub(crate) fn indent(
    text: &str,
    selection: Range<usize>,
    back: bool,
    language: Language,
) -> Option<Edit> {
    if !has_brackets(language) && language != Language::Xml {
        return None;
    }
    let unit = unit(text);
    let start = line_start(text, selection.start);
    if selection.is_empty() && !back {
        if unit == "\t" {
            return Some(Edit::new(selection, unit, 0));
        }
        let column = text[start..selection.start].chars().count();
        let fill = unit.len() - column % unit.len();
        return Some(Edit::new(selection, " ".repeat(fill), 0));
    }
    // A line of which nothing is selected stays.
    let last = if selection.end > selection.start && text[..selection.end].ends_with('\n') {
        selection.end - 1
    } else {
        selection.end
    };
    let end = text[last..]
        .find('\n')
        .map_or(text.len(), |length| last + length);
    let mut with = String::new();
    let mut moved = selection.clone();
    let mut at = start;
    for (index, line) in text[start..end].split('\n').enumerate() {
        if index > 0 {
            with.push('\n');
        }
        let (added, removed) = if !back {
            (
                if line.trim().is_empty() {
                    ""
                } else {
                    unit.as_str()
                },
                0,
            )
        } else if line.starts_with('\t') {
            ("", 1)
        } else {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            ("", spaces.min(unit.len().max(2)))
        };
        with.push_str(added);
        with.push_str(&line[removed..]);
        // Positions stay with the letters they are at.
        let shift = |from: usize, to: usize| {
            if from >= at + removed {
                to + added.len() - removed
            } else if from > at {
                to - (from - at)
            } else {
                to
            }
        };
        moved.start = shift(selection.start, moved.start);
        moved.end = shift(selection.end, moved.end);
        at += line.len() + 1;
    }
    Some(Edit {
        replace: start..end,
        with,
        selection: moved,
    })
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |end| end + 1)
}

/// The white space that the line of a position starts with.
pub(super) fn indentation(text: &str, at: usize) -> &str {
    let line = &text[line_start(text, at)..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// One level of indentation, as used in the text so far.
pub(super) fn unit(text: &str) -> String {
    let first = text.lines().find_map(|line| {
        let space = indentation(line, 0);
        (!space.is_empty() && space.len() < line.len()).then_some(space)
    });
    match first {
        Some(space) if space.starts_with('\t') => "\t".into(),
        Some(space) if (2..=8).contains(&space.len()) => " ".repeat(space.len()),
        _ => "  ".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Take a text with `|` for the cursor, or two for a selection, and give it
    /// back in that form after an edit.
    fn edited(marked: &str, edit: impl Fn(&str, Range<usize>) -> Option<Edit>) -> String {
        let start = marked.find('|').expect(marked);
        let text = marked.replacen('|', "", 1);
        let (text, end) = match text.find('|') {
            Some(end) => (text.replacen('|', "", 1), end),
            None => (text, start),
        };
        let Some(edit) = edit(&text, start..end) else {
            return "none".into();
        };
        let mut out = edit.apply(&text);
        if !edit.selection.is_empty() {
            out.insert(edit.selection.end, '|');
        }
        out.insert(edit.selection.start, '|');
        out
    }

    /// Type letters one by one, as an editor would.
    fn typing(marked: &str, letters: &str, language: Language) -> String {
        letters.chars().fold(marked.to_owned(), |marked, letter| {
            let smart = edited(&marked, |text, at| typed(text, at, letter, language));
            if smart == "none" {
                marked.replacen('|', &format!("{letter}|"), 1)
            } else {
                smart
            }
        })
    }

    #[test]
    fn brackets_and_quotes_close_themselves() {
        let json = Language::Json;
        for (before, letters, after) in [
            ("|", "{", "{|}"),
            ("|", "{\"a\":[1]}", "{\"a\":[1]}|"),
            ("|", "\"a\\\"b\"", "\"a\\\"b\"|"),
            ("{\"a\": \"x|\"}", "[(", "{\"a\": \"x[(|\"}"),
            ("|1", "[", "[|1"),
            // The outer brace is missing, so this is not the one to skip.
            ("{\"a\":{\"b\":1|}", "}", "{\"a\":{\"b\":1}|}"),
            ("[|1, 2|]", "[", "[[|1, 2|]]"),
            ("[|a|]", "\"", "[\"|a|\"]"),
        ] {
            assert_eq!(typing(before, letters, json), after, "{before} {letters}");
        }
        let script = Language::JavaScript;
        assert_eq!(typing("|", "f('a', `b`)", script), "f('a', `b`)|");
        assert_eq!(typing("// |", "don't (", script), "// don't (|");
        assert_eq!(typing("|", "it's", script), "it's|");
        assert_eq!(
            typing("|", "{a(b:\"c\")}", Language::GraphQl),
            "{a(b:\"c\")}|"
        );
        assert_eq!(typing("|", "{\"", Language::Plain), "{\"|");
    }

    #[test]
    fn references_can_be_typed_anywhere() {
        for (language, before, after) in [
            (Language::Json, "{\"a\": |}", "{\"a\": {{id}}|}"),
            (Language::Json, "{\"a\": \"|\"}", "{\"a\": \"{{id}}|\"}"),
            (Language::Json, "|", "{{id}}|"),
            (Language::Xml, "<a>|</a>", "<a>{{id}}|</a>"),
            (Language::Xml, "<a b=\"|\"/>", "<a b=\"{{id}}|\"/>"),
        ] {
            assert_eq!(typing(before, "{{id}}", language), after);
        }
        assert_eq!(typing("\"|\"", "{{", Language::Json), "\"{{|}}\"");
        assert_eq!(typing("\"|id\"", "{{", Language::Json), "\"{{|id\"");
    }

    #[test]
    fn tags_close_themselves() {
        let xml = Language::Xml;
        for (before, letters, after) in [
            ("|", "<a>", "<a>|</a>"),
            ("|", "<a>x</a>", "<a>x</a>|"),
            (
                "|",
                "<a b=\"1\" c='2'><d/></a>",
                "<a b=\"1\" c='2'><d/></a>|",
            ),
            ("|", "<a><a>", "<a><a>|</a></a>"),
            ("<a|</a>", ">", "<a>|</a>"),
            ("<a|>", ">", "<a>|"),
            ("<a>x|", "</", "<a>x</|a>"),
            ("<a><b></b>|", "</a>", "<a><b></b></a>|"),
            ("|", "<!-- <a> -->", "<!-- <a> -->|"),
            ("|", "<?xml version=\"1.0\"?>", "<?xml version=\"1.0\"?>|"),
            ("<a b=\"|\"/>", "it's >", "<a b=\"it's >|\"/>"),
            ("<a>|</a>", "say \"hi\"", "<a>say \"hi\"|</a>"),
        ] {
            assert_eq!(typing(before, letters, xml), after, "{before} {letters}");
        }
    }

    #[test]
    fn backspace_removes_empty_pairs_and_levels() {
        let back =
            |marked: &str, language| edited(marked, |text, at| backspace(text, at, language));
        assert_eq!(back("{|}", Language::Json), "|");
        assert_eq!(back("[\"|\"]", Language::Json), "[|]");
        assert_eq!(back("\"{{|}}\"", Language::Json), "\"{|}\"");
        assert_eq!(back("\"a\"|\"b\"", Language::Json), "none");
        assert_eq!(back("\"[|]\"", Language::Json), "none");
        assert_eq!(back("<a b=\"|\"/>", Language::Xml), "<a b=|/>");
        assert_eq!(back("<a>\"|\"</a>", Language::Xml), "none");
        assert_eq!(back("{\n    |1", Language::Json), "{\n|1");
        assert_eq!(back("{\n  1\n    |", Language::Json), "{\n  1\n  |");
        assert_eq!(back("{\n  1\n   |", Language::Json), "{\n  1\n  |");
        assert_eq!(back("{|}", Language::Plain), "none");
    }

    #[test]
    fn enter_keeps_the_indentation() {
        let new = |marked: &str, language| edited(marked, |text, at| enter(text, at, language));
        let json = Language::Json;
        assert_eq!(new("{|}", json), "{\n  |\n}");
        assert_eq!(
            new("{\n  \"a\": [|]\n}", json),
            "{\n  \"a\": [\n    |\n  ]\n}"
        );
        assert_eq!(
            new("{\n  \"a\": 1, | \"b\": 2\n}", json),
            "{\n  \"a\": 1,\n  |\"b\": 2\n}"
        );
        assert_eq!(new("{\n  \"a\": [1|]\n}", json), "{\n  \"a\": [1\n  |]\n}");
        assert_eq!(new("{ |\"a\": 1}", json), "{\n  |\"a\": 1}");
        assert_eq!(new("{\n\t\"a\": {|", json), "{\n\t\"a\": {\n\t\t|");
        assert_eq!(new("  \"a{|b\"", json), "  \"a{\n  |b\"");
        assert_eq!(new("\n  |x|y", json), "\n  \n  |y");
        assert_eq!(
            new("f(() => {|})", Language::JavaScript),
            "f(() => {\n  |\n})"
        );
        let xml = Language::Xml;
        assert_eq!(new("<a>|</a>", xml), "<a>\n  |\n</a>");
        assert_eq!(
            new("<a>\n    <b>|x</b>\n</a>", xml),
            "<a>\n    <b>\n        |x</b>\n</a>"
        );
        assert_eq!(new("<a>\n  <b/>|</a>", xml), "<a>\n  <b/>\n|</a>");
        assert_eq!(new("  <a/>|", xml), "  <a/>\n  |");
        assert_eq!(new("<a x=\"1\"|>", xml), "<a x=\"1\"\n  |>");
        assert_eq!(new("{|}", Language::Plain), "none");
    }

    #[test]
    fn a_closing_bracket_goes_back_a_level() {
        assert_eq!(
            typing("{\n  \"a\": 1\n  |", "}", Language::Json),
            "{\n  \"a\": 1\n}|"
        );
    }

    #[test]
    fn tab_moves_lines() {
        let tab =
            |marked: &str, back| edited(marked, |text, at| indent(text, at, back, Language::Json));
        assert_eq!(tab("|", false), "  |");
        assert_eq!(tab("[\n   |1", false), "[\n   |1".replace('|', "   |"));
        assert_eq!(
            tab("[\n|1,\n\n2|\n]", false),
            "[\n|  1,\n\n  2|\n]".replace("|  1", "  |1")
        );
        assert_eq!(tab("[\n  |1,\n  2,\n|]", true), "[\n|1,\n2,\n|]");
        assert_eq!(tab("[\n  1|", true), "[\n1|");
        assert_eq!(tab("[\n\t\t1|", true), "[\n\t1|");
        assert_eq!(tab("[\n | 1", true), "[\n|1");
        assert_eq!(tab("[\n1|", true), "[\n1|");
    }

    /// Whatever is typed wherever, positions stay on letters.
    #[test]
    fn edits_fit_the_text() {
        let texts = [
            "{\"é\": [\"ü{{a}}\", {{b}}], \"n\": {\"x\": '`'}}",
            "<é a=\"ü\"><b>{{c}} &amp;</b><!-- é --></é><",
            "{{{\"\\\"[(<a b='></",
        ];
        for text in texts {
            for language in [
                Language::Json,
                Language::JavaScript,
                Language::GraphQl,
                Language::Xml,
            ] {
                let places: Vec<usize> = (0..=text.len())
                    .filter(|&at| text.is_char_boundary(at))
                    .collect();
                for &start in &places {
                    for &end in places.iter().filter(|&&end| end >= start) {
                        let mut edits: Vec<_> = "{}[]()\"'`<>/=é"
                            .chars()
                            .map(|letter| typed(text, start..end, letter, language))
                            .collect();
                        edits.push(enter(text, start..end, language));
                        edits.push(backspace(text, start..end, language));
                        edits.push(indent(text, start..end, false, language));
                        edits.push(indent(text, start..end, true, language));
                        for edit in edits.into_iter().flatten() {
                            let after = edit.apply(text);
                            assert!(edit.selection.start <= edit.selection.end);
                            assert!(after.is_char_boundary(edit.selection.start), "{edit:?}");
                            assert!(after.is_char_boundary(edit.selection.end), "{edit:?}");
                        }
                    }
                    super::super::matching(text, start, language);
                    super::super::choices(text, start, language);
                }
            }
        }
    }
}
