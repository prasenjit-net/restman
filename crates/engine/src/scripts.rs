//! Connects the script sandbox to a run: what scripts see, and what they do.
use crate::{
    Client, Event, Failure, PreparedRequest, Response, Scope, Step, Summary, Variables, cookies,
    digest, prepare,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use restman_collection::{Body, Request, RequestItem, RequestSpec};
use restman_sandbox::{Assertion, Host, HostReply};
use serde_json::{Map, Value, json};
use std::path::Path;

/// The parts of the context that stay the same for all scripts of a phase.
pub(crate) fn context(variables: &Variables, request: Value) -> Value {
    let mut environment = scope_json(&variables.environment);
    if let Some(name) = &variables.environment_name {
        environment["name"] = name.clone().into();
    }
    let data: Map<_, _> = variables.data.clone().into_iter().collect();
    json!({
        "_variables": scope_json(&variables.local),
        "environment": environment,
        "collectionVariables": scope_json(&variables.collection),
        "globals": scope_json(&variables.globals),
        "data": data,
        "request": request,
    })
}

fn scope_json(scope: &Scope) -> Value {
    let values: Vec<_> = scope
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value, "type": "any"}))
        .collect();
    json!({"values": values})
}

/// Take over the variables a script left behind.
pub(crate) fn update_variables(variables: &mut Variables, context: &Value) {
    for (name, scope) in [
        ("_variables", &mut variables.local),
        ("environment", &mut variables.environment),
        ("collectionVariables", &mut variables.collection),
        ("globals", &mut variables.globals),
    ] {
        let Some(values) = context[name]["values"].as_array() else {
            continue;
        };
        *scope = values
            .iter()
            .filter(|value| value["disabled"] != json!(true))
            .filter_map(|value| Some((value["key"].as_str()?.to_owned(), value["value"].clone())))
            .collect();
    }
}

/// A request before variables are resolved, for pre-request scripts.
pub(crate) fn request_json(spec: &RequestSpec) -> Value {
    match spec {
        RequestSpec::Url(url) => json!({"method": "GET", "url": url}),
        RequestSpec::Full(request) => serde_json::to_value(request).unwrap_or_default(),
    }
}

/// Apply a pre-request script's changes to the URL, method, headers and body.
pub(crate) fn update_request(item: &mut RequestItem, changed: &Value) -> Result<(), String> {
    let changed: Request = serde_json::from_value(changed.clone())
        .map_err(|error| format!("the script left an invalid request: {error}"))?;
    let mut request = match std::mem::take(&mut item.request) {
        RequestSpec::Full(request) => request,
        RequestSpec::Url(_) => Box::default(),
    };
    request.url = changed.url;
    request.method = changed.method;
    request.header = changed.header;
    request.body = changed.body;
    item.request = RequestSpec::Full(request);
    Ok(())
}

/// The request as sent, for test scripts: the original structure of the body,
/// with variables resolved.
pub(crate) fn sent_json(
    item: &RequestItem,
    sent: &PreparedRequest,
    variables: &Variables,
) -> Value {
    let headers: Vec<_> = sent
        .headers
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value}))
        .collect();
    let mut request = json!({"method": sent.method, "url": sent.url.as_str(), "header": headers});
    if let RequestSpec::Full(full) = &item.request {
        for (name, value) in [
            ("body", full.body.as_ref().map(serde_json::to_value)),
            ("auth", full.auth.as_ref().map(serde_json::to_value)),
        ] {
            if let Some(Ok(mut value)) = value {
                resolve_all(&mut value, variables);
                request[name] = value;
            }
        }
    }
    request
}

fn resolve_all(value: &mut Value, variables: &Variables) {
    match value {
        Value::String(text) => *text = variables.resolve(text),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| resolve_all(item, variables)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|item| resolve_all(item, variables)),
        _ => {}
    }
}

pub(crate) fn response_json(response: &Response) -> Value {
    let headers: Vec<_> = response
        .headers
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value}))
        .collect();
    json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "code": response.status,
        "status": response.reason,
        "header": headers,
        "stream": {"type": "Base64", "data": BASE64_STANDARD.encode(&response.body)},
        "responseTime": response.timings.total.as_millis() as u64,
    })
}

/// Lets a script send requests, use cookies and report results.
pub(crate) struct ScriptHost<'a> {
    pub(crate) client: &'a mut Client,
    pub(crate) summary: &'a mut Summary,
    pub(crate) report: &'a mut dyn FnMut(Event<'_>),
}

impl Host for ScriptHost<'_> {
    fn console(&mut self, level: &str, text: &str) {
        (self.report)(Event::Console { level, text });
    }

    fn assertion(&mut self, assertion: Assertion) {
        self.summary.tests += 1;
        if assertion.skipped {
            self.summary.tests_skipped += 1;
        } else if assertion.failure.is_some() {
            self.summary.tests_failed += 1;
        }
        (self.report)(Event::Test {
            assertion: &assertion,
        });
    }

    async fn send(&mut self, request: Value) -> Result<HostReply, String> {
        let mut request: Request =
            serde_json::from_value(request).map_err(|error| format!("invalid request: {error}"))?;
        if let Some(body) = &mut request.body
            && remove_files(body)
        {
            self.console("warn", "uploading files from scripts is not allowed");
        }
        // Like Postman, `pm.sendRequest` sends text as given, without
        // resolving variables.
        let item = RequestItem {
            request: RequestSpec::Full(Box::new(request)),
            ..RequestItem::default()
        };
        let auth = match &item.request {
            RequestSpec::Full(request) => request.auth.as_ref(),
            RequestSpec::Url(_) => None,
        };
        let mut step = Step {
            item: &item,
            folders: Vec::new(),
            auth,
            behavior: Default::default(),
            events: Vec::new(),
        };
        step.behavior.disable_body_pruning = true;
        let variables = Variables::default();
        let mut prepared =
            prepare(&step, &variables, Path::new(".")).map_err(|error| error.to_string())?;
        let outcome = digest::send(self.client, &mut prepared, &step, &variables, |_, _| {}).await;
        let outcome = match outcome {
            Ok(response) => Ok(response),
            Err(Failure::Send(error)) => Err(error),
            Err(other) => return Err(other.to_string()),
        };
        // As in Newman, these count like the collection's own requests.
        self.summary.requests += 1;
        match &outcome {
            Ok(response) => {
                self.summary.received += response.transferred;
                self.summary.response_time += response.timings.total;
            }
            Err(_) => self.summary.requests_failed += 1,
        }
        (self.report)(Event::ScriptRequest {
            request: &prepared,
            outcome: outcome.as_ref(),
        });
        let response = outcome.map_err(|error| error.to_string())?;
        Ok(HostReply {
            response: response_json(&response),
            cookies: cookies::for_url(&self.client.cookies.lock(), &response.url),
        })
    }

    fn cookies(&mut self, method: &str, arguments: &[Value]) -> Result<Value, String> {
        cookies::call(&mut self.client.cookies.lock(), method, arguments)
    }
}

/// Scripts come with the collection, so they may not read local files.
fn remove_files(body: &mut Body) -> bool {
    match body.mode.as_deref() {
        Some("file") => {
            body.file = None;
            body.mode = None;
            true
        }
        Some("formdata") => {
            let before = body.formdata.len();
            body.formdata.retain(|field| !field.is_file());
            body.formdata.len() != before
        }
        _ => false,
    }
}
