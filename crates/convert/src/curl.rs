use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use restman_collection::{
    Auth, Body, FileBody, FileSource, FormParam, Headers, KeyValue, Request, RequestItem,
    RequestSpec, Url,
};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CurlError {
    #[error("this is not a curl command")]
    NotCurl,
    #[error("a quote is not closed")]
    OpenQuote,
    #[error("{0} needs a value")]
    MissingValue(String),
    #[error("the command has no URL")]
    NoUrl,
}

pub struct Imported {
    pub item: RequestItem,
    /// Options that have no counterpart in a request.
    pub ignored: Vec<String>,
}

/// Short options that mean something here, with their long names.
const SHORT: [(char, &str); 30] = [
    ('A', "user-agent"),
    ('C', "continue-at"),
    ('D', "dump-header"),
    ('E', "cert"),
    ('F', "form"),
    ('H', "header"),
    ('K', "config"),
    ('P', "ftp-port"),
    ('Q', "quote"),
    ('T', "upload-file"),
    ('U', "proxy-user"),
    ('X', "request"),
    ('Y', "speed-limit"),
    ('b', "cookie"),
    ('c', "cookie-jar"),
    ('d', "data"),
    ('e', "referer"),
    ('h', "help"),
    ('m', "max-time"),
    ('o', "output"),
    ('r', "range"),
    ('t', "telnet-option"),
    ('u', "user"),
    ('w', "write-out"),
    ('x', "proxy"),
    ('y', "speed-time"),
    ('z', "time-cond"),
    // These take none.
    ('G', "get"),
    ('I', "head"),
    ('k', "insecure"),
];

/// Options followed by a value. Unknown ones are assumed to have none.
const VALUED: [&str; 53] = [
    "aws-sigv4",
    "user-agent",
    "continue-at",
    "dump-header",
    "cert",
    "form",
    "header",
    "config",
    "ftp-port",
    "quote",
    "upload-file",
    "proxy-user",
    "request",
    "speed-limit",
    "cookie",
    "cookie-jar",
    "data",
    "referer",
    "max-time",
    "output",
    "range",
    "telnet-option",
    "user",
    "write-out",
    "proxy",
    "speed-time",
    "time-cond",
    "data-raw",
    "data-binary",
    "data-ascii",
    "data-urlencode",
    "json",
    "form-string",
    "url",
    "url-query",
    "connect-timeout",
    "retry",
    "retry-delay",
    "retry-max-time",
    "cacert",
    "capath",
    "key",
    "key-type",
    "cert-type",
    "pass",
    "ciphers",
    "resolve",
    "connect-to",
    "interface",
    "max-redirs",
    "oauth2-bearer",
    "limit-rate",
    "noproxy",
];

/// Options that make no difference to the request.
const HARMLESS: [&str; 12] = [
    "location",
    "silent",
    "show-error",
    "compressed",
    "verbose",
    "include",
    "fail",
    "output",
    "write-out",
    "no-buffer",
    "progress-bar",
    "globoff",
];

enum Data {
    Text(String),
    File(String),
}

#[derive(Default)]
struct Parts {
    url: Option<String>,
    method: Option<String>,
    headers: Vec<KeyValue>,
    data: Vec<Data>,
    form: Vec<FormParam>,
    query: Vec<String>,
    auth: Option<Auth>,
    user: Option<(String, String)>,
    digest: bool,
    /// Region and service.
    aws: Option<(String, String)>,
    http: Option<&'static str>,
    upload: Option<String>,
    as_query: bool,
    head: bool,
    json: bool,
    insecure: bool,
    ignored: Vec<String>,
}

/// Turn a curl command, such as a browser's "Copy as cURL", into a request.
pub fn import_curl(command: &str) -> Result<Imported, CurlError> {
    let mut words = words(command)?.into_iter().peekable();
    // Tolerate a copied shell prompt.
    words.next_if(|word| word == "$");
    let program = words.next().unwrap_or_default();
    if !matches!(
        program.rsplit(['/', '\\']).next(),
        Some("curl" | "curl.exe")
    ) {
        return Err(CurlError::NotCurl);
    }
    let mut parts = Parts::default();
    while let Some(word) = words.next() {
        if let Some(long) = word.strip_prefix("--").filter(|long| !long.is_empty()) {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (long, None),
            };
            let value = if inline.is_some() || !VALUED.contains(&name) {
                inline
            } else {
                Some(
                    words
                        .next()
                        .ok_or_else(|| CurlError::MissingValue(word.clone()))?,
                )
            };
            parts.option(name, value.unwrap_or_default());
        } else if word.len() > 1 && word.starts_with('-') && word != "--" {
            // Short options run together: `-sXPOST`.
            let mut rest = &word[1..];
            while let Some(letter) = rest.chars().next() {
                rest = &rest[letter.len_utf8()..];
                let name = SHORT
                    .iter()
                    .find(|(short, _)| *short == letter)
                    .map(|(_, name)| *name);
                match name {
                    Some(name) if VALUED.contains(&name) => {
                        let value = if rest.is_empty() {
                            let missing = || CurlError::MissingValue(format!("-{letter}"));
                            words.next().ok_or_else(missing)?
                        } else {
                            rest.to_owned()
                        };
                        parts.option(name, value);
                        break;
                    }
                    Some(name) => parts.option(name, String::new()),
                    None if "LsSvifgN#".contains(letter) => {}
                    None => parts.ignored.push(format!("-{letter}")),
                }
            }
        } else if parts.url.is_none() && word != "--" {
            parts.url = Some(word);
        } else if word != "--" {
            parts.ignored.push(word);
        }
    }
    parts.finish()
}

impl Parts {
    fn header(&mut self, name: &str, value: &str) {
        self.headers.push(KeyValue::new(name, value));
    }

    fn has_header(&self, name: &str) -> bool {
        self.headers
            .iter()
            .any(|header| header.key().eq_ignore_ascii_case(name))
    }

    fn option(&mut self, name: &str, value: String) {
        let file = value.strip_prefix('@').map(str::to_owned);
        match name {
            "url" => self.url = Some(value),
            "request" => self.method = Some(value),
            "header" => {
                if let Some((name, value)) = value.split_once(':') {
                    // `Name:` tells curl to leave a header out.
                    if !value.trim().is_empty() {
                        self.header(name.trim(), value.trim());
                    }
                } else if let Some(name) = value.strip_suffix(';') {
                    self.header(name, "");
                }
            }
            "user-agent" => self.header("User-Agent", &value),
            "referer" => self.header("Referer", &value),
            "range" => self.header("Range", &format!("bytes={value}")),
            // Without `=` this names a cookie file.
            "cookie" if value.contains('=') => self.header("Cookie", &value),
            "user" => {
                let (user, password) = value.split_once(':').unwrap_or((&value, ""));
                self.user = Some((user.to_owned(), password.to_owned()));
            }
            "oauth2-bearer" => {
                let mut auth = Auth::new("bearer");
                auth.set_param("token", value);
                self.auth = Some(auth);
            }
            "data" | "data-ascii" | "data-binary" | "json" => {
                self.json |= name == "json";
                self.data.push(match file {
                    Some(path) => Data::File(path),
                    None => Data::Text(value),
                });
            }
            "data-raw" => self.data.push(Data::Text(value)),
            "data-urlencode" => self.data.push(Data::Text(urlencode(&value))),
            "url-query" => self.query.push(urlencode(&value)),
            "form" => self.form.push(form_field(&value)),
            "form-string" => {
                let (name, text) = value.split_once('=').unwrap_or((&value, ""));
                self.form.push(text_field(name, text));
            }
            "upload-file" => self.upload = Some(value),
            "get" => self.as_query = true,
            "head" => self.head = true,
            "insecure" => self.insecure = true,
            "digest" => self.digest = true,
            // Such as `aws:amz:eu-west-1:s3`.
            "aws-sigv4" => {
                let part = |index| value.split(':').nth(index).unwrap_or_default().to_owned();
                self.aws = Some((part(2), part(3)));
            }
            "http1.1" => self.http = Some("http1"),
            "http2" => self.http = Some("auto"),
            "http2-prior-knowledge" => self.http = Some("http2"),
            _ if HARMLESS.contains(&name) => {}
            _ => self.ignored.push(format!("--{name}")),
        }
    }

    fn finish(mut self) -> Result<Imported, CurlError> {
        let mut address = self.url.take().ok_or(CurlError::NoUrl)?;
        if self.as_query {
            for data in std::mem::take(&mut self.data) {
                match data {
                    Data::Text(text) => self.query.push(text),
                    Data::File(path) => self.ignored.push(format!("@{path}")),
                }
            }
        }
        for query in &self.query {
            address.push(if address.contains('?') { '&' } else { '?' });
            address.push_str(query);
        }
        let mut url = Url::default();
        url.set_text(&address);

        if self.json {
            for (name, value) in [
                ("Content-Type", "application/json"),
                ("Accept", "application/json"),
            ] {
                if !self.has_header(name) {
                    self.header(name, value);
                }
            }
        }
        if let Some((user, password)) = self.user.take() {
            let (kind, names) = match (&self.aws, self.digest) {
                (Some(_), _) => ("awsv4", ["accessKey", "secretKey"]),
                (None, true) => ("digest", ["username", "password"]),
                (None, false) => ("basic", ["username", "password"]),
            };
            let mut auth = Auth::new(kind);
            auth.set_param(names[0], user);
            auth.set_param(names[1], password);
            if let Some((region, service)) = self.aws.take() {
                auth.set_param("region", region);
                auth.set_param("service", service);
            }
            self.auth = Some(auth);
        }
        let body = self.body();
        let implied = if self.head {
            "HEAD"
        } else if self.upload.is_some() {
            "PUT"
        } else if body.is_some() {
            "POST"
        } else {
            "GET"
        };
        let method = self.method.unwrap_or_else(|| implied.into());
        let name = address.split(['?', '#']).next().unwrap_or_default();
        let name = name.split_once("://").map_or(name, |(_, rest)| rest);
        let mut item = RequestItem {
            name: Some(name.trim_end_matches('/').to_owned()),
            request: RequestSpec::Full(Box::new(Request {
                method: Some(method.clone()),
                auth: self.auth,
                header: Headers::List(self.headers),
                url: Some(url),
                ..Request::default()
            })),
            ..RequestItem::default()
        };
        let mut behavior = serde_json::Map::new();
        if self.insecure {
            behavior.insert("strictSSL".into(), false.into());
        }
        if let Some(version) = self.http {
            behavior.insert("protocolVersion".into(), version.into());
        }
        if body.is_some() && matches!(method.as_str(), "GET" | "HEAD") {
            behavior.insert("disableBodyPruning".into(), true.into());
        }
        if !behavior.is_empty() {
            item.extra
                .insert("protocolProfileBehavior".into(), behavior.into());
        }
        item.request.full_mut().body = body;
        Ok(Imported {
            item,
            ignored: self.ignored,
        })
    }

    fn body(&mut self) -> Option<Body> {
        let file = |path: String| Body {
            mode: Some("file".into()),
            file: Some(FileBody::Detailed {
                src: Some(path),
                content: None,
                extra: Default::default(),
            }),
            ..Body::default()
        };
        if let Some(path) = &self.upload {
            return Some(file(path.clone()));
        }
        if !self.form.is_empty() {
            // The boundary in a copied type would not match the new body.
            self.headers.retain(|header| {
                !(header.key().eq_ignore_ascii_case("content-type")
                    && header.value_text().starts_with("multipart/"))
            });
            return Some(Body {
                mode: Some("formdata".into()),
                formdata: std::mem::take(&mut self.form),
                ..Body::default()
            });
        }
        let mut texts = Vec::new();
        let mut path = None;
        for data in std::mem::take(&mut self.data) {
            match data {
                Data::Text(text) => texts.push(text),
                // A body is either one file or text.
                Data::File(name) if path.is_none() => path = Some(name),
                Data::File(name) => self.ignored.push(format!("@{name}")),
            }
        }
        let form_type = "application/x-www-form-urlencoded";
        if let Some(path) = path {
            self.ignored.extend(texts);
            if !self.has_header("content-type") {
                self.header("Content-Type", form_type);
            }
            return Some(file(path));
        }
        if texts.is_empty() {
            return None;
        }
        let text = texts.join(if self.json { "" } else { "&" });
        let kind = self
            .headers
            .iter()
            .find(|header| header.key().eq_ignore_ascii_case("content-type"))
            .map(|header| header.value_text().to_ascii_lowercase());
        if kind
            .as_deref()
            .is_none_or(|kind| kind.starts_with(form_type))
            && let Some(fields) = form_rows(&text)
        {
            return Some(Body {
                mode: Some("urlencoded".into()),
                urlencoded: fields,
                ..Body::default()
            });
        }
        let mut body = Body {
            mode: Some("raw".into()),
            raw: Some(text),
            ..Body::default()
        };
        match kind {
            // What curl would have sent.
            None => self.header("Content-Type", form_type),
            Some(kind) => {
                for language in ["json", "xml", "html", "javascript"] {
                    if kind.contains(language) {
                        body.set_raw_language(language);
                        break;
                    }
                }
            }
        }
        Some(body)
    }
}

/// Escaped the way the engine does for form bodies.
const FORM: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Take a form body apart; None unless it consists of `name=value` pairs.
fn form_rows(text: &str) -> Option<Vec<KeyValue>> {
    let decode = |text: &str| {
        let spaced = text.replace('+', " ");
        let decoded = percent_decode_str(&spaced).decode_utf8().ok()?;
        Some(decoded.into_owned())
    };
    // A JSON or XML body may well contain an equals sign.
    if text.trim_start().starts_with(['{', '[', '<', '"']) && !text.starts_with("{{") {
        return None;
    }
    text.split('&')
        .map(|pair| {
            let (name, value) = pair.split_once('=')?;
            (!name.is_empty() && !name.contains(char::is_whitespace))
                .then(|| Some(KeyValue::new(decode(name)?, decode(value)?)))?
        })
        .collect()
}

/// `--data-urlencode`: `text`, `=text` or `name=text`.
fn urlencode(value: &str) -> String {
    let escape = |text: &str| utf8_percent_encode(text, FORM).to_string();
    match value.split_once('=') {
        None => escape(value),
        Some(("", text)) => escape(text),
        Some((name, text)) => format!("{name}={}", escape(text)),
    }
}

fn text_field(name: &str, text: &str) -> FormParam {
    FormParam {
        key: Some(name.into()),
        value: Some(text.into()),
        kind: Some("text".into()),
        ..FormParam::default()
    }
}

/// `-F name=text;type=…`, `name=@file` or `name=<file`.
fn form_field(value: &str) -> FormParam {
    let (name, content) = value.split_once('=').unwrap_or((value, ""));
    let (is_file, content) = match content.strip_prefix(['@', '<']) {
        Some(path) => (true, path),
        None => (false, content),
    };
    // Quotes protect semicolons in the content.
    let (content, options) = match content.strip_prefix('"') {
        Some(quoted) => {
            let mut text = String::new();
            let mut characters = quoted.chars();
            while let Some(character) = characters.next() {
                match character {
                    '\\' => text.extend(characters.next()),
                    '"' => break,
                    other => text.push(other),
                }
            }
            (text, characters.as_str())
        }
        None => match content.split_once(';') {
            Some((text, options)) => (text.to_owned(), options),
            None => (content.to_owned(), ""),
        },
    };
    let content_type = options
        .split(';')
        .find_map(|option| option.trim().strip_prefix("type="))
        .map(str::to_owned);
    if !is_file {
        return FormParam {
            content_type,
            ..text_field(name, &content)
        };
    }
    FormParam {
        key: Some(name.into()),
        src: Some(FileSource::One(content)),
        kind: Some("file".into()),
        content_type,
        ..FormParam::default()
    }
}

/// Split a command into words like a POSIX shell, plus `$'…'`. The Windows
/// prompt's `^` escapes are understood when the command uses them.
fn words(command: &str) -> Result<Vec<String>, CurlError> {
    let windows = command.contains("^\n") || command.contains("^\r\n") || command.contains("^\"");
    let unescaped;
    let command = if windows {
        unescaped = without_carets(command);
        &unescaped
    } else {
        command
    };
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut characters = command.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => match characters.next() {
                Some('\n') => {}
                Some('\r') => {
                    characters.next_if_eq(&'\n');
                }
                Some(next) => word.get_or_insert_default().push(next),
                None => {}
            },
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match characters.next().ok_or(CurlError::OpenQuote)? {
                        '\'' => break,
                        other => word.push(other),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match characters.next().ok_or(CurlError::OpenQuote)? {
                        '"' => break,
                        '\\' => match characters.next().ok_or(CurlError::OpenQuote)? {
                            '\n' => {}
                            next @ ('"' | '\\' | '$' | '`') => word.push(next),
                            next => word.extend(['\\', next]),
                        },
                        other => word.push(other),
                    }
                }
            }
            '$' if characters.peek() == Some(&'\'') => {
                characters.next();
                ansi(&mut characters, word.get_or_insert_default())?;
            }
            space if space.is_whitespace() => words.extend(word.take()),
            other => word.get_or_insert_default().push(other),
        }
    }
    words.extend(word);
    Ok(words)
}

/// The rest of a `$'…'` string, as browsers write for unusual characters.
fn ansi(
    characters: &mut std::iter::Peekable<std::str::Chars>,
    word: &mut String,
) -> Result<(), CurlError> {
    // Escapes may spell out single bytes of a character.
    let mut bytes = Vec::new();
    let push = |bytes: &mut Vec<u8>, character: char| {
        bytes.extend(character.encode_utf8(&mut [0; 4]).as_bytes());
    };
    loop {
        let character = match characters.next().ok_or(CurlError::OpenQuote)? {
            '\'' => break,
            '\\' => characters.next().ok_or(CurlError::OpenQuote)?,
            other => {
                push(&mut bytes, other);
                continue;
            }
        };
        let mut hex = |most: usize| {
            let mut code = 0;
            for _ in 0..most {
                let Some(digit) = characters.peek().and_then(|next| next.to_digit(16)) else {
                    break;
                };
                code = code * 16 + digit;
                characters.next();
            }
            code
        };
        match character {
            'n' => bytes.push(b'\n'),
            'r' => bytes.push(b'\r'),
            't' => bytes.push(b'\t'),
            'x' => bytes.push(hex(2) as u8),
            'u' => {
                let mut code = hex(4);
                // Characters beyond the first plane are written as two halves.
                if (0xD800..0xDC00).contains(&code) {
                    let mut ahead = characters.clone();
                    if ahead.next() == Some('\\') && ahead.next() == Some('u') {
                        let low: String = ahead.by_ref().take(4).collect();
                        if let Ok(low @ 0xDC00..0xE000) = u32::from_str_radix(&low, 16) {
                            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            *characters = ahead;
                        }
                    }
                }
                let decoded = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
                push(&mut bytes, decoded);
            }
            other => push(&mut bytes, other),
        }
    }
    word.push_str(&String::from_utf8_lossy(&bytes));
    Ok(())
}

/// Undo the Windows prompt's escapes: `^` makes the next character ordinary.
fn without_carets(command: &str) -> String {
    let mut out = String::new();
    let mut characters = command.chars();
    while let Some(character) = characters.next() {
        if character != '^' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some('\n') => out.push(' '),
            Some('\r') => {
                if characters.clone().next() == Some('\n') {
                    characters.next();
                }
                out.push(' ');
            }
            Some(next) => out.push(next),
            None => {}
        }
    }
    out
}
