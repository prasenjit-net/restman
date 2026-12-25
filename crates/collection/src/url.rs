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

impl UrlPath {
    pub fn joined(&self, separator: &str) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Segments(segments) => segments
                .iter()
                .map(|segment| match segment {
                    UrlSegment::Text(text) => text.as_str(),
                    UrlSegment::Typed { value, .. } => value.as_deref().unwrap_or_default(),
                })
                .collect::<Vec<_>>()
                .join(separator),
        }
    }
}

impl Url {
    /// The URL as typed, with `{{variables}}` unresolved and disabled query
    /// parameters left out. Built from the parts when there is no `raw`.
    pub fn text(&self) -> String {
        let parts = match self {
            Self::Raw(raw) => return raw.clone(),
            Self::Parts(parts) => parts,
        };
        if let Some(raw) = &parts.raw {
            return raw.clone();
        }
        let mut url = String::new();
        if let Some(protocol) = &parts.protocol {
            url.push_str(protocol.trim_end_matches("://"));
            url.push_str("://");
        }
        if let Some(host) = &parts.host {
            url.push_str(&host.joined("."));
        }
        if let Some(port) = parts.port.as_deref().filter(|port| !port.is_empty()) {
            url.push(':');
            url.push_str(port);
        }
        if let Some(path) = &parts.path {
            let path = path.joined("/");
            if !path.starts_with('/') {
                url.push('/');
            }
            url.push_str(&path);
        }
        let mut separator = '?';
        for param in parts.query.iter().filter(|param| !param.disabled) {
            url.push(separator);
            separator = '&';
            url.push_str(param.key());
            // `?flag` and `?flag=` are different requests.
            if param.value.is_some() {
                url.push('=');
                url.push_str(&param.value_text());
            }
        }
        if let Some(hash) = &parts.hash {
            url.push('#');
            url.push_str(hash);
        }
        url
    }
}
