use crate::{Auth, Body, Description, Extra, Headers, TextOrLines, Url, Variable, lenient::*};
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::Value;

pub const SCHEMA_V2_1: &str =
    "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub info: Info,
    #[serde(default, deserialize_with = "null_default")]
    pub item: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub event: Vec<Event>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub variable: Vec<Variable>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Collection {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            info: Info {
                postman_id: None,
                name: Some(name.into()),
                description: None,
                schema: SCHEMA_V2_1.into(),
                extra: Extra::new(),
            },
            item: Vec::new(),
            auth: None,
            event: Vec::new(),
            variable: Vec::new(),
            extra: Extra::new(),
        }
    }

    pub fn name(&self) -> &str {
        self.info.name.as_deref().unwrap_or("Untitled collection")
    }

    /// Requests at any depth, in run order.
    pub fn requests(&self) -> Vec<&RequestItem> {
        fn collect<'a>(items: &'a [Item], out: &mut Vec<&'a RequestItem>) {
            for item in items {
                match item {
                    Item::Folder(folder) => collect(&folder.item, out),
                    Item::Request(request) => out.push(request),
                }
            }
        }
        let mut out = Vec::new();
        collect(&self.item, &mut out);
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Info {
    #[serde(
        rename = "_postman_id",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub postman_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    pub schema: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Item {
    Folder(Box<Folder>),
    Request(Box<RequestItem>),
}

impl Item {
    pub fn name(&self) -> &str {
        match self {
            Self::Folder(folder) => folder.name.as_deref(),
            Self::Request(request) => request.name.as_deref(),
        }
        .unwrap_or_default()
    }
}

// Written by hand rather than `untagged` so an error says which item is broken.
impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("unnamed item")
            .to_owned();
        let item = if value.get("item").is_some() {
            serde_json::from_value(value).map(Self::Folder)
        } else if value.get("request").is_some() {
            serde_json::from_value(value).map(Self::Request)
        } else {
            return Err(D::Error::custom(format!(
                "\"{name}\" is neither a folder nor a request"
            )));
        };
        item.map_err(|error| D::Error::custom(format!("in \"{name}\": {error}")))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub item: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub event: Vec<Event>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub variable: Vec<Variable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub event: Vec<Event>,
    pub request: RequestSpec,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub response: Vec<SavedResponse>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A request, or just a URL to GET.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum RequestSpec {
    Url(String),
    Full(Box<Request>),
}

// Like `Item`, not derived so that errors name the offending field.
impl<'de> Deserialize<'de> for RequestSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::String(url) => Ok(Self::Url(url)),
            value => serde_json::from_value(value)
                .map(Self::Full)
                .map_err(D::Error::custom),
        }
    }
}

impl RequestSpec {
    /// The request with all its fields, for editing.
    pub fn full_mut(&mut self) -> &mut Request {
        if let Self::Url(url) = self {
            let request = Request {
                method: Some("GET".into()),
                url: Some(Url::Raw(std::mem::take(url))),
                ..Request::default()
            };
            *self = Self::Full(Box::new(request));
        }
        match self {
            Self::Full(request) => request,
            Self::Url(_) => unreachable!("converted above"),
        }
    }
}

impl Default for RequestSpec {
    fn default() -> Self {
        Self::Full(Box::default())
    }
}

impl RequestSpec {
    pub fn method(&self) -> &str {
        match self {
            Self::Url(_) => "GET",
            Self::Full(request) => request.method.as_deref().unwrap_or("GET"),
        }
    }

    pub fn url(&self) -> String {
        match self {
            Self::Url(url) => url.clone(),
            Self::Full(request) => request.url.as_ref().map(Url::text).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// None inherits from the parent folder or collection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Headers::is_empty"
    )]
    pub header: Headers,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<Url>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// An example response saved with a request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        rename = "originalRequest",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub original_request: Option<RequestSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A script attached to `prerequest` or `test`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub listen: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<Script>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "is_false"
    )]
    pub disabled: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Script {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<TextOrLines>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The source of the script for `prerequest` or `test`.
pub fn script_source(events: &[Event], listen: &str) -> String {
    events
        .iter()
        .find(|event| event.listen == listen)
        .and_then(|event| event.script.as_ref())
        .map(Script::source)
        .unwrap_or_default()
}

/// Replace a script. An empty one is removed.
pub fn set_script_source(events: &mut Vec<Event>, listen: &str, source: &str) {
    let position = events.iter().position(|event| event.listen == listen);
    if source.is_empty() {
        if let Some(position) = position {
            events.remove(position);
        }
        return;
    }
    let position = position.unwrap_or_else(|| {
        let mut extra = Extra::new();
        extra.insert("type".into(), "text/javascript".into());
        events.push(Event {
            listen: listen.into(),
            script: Some(Script { exec: None, extra }),
            disabled: false,
            extra: Extra::new(),
        });
        events.len() - 1
    });
    let script = events[position].script.get_or_insert_default();
    script.exec = Some(match script.exec {
        Some(TextOrLines::Text(_)) => TextOrLines::Text(source.into()),
        _ => TextOrLines::Lines(source.split('\n').map(str::to_owned).collect()),
    });
}

impl Script {
    pub fn source(&self) -> String {
        self.exec
            .as_ref()
            .map(|exec| exec.joined("\n"))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scripts_are_edited_in_place() {
        let mut events: Vec<Event> = serde_json::from_value(json!([
            {"listen": "test", "script": {"id": "s", "exec": ["a", "b"]}}
        ]))
        .unwrap();
        assert_eq!(script_source(&events, "test"), "a\nb");
        set_script_source(&mut events, "test", "c\n");
        set_script_source(&mut events, "prerequest", "d");
        assert_eq!(
            serde_json::to_value(&events).unwrap(),
            json!([
                {"listen": "test", "script": {"id": "s", "exec": ["c", ""]}},
                {"listen": "prerequest", "script": {"type": "text/javascript", "exec": ["d"]}}
            ])
        );
        set_script_source(&mut events, "test", "");
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn a_plain_url_becomes_a_full_request() {
        let mut spec = RequestSpec::Url("http://h/x".into());
        spec.full_mut().method = Some("PUT".into());
        assert_eq!(
            serde_json::to_value(&spec).unwrap(),
            json!({"method": "PUT", "url": "http://h/x"})
        );
    }
}
