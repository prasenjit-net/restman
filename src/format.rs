//! Turns response bodies and source text into something readable.
use crate::code;
use serde::de::IgnoredAny;
use std::{ops::Range, sync::OnceLock};

/// Longer lines are broken for display; laying out a megabyte in one row would
/// stall the window.
const MAX_LINE: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Language {
    Json,
    JavaScript,
    /// JavaScript for the sandbox, in which `{{references}}` mean nothing.
    Script,
    Xml,
    GraphQl,
    /// Commands and Python, with `#` for comments.
    Shell,
    #[default]
    Plain,
}

/// A response body prepared for display.
#[derive(Default)]
pub(crate) struct BodyText {
    pub(crate) language: Language,
    /// As received, in lines. Empty for binary content.
    pub(crate) raw: Vec<String>,
    /// The lines that go on with the one before, which was too long.
    pub(crate) raw_joined: Vec<usize>,
    /// Indented, if the format is known.
    pub(crate) pretty: Option<Vec<String>>,
    pub(crate) pretty_joined: Vec<usize>,
    /// For each line of `pretty`.
    pub(crate) nodes: Vec<Node>,
    grid: OnceLock<Option<Grid>>,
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
        let nodes = pretty.as_deref().map(nodes).unwrap_or_default();
        let (raw, raw_joined) = lines(&text);
        let (pretty, pretty_joined) = pretty.map(|text| lines(&text)).unzip();
        Self {
            language: if json {
                Language::Json
            } else {
                Language::Plain
            },
            raw,
            raw_joined,
            nodes,
            pretty,
            pretty_joined: pretty_joined.unwrap_or_default(),
            grid: OnceLock::new(),
            binary: false,
        }
    }

    /// The list of objects in it, worked out when first asked for.
    pub(crate) fn grid(&self) -> Option<&Grid> {
        let grid = || Grid::new(self.pretty.as_deref()?, &self.nodes);
        self.grid.get_or_init(grid).as_ref()
    }

    /// The line its JSON starts on, if it is JSON.
    pub(crate) fn root(&self) -> Option<usize> {
        self.pretty.as_ref().and(self.nodes.first()).map(|_| 0)
    }

    /// The names in an object, and the lines of their values.
    pub(crate) fn fields(&self, line: usize) -> Vec<(String, usize)> {
        let lines = self.pretty.as_deref().unwrap_or_default();
        if !lines.get(line).is_some_and(|line| line.ends_with('{')) {
            return Vec::new();
        }
        let fields = children(&self.nodes, line).filter_map(|line| {
            let (key, _) = key_of(&lines[line])?;
            Some((serde_json::from_str(key).ok()?, line))
        });
        fields.collect()
    }

    /// The lines of what is in a list. None for anything else.
    pub(crate) fn items(&self, line: usize) -> Option<impl Iterator<Item = usize>> {
        let text = self.pretty.as_deref()?.get(line)?;
        let list = text.ends_with('[') || self.value(line) == "[]";
        list.then(|| children(&self.nodes, line))
    }

    /// The value on a line, or how it starts.
    pub(crate) fn value(&self, line: usize) -> &str {
        let lines = self.pretty.as_deref().unwrap_or_default();
        let text = lines.get(line).map_or("", |line| line.trim_start());
        let value = key_of(text).map_or(text, |(_, value)| value);
        value.strip_suffix(',').unwrap_or(value)
    }

    /// Where in the JSON a line of `pretty` is, such as `$.items[2].name`.
    pub(crate) fn path(&self, line: usize) -> String {
        let (Some(lines), Some(node)) = (&self.pretty, self.nodes.get(line)) else {
            return String::new();
        };
        let mut steps = Vec::new();
        let mut at = node.start;
        while let Some(parent) = self.nodes[at].parent {
            steps.push(match key_of(&lines[at]) {
                Some((key, _)) if lines[parent].ends_with('{') => {
                    let plain =
                        |letter: char| letter.is_alphanumeric() || matches!(letter, '_' | '$');
                    match serde_json::from_str::<String>(key) {
                        Ok(name) if !name.is_empty() && name.chars().all(plain) => {
                            format!(".{name}")
                        }
                        _ => format!("[{key}]"),
                    }
                }
                _ => format!("[{}]", self.nodes[at].index),
            });
            at = parent;
        }
        steps.push("$".into());
        steps.reverse();
        steps.concat()
    }
}

/// What a line of indented JSON belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Node {
    /// The line its value starts on: another one for closing brackets, and for
    /// the rest of a line that was broken.
    pub(crate) start: usize,
    /// The line that opens the object or list it is in.
    parent: Option<usize>,
    /// Its place in there.
    index: usize,
    /// For a line that opens an object or list, the one that closes it.
    pub(crate) end: Option<usize>,
}

impl Node {
    /// Whether it is directly in what this line opens.
    pub(crate) fn is_child(&self, opener: usize) -> bool {
        self.parent == Some(opener)
    }
}

fn nodes(pretty: &str) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    // The lines that opened what we are in, and how much there was so far.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for line in pretty.lines() {
        let at = nodes.len();
        let closing = line.trim_start().starts_with(['}', ']']);
        let node = match open.last_mut() {
            Some((start, _)) if closing => {
                let start = *start;
                nodes[start].end = Some(at);
                open.pop();
                Node {
                    end: None,
                    ..nodes[start]
                }
            }
            parent => {
                let parent = parent.map(|(line, count)| {
                    *count += 1;
                    (*line, *count - 1)
                });
                Node {
                    start: at,
                    parent: parent.map(|(line, _)| line),
                    index: parent.map_or(0, |(_, index)| index),
                    end: None,
                }
            }
        };
        nodes.extend(std::iter::repeat_n(node, pieces(line).count()));
        if line.ends_with(['{', '[']) {
            open.push((at, 0));
        }
    }
    nodes
}

/// The lines of what is directly in the object or list that a line opens.
fn children(nodes: &[Node], parent: usize) -> impl Iterator<Item = usize> {
    let end = nodes[parent].end.unwrap_or(parent + 1);
    let next = move |at: &usize| {
        let mut next = nodes[*at].end.unwrap_or(*at) + 1;
        while next < end && nodes[next].start != next {
            next += 1;
        }
        (next < end).then_some(next)
    };
    std::iter::successors((parent + 1 < end).then_some(parent + 1), next)
}

/// The key at the start of a line of indented JSON, quoted, and what follows.
fn key_of(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    if !line.starts_with('"') {
        return None;
    }
    let end = string_end(line, '"');
    Some((&line[..end], line[end..].strip_prefix(": ")?))
}

/// Objects in rows, their fields in columns.
pub(crate) struct Grid {
    pub(crate) columns: Vec<String>,
    /// Empty for fields that an object lacks.
    pub(crate) rows: Vec<Vec<String>>,
}

impl Grid {
    /// More would not be readable anyway.
    const COLUMNS: usize = 60;

    fn new(lines: &[String], nodes: &[Node]) -> Option<Self> {
        let children = |parent: usize| children(nodes, parent);
        let is_list = |line: usize| {
            lines[line].ends_with('[')
                && children(line)
                    .next()
                    .is_some_and(|child| lines[child].ends_with('{'))
        };
        let list = if is_list(0) {
            0
        } else {
            children(0).find(|line| is_list(*line))?
        };
        let mut grid = Self {
            columns: Vec::new(),
            rows: Vec::new(),
        };
        for object in children(list).filter(|line| lines[*line].ends_with('{')) {
            let mut row = vec![String::new(); grid.columns.len()];
            for field in children(object) {
                let Some((key, first)) = key_of(&lines[field]) else {
                    continue;
                };
                let name = serde_json::from_str(key).unwrap_or_else(|_| key.to_owned());
                let known = grid.columns.iter().position(|column| *column == name);
                let column = known.unwrap_or_else(|| {
                    if grid.columns.len() < Self::COLUMNS {
                        grid.columns.push(name);
                        row.push(String::new());
                        grid.columns.len() - 1
                    } else {
                        usize::MAX
                    }
                });
                let mut text = first.to_owned();
                for line in &lines[field + 1..=nodes[field].end.unwrap_or(field)] {
                    if text.len() > 200 {
                        text.push('…');
                        break;
                    }
                    text.push_str(line.trim_start());
                    if line.ends_with(',') {
                        text.push(' ');
                    }
                }
                if let Some(cell) = row.get_mut(column) {
                    text.truncate(text.trim_end().trim_end_matches(',').len());
                    *cell = text;
                }
            }
            grid.rows.push(row);
        }
        for row in &mut grid.rows {
            row.resize(grid.columns.len(), String::new());
        }
        Some(grid)
    }
}

/// The lines of a text, and which of them go on with the one before.
fn lines(text: &str) -> (Vec<String>, Vec<usize>) {
    let (mut lines, mut joined) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let first = lines.len();
        lines.extend(pieces(line).map(str::to_owned));
        joined.extend(first + 1..lines.len());
    }
    (lines, joined)
}

/// At most `limit` letters of a name.
pub(crate) fn shortened(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// A line in parts that are not too long; at least one.
fn pieces(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(line);
    std::iter::from_fn(move || {
        let line = rest?;
        if line.len() <= MAX_LINE {
            return rest.take();
        }
        let mut end = MAX_LINE;
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        rest = Some(&line[end..]);
        Some(&line[..end])
    })
}

/// Indent a JSON object or array.
fn pretty_json(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('\u{feff}');
    let valid = text.starts_with(['{', '[']) && serde_json::from_str::<IgnoredAny>(text).is_ok();
    valid.then(|| code::indent_json(text))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Plain,
    Key,
    Text,
    /// A regular expression.
    Pattern,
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

/// The keywords that stand for a value.
const VALUES: [&str; 5] = ["false", "null", "this", "true", "undefined"];

const GRAPHQL_KEYWORDS: [&str; 8] = [
    "false",
    "fragment",
    "mutation",
    "null",
    "on",
    "query",
    "subscription",
    "true",
];

const SHELL_KEYWORDS: [&str; 8] = [
    "False", "None", "True", "curl", "from", "import", "open", "print",
];

/// Split source text into colored pieces that together cover all of it.
pub(crate) fn tokens(text: &str, language: Language) -> Vec<(Range<usize>, Token)> {
    if language == Language::Xml {
        return code::xml_tokens(text);
    }
    let mut tokens: Vec<(Range<usize>, Token)> = Vec::new();
    let mut position = 0;
    // Whether a slash would divide what is before it.
    let mut divides = false;
    while let Some(first) = text[position..].chars().next() {
        let rest = &text[position..];
        let script = matches!(language, Language::JavaScript | Language::Script);
        let shell = language == Language::Shell;
        let graphql = language == Language::GraphQl;
        let word = |rest: &str| {
            rest.find(|next: char| !next.is_alphanumeric() && next != '_' && next != '$')
                .unwrap_or(rest.len())
        };
        let reference = code::reference(rest).filter(|_| language != Language::Script);
        let (length, token) = if let Some(length) = reference {
            (length, Token::Reference)
        } else if language == Language::Plain {
            let next = rest[first.len_utf8()..].find("{{");
            (
                next.map_or(rest.len(), |at| at + first.len_utf8()),
                Token::Plain,
            )
        } else if graphql && rest.starts_with("\"\"\"") {
            let end = rest[3..].find("\"\"\"").map_or(rest.len(), |at| at + 6);
            (end, Token::Text)
        } else if graphql && first == '#' {
            (rest.find('\n').unwrap_or(rest.len()), Token::Comment)
        } else if first == '"'
            || (script && matches!(first, '\'' | '`'))
            || (shell && first == '\'')
        {
            let end = match shell && first == '\'' {
                // Commands have no escapes in these, and they may span lines.
                true => rest[1..].find('\'').map_or(rest.len(), |at| at + 2),
                false => string_end(rest, first),
            };
            let key = language == Language::Json && rest[end..].trim_start().starts_with(':');
            (end, if key { Token::Key } else { Token::Text })
        } else if script && rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), Token::Comment)
        } else if shell && rest.starts_with(r"\'") {
            (2, Token::Plain)
        } else if shell && first == '#' && !text[..position].ends_with(|last: char| last != '\n') {
            (rest.find('\n').unwrap_or(rest.len()), Token::Comment)
        } else if script && rest.starts_with("/*") {
            let end = rest[2..].find("*/").map_or(rest.len(), |at| at + 4);
            (end, Token::Comment)
        } else if script && first == '/' && !divides {
            (pattern_end(rest), Token::Pattern)
        } else if script && (rest.starts_with("++") || rest.starts_with("--")) {
            (2, Token::Plain)
        } else if first.is_ascii_digit() {
            let number = |next: char| !next.is_ascii_alphanumeric() && next != '.';
            (rest.find(number).unwrap_or(rest.len()), Token::Number)
        } else if first.is_alphabetic() || matches!(first, '_' | '$') {
            let end = word(rest);
            let word = &rest[..end];
            let keyword = match language {
                Language::Shell => SHELL_KEYWORDS.contains(&word),
                Language::GraphQl => GRAPHQL_KEYWORDS.contains(&word),
                _ => KEYWORDS.contains(&word),
            };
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
        divides = match token {
            Token::Comment => divides,
            Token::Keyword => VALUES.contains(&&rest[..length]),
            // Spaces, `++` and `--` change nothing.
            Token::Plain if first.is_whitespace() || (length == 2 && "+-".contains(first)) => {
                divides
            }
            Token::Plain => matches!(first, ')' | ']' | '}' | '_' | '$') || first.is_alphanumeric(),
            _ => true,
        };
        match tokens.last_mut() {
            Some((last, kind)) if *kind == token && token == Token::Plain => last.end = range.end,
            _ => tokens.push((range, token)),
        }
    }
    tokens
}

/// Length of the regular expression at the start, or of its line if
/// unterminated.
fn pattern_end(text: &str) -> usize {
    let (mut escaped, mut class) = (false, false);
    for (index, character) in text.char_indices().skip(1) {
        match character {
            '\n' => return index,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '/' if !class => {
                let flags = text[index + 1..].find(|flag: char| !flag.is_ascii_alphabetic());
                return flags.map_or(text.len(), |length| index + 1 + length);
            }
            _ => {}
        }
    }
    text.len()
}

/// Length of the string literal at the start, or of its line if unterminated.
pub(crate) fn string_end(text: &str, quote: char) -> usize {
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
    fn json_lines_know_their_place() {
        let long = "x".repeat(MAX_LINE * 2);
        let text = format!(
            r#"{{"a b":[1,{{"c":{{}}}}],"long":"{long}","d":{{"e":[]}},"n":[{{"x":1.50,"y":[1,2]}},{{"z":"v,"}}]}}"#
        );
        let body = BodyText::new(None, text.as_bytes());
        let lines = body.pretty.as_ref().unwrap();
        assert_eq!(lines.len(), body.nodes.len());
        let at = |text: &str| lines.iter().position(|line| line.contains(text)).unwrap();
        assert_eq!(body.path(0), "$");
        assert_eq!(body.path(lines.len() - 1), "$");
        assert_eq!(body.path(at("\"c\"")), "$[\"a b\"][1].c");
        assert_eq!(body.path(at("\"long\"") + 1), "$.long");
        assert_eq!(body.path(at("\"e\"")), "$.d.e");
        assert_eq!(body.path(at("\"d\"") + 2), "$.d", "closing bracket");
        assert_eq!(body.nodes[0].end, Some(lines.len() - 1));
        let grid = body.grid().unwrap();
        assert_eq!(grid.columns, ["x", "y", "z"]);
        assert_eq!(grid.rows, [["1.50", "[1, 2]", ""], ["", "", "\"v,\""]]);
        for none in ["[1]", "{}", "[]", "{\"a\": 1}", "plain"] {
            assert!(BodyText::new(None, none.as_bytes()).grid().is_none());
        }
    }

    #[test]
    fn json_can_be_walked() {
        let long = "x".repeat(MAX_LINE * 2);
        let text = format!(
            r#"{{"a b":[1,{{"c":{{}}}}],"long":"{long}","\u0065":[],"o":{{"s":"v,","n":2}}}}"#
        );
        let body = BodyText::new(None, text.as_bytes());
        let fields = body.fields(body.root().unwrap());
        let names: Vec<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["a b", "long", "e", "o"]);
        let items: Vec<_> = body.items(fields[0].1).unwrap().collect();
        assert_eq!((items.len(), body.value(items[0])), (2, "1"));
        assert_eq!(body.fields(items[1])[0].0, "c");
        assert_eq!(body.fields(body.fields(items[1])[0].1), []);
        assert_eq!(body.items(fields[2].1).unwrap().count(), 0);
        assert!(body.items(fields[3].1).is_none());
        let inner = body.fields(fields[3].1);
        assert_eq!(body.value(inner[0].1), "\"v,\"");
        assert_eq!(body.value(inner[1].1), "2");
        assert_eq!(BodyText::new(None, b"plain").root(), None);
        assert_eq!(BodyText::default().root(), None);
    }

    #[test]
    fn regular_expressions_are_not_divisions() {
        let patterns = |text: &str| -> Vec<String> {
            let tokens = tokens(text, Language::Script).into_iter();
            let patterns = tokens.filter(|(_, token)| *token == Token::Pattern);
            patterns.map(|(range, _)| text[range].to_owned()).collect()
        };
        assert_eq!(patterns(r#"a.match(/["'\/]/g, 1)"#), [r#"/["'\/]/g"#]);
        assert_eq!(patterns("x = /[/]/; y"), ["/[/]/"]);
        assert_eq!(
            patterns("return /a/.test(b) && !/c/i.test(d)"),
            ["/a/", "/c/i"]
        );
        assert_eq!(patterns("x = /open\ny"), ["/open"]);
        for division in [
            "a / b / c",
            "f(x) / 2 / 3",
            "a[0] /* x */ / 2 / 1",
            "i++ / 2 / 3",
            "1 / 2 / 3",
            "this / a / b",
            "// /a/",
        ] {
            assert_eq!(patterns(division), [""; 0], "{division}");
        }
    }

    #[test]
    fn tokens_cover_the_text() {
        let script = "const a = 'it\\'s'; // é\npm.test(`x\n${1}`, 0x1F); /* open";
        for language in [
            Language::Json,
            Language::JavaScript,
            Language::Script,
            Language::Shell,
            Language::Xml,
            Language::GraphQl,
            Language::Plain,
        ] {
            for text in [
                script,
                "",
                "{{a}} {{",
                "{\"k\" : \"v\", \"n\":-1.5}",
                "\"open",
                "é\"ü",
                "<?x?><é a=\"{{b}}&amp;\" c>t {{d}}</é ><!-- <",
                "query { a(b: \"\"\"c\"\n\"\"\") } # d",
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
