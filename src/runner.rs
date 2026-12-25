//! `restman run`: a collection run printed to the terminal.
use crate::cli::RunArgs;
use restman_collection::Environment;
use restman_engine::{
    ClientOptions, Event, RunOptions, Scope, Summary, Variables, plan, run as run_engine,
};
use serde_json::Value;
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

pub(crate) fn run(args: &RunArgs) -> ExitCode {
    match execute(args) {
        Ok(summary) if summary.failed == 0 => ExitCode::SUCCESS,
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
    let mut variables = Variables {
        environment: scope(args.environment.as_ref(), &args.env_var)?,
        globals: scope(args.globals.as_ref(), &args.global_var)?,
        collection: Variables::collection_scope(&collection.variable),
        ..Variables::default()
    };
    let options = RunOptions {
        client: ClientOptions {
            follow_redirects: !args.ignore_redirects,
            verify_certificates: !args.insecure,
            timeout: args.timeout_request.map(Duration::from_millis),
        },
        iterations: args.iteration_count,
        folders: args.folder.clone(),
        bail: args.bail,
        delay: Duration::from_millis(args.delay_request),
        working_dir: args
            .working_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    let steps = plan(&collection, &options.folders).map_err(|error| error.to_string())?;
    // A green run must not suggest that tests passed when none were executed.
    let scripts = steps
        .iter()
        .flat_map(|step| &step.events)
        .filter(|event| !event.disabled)
        .filter_map(|event| event.script.as_ref())
        .any(|script| !script.source().trim().is_empty());
    if scripts {
        eprintln!("restman: warning: scripts and tests in this collection are not run yet");
    }
    drop(steps);

    let mut printer = Printer::new(args.verbose);
    printer.title(collection.name());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start: {error}"))?;
    let summary = runtime
        .block_on(run_engine(&collection, &mut variables, &options, |event| {
            printer.event(&event);
        }))
        .map_err(|error| error.to_string())?;
    printer.summary(&summary);
    Ok(summary)
}

fn scope(file: Option<&PathBuf>, overrides: &[(String, String)]) -> Result<Scope, String> {
    let environment = match file {
        Some(path) => {
            restman_store::load_environment(path)
                .map_err(|error| error.to_string())?
                .content
        }
        None => Environment::default(),
    };
    let mut scope = Variables::environment_scope(&environment);
    for (key, value) in overrides {
        scope.insert(key.clone(), Value::String(value.clone()));
    }
    Ok(scope)
}

struct Printer {
    out: io::Stdout,
    color: bool,
    verbose: bool,
    folders: Vec<String>,
}

const BOLD: &str = "1";
const DIM: &str = "2";
const RED: &str = "31";
const GREEN: &str = "32";
const YELLOW: &str = "33";

impl Printer {
    fn new(verbose: bool) -> Self {
        let out = io::stdout();
        let color = out.is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self {
            out,
            color,
            verbose,
            folders: Vec::new(),
        }
    }

    /// A closed pipe (`restman run … | head`) must not end the run in a panic.
    fn line(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
    }

    fn paint(&self, style: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{style}m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    fn title(&mut self, name: &str) {
        let name = self.paint(BOLD, name);
        self.line(&name);
    }

    fn event(&mut self, event: &Event) {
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
            Event::Failed { failure } => {
                let text = self.paint(RED, &format!("failed: {failure}"));
                self.line(&format!("  {text}"));
            }
        }
    }

    fn summary(&mut self, summary: &Summary) {
        let plural = |count: usize, noun: &str| match count {
            1 => format!("1 {noun}"),
            _ => format!("{count} {noun}s"),
        };
        let answered = summary.requests - summary.failed;
        let failed = format!("{} failed", summary.failed);
        let failed = self.paint(if summary.failed > 0 { RED } else { GREEN }, &failed);
        let mut text = format!(
            "\n{}, {failed}, {} received in {}",
            plural(summary.requests, "request"),
            bytes(summary.received),
            millis(summary.duration)
        );
        if summary.iterations > 1 {
            text.push_str(&format!(
                " over {}",
                plural(summary.iterations, "iteration")
            ));
        }
        if answered > 0 {
            let average = summary.response_time.div_f64(answered as f64);
            text.push_str(&format!(" (average response {})", millis(average)));
        }
        self.line(&text);
    }
}

fn bytes(count: usize) -> String {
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
