use crate::{PrepareError, Variables};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use restman_collection::{Body, FileBody, FileSource, FormParam, display_value};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Everything but RFC 3986 unreserved characters.
const FORM: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) struct Encoded {
    pub(crate) bytes: Vec<u8>,
    pub(crate) content_type: Option<String>,
}

/// The bytes to send, or None for no body at all.
pub(crate) fn encode(
    body: &Body,
    variables: &Variables,
    working_dir: &Path,
) -> Result<Option<Encoded>, PrepareError> {
    if body.disabled {
        return Ok(None);
    }
    let encoded = match body.mode.as_deref() {
        Some("raw") => {
            let text = variables.resolve(body.raw.as_deref().unwrap_or_default());
            if text.is_empty() {
                return Ok(None);
            }
            let kind = match body.raw_language() {
                Some("json") => "application/json",
                Some("xml") => "application/xml",
                Some("html") => "text/html",
                Some("javascript") => "application/javascript",
                _ => "text/plain",
            };
            Encoded {
                bytes: text.into(),
                content_type: Some(kind.into()),
            }
        }
        Some("urlencoded") => {
            let fields: Vec<_> = body
                .urlencoded
                .iter()
                .filter(|field| !field.disabled)
                .collect();
            if fields.is_empty() {
                return Ok(None);
            }
            let escape =
                |text: &str| utf8_percent_encode(&variables.resolve(text), FORM).to_string();
            let text = fields
                .iter()
                .map(|field| format!("{}={}", escape(field.key()), escape(&field.value_text())))
                .collect::<Vec<_>>()
                .join("&");
            Encoded {
                bytes: text.into(),
                content_type: Some("application/x-www-form-urlencoded".into()),
            }
        }
        Some("formdata") => {
            let fields: Vec<_> = body
                .formdata
                .iter()
                .filter(|field| !field.disabled)
                .collect();
            if fields.is_empty() {
                return Ok(None);
            }
            multipart(&fields, variables, working_dir)?
        }
        Some("file") => {
            let (path, content) = match &body.file {
                Some(FileBody::Path(path)) => (Some(path), None),
                Some(FileBody::Detailed { src, content, .. }) => (src.as_ref(), content.as_ref()),
                None => (None, None),
            };
            match (path, content) {
                (Some(path), _) => Encoded {
                    bytes: read(path, variables, working_dir)?,
                    content_type: mime_guess::from_path(variables.resolve(path))
                        .first_raw()
                        .map(str::to_owned),
                },
                (None, Some(content)) => Encoded {
                    bytes: variables.resolve(content).into(),
                    content_type: None,
                },
                (None, None) => return Ok(None),
            }
        }
        Some("graphql") => match body
            .graphql
            .as_ref()
            .and_then(|graphql| graphql_json(graphql, variables))
        {
            Some(text) => Encoded {
                bytes: text.into(),
                content_type: Some("application/json".into()),
            },
            None => return Ok(None),
        },
        Some(other) => return Err(PrepareError::UnsupportedBody(other.into())),
        None => return Ok(None),
    };
    Ok(Some(encoded))
}

/// Postman stores `variables` as the text of a JSON object, which goes into the
/// payload untouched so that number formatting and key order survive.
fn graphql_json(graphql: &Value, variables: &Variables) -> Option<String> {
    let mut fields = Vec::new();
    for name in ["query", "operationName", "variables"] {
        let text = match graphql.get(name) {
            None | Some(Value::Null) => continue,
            Some(Value::String(text)) => {
                let text = variables.resolve(text);
                if name != "variables" {
                    Value::String(text).to_string()
                } else if text.trim().is_empty() {
                    continue;
                } else {
                    text
                }
            }
            Some(other) => variables.resolve(&other.to_string()),
        };
        fields.push(format!("\"{name}\":{text}"));
    }
    (!fields.is_empty()).then(|| format!("{{{}}}", fields.join(",")))
}

fn multipart(
    fields: &[&FormParam],
    variables: &Variables,
    working_dir: &Path,
) -> Result<Encoded, PrepareError> {
    let boundary = format!("--------------------------{:024}", fastrand::u64(..));
    let mut bytes = Vec::new();
    for field in fields {
        let name = variables.resolve(field.key.as_deref().unwrap_or_default());
        let kind = field
            .content_type
            .as_deref()
            .map(|kind| variables.resolve(kind));
        if !field.is_file() {
            let value = field.value.as_ref().map(display_value).unwrap_or_default();
            let value = variables.resolve(&value);
            part(
                &mut bytes,
                &boundary,
                &name,
                None,
                kind.as_deref(),
                value.as_bytes(),
            );
            continue;
        }
        let paths = match &field.src {
            Some(FileSource::One(path)) => std::slice::from_ref(path),
            Some(FileSource::Many(paths)) => paths,
            None => &[],
        };
        if paths.is_empty() {
            // As a browser submits a file input with nothing chosen.
            part(&mut bytes, &boundary, &name, Some(""), kind.as_deref(), b"");
        }
        for path in paths {
            let content = read(path, variables, working_dir)?;
            let path = PathBuf::from(variables.resolve(path));
            let file_name = path.file_name().unwrap_or_default().to_string_lossy();
            let guessed = mime_guess::from_path(&path).first_or_octet_stream();
            let kind = kind.as_deref().unwrap_or(guessed.essence_str());
            part(
                &mut bytes,
                &boundary,
                &name,
                Some(&file_name),
                Some(kind),
                &content,
            );
        }
    }
    bytes.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok(Encoded {
        bytes,
        content_type: Some(format!("multipart/form-data; boundary={boundary}")),
    })
}

fn part(
    out: &mut Vec<u8>,
    boundary: &str,
    name: &str,
    file_name: Option<&str>,
    content_type: Option<&str>,
    content: &[u8],
) {
    // The escapes browsers use; a bare quote or line break would end the value.
    let quote = |text: &str| {
        text.replace('"', "%22")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    };
    let mut head = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
        quote(name)
    );
    if let Some(file_name) = file_name {
        head.push_str(&format!("; filename=\"{}\"", quote(file_name)));
    }
    if let Some(content_type) = content_type {
        head.push_str(&format!("\r\nContent-Type: {content_type}"));
    }
    head.push_str("\r\n\r\n");
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(content);
    out.extend_from_slice(b"\r\n");
}

fn read(path: &str, variables: &Variables, working_dir: &Path) -> Result<Vec<u8>, PrepareError> {
    let path = working_dir.join(variables.resolve(path));
    fs::read(&path).map_err(|source| PrepareError::File { path, source })
}
