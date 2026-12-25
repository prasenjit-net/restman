//! A resolved request that still names its files, for generating code.
use crate::{
    PrepareError, Step, Variables, body,
    prepare::{Head, body_of, head, parse_url},
};
use restman_collection::{Body, FileBody, FileSource};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    pub method: String,
    pub url: String,
    /// Those set by the user or needed by the body; none that every client adds.
    pub headers: Vec<(String, String)>,
    pub body: Option<OutlineBody>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutlineBody {
    Text(String),
    File(String),
    Multipart(Vec<OutlinePart>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlinePart {
    pub name: String,
    pub content: PartContent,
    pub content_type: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartContent {
    Text(String),
    File(String),
}

/// Resolve a request without reading its files. Variables without a value stay
/// as written.
pub fn outline(step: &Step, variables: &Variables) -> Result<Outline, PrepareError> {
    let Head {
        method,
        url,
        mut headers,
    } = head(step, variables)?;
    let mut content_type = None;
    let body = match body_of(step, &method).filter(|body| !body.disabled) {
        Some(body) if body.mode.as_deref() == Some("formdata") => multipart(body, variables),
        Some(Body {
            mode: Some(mode),
            file:
                Some(
                    FileBody::Path(path)
                    | FileBody::Detailed {
                        src: Some(path), ..
                    },
                ),
            ..
        }) if mode == "file" => {
            let path = variables.resolve(path);
            content_type = mime_guess::from_path(&path).first_raw().map(str::to_owned);
            Some(OutlineBody::File(path))
        }
        // The other kinds involve no files.
        Some(body) => body::encode(body, variables, Path::new("."))?.map(|encoded| {
            content_type = encoded.content_type;
            OutlineBody::Text(String::from_utf8_lossy(&encoded.bytes).into_owned())
        }),
        None => None,
    };
    let has_type = headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
    if let Some(content_type) = content_type.filter(|_| !has_type) {
        headers.push(("Content-Type".into(), content_type));
    }
    Ok(Outline {
        method,
        url: parse_url(&url).map_or(url, String::from),
        headers,
        body,
    })
}

fn multipart(body: &Body, variables: &Variables) -> Option<OutlineBody> {
    let mut parts = Vec::new();
    for field in body.formdata.iter().filter(|field| !field.disabled) {
        let mut part = |content| {
            parts.push(OutlinePart {
                name: variables.resolve(field.key.as_deref().unwrap_or_default()),
                content,
                content_type: field
                    .content_type
                    .as_deref()
                    .map(|kind| variables.resolve(kind)),
            });
        };
        let file = |path: &String| PartContent::File(variables.resolve(path));
        match &field.src {
            _ if !field.is_file() => {
                part(PartContent::Text(variables.resolve(&field.value_text())));
            }
            Some(FileSource::One(path)) => part(file(path)),
            Some(FileSource::Many(paths)) => paths.iter().for_each(|path| part(file(path))),
            None => {}
        }
    }
    (!parts.is_empty()).then_some(OutlineBody::Multipart(parts))
}
