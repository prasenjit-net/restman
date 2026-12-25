use crate::{PrepareError, Variables, prepare::Header};
use base64::{Engine, prelude::BASE64_STANDARD};
use restman_collection::{Auth, display_value};

/// What signing adds to a request.
pub(crate) enum Credential {
    None,
    /// Replaces a header of the same name.
    Header(Header),
    /// Replaces query parameters of the same name.
    Query(String, String),
}

pub(crate) fn credential(
    auth: Option<&Auth>,
    variables: &Variables,
) -> Result<Credential, PrepareError> {
    let Some(auth) = auth else {
        return Ok(Credential::None);
    };
    let param = |name: &str| {
        auth.param(name)
            .map(|value| variables.resolve(&display_value(value)))
            .unwrap_or_default()
    };
    let authorization = |value: String| Credential::Header(("Authorization".into(), value));
    Ok(match auth.kind.as_str() {
        "noauth" => Credential::None,
        "basic" => {
            let pair = format!("{}:{}", param("username"), param("password"));
            authorization(format!("Basic {}", BASE64_STANDARD.encode(pair)))
        }
        "bearer" => match param("token") {
            token if token.is_empty() => Credential::None,
            token => authorization(format!("Bearer {token}")),
        },
        "apikey" => {
            let (key, value) = (param("key"), param("value"));
            if key.is_empty() {
                Credential::None
            } else if param("in") == "query" {
                Credential::Query(key, value)
            } else {
                Credential::Header((key, value))
            }
        }
        other => return Err(PrepareError::UnsupportedAuth(other.into())),
    })
}
