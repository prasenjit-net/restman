use crate::Extra;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Authentication settings. Parameters of every scheme the user has filled in
/// are kept; `kind` names the one in use, `noauth` meaning explicitly none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Auth {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub schemes: Extra,
}

impl Auth {
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            schemes: Extra::new(),
        }
    }

    /// A parameter of the scheme in use. Reads both the v2.1 list of
    /// `{key, value}` entries and the plain object used by v2.0.
    pub fn param(&self, key: &str) -> Option<&Value> {
        match self.schemes.get(&self.kind)? {
            Value::Array(params) => params
                .iter()
                .find(|param| param.get("key").and_then(Value::as_str) == Some(key))?
                .get("value"),
            Value::Object(params) => params.get(key),
            _ => None,
        }
    }

    /// Set a parameter of the scheme in use, keeping the layout already there.
    pub fn set_param(&mut self, key: &str, value: impl Into<Value>) {
        let value = value.into();
        let scheme = self
            .schemes
            .entry(self.kind.clone())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Object(params) = scheme {
            params.insert(key.to_owned(), value);
            return;
        }
        if !scheme.is_array() {
            *scheme = Value::Array(Vec::new());
        }
        let Value::Array(params) = scheme else { return };
        let existing = params
            .iter_mut()
            .filter_map(Value::as_object_mut)
            .find(|param| param.get("key").and_then(Value::as_str) == Some(key));
        match existing {
            Some(param) => {
                param.insert("value".into(), value);
            }
            None => {
                let kind = match value {
                    Value::Bool(_) => "boolean",
                    Value::Array(_) | Value::Object(_) => "any",
                    _ => "string",
                };
                params.push(json!({"key": key, "value": value, "type": kind}));
            }
        }
    }
}
