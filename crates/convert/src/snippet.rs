use restman_engine::{Outline, OutlineBody, PartContent};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Curl,
    JavaScript,
    Python,
}

impl Target {
    pub const ALL: [Self; 3] = [Self::Curl, Self::JavaScript, Self::Python];

    pub fn name(self) -> &'static str {
        match self {
            Self::Curl => "cURL",
            Self::JavaScript => "JavaScript",
            Self::Python => "Python",
        }
    }
}

/// Code that sends the request.
pub fn snippet(request: &Outline, target: Target) -> String {
    match target {
        Target::Curl => curl(request),
        Target::JavaScript => javascript(request),
        Target::Python => python(request),
    }
}

fn shell(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn curl(request: &Outline) -> String {
    // curl follows redirects only when told to; Postman always does.
    let mut out = String::from("curl -L");
    if request.url.contains(['{', '}', '[', ']']) {
        // Otherwise curl reads these as a list of addresses.
        out.push_str(" -g");
    }
    let implied = if request.body.is_some() {
        "POST"
    } else {
        "GET"
    };
    if request.method == "HEAD" && request.body.is_none() {
        out.push_str(" -I");
    } else if request.method != implied {
        let _ = write!(out, " -X {}", shell(&request.method));
    }
    let _ = write!(out, " {}", shell(&request.url));
    if request.digest.is_some() {
        out.push_str(" --digest");
    }
    let mut option = |name: &str, value: &str| {
        let _ = write!(out, " \\\n  {name} {}", shell(value));
    };
    if let Some((user, password)) = &request.digest {
        option("-u", &format!("{user}:{password}"));
    }
    for (name, value) in &request.headers {
        if value.is_empty() {
            option("-H", &format!("{name};"));
        } else {
            option("-H", &format!("{name}: {value}"));
        }
    }
    let has_type = request
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
    if !has_type
        && matches!(
            request.body,
            Some(OutlineBody::File(_) | OutlineBody::Text(_))
        )
    {
        // Keep curl from claiming the body is a form.
        option("-H", "Content-Type:");
    }
    match &request.body {
        None => {}
        Some(OutlineBody::Text(text)) => option("--data-raw", text),
        Some(OutlineBody::File(path)) => option("--data-binary", &format!("@{path}")),
        Some(OutlineBody::Multipart(parts)) => {
            let quoted =
                |text: &str| format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""));
            for part in parts {
                let kind = part.content_type.as_ref();
                let kind = kind.map(|kind| format!(";type={kind}")).unwrap_or_default();
                match &part.content {
                    PartContent::Text(text) if kind.is_empty() => {
                        option("--form-string", &format!("{}={text}", part.name));
                    }
                    PartContent::Text(text) => {
                        option("-F", &format!("{}={}{kind}", part.name, quoted(text)));
                    }
                    PartContent::File(path) => {
                        option("-F", &format!("{}=@{}{kind}", part.name, quoted(path)));
                    }
                }
            }
        }
    }
    out
}

/// A string literal that JavaScript and Python both understand.
fn literal(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn headers(request: &Outline, indent: &str) -> String {
    // Both languages hold headers by name, so repeated ones have to be joined.
    let mut merged: Vec<(&str, String)> = Vec::new();
    for (name, value) in &request.headers {
        match merged
            .iter_mut()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
        {
            Some((_, joined)) => {
                joined.push_str(", ");
                joined.push_str(value);
            }
            None => merged.push((name, value.clone())),
        }
    }
    merged
        .iter()
        .map(|(name, value)| format!("{indent}{}: {},\n", literal(name), literal(value)))
        .collect()
}

fn javascript(request: &Outline) -> String {
    let mut out = String::new();
    if request.digest.is_some() {
        out.push_str("// fetch() has no Digest authentication, so this lacks the credentials.\n");
    }
    let mut body = None;
    match &request.body {
        None => {}
        Some(OutlineBody::Text(text)) => body = Some(literal(text)),
        Some(OutlineBody::File(path)) => {
            out.push_str("import { readFile } from \"node:fs/promises\";\n\n");
            body = Some(format!("await readFile({})", literal(path)));
        }
        Some(OutlineBody::Multipart(parts)) => {
            if parts
                .iter()
                .any(|part| matches!(part.content, PartContent::File(_)))
            {
                out.push_str("import { openAsBlob } from \"node:fs\";\n\n");
            }
            out.push_str("const form = new FormData();\n");
            for part in parts {
                let name = literal(&part.name);
                let kind = part.content_type.as_ref();
                let kind = kind.map(|kind| format!(", {{ type: {} }}", literal(kind)));
                let _ = match (&part.content, kind) {
                    (PartContent::Text(text), None) => {
                        writeln!(out, "form.append({name}, {});", literal(text))
                    }
                    (PartContent::Text(text), Some(kind)) => {
                        writeln!(
                            out,
                            "form.append({name}, new Blob([{}]{kind}));",
                            literal(text)
                        )
                    }
                    (PartContent::File(path), kind) => writeln!(
                        out,
                        "form.append({name}, await openAsBlob({}{}), {});",
                        literal(path),
                        kind.unwrap_or_default(),
                        literal(file_name(path))
                    ),
                };
            }
            out.push('\n');
            body = Some("form".into());
        }
    }
    let _ = write!(
        out,
        "const response = await fetch({}",
        literal(&request.url)
    );
    let mut options = String::new();
    if request.method != "GET" {
        let _ = writeln!(options, "  method: {},", literal(&request.method));
    }
    if !request.headers.is_empty() {
        let _ = writeln!(options, "  headers: {{\n{}  }},", headers(request, "    "));
    }
    if let Some(body) = body {
        let _ = writeln!(options, "  body: {body},");
    }
    if !options.is_empty() {
        let _ = write!(out, ", {{\n{options}}}");
    }
    out.push_str(");\nconsole.log(response.status, await response.text());\n");
    out
}

fn python(request: &Outline) -> String {
    let mut out = String::from("import requests\n");
    if request.digest.is_some() {
        out.push_str("from requests.auth import HTTPDigestAuth\n");
    }
    out.push_str("\nresponse = requests.request(\n");
    let _ = writeln!(out, "    {},", literal(&request.method));
    let _ = writeln!(out, "    {},", literal(&request.url));
    if let Some((user, password)) = &request.digest {
        let (user, password) = (literal(user), literal(password));
        let _ = writeln!(out, "    auth=HTTPDigestAuth({user}, {password}),");
    }
    if !request.headers.is_empty() {
        let _ = writeln!(
            out,
            "    headers={{\n{}    }},",
            headers(request, "        ")
        );
    }
    match &request.body {
        None => {}
        Some(OutlineBody::Text(text)) => {
            let _ = writeln!(out, "    data={}.encode(),", literal(text));
        }
        Some(OutlineBody::File(path)) => {
            let _ = writeln!(out, "    data=open({}, \"rb\"),", literal(path));
        }
        Some(OutlineBody::Multipart(parts)) => {
            out.push_str("    files=[\n");
            for part in parts {
                let (file_name, content) = match &part.content {
                    PartContent::Text(text) => ("None".into(), literal(text)),
                    PartContent::File(path) => {
                        let open = format!("open({}, \"rb\")", literal(path));
                        (literal(file_name(path)), open)
                    }
                };
                let kind = part.content_type.as_ref();
                let kind = kind
                    .map(|kind| format!(", {}", literal(kind)))
                    .unwrap_or_default();
                let name = literal(&part.name);
                let _ = writeln!(out, "        ({name}, ({file_name}, {content}{kind})),");
            }
            out.push_str("    ],\n");
        }
    }
    out.push_str(")\nprint(response.status_code, response.text)\n");
    out
}
