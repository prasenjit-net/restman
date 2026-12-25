use crate::{Collection, Environment, preserve};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, ser::PrettyFormatter};

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("not valid JSON: {0}")]
    Json(serde_json::Error),
    #[error("{0}")]
    Unsupported(String),
    #[error("unexpected content: {0}")]
    Shape(serde_json::Error),
}

/// A parsed file together with the layout it had on disk.
#[derive(Clone, Debug)]
pub struct Document<T> {
    pub content: T,
    source: Option<Value>,
    indent: String,
    final_newline: bool,
}

impl<T: Serialize + DeserializeOwned> Document<T> {
    /// A document that has no file yet, laid out like a Postman export.
    pub fn new(content: T) -> Self {
        Self {
            content,
            source: None,
            indent: "\t".into(),
            final_newline: false,
        }
    }

    fn from_value(text: &str, source: Value) -> Result<Self, FormatError> {
        Ok(Self {
            content: T::deserialize(&source).map_err(FormatError::Shape)?,
            source: Some(source),
            indent: detect_indent(text),
            final_newline: text.ends_with('\n'),
        })
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        let mut value = serde_json::to_value(&self.content)?;
        if let Some(source) = &self.source {
            value = preserve::align(source, value);
        }
        let mut bytes = Vec::new();
        if self.indent.is_empty() {
            serde_json::to_writer(&mut bytes, &value)?;
        } else {
            let formatter = PrettyFormatter::with_indent(self.indent.as_bytes());
            let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
            value.serialize(&mut serializer)?;
        }
        if self.final_newline {
            bytes.push(b'\n');
        }
        Ok(String::from_utf8(bytes).expect("serde_json writes UTF-8"))
    }
}

impl Document<Collection> {
    pub fn parse(text: &str) -> Result<Self, FormatError> {
        let text = strip_bom(text);
        let value: Value = serde_json::from_str(text).map_err(FormatError::Json)?;
        check_collection(&value)?;
        Self::from_value(text, value)
    }
}

impl Document<Environment> {
    pub fn parse(text: &str) -> Result<Self, FormatError> {
        let text = strip_bom(text);
        let value: Value = serde_json::from_str(text).map_err(FormatError::Json)?;
        if !value.get("values").is_some_and(Value::is_array) {
            return Err(FormatError::Unsupported(
                "not a Postman environment: it has no \"values\" list".into(),
            ));
        }
        Self::from_value(text, value)
    }
}

fn check_collection(value: &Value) -> Result<(), FormatError> {
    let unsupported = |message: &str| Err(FormatError::Unsupported(message.into()));
    let Some(schema) = value.pointer("/info/schema").and_then(Value::as_str) else {
        if value.get("collection").is_some() {
            return unsupported(
                "this is a Postman API response; save the object inside \"collection\" instead",
            );
        }
        if value.get("requests").is_some() {
            return unsupported(
                "collection format v1 is not supported; export it from Postman as v2.1",
            );
        }
        return unsupported("not a Postman collection: \"info.schema\" is missing");
    };
    // v2.0 differs only in fields this model already reads both ways, and is
    // written back as v2.0.
    if schema.contains("/v2.1.") || schema.contains("/v2.0.") {
        Ok(())
    } else {
        Err(FormatError::Unsupported(format!(
            "unsupported collection schema {schema}; export it as v2.1"
        )))
    }
}

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// The whitespace before the first nested line, or empty for one-line JSON.
fn detect_indent(text: &str) -> String {
    text.trim_start()
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())
        .map(|line| {
            line.chars()
                .take_while(|character| matches!(character, ' ' | '\t'))
                .collect()
        })
        .unwrap_or_default()
}
