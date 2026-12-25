use crate::{Extra, lenient::*};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Text of a JSON value as Postman shows it: strings bare, everything else as JSON.
pub fn display_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Description {
    Text(String),
    Detailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(flatten)]
        extra: Extra,
    },
}

impl Description {
    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Detailed { content, .. } => content.as_deref().unwrap_or_default(),
        }
    }
}

/// Script source and similar fields: one string, or one string per line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TextOrLines {
    Text(String),
    Lines(Vec<String>),
}

impl TextOrLines {
    pub fn joined(&self, separator: &str) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Lines(lines) => lines.join(separator),
        }
    }
}

/// A header, query parameter or urlencoded field.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyValue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Normally a string; hand-written files also hold numbers and booleans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "is_false"
    )]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl KeyValue {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: Some(key.into()),
            value: Some(Value::String(value.into())),
            ..Self::default()
        }
    }

    pub fn key(&self) -> &str {
        self.key.as_deref().unwrap_or_default()
    }

    pub fn value_text(&self) -> String {
        self.value.as_ref().map(display_value).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Headers {
    /// `Name: value` lines.
    Raw(String),
    List(Vec<KeyValue>),
}

impl Default for Headers {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl Headers {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Raw(text) => text.is_empty(),
            Self::List(list) => list.is_empty(),
        }
    }

    /// The headers as a list to edit, converting raw text if needed.
    pub fn list_mut(&mut self) -> &mut Vec<KeyValue> {
        if let Self::Raw(_) = self {
            *self = Self::List(self.to_list());
        }
        match self {
            Self::List(list) => list,
            Self::Raw(_) => unreachable!("converted above"),
        }
    }

    /// Every header, including disabled ones. A `//` prefix disables a raw line.
    pub fn to_list(&self) -> Vec<KeyValue> {
        match self {
            Self::List(list) => list.clone(),
            Self::Raw(text) => text
                .lines()
                .filter_map(|line| {
                    let line = line.trim();
                    let (line, disabled) = match line.strip_prefix("//") {
                        Some(rest) => (rest.trim_start(), true),
                        None => (line, false),
                    };
                    let (key, value) = line.split_once(':')?;
                    let mut header = KeyValue::new(key.trim(), value.trim());
                    header.disabled = disabled;
                    Some(header)
                })
                .collect(),
        }
    }
}

/// A collection, folder or path variable.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "is_false"
    )]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Variable {
    pub fn is_secret(&self) -> bool {
        self.kind.as_deref() == Some("secret")
    }

    /// The variable's name; older exports only carry an `id`.
    pub fn name(&self) -> &str {
        self.key
            .as_deref()
            .or(self.id.as_deref())
            .unwrap_or_default()
    }

    pub fn value_text(&self) -> String {
        self.value.as_ref().map(display_value).unwrap_or_default()
    }
}
