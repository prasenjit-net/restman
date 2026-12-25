//! Reading, checking and indenting XML that may be unfinished.
use super::{Problem, reference};
use crate::format::Token;
use std::{collections::HashSet, ops::Range};

#[derive(Debug)]
pub(super) struct Attribute {
    pub(super) name: Range<usize>,
    /// With its quotes.
    pub(super) value: Option<Range<usize>>,
    pub(super) closed: bool,
}

#[derive(Debug)]
pub(super) enum Kind {
    Open {
        name: Range<usize>,
        attributes: Vec<Attribute>,
        /// Written as `<a/>`.
        empty: bool,
        /// The first thing in it that makes no sense.
        stray: Option<usize>,
    },
    Close {
        name: Range<usize>,
    },
    Text,
    /// `<![CDATA[…]]>`
    Data,
    Comment,
    /// `<?…?>` and `<!DOCTYPE …>`
    Other,
}

/// A tag, a comment or the text between them.
#[derive(Debug)]
pub(super) struct Piece {
    pub(super) range: Range<usize>,
    pub(super) kind: Kind,
    /// Whether its end was found.
    pub(super) complete: bool,
}

fn name_end(text: &str, start: usize) -> usize {
    let mut at = start;
    while let Some(next) = text[at..].chars().next() {
        if let Some(length) = reference(&text[at..]) {
            at += length;
        } else if next.is_alphanumeric() || matches!(next, '_' | '-' | '.' | ':') {
            at += next.len_utf8();
        } else {
            break;
        }
    }
    at
}

fn skip_space(text: &str, at: usize) -> usize {
    at + text[at..].len() - text[at..].trim_start().len()
}

/// Split into pieces that together cover all of the text.
pub(super) fn scan(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let until = |end: &str, kind: Kind| {
            let found = rest.find(end);
            let length = found.map_or(rest.len(), |found| found + end.len());
            Piece {
                range: at..at + length,
                kind,
                complete: found.is_some(),
            }
        };
        let piece = if rest.starts_with("<!--") {
            until("-->", Kind::Comment)
        } else if rest.starts_with("<![CDATA[") {
            until("]]>", Kind::Data)
        } else if rest.starts_with("<?") {
            until("?>", Kind::Other)
        } else if rest.starts_with("<!") {
            // Declarations inside brackets have their own `>`.
            let inner = rest.find('[').filter(|&open| !rest[..open].contains('>'));
            until(if inner.is_some() { "]>" } else { ">" }, Kind::Other)
        } else if rest.starts_with("</") {
            let name = at + 2..name_end(text, at + 2);
            let end = skip_space(text, name.end);
            let complete = text[end..].starts_with('>');
            Piece {
                range: at..if complete { end + 1 } else { name.end },
                kind: Kind::Close { name },
                complete,
            }
        } else if rest.starts_with('<') {
            open(text, at)
        } else {
            let end = rest.find('<').map_or(text.len(), |length| at + length);
            Piece {
                range: at..end,
                kind: Kind::Text,
                complete: true,
            }
        };
        at = piece.range.end;
        pieces.push(piece);
    }
    pieces
}

/// Read the opening tag at `start`. It ends before the next `<` at the latest.
fn open(text: &str, start: usize) -> Piece {
    let name = start + 1..name_end(text, start + 1);
    let mut attributes = Vec::new();
    let mut stray = None;
    let mut empty = false;
    let mut at = name.end;
    let complete = loop {
        at = skip_space(text, at);
        let rest = &text[at..];
        if rest.is_empty() || rest.starts_with('<') {
            break false;
        }
        if rest.starts_with('>') {
            at += 1;
            break true;
        }
        if rest.starts_with("/>") {
            at += 2;
            empty = true;
            break true;
        }
        let end = name_end(text, at);
        if end == at {
            stray = stray.or(Some(at));
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let mut attribute = Attribute {
            name: at..end,
            value: None,
            closed: false,
        };
        at = end;
        let equals = skip_space(text, at);
        if text[equals..].starts_with('=') {
            at = equals + 1;
            let from = skip_space(text, at);
            let rest = &text[from..];
            if let Some(quote) = rest
                .chars()
                .next()
                .filter(|next| matches!(next, '"' | '\''))
            {
                let end = rest[1..].find([quote, '<']).map(|end| end + 1);
                let closed = end.filter(|&end| rest[end..].starts_with(quote));
                let length = closed.map(|end| end + 1).unwrap_or_else(|| {
                    let ends = |next: char| next.is_whitespace() || matches!(next, '>' | '<');
                    rest.find(ends).unwrap_or(rest.len())
                });
                attribute.value = Some(from..from + length);
                attribute.closed = closed.is_some();
                at = from + length;
            }
        }
        attributes.push(attribute);
    };
    let kind = Kind::Open {
        name,
        attributes,
        empty,
        stray,
    };
    Piece {
        range: start..at,
        kind,
        complete,
    }
}

/// Which tags belong together, as indices into the pieces.
#[derive(Default)]
pub(super) struct Pairs {
    pub(super) pairs: Vec<(usize, usize)>,
    /// Opening tags that nothing closes, the innermost last.
    pub(super) unclosed: Vec<usize>,
}

pub(super) fn pairs(text: &str, pieces: &[Piece]) -> Pairs {
    let mut result = Pairs::default();
    let mut open: Vec<(usize, &str)> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        match &piece.kind {
            Kind::Open { name, empty, .. } if !empty && !name.is_empty() && piece.complete => {
                open.push((index, &text[name.clone()]));
            }
            Kind::Close { name } => {
                let name = &text[name.clone()];
                let Some(at) = open.iter().rposition(|(_, open)| *open == name) else {
                    continue;
                };
                result.pairs.push((open[at].0, index));
                let skipped = open.drain(at..).skip(1);
                result.unclosed.extend(skipped.map(|(index, _)| index));
            }
            _ => {}
        }
    }
    result.unclosed.extend(open.iter().map(|(index, _)| *index));
    result.unclosed.sort_unstable();
    result
}

pub(super) fn problem(text: &str) -> Option<Problem> {
    let pieces = scan(text);
    let mut open: Vec<Range<usize>> = Vec::new();
    let mut root = false;
    for piece in &pieces {
        let whole = || piece.range.clone();
        let wrong = |range: Range<usize>, message: &str| Some(Problem::new(range, message));
        match &piece.kind {
            Kind::Open {
                name,
                attributes,
                empty,
                stray,
            } => {
                let start = piece.range.start..name.end;
                if name.is_empty() {
                    let message = "Expected a tag name; a < in text is written as &lt;";
                    return wrong(start, message);
                }
                let mut seen = HashSet::new();
                for attribute in attributes {
                    match &attribute.value {
                        None if reference(&text[attribute.name.clone()])
                            == Some(attribute.name.len()) => {}
                        None => {
                            let message = "An attribute needs a value in quotes";
                            return wrong(attribute.name.clone(), message);
                        }
                        Some(value) if !attribute.closed => {
                            return wrong(value.clone(), "This value has no closing quote");
                        }
                        Some(value) => {
                            if let Some(problem) = ampersand(text, value.clone()) {
                                return Some(problem);
                            }
                        }
                    }
                    if !seen.insert(&text[attribute.name.clone()]) {
                        return wrong(attribute.name.clone(), "This attribute is there twice");
                    }
                }
                if let Some(at) = *stray {
                    let length = text[at..].chars().next().map_or(0, char::len_utf8);
                    return wrong(at..at + length, "This does not belong in a tag");
                }
                if !piece.complete {
                    return wrong(start, "This tag has no closing >");
                }
                if open.is_empty() && std::mem::replace(&mut root, true) {
                    return wrong(start, "There can only be one outermost element");
                }
                if !empty {
                    open.push(name.clone());
                }
            }
            Kind::Close { name } => {
                if !piece.complete {
                    return wrong(whole(), "This tag has no closing >");
                }
                let Some(expected) = open.pop() else {
                    return wrong(whole(), "Nothing is open that this could close");
                };
                let expected = &text[expected];
                if *expected != text[name.clone()] {
                    return wrong(whole(), &format!("Expected </{expected}> here"));
                }
            }
            Kind::Text => {
                if let Some(problem) = ampersand(text, whole()) {
                    return Some(problem);
                }
                let content = &text[whole()];
                let start = piece.range.start + content.len() - content.trim_start().len();
                let content = content.trim();
                if open.is_empty() && !only_references(content) {
                    let line = content.lines().next().unwrap_or_default().len();
                    return wrong(start..start + line, "Text has to be inside an element");
                }
            }
            Kind::Data if piece.complete && open.is_empty() => {
                return wrong(whole(), "Text has to be inside an element");
            }
            Kind::Data | Kind::Comment | Kind::Other if !piece.complete => {
                let start = piece.range.start;
                return wrong(start..(start + 2).min(text.len()), "This is not closed");
            }
            Kind::Data | Kind::Comment | Kind::Other => {}
        }
    }
    let name = open.pop()?;
    let message = format!("<{}> is not closed", &text[name.clone()]);
    Some(Problem::new(name.start - 1..name.end, message))
}

fn only_references(text: &str) -> bool {
    let mut rest = text;
    while let Some(length) = reference(rest) {
        rest = rest[length..].trim_start();
    }
    rest.is_empty()
}

/// Length of the entity at the start, such as `&amp;`.
fn entity(text: &str) -> Option<usize> {
    let end = text.strip_prefix('&')?.find(';')? + 1;
    let name = text[1..end].trim_start_matches('#');
    let letters = name.chars().all(|letter| letter.is_alphanumeric());
    (!name.is_empty() && letters).then_some(end + 1)
}

/// An `&` that starts no entity.
fn ampersand(text: &str, range: Range<usize>) -> Option<Problem> {
    let mut at = range.start;
    while let Some(next) = text[at..range.end].chars().next() {
        let rest = &text[at..range.end];
        at += match reference(rest).or_else(|| entity(rest)) {
            Some(length) => length,
            None if next == '&' => {
                return Some(Problem::new(at..at + 1, "An & is written as &amp;"));
            }
            None => next.len_utf8(),
        };
    }
    None
}

/// Colored pieces that together cover all of the text.
pub(crate) fn tokens(text: &str) -> Vec<(Range<usize>, Token)> {
    let mut tokens = Tokens {
        text,
        found: Vec::new(),
        at: 0,
    };
    for piece in scan(text) {
        match &piece.kind {
            Kind::Open {
                name, attributes, ..
            } => {
                tokens.add(name.clone(), Token::Keyword);
                for attribute in attributes {
                    tokens.add(attribute.name.clone(), Token::Key);
                    if let Some(value) = &attribute.value {
                        tokens.content(value.clone(), Token::Text);
                    }
                }
            }
            Kind::Close { name } => tokens.add(name.clone(), Token::Keyword),
            Kind::Text => tokens.content(piece.range.clone(), Token::Plain),
            Kind::Data => tokens.content(piece.range.clone(), Token::Text),
            Kind::Comment | Kind::Other => tokens.add(piece.range.clone(), Token::Comment),
        }
        tokens.add(piece.range.end..piece.range.end, Token::Plain);
    }
    tokens.found
}

struct Tokens<'a> {
    text: &'a str,
    found: Vec<(Range<usize>, Token)>,
    at: usize,
}

impl Tokens<'_> {
    /// Add a token, and what was left out before it as plain text.
    fn add(&mut self, range: Range<usize>, token: Token) {
        for (range, token) in [(self.at..range.start, Token::Plain), (range, token)] {
            if !range.is_empty() {
                self.at = range.end;
                self.found.push((range, token));
            }
        }
    }

    /// Add text in which references and entities stand out.
    fn content(&mut self, range: Range<usize>, token: Token) {
        let mut from = range.start;
        let mut at = range.start;
        while let Some(next) = self.text[at..range.end].chars().next() {
            let rest = &self.text[at..range.end];
            let special = reference(rest)
                .map(|length| (length, Token::Reference))
                .or_else(|| Some((entity(rest)?, Token::Number)));
            if let Some((length, special)) = special {
                self.add(from..at, token);
                self.add(at..at + length, special);
                at += length;
                from = at;
            } else {
                at += next.len_utf8();
            }
        }
        self.add(from..range.end, token);
    }
}

/// Indent XML that has no mistakes. Elements with text of their own are left
/// alone, since white space may matter there.
pub(super) fn indent(text: &str) -> String {
    let pieces = scan(text);
    let pairs = pairs(text, &pieces).pairs;
    let mut ends = vec![None; pieces.len()];
    for (open, close) in pairs {
        ends[open] = Some(close);
    }
    // What each element has directly in it.
    let mut has_text = vec![false; pieces.len()];
    let mut has_more = vec![false; pieces.len()];
    let mut open: Vec<usize> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let content = &text[piece.range.clone()];
        if let Kind::Close { .. } = piece.kind {
            open.pop();
            continue;
        }
        if let Some(&parent) = open.last() {
            match piece.kind {
                Kind::Text => has_text[parent] |= !content.trim().is_empty(),
                Kind::Data => has_text[parent] = true,
                _ => has_more[parent] = true,
            }
        }
        if ends[index].is_some() {
            open.push(index);
        }
    }
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0_usize;
    let mut index = 0;
    while let Some(piece) = pieces.get(index) {
        let mut range = piece.range.clone();
        let mut deeper = false;
        match &piece.kind {
            Kind::Open { attributes, .. } => {
                let preserve = attributes
                    .iter()
                    .any(|attribute| text[attribute.name.clone()] == *"xml:space");
                if let Some(end) = ends[index] {
                    if has_text[index] || !has_more[index] || preserve {
                        range.end = pieces[end].range.end;
                        index = end;
                    } else {
                        deeper = true;
                    }
                }
            }
            Kind::Close { .. } => depth = depth.saturating_sub(1),
            _ => {}
        }
        index += 1;
        let content = text[range].trim();
        if content.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.extend(std::iter::repeat_n("  ", depth));
        out.push_str(content);
        depth += usize::from(deeper);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_xml_has_no_problem() {
        for text in [
            "<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ELEMENT a ANY>]>\n<a/>",
            "<a x='1' y=\"&lt;>\"><b/><!-- <c> --><![CDATA[<d>&]]>t &#233; &amp;</a >\n",
            "{{xml}}",
            "<{{tag}} id=\"{{a&b}}\" {{more}}>{{x}}</{{tag}}>",
            "<s:Envelope xmlns:s=\"u\"><s:Body>é</s:Body></s:Envelope>",
        ] {
            assert_eq!(problem(text), None, "{text}");
        }
    }

    #[test]
    fn mistakes_are_explained_where_they_are() {
        for (text, place, says) in [
            ("<a><b></a>", "</a>", "Expected </b> here"),
            ("<a><b></b>", "<a", "<a> is not closed"),
            ("</a>", "</a>", "Nothing is open"),
            ("<a x=1/>", "x", "value in quotes"),
            ("<a x>", "x", "value in quotes"),
            ("<a x=\"1></a>", "\"1", "no closing quote"),
            ("<a x=\"1\" x=\"2\"/>", "x", "twice"),
            ("<a <b/></a>", "<a", "no closing >"),
            ("<a/><b/>", "<b", "one outermost"),
            ("<a>x & y</a>", "&", "&amp;"),
            ("<a>1 < 2</a>", "<", "&lt;"),
            ("text", "text", "inside an element"),
            ("<a><!-- x</a>", "<!", "not closed"),
            ("<a \"/>", "\"", "does not belong"),
        ] {
            let problem = problem(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(&text[problem.range], place, "{text}");
            assert!(
                problem.message.contains(says),
                "{text}: {}",
                problem.message
            );
        }
    }

    #[test]
    fn elements_are_indented_and_their_text_is_kept() {
        let text = "<?xml version=\"1.0\"?><a x=\"1\"><b> two  words </b><!-- c --><d><e/>\n\n<f></f></d>\
            <g>mixed <b>text</b> <i/></g><h xml:space=\"preserve\"> <i/> </h>{{more}}</a>";
        let mixed = indent(text);
        let kept = &text[text.find("<a").unwrap()..];
        assert!(
            mixed.ends_with(&format!(
                "
{kept}"
            )),
            "{mixed}"
        );
        let indented = indent(&text.replace("{{more}}", ""));
        assert_eq!(
            indented,
            "<?xml version=\"1.0\"?>\n<a x=\"1\">\n  <b> two  words </b>\n  <!-- c -->\n  <d>\n    <e/>\n    <f></f>\n  </d>\n  \
             <g>mixed <b>text</b> <i/></g>\n  <h xml:space=\"preserve\"> <i/> </h>\n</a>"
        );
        assert_eq!(indent(&indented), indented);
    }
}
