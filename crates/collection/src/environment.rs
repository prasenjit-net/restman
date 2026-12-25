use crate::{Extra, display_value, lenient::null_default};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An environment or globals export; both use the same layout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub values: Vec<EnvironmentValue>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Environment {
    pub fn is_globals(&self) -> bool {
        self.extra
            .get("_postman_variable_scope")
            .and_then(Value::as_str)
            == Some("globals")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentValue {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `default` or `secret`.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl EnvironmentValue {
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub fn is_secret(&self) -> bool {
        self.kind.as_deref() == Some("secret")
    }

    pub fn value_text(&self) -> String {
        self.value.as_ref().map(display_value).unwrap_or_default()
    }
}
