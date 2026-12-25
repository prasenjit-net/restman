use crate::{Description, Extra, KeyValue, display_value, lenient::*};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A request body. Postman keeps the content of every mode the user has filled
/// in; only the one named by `mode` is sent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// `raw`, `urlencoded`, `formdata`, `file` or `graphql`; none means no body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    #[serde(
        default,
        deserialize_with = "form_fields",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub urlencoded: Vec<KeyValue>,
    #[serde(
        default,
        deserialize_with = "form_fields",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub formdata: Vec<FormParam>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileBody>,
    /// `query` and `variables`, both as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphql: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "is_false"
    )]
    pub disabled: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Body {
    /// `json`, `xml`, `javascript`… as chosen for a raw body.
    pub fn raw_language(&self) -> Option<&str> {
        self.options.as_ref()?.pointer("/raw/language")?.as_str()
    }

    pub fn set_raw_language(&mut self, language: &str) {
        let options = self.options.get_or_insert_with(|| json!({}));
        if !options.is_object() {
            *options = json!({});
        }
        if !options["raw"].is_object() {
            options["raw"] = json!({});
        }
        options["raw"]["language"] = language.into();
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FileBody {
    Path(String),
    Detailed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        src: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(flatten)]
        extra: Extra,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FileSource {
    One(String),
    Many(Vec<String>),
}

/// A multipart field: text (`value`) or one or more files (`src`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FormParam {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<FileSource>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(
        rename = "contentType",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub content_type: Option<String>,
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

impl FormParam {
    pub fn is_file(&self) -> bool {
        self.kind.as_deref() == Some("file") || (self.kind.is_none() && self.src.is_some())
    }

    pub fn value_text(&self) -> String {
        self.value.as_ref().map(display_value).unwrap_or_default()
    }
}
