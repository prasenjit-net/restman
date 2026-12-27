//! `restman run`: a collection run printed to the terminal.
use crate::{
    cli::{NetworkArgs, Reporter, RunArgs, SourceArgs, Version},
    report::Report,
};
use restman_collection::{Collection, Document, Environment, EnvironmentValue};
use restman_engine::{
    ClientCertificate, ClientOptions, Event, HttpVersion, ProxySettings, RunOptions, Scope,
    Summary, Variables, parse_data, run as run_engine,
};
use serde_json::Value;
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

pub(crate) fn run(args: &RunArgs) -> ExitCode {
    match execute(args) {
        Ok(summary) if summary.failures() == 0 => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("restman: {message}");
            ExitCode::from(2)
        }
    }
}

fn execute(args: &RunArgs) -> Result<Summary, String> {
    let collection = restman_store::load_collection(&args.collection)
        .map_err(|error| error.to_string())?
        .content;
    let source = &args.source;
    let environment = load(source.environment.as_deref())?;
    let globals = load(source.globals.as_deref())?;
    let mut variables = variables(&collection, &environment, &globals, source);
    let options = RunOptions {
        client: client_options(&args.network, args.timeout_request)?,
        iterations: args.iteration_count,
        bail: args.bail,
        ..run_options(source)?
    };

    let mut printer = args
        .reporters
        .contains(&Reporter::Cli)
        .then(|| Printer::new(args.verbose));
    if let Some(printer) = &mut printer {
        printer.title(collection.name());
    }
    let mut report = Report::new(collection.name());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start: {error}"))?;
    let summary = runtime
        .block_on(run_engine(&collection, &mut variables, &options, |event| {
            report.event(&event);
            if let Some(printer) = &mut printer {
                printer.event(&event);
            }
        }))
        .map_err(|error| error.to_string())?;
    if let Some(printer) = &mut printer {
        printer.summary(&summary);
    }

    let write = |path: &Path, text: String| {
        fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
    };
    if args.reporters.contains(&Reporter::Json) {
        write(&args.reporter_json_export, report.json(&summary))?;
    }
    if args.reporters.contains(&Reporter::Junit) {
        write(&args.reporter_junit_export, report.junit(&summary))?;
    }
    for (path, document, scope) in [
        (
            &args.export_environment,
            environment,
            &variables.environment,
        ),
        (&args.export_globals, globals, &variables.globals),
    ] {
        if let Some(path) = path {
            restman_store::save_environment(path, &with_values(document, scope))
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(summary)
}

pub(crate) fn variables(
    collection: &Collection,
    environment: &Document<Environment>,
    globals: &Document<Environment>,
    source: &SourceArgs,
) -> Variables {
    Variables {
        environment: scope(environment, &source.env_var),
        environment_name: environment.content.name.clone(),
        globals: scope(globals, &source.global_var),
        collection: Variables::collection_scope(&collection.variable),
        ..Variables::default()
    }
}

pub(crate) fn run_options(source: &SourceArgs) -> Result<RunOptions, String> {
    let data = match &source.iteration_data {
        None => Vec::new(),
        Some(path) => fs::read_to_string(path)
            .map_err(|error| error.to_string())
            .and_then(|text| parse_data(&text).map_err(|error| error.to_string()))
            .map_err(|error| format!("cannot use {}: {error}", path.display()))?,
    };
    Ok(RunOptions {
        data,
        folders: source.folder.clone(),
        delay: Duration::from_millis(source.delay_request),
        script_timeout: (source.timeout_script > 0)
            .then(|| Duration::from_millis(source.timeout_script)),
        working_dir: source
            .working_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(".")),
        ..RunOptions::default()
    })
}

pub(crate) fn client_options(
    args: &NetworkArgs,
    timeout: Option<u64>,
) -> Result<ClientOptions, String> {
    Ok(ClientOptions {
        follow_redirects: !args.ignore_redirects,
        verify_certificates: !args.insecure,
        timeout: timeout.map(Duration::from_millis),
        http_version: match args.http_version {
            Version::Http1 => HttpVersion::Http1,
            Version::Auto => HttpVersion::Auto,
            Version::Http2 => HttpVersion::Http2,
        },
        proxy: match (ProxySettings::from_env(), &args.proxy) {
            (env, None) => env,
            (env, Some(address)) => ProxySettings::single(address, &env.bypass),
        },
        certificates: certificates(args)?,
        extra_roots: args.ssl_extra_ca_certs.clone(),
        ..ClientOptions::default()
    })
}

/// Those of the list come first, as in Newman.
fn certificates(args: &NetworkArgs) -> Result<Vec<ClientCertificate>, String> {
    let mut certificates = Vec::new();
    if let Some(path) = &args.ssl_client_cert_list {
        let failed = |error: String| format!("cannot use {}: {error}", path.display());
        let text = fs::read_to_string(path).map_err(|error| failed(error.to_string()))?;
        let list: Value = serde_json::from_str(&text).map_err(|error| failed(error.to_string()))?;
        let list = list
            .as_array()
            .ok_or_else(|| failed("expected a list".into()))?;
        for entry in list {
            let source = |name: &str| entry[name]["src"].as_str().map(PathBuf::from);
            certificates.push(ClientCertificate {
                matches: entry["matches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|pattern| pattern.as_str().map(str::to_owned))
                    .collect(),
                certificate: source("cert")
                    .ok_or_else(|| failed("an entry has no cert.src".into()))?,
                key: source("key"),
                passphrase: entry["passphrase"].as_str().unwrap_or_default().into(),
            });
        }
    }
    if let Some(certificate) = &args.ssl_client_cert {
        certificates.push(ClientCertificate {
            matches: vec!["*".into()],
            certificate: certificate.clone(),
            key: args.ssl_client_key.clone(),
            passphrase: args.ssl_client_passphrase.clone().unwrap_or_default(),
        });
    }
    Ok(certificates)
}

pub(crate) fn load(path: Option<&Path>) -> Result<Document<Environment>, String> {
    match path {
        Some(path) => restman_store::load_environment(path).map_err(|error| error.to_string()),
        None => Ok(Document::new(Environment::default())),
    }
}

fn scope(document: &Document<Environment>, overrides: &[(String, String)]) -> Scope {
    let mut scope = Variables::environment_scope(&document.content);
    for (key, value) in overrides {
        scope.insert(key.clone(), Value::String(value.clone()));
    }
    scope
}

/// Bring a file's variables up to date, leaving disabled ones and everything
/// else about the file alone.
fn with_values(mut document: Document<Environment>, scope: &Scope) -> Document<Environment> {
    let values = &mut document.content.values;
    values.retain(|value| !value.is_enabled() || scope.contains_key(&value.key));
    let mut added: Vec<_> = scope.iter().collect();
    for value in values.iter_mut().filter(|value| value.is_enabled()) {
        added.retain(|(key, _)| **key != value.key);
        value.value = scope.get(&value.key).cloned();
    }
    added.sort_by_key(|(key, _)| *key);
    values.extend(added.into_iter().map(|(key, value)| EnvironmentValue {
        key: key.clone(),
        value: Some(value.clone()),
        enabled: Some(true),
        ..EnvironmentValue::default()
    }));
    document
}

pub(crate) struct Printer {
    out: io::Stdout,
    color: bool,
    verbose: bool,
    folders: Vec<String>,
    /// The request being run, for the list of failures.
    current: String,
    failures: Vec<String>,
}

pub(crate) const BOLD: &str = "1";
pub(crate) const DIM: &str = "2";
pub(crate) const RED: &str = "31";
pub(crate) const GREEN: &str = "32";
pub(crate) const YELLOW: &str = "33";

impl Printer {
    pub(crate) fn new(verbose: bool) -> Self {
        let out = io::stdout();
        let color = out.is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self {
            out,
            color,
            verbose,
            folders: Vec::new(),
            current: String::new(),
            failures: Vec::new(),
        }
    }

    /// A closed pipe (`restman run … | head`) must not end the run in a panic.
    pub(crate) fn line(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
    }

    pub(crate) fn paint(&self, style: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{style}m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    pub(crate) fn title(&mut self, name: &str) {
        let name = self.paint(BOLD, name);
        self.line(&name);
    }

    pub(crate) fn event(&mut self, event: &Event) {
        match event {
            Event::IterationStarted { number, of } => {
                self.folders.clear();
                if *of > 1 {
                    let text = self.paint(BOLD, &format!("Iteration {number} of {of}"));
                    self.line(&format!("\n{text}"));
                }
            }
            Event::RequestStarted { step } => {
                if step.folders != self.folders {
                    self.folders = step.folders.iter().map(|&name| name.to_owned()).collect();
                    if !self.folders.is_empty() {
                        let path = self.paint(BOLD, &self.folders.join(" / "));
                        self.line(&format!("\n{path}"));
                    }
                }
                self.line(&format!("\n→ {}", step.name()));
                self.current = step.name().to_owned();
            }
            Event::Sending { request } => {
                self.line(&format!("  {} {}", request.method, request.url));
                if !request.unresolved.is_empty() {
                    let names = request.unresolved.join(", ");
                    let text = self.paint(YELLOW, &format!("undefined variables: {names}"));
                    self.line(&format!("  {text}"));
                }
            }
            Event::Received { response } => {
                let style = match response.status {
                    ..300 => GREEN,
                    300..400 => YELLOW,
                    _ => RED,
                };
                let status = format!("{} {}", response.status, response.reason);
                let status = self.paint(style, status.trim_end());
                let mut details = format!(
                    "{}, {}",
                    bytes(response.transferred),
                    millis(response.timings.total)
                );
                match response.redirects.len() {
                    0 => {}
                    1 => details.push_str(", 1 redirect"),
                    count => details.push_str(&format!(", {count} redirects")),
                }
                let details = self.paint(DIM, &details);
                self.line(&format!("  {status}  {details}"));
                if self.verbose && !response.body.is_empty() {
                    let body = match std::str::from_utf8(&response.body) {
                        Ok(text) => text.trim_end().to_owned(),
                        Err(_) => format!("({} of binary data)", bytes(response.body.len())),
                    };
                    self.line(&body);
                }
            }
            Event::Failed { failure } => self.failure("request failed", &failure.to_string()),
            Event::ScriptFailed { listen, failure } => {
                self.failure(&format!("{listen} script failed"), &failure.to_string());
            }
            Event::Test { assertion } => match &assertion.failure {
                Some(failure) => self.failure(&assertion.name, &failure.message),
                None => {
                    let (mark, style) = if assertion.skipped {
                        ("- skipped:", DIM)
                    } else {
                        ("✓", GREEN)
                    };
                    let mark = self.paint(style, mark);
                    self.line(&format!("  {mark} {}", assertion.name));
                }
            },
            Event::Skipped => {
                let text = self.paint(DIM, "skipped by script");
                self.line(&format!("  {text}"));
            }
            Event::Console { level, text } => {
                let style = match *level {
                    "error" => RED,
                    "warn" => YELLOW,
                    _ => DIM,
                };
                for line in text.lines() {
                    let line = self.paint(style, &format!("│ {line}"));
                    self.line(&format!("  {line}"));
                }
            }
            Event::ScriptRequest { request, outcome } => {
                let line = format!("{} {}", request.method, request.url);
                match outcome {
                    Ok(response) => {
                        let text = format!("↳ {line} {} {}", response.status, response.reason);
                        let text = self.paint(DIM, text.trim_end());
                        self.line(&format!("  {text}"));
                    }
                    Err(error) => {
                        self.failure(&format!("script request {line} failed"), &error.to_string());
                    }
                }
            }
            Event::Answering { .. } => {
                let text = self.paint(DIM, "sent again with Digest credentials");
                self.line(&format!("  {text}"));
            }
            Event::RequestFinished { .. } => {}
        }
    }

    /// Print a failure now and again, numbered, after the run.
    fn failure(&mut self, what: &str, message: &str) {
        self.failures
            .push(format!("{} · {what}: {message}", self.current));
        let number = self.failures.len();
        let text = self.paint(RED, &format!("✗ {number}. {what}: {message}"));
        self.line(&format!("  {text}"));
    }

    fn summary(&mut self, summary: &Summary) {
        self.line("");
        let count = |count: usize, noun: &str| match count {
            1 => format!("1 {noun}"),
            _ => format!("{count} {noun}s"),
        };
        for (total, failed, noun) in [
            (summary.requests, summary.requests_failed, "request"),
            (summary.tests, summary.tests_failed, "test"),
        ] {
            let failed_text = format!("{failed} failed");
            let failed_text = self.paint(if failed > 0 { RED } else { GREEN }, &failed_text);
            self.line(&format!("{}, {failed_text}", count(total, noun)));
        }
        if summary.tests_skipped > 0 {
            self.line(&format!("{} skipped", count(summary.tests_skipped, "test")));
        }
        if summary.scripts_failed > 0 {
            let text = count(summary.scripts_failed, "script error");
            let text = self.paint(RED, &text);
            self.line(&text);
        }
        let mut text = format!(
            "{} received in {}",
            bytes(summary.received),
            millis(summary.duration)
        );
        if summary.iterations > 1 {
            text.push_str(&format!(" over {} iterations", summary.iterations));
        }
        let answered = summary.requests - summary.requests_failed;
        if answered > 0 {
            let average = summary.response_time.div_f64(answered as f64);
            text.push_str(&format!(", average response {}", millis(average)));
        }
        self.line(&text);
        if !self.failures.is_empty() {
            self.line("\nFailures:");
            for (index, failure) in std::mem::take(&mut self.failures).iter().enumerate() {
                let failure = failure.replace('\n', "\n     ");
                self.line(&format!("{:>3}. {failure}", index + 1));
            }
        }
    }
}

pub(crate) fn bytes(count: usize) -> String {
    if count < 1_000 {
        format!("{count} B")
    } else if count < 1_000_000 {
        format!("{:.1} kB", count as f64 / 1e3)
    } else {
        format!("{:.1} MB", count as f64 / 1e6)
    }
}

fn millis(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis < 1_000 {
        format!("{millis} ms")
    } else {
        format!("{:.1} s", duration.as_secs_f64())
    }
}
