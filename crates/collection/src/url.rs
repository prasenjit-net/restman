use crate::{Extra, KeyValue, Variable, lenient::*};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Url {
    Raw(String),
    Parts(Box<UrlParts>),
}

impl Default for Url {
    fn default() -> Self {
        Self::Raw(String::new())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UrlParts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    /// Dot-separated labels, or the whole host as one string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<UrlPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<UrlPath>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub query: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// Values for `:name` path segments.
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub variable: Vec<Variable>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UrlPath {
    Text(String),
    Segments(Vec<UrlSegment>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UrlSegment {
    Text(String),
    Typed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(flatten)]
        extra: Extra,
    },
}

impl UrlSegment {
    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Typed { value, .. } => value.as_deref().unwrap_or_default(),
        }
    }
}

impl UrlPath {
    pub fn joined(&self, separator: &str) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Segments(segments) => segments
                .iter()
                .map(UrlSegment::text)
                .collect::<Vec<_>>()
                .join(separator),
        }
    }
}

impl Url {
    /// The URL as typed, for display and editing.
    pub fn text(&self) -> String {
        match self {
            Self::Raw(raw) => raw.clone(),
            Self::Parts(parts) => parts.raw.clone().unwrap_or_else(|| parts.assemble(false)),
        }
    }

    /// The URL to send, with `{{variables}}` still unresolved. Like Postman this
    /// trusts the parts over `raw`, drops disabled parameters and fills in path
    /// variables.
    pub fn request_text(&self) -> String {
        match self {
            Self::Raw(raw) => raw.clone(),
            Self::Parts(parts) if parts.host.is_none() => {
                parts.raw.clone().unwrap_or_else(|| parts.assemble(true))
            }
            Self::Parts(parts) => parts.assemble(true),
        }
    }
}

impl Url {
    /// The URL for an address bar: enabled parameters only, `:name` path
    /// segments as written. [`Url::set_text`] is its inverse.
    pub fn edit_text(&self) -> String {
        match self {
            Self::Parts(parts) if parts.host.is_some() => parts.assemble(false),
            other => other.text(),
        }
    }

    /// Split into parts if needed, for editing them one by one. Call
    /// [`UrlParts::update_raw`] afterwards.
    pub fn parts_mut(&mut self) -> &mut UrlParts {
        let text = match self {
            Self::Raw(raw) => Some(raw.clone()),
            Self::Parts(parts) if parts.host.is_none() => Some(self.text()),
            Self::Parts(_) => None,
        };
        if let Some(text) = text {
            self.set_text(&text);
        }
        match self {
            Self::Parts(parts) => parts,
            Self::Raw(_) => unreachable!("set_text always leaves parts"),
        }
    }

    /// Replace the URL by an edited one. Disabled parameters, descriptions and
    /// path variable values survive as far as they still apply.
    pub fn set_text(&mut self, text: &str) {
        let before = match std::mem::take(self) {
            Self::Parts(parts) => *parts,
            Self::Raw(_) => UrlParts::default(),
        };
        let mut parts = UrlParts::parse(text);
        parts.extra = before.extra;
        parts.query = merge_query(before.query, parts.query);
        parts.variable = path_variables(before.variable, parts.path.as_ref());
        parts.update_raw();
        *self = Self::Parts(Box::new(parts));
    }
}

/// Carry over what the text of a URL does not show. Parameters pair up by key,
/// then in order, so that renaming one keeps its description.
fn merge_query(before: Vec<KeyValue>, after: Vec<KeyValue>) -> Vec<KeyValue> {
    let mut disabled = Vec::new();
    let mut enabled = Vec::new();
    for (index, param) in before.into_iter().enumerate() {
        if param.disabled {
            disabled.push((index, param));
        } else {
            enabled.push(param);
        }
    }
    let keys: Vec<_> = after.iter().map(|param| param.key().to_owned()).collect();
    let partners = pair(enabled, &keys, KeyValue::key);
    let mut merged: Vec<_> = after
        .into_iter()
        .zip(partners)
        .map(|(param, partner)| KeyValue {
            key: param.key,
            value: param.value,
            ..partner.unwrap_or_default()
        })
        .collect();
    for (index, param) in disabled {
        merged.insert(index.min(merged.len()), param);
    }
    merged
}

fn path_variables(before: Vec<Variable>, path: Option<&UrlPath>) -> Vec<Variable> {
    let mut names: Vec<String> = Vec::new();
    let path = path.map(|path| path.joined("/")).unwrap_or_default();
    for segment in split_outside(&path, '/') {
        let name = segment.strip_prefix(':').unwrap_or_default();
        let name = name.split('.').next().unwrap_or_default();
        if !name.is_empty() && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    let partners = pair(before, &names, Variable::name);
    names
        .into_iter()
        .zip(partners)
        .map(|(name, partner)| {
            let mut variable = partner.unwrap_or_default();
            if variable.name() != name {
                variable.key = Some(name);
            }
            variable.value.get_or_insert_with(|| "".into());
            variable
        })
        .collect()
}

/// Find each name's former entry: the one with the same name or, failing that,
/// the next one no other name claims.
fn pair<T>(before: Vec<T>, names: &[String], name_of: impl Fn(&T) -> &str) -> Vec<Option<T>> {
    let mut before: Vec<_> = before.into_iter().map(Some).collect();
    let mut partners: Vec<Option<T>> = names
        .iter()
        .map(|name| {
            before
                .iter_mut()
                .find(|entry| entry.as_ref().is_some_and(|entry| name_of(entry) == name))
                .and_then(Option::take)
        })
        .collect();
    let mut left = before.into_iter().flatten();
    for partner in partners.iter_mut().filter(|partner| partner.is_none()) {
        *partner = left.next();
    }
    partners
}

/// Position of the first match that is not inside a `{{reference}}`.
fn find_outside(text: &str, wanted: impl Fn(&str) -> bool) -> Option<usize> {
    let mut position = 0;
    while let Some(character) = text[position..].chars().next() {
        let rest = &text[position..];
        if rest.starts_with("{{")
            && let Some(end) = rest.find("}}")
        {
            position += end + 2;
            continue;
        }
        if wanted(rest) {
            return Some(position);
        }
        position += character.len_utf8();
    }
    None
}

fn split_outside(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = find_outside(rest, |rest| rest.starts_with(separator)) {
        parts.push(&rest[..at]);
        rest = &rest[at + separator.len_utf8()..];
    }
    parts.push(rest);
    parts
}

fn segments(text: &str, separator: char) -> Option<UrlPath> {
    let segments = split_outside(text, separator)
        .into_iter()
        .map(|segment| UrlSegment::Text(segment.to_owned()))
        .collect();
    Some(UrlPath::Segments(segments))
}

impl UrlParts {
    /// Take a URL apart, leaving `{{references}}` whole. Nothing is dropped:
    /// putting the parts together gives the same text.
    fn parse(text: &str) -> Self {
        let mut parts = Self::default();
        let mut rest = text;
        if let Some(at) = find_outside(rest, |rest| rest.starts_with('#')) {
            parts.hash = Some(rest[at + 1..].to_owned());
            rest = &rest[..at];
        }
        if let Some(at) = find_outside(rest, |rest| rest.starts_with('?')) {
            parts.query = split_outside(&rest[at + 1..], '&')
                .into_iter()
                .map(|param| {
                    let equals = find_outside(param, |rest| rest.starts_with('='));
                    KeyValue {
                        key: Some(param[..equals.unwrap_or(param.len())].to_owned()),
                        value: equals.map(|at| param[at + 1..].into()),
                        ..KeyValue::default()
                    }
                })
                .collect();
            rest = &rest[..at];
        }
        if let Some(at) = find_outside(rest, |rest| rest.starts_with([':', '/']))
            && rest[at..].starts_with("://")
        {
            parts.protocol = Some(rest[..at].to_owned());
            rest = &rest[at + 3..];
        }
        if let Some(at) = find_outside(rest, |rest| rest.starts_with('/')) {
            parts.path = segments(&rest[at + 1..], '/');
            rest = &rest[..at];
        }
        // The colons of credentials and IPv6 addresses do not start a port.
        let port = split_outside(rest, ':').last().copied().unwrap_or_default();
        if !port.is_empty() && port.len() < rest.len() && !port.contains(['@', ']']) {
            parts.port = Some(port.to_owned());
            rest = &rest[..rest.len() - port.len() - 1];
        }
        parts.host = segments(rest, '.');
        parts
    }

    /// Bring `raw` in line with the parts.
    pub fn update_raw(&mut self) {
        self.raw = Some(self.assemble(false));
    }

    /// The URL as text, with `:name` path segments filled in on request.
    fn assemble(&self, fill: bool) -> String {
        let mut url = String::new();
        if let Some(protocol) = &self.protocol {
            url.push_str(protocol.trim_end_matches("://"));
            url.push_str("://");
        }
        if let Some(host) = &self.host {
            url.push_str(&host.joined("."));
        }
        if let Some(port) = self.port.as_deref().filter(|port| !port.is_empty()) {
            url.push(':');
            url.push_str(port);
        }
        match &self.path {
            None => {}
            Some(UrlPath::Text(path)) => {
                let segments: Vec<_> = path
                    .trim_start_matches('/')
                    .split('/')
                    .map(|segment| {
                        if fill {
                            self.fill(segment)
                        } else {
                            segment.to_owned()
                        }
                    })
                    .collect();
                url.push('/');
                url.push_str(&segments.join("/"));
            }
            Some(UrlPath::Segments(segments)) => {
                for segment in segments {
                    url.push('/');
                    if fill {
                        url.push_str(&self.fill(segment.text()));
                    } else {
                        url.push_str(segment.text());
                    }
                }
            }
        }
        let mut separator = '?';
        for param in self.query.iter().filter(|param| !param.disabled) {
            url.push(separator);
            separator = '&';
            url.push_str(&escape_literal(param.key(), &['&', '#', '=']));
            // `?flag` and `?flag=` are different requests.
            if param.value.is_some() {
                url.push('=');
                url.push_str(&escape_literal(&param.value_text(), &['&', '#']));
            }
        }
        if let Some(hash) = &self.hash {
            url.push('#');
            url.push_str(hash);
        }
        url
    }

    /// Replace `:name` or `:name.suffix` by the path variable's value, if set.
    fn fill(&self, segment: &str) -> String {
        let Some(rest) = segment.strip_prefix(':') else {
            return segment.to_owned();
        };
        let name = rest.split('.').next().unwrap_or_default();
        let value = self
            .variable
            .iter()
            .find(|variable| !name.is_empty() && !variable.disabled && variable.name() == name)
            .map(Variable::value_text)
            .filter(|value| !value.is_empty());
        match value {
            Some(value) => value + &rest[name.len()..],
            None => segment.to_owned(),
        }
    }
}

/// Percent-encode separators so a parameter stays one parameter. References
/// like `{{name}}` are left alone; what they expand to is up to the user.
fn escape_literal(text: &str, separators: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let reference = rest
            .starts_with("{{")
            .then(|| rest.find("}}"))
            .flatten()
            .map(|end| end + 2);
        if let Some(end) = reference {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let mut characters = rest.chars();
        if let Some(character) = characters.next() {
            if separators.contains(&character) {
                out.push_str(&format!("%{:02X}", u32::from(character)));
            } else {
                out.push(character);
            }
        }
        rest = characters.as_str();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edited_text_survives_the_split_into_parts() {
        for text in [
            "",
            "localhost",
            "localhost:",
            "http://localhost:80/",
            "{{base}}/a//b/?x",
            "{{scheme}}://{{a.b}}.{{c/d}}.com:{{port}}/{{x?y}}/:id.json?{{q&r}}={{s#t}}&&k=v=w&e=#top#2",
            "https://us:er@[::1]:8080?",
            "http://user:secret@host/a:b",
            "[::1]",
            "a b/é?ü=ß",
            "{{broken/x?y",
        ] {
            let mut url = Url::default();
            url.set_text(text);
            assert_eq!(url.edit_text(), text);
            assert_eq!(url.text(), text);
        }
    }

    #[test]
    fn editing_the_text_keeps_what_it_does_not_show() {
        let mut url: Url = serde_json::from_value(json!({
            "raw": "http://h/:id/:kind?a=1&c=3", "protocol": "http", "host": ["h"],
            "path": [":id", ":kind"],
            "query": [{"key": "a", "value": "1", "description": "first"},
                      {"key": "b", "value": "2", "disabled": true},
                      {"key": "c", "value": "3"}],
            "variable": [{"key": "id", "value": "7", "description": "the id"},
                         {"key": "kind", "value": "x"}],
            "note": "kept"
        }))
        .unwrap();
        url.set_text("http://h/:ids/:kind?aa=1&c=4");
        assert_eq!(
            serde_json::to_value(&url).unwrap(),
            json!({
                "raw": "http://h/:ids/:kind?aa=1&c=4", "protocol": "http", "host": ["h"],
                "path": [":ids", ":kind"],
                "query": [{"key": "aa", "value": "1", "description": "first"},
                          {"key": "b", "value": "2", "disabled": true},
                          {"key": "c", "value": "4"}],
                "variable": [{"key": "ids", "value": "7", "description": "the id"},
                             {"key": "kind", "value": "x"}],
                "note": "kept"
            })
        );
        assert_eq!(url.request_text(), "http://h/7/x?aa=1&c=4");
        assert_eq!(url.edit_text(), "http://h/:ids/:kind?aa=1&c=4");
    }
}
