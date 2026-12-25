//! Finding text in a response body.
use crate::format::BodyText;
use std::ops::Range;

/// More are not worth stepping through.
pub(crate) const LIMIT: usize = 100_000;

/// A line, and a byte in it.
type Spot = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Match {
    pub(crate) start: Spot,
    /// In a later line if it goes across a place where a long line was broken.
    pub(crate) end: Spot,
}

/// A search in a reply, for as long as its field is shown.
#[derive(Debug, Default)]
pub(crate) struct Search {
    pub(crate) text: String,
    pub(crate) current: usize,
    /// The field is to be focused.
    pub(crate) focus: bool,
    /// The current match is to be scrolled to, and unfolded.
    pub(crate) reveal: bool,
    found: Option<Found>,
}

#[derive(Debug)]
struct Found {
    text: String,
    raw: bool,
    matches: Vec<Match>,
}

impl Search {
    /// Search again if the text or what is shown of the body has changed.
    pub(crate) fn update(&mut self, body: &BodyText, raw: bool) {
        let known = self.found.as_ref();
        if known.is_some_and(|found| found.text == self.text && found.raw == raw) {
            return;
        }
        // A new reply is shown from where the last one was.
        self.reveal |= known.is_some();
        if known.is_none_or(|found| found.text != self.text) {
            self.current = 0;
        }
        let (lines, joined) = match &body.pretty {
            Some(pretty) if !raw => (pretty, &body.pretty_joined),
            _ => (&body.raw, &body.raw_joined),
        };
        let matches = find(lines, joined, &self.text);
        self.current = self.current.min(matches.len().saturating_sub(1));
        self.found = Some(Found {
            text: self.text.clone(),
            raw,
            matches,
        });
    }

    /// The body has been replaced.
    pub(crate) fn outdated(&mut self) {
        self.found = None;
    }

    pub(crate) fn matches(&self) -> &[Match] {
        self.found.as_ref().map_or(&[], |found| &found.matches)
    }

    pub(crate) fn current(&self) -> Option<Match> {
        self.matches().get(self.current).copied()
    }

    /// Go to the next match, or the one before; around at the ends.
    pub(crate) fn step(&mut self, forward: bool) {
        let count = self.matches().len();
        if count > 0 {
            let step = if forward { 1 } else { count - 1 };
            self.current = (self.current + step) % count;
            self.reveal = true;
        }
    }

    /// The matches in a line, and whether each is the current one.
    pub(crate) fn marks(&self, line: usize, length: usize) -> Vec<(Range<usize>, bool)> {
        let matches = self.matches();
        let first = matches.partition_point(|found| found.end.0 < line);
        let here = matches[first..].iter().enumerate();
        here.take_while(|(_, found)| found.start.0 <= line)
            .map(|(index, found)| {
                let start = if found.start.0 == line {
                    found.start.1
                } else {
                    0
                };
                let end = if found.end.0 == line {
                    found.end.1
                } else {
                    length
                };
                (start..end, first + index == self.current)
            })
            .collect()
    }
}

/// Every place where the lines hold the text, in any case. Lines listed in
/// `joined` go on with the one before.
fn find(lines: &[String], joined: &[usize], text: &str) -> Vec<Match> {
    let text = text.to_lowercase();
    let mut matches = Vec::new();
    if text.is_empty() {
        return matches;
    }
    let mut joined = joined.iter().peekable();
    let mut index = 0;
    while index < lines.len() && matches.len() < LIMIT {
        let first = index;
        index += 1;
        while joined.next_if(|line| **line == index).is_some() {
            index += 1;
        }
        if index == first + 1 {
            let ranges = find_in(&lines[first], &text).into_iter();
            matches.extend(ranges.map(|range| Match {
                start: (first, range.start),
                end: (first, range.end),
            }));
            continue;
        }
        let pieces = &lines[first..index];
        let mut starts = Vec::with_capacity(pieces.len());
        let mut whole = String::new();
        for piece in pieces {
            starts.push(whole.len());
            whole.push_str(piece);
        }
        for range in find_in(&whole, &text) {
            let start = starts.partition_point(|at| *at <= range.start) - 1;
            // An end where a line was broken is in the line before.
            let end = starts.partition_point(|at| *at < range.end) - 1;
            matches.push(Match {
                start: (first + start, range.start - starts[start]),
                end: (first + end, range.end - starts[end]),
            });
        }
    }
    matches.truncate(LIMIT);
    matches
}

/// `text` is in lower case.
fn find_in(line: &str, text: &str) -> Vec<Range<usize>> {
    if line.is_ascii() {
        let line = line.to_ascii_lowercase();
        let found = line.match_indices(text);
        return found.map(|(at, _)| at..at + text.len()).collect();
    }
    // Letters may be longer or shorter in lower case, so note where each
    // byte came from.
    let mut lower = String::with_capacity(line.len());
    let mut origins = Vec::with_capacity(line.len());
    for (at, letter) in line.char_indices() {
        let range = at..at + letter.len_utf8();
        lower.extend(letter.to_lowercase());
        origins.resize(lower.len(), range);
    }
    let found = lower.match_indices(text);
    found
        .map(|(at, _)| origins[at].start..origins[at + text.len() - 1].end)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(body: &BodyText, raw: bool, text: &str) -> Vec<String> {
        let mut search = Search {
            text: text.into(),
            ..Search::default()
        };
        search.update(body, raw);
        let lines = if raw {
            &body.raw
        } else {
            body.pretty.as_ref().unwrap()
        };
        let mut found = vec![String::new(); search.matches().len()];
        for (index, line) in lines.iter().enumerate() {
            let first = search
                .matches()
                .partition_point(|found| found.end.0 < index);
            for (at, (range, _)) in search.marks(index, line.len()).into_iter().enumerate() {
                found[first + at].push_str(&line[range]);
            }
        }
        found
    }

    #[test]
    fn text_is_found_in_any_case() {
        let body = BodyText::new(
            None,
            "Straße ÉTÉ été\nİstanbul KELVIN \u{212a}elvin".as_bytes(),
        );
        assert_eq!(found(&body, true, "été"), ["ÉTÉ", "été"]);
        assert_eq!(found(&body, true, "STRASS"), Vec::<String>::new());
        assert_eq!(found(&body, true, "stra"), ["Stra"]);
        assert_eq!(found(&body, true, "i"), ["İ", "I", "i"]);
        assert_eq!(found(&body, true, "kelvin"), ["KELVIN", "\u{212a}elvin"]);
        assert!(found(&body, true, "").is_empty());
    }

    #[test]
    fn broken_lines_are_searched_as_a_whole() {
        for letter in ["x", "é"] {
            // The words lie at every distance from where the lines are broken.
            let words: Vec<_> = (0..900).map(|n| format!("{letter}needle{n:03}")).collect();
            let text = format!("[\"{}\"]", words.concat());
            let body = BodyText::new(None, text.as_bytes());
            assert!(body.raw.len() > 3);
            for raw in [true, false] {
                assert_eq!(found(&body, raw, "NEEDLE").len(), 900);
                let all = found(&body, raw, letter);
                assert_eq!(all.len(), 900);
                assert_eq!(found(&body, raw, &words[250]), [words[250].as_str()]);
                let long = words[100..700].concat();
                assert_eq!(found(&body, raw, &long), [long]);
            }
        }
        // Lines of their own are not joined.
        let body = BodyText::new(None, b"one\ntwo");
        assert!(found(&body, true, "onetwo").is_empty());
    }

    #[test]
    fn steps_go_around() {
        let body = BodyText::new(None, b"a a\na");
        let mut search = Search {
            text: "a".into(),
            ..Search::default()
        };
        search.update(&body, true);
        search.step(false);
        assert_eq!(search.current().unwrap().start, (1, 0));
        search.step(true);
        assert_eq!(search.current().unwrap().start, (0, 0));
        search.text = "b".into();
        search.update(&body, true);
        search.step(true);
        assert_eq!(search.current(), None);
    }
}
