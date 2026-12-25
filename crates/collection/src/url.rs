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
            Self::Parts(parts) => parts.raw.clone().unwrap_or_else(|| parts.assemble()),
        }
    }

    /// The URL to send, with `{{variables}}` still unresolved. Like Postman this
    /// trusts the parts over `raw`, drops disabled parameters and fills in path
    /// variables.
    pub fn request_text(&self) -> String {
        match self {
            Self::Raw(raw) => raw.clone(),
            Self::Parts(parts) if parts.host.is_none() => {
                parts.raw.clone().unwrap_or_else(|| parts.assemble())
            }
            Self::Parts(parts) => parts.assemble(),
        }
    }
}

impl UrlParts {
    fn assemble(&self) -> String {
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
                    .map(|segment| self.fill(segment))
                    .collect();
                url.push('/');
                url.push_str(&segments.join("/"));
            }
            Some(UrlPath::Segments(segments)) => {
                for segment in segments {
                    url.push('/');
                    url.push_str(&self.fill(segment.text()));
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
