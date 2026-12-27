use crate::{
    Step, Variables,
    auth::{Credential, credential},
    aws, body,
    digest::Digest,
    variables::unresolved,
};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use restman_collection::{Body, RequestSpec, Url};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};

pub(crate) type Header = (String, String);

/// Methods Postman sends without a body unless `disableBodyPruning` is set.
const WITHOUT_BODY: [&str; 5] = ["GET", "COPY", "HEAD", "PURGE", "UNLOCK"];

const QUERY_PART: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'&')
    .add(b'\'')
    .add(b'<')
    .add(b'>');
const QUERY_KEY: &AsciiSet = &QUERY_PART.add(b'=');

#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    #[error("the request has no URL")]
    NoUrl,
    #[error("variable {{{{{0}}}}} in the host is not defined")]
    UndefinedHost(String),
    #[error("invalid URL {url}: {reason}")]
    Url { url: String, reason: String },
    #[error("{0} authentication is not supported yet")]
    UnsupportedAuth(String),
    #[error("code for {0} is not available")]
    NoCode(&'static str),
    #[error("unknown body type \"{0}\"")]
    UnsupportedBody(String),
    #[error("cannot read {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
}

/// A request with every variable resolved, ready to send.
#[derive(Clone, Debug)]
pub struct PreparedRequest {
    pub method: String,
    pub url: url::Url,
    pub headers: Vec<Header>,
    pub body: Option<Vec<u8>>,
    /// Names of variables that had no value and were sent as written.
    pub unresolved: Vec<String>,
}

impl PreparedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn remove_header(&mut self, name: &str) {
        self.headers
            .retain(|(key, _)| !key.eq_ignore_ascii_case(name));
    }
}

/// Method, address and headers with variables resolved and auth applied.
pub(crate) struct Head {
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) headers: Vec<Header>,
}

pub(crate) fn head(step: &Step, variables: &Variables) -> Result<Head, PrepareError> {
    let method = variables
        .resolve(step.item.request.method())
        .to_ascii_uppercase();
    let mut headers = Vec::new();
    let url = match &step.item.request {
        RequestSpec::Url(url) => url.clone(),
        RequestSpec::Full(request) => {
            for header in request
                .header
                .to_list()
                .iter()
                .filter(|header| !header.disabled)
            {
                let name = variables.resolve(header.key());
                if !name.trim().is_empty() {
                    let value = variables.resolve(&header.value_text());
                    headers.push((name.trim().to_owned(), value));
                }
            }
            request
                .url
                .as_ref()
                .map(Url::request_text)
                .unwrap_or_default()
        }
    };
    let mut url = variables.resolve(url.trim());
    match credential(step.auth, variables)? {
        Credential::None => {}
        Credential::Header((name, value)) => {
            headers.retain(|(key, _)| !key.eq_ignore_ascii_case(&name));
            headers.push((name, value));
        }
        Credential::Query(name, value) => url = with_query_param(&url, &name, &value),
    }
    Ok(Head {
        method,
        url,
        headers,
    })
}

/// The body, unless the method goes without one.
pub(crate) fn body_of<'a>(step: &Step<'a>, method: &str) -> Option<&'a Body> {
    let RequestSpec::Full(request) = &step.item.request else {
        return None;
    };
    let sends = step.behavior.disable_body_pruning || !WITHOUT_BODY.contains(&method);
    request.body.as_ref().filter(|_| sends)
}

/// Turn a request into what goes on the wire. Relative file paths in the body
/// are looked up in `working_dir`.
pub fn prepare(
    step: &Step,
    variables: &Variables,
    working_dir: &Path,
) -> Result<PreparedRequest, PrepareError> {
    let Head {
        method,
        url,
        headers,
    } = head(step, variables)?;
    let encoded = match body_of(step, &method) {
        Some(body) => body::encode(body, variables, working_dir)?,
        None => None,
    };
    let mut names = BTreeSet::new();
    unresolved(&url, &mut names);
    for (name, value) in &headers {
        unresolved(name, &mut names);
        unresolved(value, &mut names);
    }
    let mut prepared = PreparedRequest {
        method,
        url: parse_url(&url)?,
        headers,
        body: None,
        unresolved: names.into_iter().collect(),
    };
    if let Some(encoded) = encoded {
        set_content_type(&mut prepared, encoded.content_type, step);
        prepared.body = Some(encoded.bytes);
    }
    sign(&mut prepared, step, variables)?;
    add_default_headers(&mut prepared, step);
    Ok(prepared)
}

/// Add the credentials that depend on everything else about the request.
pub(crate) fn sign(
    prepared: &mut PreparedRequest,
    step: &Step,
    variables: &Variables,
) -> Result<(), PrepareError> {
    if let Some(digest) = Digest::new(step.auth, variables).filter(Digest::is_complete) {
        digest.sign(prepared)?;
    }
    if let Some(auth) = step.auth.filter(|auth| auth.kind == "awsv4") {
        aws::sign(prepared, auth, variables, &aws::now());
    }
    Ok(())
}

fn set_content_type(prepared: &mut PreparedRequest, automatic: Option<String>, step: &Step) {
    let Some(automatic) = automatic else { return };
    let existing = prepared
        .headers
        .iter_mut()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-type"));
    match existing {
        // A hand-written multipart type cannot know the boundary.
        Some((_, value)) => {
            let kind = value.to_ascii_lowercase();
            if kind.starts_with("multipart/")
                && !kind.contains("boundary=")
                && let Some((_, boundary)) = automatic.split_once("; ")
            {
                *value = format!("{}; {boundary}", value.trim_end_matches([';', ' ']));
            }
        }
        None if is_disabled(step, "content-type") => {}
        None => prepared.headers.push(("Content-Type".into(), automatic)),
    }
}

fn add_default_headers(prepared: &mut PreparedRequest, step: &Step) {
    for (name, value) in [
        ("User-Agent", concat!("Restman/", env!("CARGO_PKG_VERSION"))),
        ("Accept", "*/*"),
        ("Cache-Control", "no-cache"),
        ("Accept-Encoding", "gzip, deflate, br"),
    ] {
        if prepared.header(name).is_none() && !is_disabled(step, &name.to_ascii_lowercase()) {
            prepared.headers.push((name.into(), value.into()));
        }
    }
}

fn is_disabled(step: &Step, lower_case_name: &str) -> bool {
    step.behavior
        .disabled_headers
        .iter()
        .any(|name| name == lower_case_name)
}

/// The host a request goes to, with its port if it is unusual. None while
/// variables in it have no value.
pub fn host(step: &Step, variables: &Variables) -> Option<String> {
    let url = match &step.item.request {
        RequestSpec::Url(url) => url.clone(),
        RequestSpec::Full(request) => request.url.as_ref()?.request_text(),
    };
    let url = parse_url(variables.resolve(url.trim()).trim()).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.into(),
    })
}

pub(crate) fn parse_url(text: &str) -> Result<url::Url, PrepareError> {
    if text.is_empty() {
        return Err(PrepareError::NoUrl);
    }
    let absolute = if text.contains("://") {
        text.to_owned()
    } else {
        format!("http://{text}")
    };
    // An undefined host variable would otherwise surface as a DNS failure.
    let authority = absolute.split_once("://").map_or("", |(_, rest)| rest);
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let mut names = BTreeSet::new();
    unresolved(authority, &mut names);
    if let Some(name) = names.into_iter().next() {
        return Err(PrepareError::UndefinedHost(name));
    }
    let invalid = |reason: String| PrepareError::Url {
        url: text.to_owned(),
        reason,
    };
    let url = url::Url::parse(&absolute).map_err(|error| invalid(error.to_string()))?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        other => Err(invalid(format!("{other} is not supported"))),
    }
}

fn with_query_param(url: &str, name: &str, value: &str) -> String {
    let (head, hash) = match url.split_once('#') {
        Some((head, hash)) => (head, format!("#{hash}")),
        None => (url, String::new()),
    };
    let (base, query) = head.split_once('?').unwrap_or((head, ""));
    let mut params: Vec<_> = query
        .split('&')
        .filter(|param| !param.is_empty() && param.split('=').next() != Some(name))
        .map(str::to_owned)
        .collect();
    params.push(format!(
        "{}={}",
        utf8_percent_encode(name, QUERY_KEY),
        utf8_percent_encode(value, QUERY_PART)
    ));
    format!("{base}?{}{hash}", params.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan;
    use restman_collection::Collection;
    use serde_json::{Value, json};

    fn prepared(request: Value) -> Result<PreparedRequest, PrepareError> {
        let collection: Collection = serde_json::from_value(json!({
            "info": {"name": "c", "schema": "s"},
            "item": [{"name": "r", "request": request}]
        }))
        .unwrap();
        let mut variables = Variables::default();
        for (key, value) in [
            ("base", "https://api.test/v1"),
            ("id", "7"),
            ("both", "x&y=1"),
            ("secret", "s3cret"),
        ] {
            variables.environment.insert(key.into(), json!(value));
        }
        prepare(
            &plan(&collection, &[]).unwrap()[0],
            &variables,
            Path::new("."),
        )
    }

    fn url(value: Value) -> String {
        prepared(json!({"url": value})).unwrap().url.to_string()
    }

    #[test]
    fn urls_are_assembled_like_postman_does() {
        assert_eq!(
            url(json!("example.test/a b?q=1 2")),
            "http://example.test/a%20b?q=1%202"
        );
        // Substitution happens on the whole text, so a value may add parameters.
        assert_eq!(
            url(json!("{{base}}/x?a={{both}}")),
            "https://api.test/v1/x?a=x&y=1"
        );
        // The parts win over `raw`, and path variables keep their suffix.
        assert_eq!(
            url(json!({
                "raw": "stale", "host": ["{{base}}"], "path": ["users", ":user.json", ":unset"],
                "query": [{"key": "on", "value": "1"}, {"key": "off", "value": "1", "disabled": true}],
                "variable": [{"key": "user", "value": "{{id}}"}]
            })),
            "https://api.test/v1/users/7.json/:unset?on=1"
        );
    }

    #[test]
    fn unusable_urls_are_explained() {
        let error = |value: Value| prepared(json!({"url": value})).unwrap_err().to_string();
        assert!(error(json!("")).contains("no URL"));
        assert!(error(json!("{{nope}}/x")).contains("{{nope}}"));
        assert!(error(json!("ftp://host/x")).contains("ftp"));
    }

    #[test]
    fn credentials_replace_what_the_user_typed() {
        let auth = |auth: Value| {
            prepared(json!({
                "auth": auth, "url": "http://h.test/?api_key=old&z=1",
                "header": [{"key": "authorization", "value": "typed"}]
            }))
            .unwrap()
        };
        let basic = auth(json!({"type": "basic", "basic": [
            {"key": "username", "value": "ada"}, {"key": "password", "value": "{{secret}}"}]}));
        assert_eq!(
            basic.header("Authorization"),
            Some("Basic YWRhOnMzY3JldA==")
        );
        let bearer =
            auth(json!({"type": "bearer", "bearer": [{"key": "token", "value": "{{secret}}"}]}));
        assert_eq!(bearer.header("Authorization"), Some("Bearer s3cret"));
        assert_eq!(
            bearer
                .headers
                .iter()
                .filter(|(key, _)| key.eq_ignore_ascii_case("authorization"))
                .count(),
            1
        );
        let query = auth(json!({"type": "apikey", "apikey": [
            {"key": "key", "value": "api_key"}, {"key": "value", "value": "a&b"}, {"key": "in", "value": "query"}]}));
        assert_eq!(query.url.as_str(), "http://h.test/?z=1&api_key=a%26b");
        assert_eq!(query.header("Authorization"), Some("typed"));
        assert!(matches!(
            prepared(json!({"auth": {"type": "hawk"}, "url": "http://h.test"})),
            Err(PrepareError::UnsupportedAuth(_))
        ));
    }

    #[test]
    fn undefined_variables_are_reported() {
        let request = prepared(json!({
            "url": "{{base}}/{{gone}}", "header": [{"key": "X", "value": "{{missing}}"}]
        }))
        .unwrap();
        assert_eq!(request.unresolved, ["gone", "missing"]);
    }

    #[test]
    fn bodies_are_dropped_for_get_and_typed_otherwise() {
        let body = json!({"mode": "raw", "raw": "{\"id\": {{id}}}", "options": {"raw": {"language": "json"}}});
        let get = prepared(json!({"url": "http://h.test", "body": body})).unwrap();
        assert!(get.body.is_none() && get.header("Content-Type").is_none());
        let post =
            prepared(json!({"method": "post", "url": "http://h.test", "body": body})).unwrap();
        assert_eq!(post.method, "POST");
        assert_eq!(post.body.as_deref(), Some(&b"{\"id\": 7}"[..]));
        assert_eq!(post.header("Content-Type"), Some("application/json"));
    }
}
