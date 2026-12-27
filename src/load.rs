//! `restman load`: a load test, from the terminal or on behalf of the app.
pub(crate) mod compare;
pub(crate) mod config;
pub(crate) mod console;
pub(crate) mod control;
pub(crate) mod figures;
pub(crate) mod form;
pub(crate) mod html;
pub(crate) mod limit;
pub(crate) mod process;
pub(crate) mod report;
pub(crate) mod sessions;
pub(crate) mod summary;
pub(crate) mod values;

pub(crate) use limit::Limit;

use crate::{
    cli::{DataOrder, KeepArg, LoadArgs},
    runner,
};
use config::Settings;
use console::Console;
use control::{Job, Message};
use report::{Limited, Progress, Report, Request, VERSION};
use restman_collection::{Collection, Document, Environment};
use restman_engine::{
    ClientOptions, Event, Keep, LoadError, LoadOptions, LoadResult, Profile, RunOptions, Stop,
    Variables, host, load, load_steps,
};
use std::{
    cell::RefCell, collections::BTreeSet, env, path::Path, process::ExitCode, thread,
    time::Duration,
};
use values::Rate;

/// For as long as nothing else ends the test.
const DEFAULT_DURATION: Duration = Duration::from_secs(30);
/// Waiting for scripts longer than this share of the time is worth a warning.
const WAITED: f64 = 0.1;
/// After so many seconds beyond a limit there is no point in going on.
pub(crate) const HOPELESS: u32 = 5;

pub(crate) fn run(args: LoadArgs) -> ExitCode {
    ExitCode::from(status(args))
}

fn status(args: LoadArgs) -> u8 {
    let controlled = args.controlled;
    // The main thread is too small for scripts on some systems.
    let test = thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || execute(controlled));
    let outcome = match test.map(thread::JoinHandle::join) {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => Err("the test ended unexpectedly; this is a bug in Restman".into()),
        Err(error) => Err(format!("cannot start: {error}")),
    };
    match outcome {
        Ok(passed) => u8::from(!passed),
        Err(message) => {
            if controlled {
                control::send(&Message::Error { message });
            } else {
                eprintln!("restman: {message}");
            }
            2
        }
    }
}

struct Test {
    args: LoadArgs,
    settings: Settings,
    collection: Collection,
    variables: Variables,
    options: LoadOptions,
}

/// Returns whether the test passed.
fn execute(controlled: bool) -> Result<bool, String> {
    let stop = Stop::default();
    let test = if controlled {
        Test::from_app(control::receive(&stop)?)?
    } else {
        Test::from_command_line()?
    };
    let args = &test.args;
    let mut report = test.plan()?;
    for path in args.report.iter().chain(&args.html) {
        let directory = path.parent().unwrap_or(Path::new(""));
        if path.is_dir() || !directory.as_os_str().is_empty() && !directory.is_dir() {
            return Err(format!("cannot write {}", path.display()));
        }
    }
    let console = RefCell::new(Console::new(args));
    if args.dry_run {
        console.borrow_mut().plan(&report);
        return Ok(true);
    }
    if !controlled {
        stop_on_interrupt(&stop);
    }
    // Every user needs a connection. If the system refuses, the test may still
    // be small enough.
    let _ = rlimit::increase_nofile_limit(u64::MAX);

    console.borrow_mut().start(&report);
    let mut problems = Problems::default();
    let mut watch = Watch::new(&args.abort_if);
    let result = load(
        &test.collection,
        &test.variables,
        &test.options,
        &stop,
        |event| problems.event(&event),
        |progress| {
            let progress = report.progress(progress);
            if !stop.is_set() && watch.is_over(&progress) {
                stop.set();
            }
            console.borrow_mut().progress(progress);
        },
    );
    let result = result.map_err(|error| match error {
        LoadError::Setup => format!("{error}:\n  {}", problems.found.join("\n  ")),
        error => error.to_string(),
    })?;
    report.finish(&result);
    report.aborted = watch.broken;
    report.stopped &= report.aborted.is_none();
    judge(&mut report, &args.fail_if, &args.abort_if, &result);
    if let Some(path) = &args.report {
        let text = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())? + "\n";
        let saved = if controlled {
            // It belongs to the app, and may hold responses.
            restman_store::save_private(path, text.as_bytes())
        } else {
            restman_store::save_text(path, &text)
        };
        saved.map_err(|error| error.to_string())?;
    }
    if let Some(path) = &args.html {
        let page = html::page(&report);
        restman_store::save_text(path, &page).map_err(|error| error.to_string())?;
    }
    console.borrow_mut().finish(&report);
    Ok(report.passed)
}

/// Looks for a reason to end the test early.
struct Watch<'a> {
    limits: &'a [Limit],
    /// How often in a row each of them was broken.
    times: Vec<u32>,
    /// The one that was broken for too long.
    broken: Option<String>,
}

impl<'a> Watch<'a> {
    fn new(limits: &'a [Limit]) -> Self {
        Self {
            limits,
            times: vec![0; limits.len()],
            broken: None,
        }
    }

    /// Called every second.
    fn is_over(&mut self, now: &Progress) -> bool {
        for (limit, times) in self.limits.iter().zip(&mut self.times) {
            let broken = limit.has_begun(&now.total, &now.requests)
                && limit.check(&now.total, &now.requests).broken;
            *times = if broken { *times + 1 } else { 0 };
            if *times >= HOPELESS && self.broken.is_none() {
                self.broken = Some(limit.to_string());
            }
        }
        self.broken.is_some()
    }
}

/// What went wrong during the setup.
#[derive(Default)]
struct Problems {
    request: String,
    found: Vec<String>,
}

impl Problems {
    fn event(&mut self, event: &Event) {
        let problem = match event {
            Event::RequestStarted { step } => {
                step.name().clone_into(&mut self.request);
                return;
            }
            Event::Failed { failure } => failure.to_string(),
            Event::ScriptFailed { failure, .. } => failure.to_string(),
            Event::Test { assertion } => match &assertion.failure {
                Some(failure) => format!("{}: {}", assertion.name, failure.message),
                None => return,
            },
            _ => return,
        };
        self.found.push(format!("{} · {problem}", self.request));
    }
}

impl Test {
    fn from_command_line() -> Result<Self, String> {
        let (args, settings) = config::complete(env::args_os().collect())?;
        let path = args.collection.as_ref();
        let path =
            path.ok_or("which collection? Give its file, or \"collection\" with --config")?;
        let collection = restman_store::load_collection(path)
            .map_err(|error| error.to_string())?
            .content;
        let environment = runner::load(args.source.environment.as_deref())?;
        let globals = runner::load(args.source.globals.as_deref())?;
        Self::new(args, settings, collection, &environment, &globals)
    }

    fn from_app(job: Job) -> Result<Self, String> {
        let (mut args, settings) = config::from_settings(&job.settings)?;
        args.controlled = true;
        let document = |content: Option<Environment>| Document::new(content.unwrap_or_default());
        let (environment, globals) = (document(job.environment), document(job.globals));
        if args.source.working_dir.is_none() {
            args.source.working_dir = job.working_dir;
        }
        let mut test = Self::new(args, settings, job.collection, &environment, &globals)?;
        let run = &mut test.options.run;
        run.cookies = job.cookies;
        run.tokens = job.tokens;
        if let Some(preferences) = job.preferences {
            let given = std::mem::replace(&mut run.client, preferences.client());
            overrule(&mut run.client, given, &job.settings);
        }
        Ok(test)
    }

    fn new(
        args: LoadArgs,
        settings: Settings,
        collection: Collection,
        environment: &Document<Environment>,
        globals: &Document<Environment>,
    ) -> Result<Self, String> {
        let variables = runner::variables(&collection, environment, globals, &args.source);
        let timeout = (args.timeout_request > 0).then_some(args.timeout_request);
        let client = ClientOptions {
            reuse_connections: !args.no_connection_reuse,
            ..runner::client_options(&args.network, timeout)?
        };
        let run = RunOptions {
            client,
            ..runner::run_options(&args.source)?
        };
        let profile = profile(&args)?;
        Ok(Self {
            options: LoadOptions {
                run,
                profile: profile.users,
                rate: profile.rate,
                iterations: args.iteration_count,
                iterations_per_user: args.iterations_per_user,
                pause: args.delay_iteration.0.clone(),
                grace: args.grace,
                setup: args.setup.clone(),
                keep: match args.keep {
                    KeepArg::Iteration => Keep::Iteration,
                    KeepArg::User => Keep::User,
                },
                random_data: args.data_order == DataOrder::Random,
                script_engines: args.script_engines,
                keep_bodies: args.failure_details,
            },
            args,
            settings,
            collection,
            variables,
        })
    }

    /// The report as far as it is known before the test.
    fn plan(&self) -> Result<Report, String> {
        let options = &self.options;
        let steps = load_steps(&self.collection, options).map_err(|error| error.to_string())?;
        let mut hosts = BTreeSet::new();
        for step in &steps {
            hosts.extend(host(step, &self.variables));
        }
        let requests = steps.iter().map(|step| {
            let mut name = step.folders.clone();
            name.push(step.name());
            Request {
                name: name.join(" / "),
                method: step.item.request.method().to_owned(),
                ..Request::default()
            }
        });
        let mut report = Report {
            version: VERSION,
            restman: env!("CARGO_PKG_VERSION").into(),
            name: self.collection.name().into(),
            started: jiff::Timestamp::now(),
            hosts: hosts.into_iter().collect(),
            users: options.profile.users(),
            planned_seconds: options.profile.duration().map(|time| time.as_secs_f64()),
            settings: self.settings.clone(),
            total: Request {
                name: "Total".into(),
                ..Request::default()
            },
            requests: requests.collect(),
            ..Report::default()
        };
        let limits = self.args.fail_if.iter().chain(&self.args.abort_if);
        for limit in limits.clone() {
            if let Some(name) = limit.unknown_request(&report.requests) {
                return Err(format!(
                    "the limit {limit} is for \"{name}\", which is not part of the test"
                ));
            }
        }
        let limited = limits.filter_map(Limit::percentile);
        report.measure(self.args.percentiles.iter().copied().chain(limited));
        Ok(report)
    }
}

/// Let the settings of a test replace the app's own.
fn overrule(client: &mut ClientOptions, given: ClientOptions, settings: &Settings) {
    let is_set = |names: &[&str]| names.iter().any(|name| settings.contains_key(*name));
    client.timeout = given.timeout;
    client.reuse_connections = given.reuse_connections;
    if is_set(&["insecure"]) {
        client.verify_certificates = given.verify_certificates;
    }
    if is_set(&["ignore-redirects"]) {
        client.follow_redirects = given.follow_redirects;
    }
    if is_set(&["http-version"]) {
        client.http_version = given.http_version;
    }
    if is_set(&["proxy"]) {
        client.proxy = given.proxy;
    }
    if is_set(&["ssl-extra-ca-certs"]) {
        client.extra_roots = given.extra_roots;
    }
    if is_set(&["ssl-client-cert", "ssl-client-cert-list"]) {
        client.certificates = given.certificates;
    }
}

/// How much load there is when.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
    pub(crate) users: Profile,
    /// Iterations per second, if they do not depend on the users.
    pub(crate) rate: Option<Profile>,
}

impl Shape {
    /// The most iterations per second.
    pub(crate) fn highest_rate(&self) -> Option<f64> {
        let points = self.rate.as_ref()?.points();
        Some(points.iter().map(|(_, rate)| *rate).fold(0.0, f64::max))
    }
}

pub(crate) fn profile(args: &LoadArgs) -> Result<Shape, String> {
    if !args.stage.is_empty() {
        let users = Profile::stages(&args.stage);
        return match (users.users(), users.duration()) {
            (0, _) => Err("the stages have no users".into()),
            (_, Some(Duration::ZERO)) => Err("the stages take no time".into()),
            _ => Ok(Shape { users, rate: None }),
        };
    }
    let limited = args.iteration_count.is_some() || args.iterations_per_user.is_some();
    let duration = args
        .duration
        .or((!limited).then(|| DEFAULT_DURATION.max(args.ramp_up)));
    if duration.is_some_and(|duration| duration < args.ramp_up + args.ramp_down) {
        return Err("the ramps are longer than the test".into());
    }
    if duration.is_some_and(|duration| duration.is_zero()) {
        return Err("the test takes no time".into());
    }
    let users = usize::try_from(args.users).unwrap_or(usize::MAX);
    let (up, down) = (args.ramp_up, args.ramp_down);
    Ok(match args.rate {
        // The users are there from the start, for when they are needed.
        Some(Rate(rate)) => Shape {
            users: Profile::ramps(users, Duration::ZERO, Duration::ZERO, duration),
            rate: Some(Profile::rate(rate, up, down, duration)),
        },
        None => Shape {
            users: Profile::ramps(users, up, down, duration),
            rate: None,
        },
    })
}

/// Decide whether the test passed, and point out what may mislead.
///
/// Limits that end the test early say nothing about a few failures, so these
/// are only accepted if there is another limit.
fn judge(report: &mut Report, limits: &[Limit], early: &[Limit], result: &LoadResult) {
    let mut checked: Vec<Limited> = Vec::new();
    for limit in limits.iter().chain(early) {
        let limit = limit.check(&report.total, &report.requests);
        if !checked.contains(&limit) {
            checked.push(limit);
        }
    }
    report.limits = checked;
    let kept = report.aborted.is_none() && !report.limits.iter().any(|limit| limit.broken);
    report.passed =
        report.total.count > 0 && kept && (!limits.is_empty() || report.total.failed == 0);

    let users = console::count(report.users as u64, "user");
    let busiest = report.timeline.iter().map(|moment| moment.users).max();
    let used_up = busiest >= Some(report.users);
    let mut warn = |text: String| report.warnings.push(text);
    if let Some(pace) = &report.pace
        && let missed = pace.planned.saturating_sub(pace.started)
        && (missed + pace.late) * 100 > pace.planned
    {
        let mut text = match used_up {
            true => format!("The rate was not kept with at most {users}: "),
            false => "This computer was too slow to keep the rate: ".into(),
        };
        let planned = console::count(pace.planned, "iteration");
        if pace.late > 0 {
            let (late, most) = (console::grouped(pace.late), console::time(pace.max));
            text.push_str(&format!(
                "{late} of {planned} started late, by {most} at most"
            ));
        }
        if missed > 0 {
            let missed = console::grouped(missed);
            text.push_str(&match pace.late {
                0 => format!("{missed} of {planned} did not start"),
                _ => format!(", and {missed} not at all"),
            });
        }
        warn(text + ".");
    }
    if report.total.count == 0 {
        warn("No request was completed.".into());
    }
    if result.waited > WAITED {
        let share = (result.waited * 100.0).round();
        warn(format!(
            "Users spent {share}% of the time waiting for this computer to run scripts. \
             The server may handle more than this."
        ));
    }
    if let Some(limit) = result.limit {
        warn(format!(
            "This computer ran out of {limit}. Some requests failed because of that, not \
             because of the server."
        ));
    }
    let unfinished = report.total.unfinished;
    if unfinished > 0 {
        warn(format!(
            "{} had no answer yet when the test was over.",
            console::count(unfinished, "request")
        ));
    }
    let errors: u64 = report
        .requests
        .iter()
        .map(|request| request.script_errors)
        .sum();
    if errors > 0 {
        warn(format!(
            "Pre-request scripts stopped with an error {}. Their requests were sent anyway.",
            if errors == 1 {
                "once".to_owned()
            } else {
                format!("{} times", console::grouped(errors))
            }
        ));
    }
}

/// The first Ctrl-C ends the test properly, the second one at once.
fn stop_on_interrupt(stop: &Stop) {
    let stop = stop.clone();
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        // Without this, Ctrl-C simply ends the process.
        let Ok(runtime) = runtime else { return };
        runtime.block_on(async {
            if tokio::signal::ctrl_c().await.is_ok() {
                stop.set();
                eprintln!("\nStopping. Press Ctrl-C again to quit at once.");
                let _ = tokio::signal::ctrl_c().await;
                std::process::exit(130);
            }
        });
    });
}
