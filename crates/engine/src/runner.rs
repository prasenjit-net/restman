use crate::{
    Client, ClientOptions, CookieJar, PrepareError, PreparedRequest, Response, Scope, SendError,
    Step, TokenError, Tokens, UnknownFolder, Variables, cookies, digest,
    oauth2::ensure_token,
    plan, prepare,
    scripts::{self, ScriptHost},
    step_for,
};
use restman_collection::{Collection, RequestItem};
use restman_sandbox::{Assertion, Outcome, Sandbox, SandboxError, Script, ScriptFailure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::PathBuf,
    ptr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::watch;

#[derive(Clone, Debug)]
pub struct RunOptions {
    pub client: ClientOptions,
    /// Cookies to start with; new ones are added to the same jar.
    pub cookies: CookieJar,
    /// OAuth 2.0 access tokens to start with; new ones are added.
    pub tokens: Tokens,
    /// None runs once, or once per data row.
    pub iterations: Option<usize>,
    /// Variables for each iteration; the last row serves any further ones.
    pub data: Vec<Scope>,
    /// Names or ids of folders and requests to run; empty runs everything.
    pub folders: Vec<String>,
    /// Positions in [`Collection::requests`] to run; None runs all of them.
    pub requests: Option<HashSet<usize>>,
    /// Stop after the first request with a failure.
    pub bail: bool,
    /// Pause between requests.
    pub delay: Duration,
    /// Limit for each script, including requests it waits for.
    pub script_timeout: Option<Duration>,
    /// Where relative file paths in request bodies start.
    pub working_dir: PathBuf,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            client: ClientOptions::default(),
            cookies: CookieJar::default(),
            tokens: Tokens::default(),
            iterations: None,
            data: Vec::new(),
            folders: Vec::new(),
            requests: None,
            bail: false,
            delay: Duration::ZERO,
            script_timeout: Some(Duration::from_secs(60)),
            working_dir: PathBuf::from("."),
        }
    }
}

/// Why a run could not start or go on.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error(transparent)]
    UnknownFolder(#[from] UnknownFolder),
    #[error(transparent)]
    Sandbox(#[from] SandboxError),
}

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error(transparent)]
    Prepare(#[from] PrepareError),
    #[error(transparent)]
    Send(#[from] SendError),
    #[error(transparent)]
    Token(#[from] TokenError),
}

/// Progress of a run, in order.
#[derive(Debug)]
pub enum Event<'a> {
    IterationStarted {
        /// Counted from 1.
        number: usize,
        of: usize,
    },
    RequestStarted {
        step: &'a Step<'a>,
    },
    Sending {
        request: &'a PreparedRequest,
    },
    /// The server asked for Digest credentials, so the request goes out again.
    Answering {
        request: &'a PreparedRequest,
        challenge: &'a Response,
    },
    Received {
        response: &'a Response,
    },
    Failed {
        failure: &'a Failure,
    },
    /// A pre-request script called `pm.execution.skipRequest()`.
    Skipped,
    Console {
        /// `log`, `info`, `warn`, `error` or `debug`.
        level: &'a str,
        text: &'a str,
    },
    /// A script used `pm.sendRequest`.
    ScriptRequest {
        request: &'a PreparedRequest,
        outcome: Result<&'a Response, &'a SendError>,
    },
    Test {
        assertion: &'a Assertion,
    },
    ScriptFailed {
        /// `prerequest` or `test`.
        listen: &'a str,
        failure: &'a ScriptFailure,
    },
    RequestFinished {
        /// How long its scripts ran, including requests they waited for.
        scripts: Duration,
    },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Summary {
    pub iterations: usize,
    /// Including those sent by scripts.
    pub requests: usize,
    pub requests_failed: usize,
    pub tests: usize,
    pub tests_failed: usize,
    pub tests_skipped: usize,
    /// Uncaught errors in scripts.
    pub scripts_failed: usize,
    pub duration: Duration,
    /// Body bytes received, as transferred.
    pub received: usize,
    /// Sum over successful requests.
    pub response_time: Duration,
}

impl Summary {
    pub fn failures(&self) -> usize {
        self.requests_failed + self.tests_failed + self.scripts_failed
    }
}

/// Run a collection, reporting each event as it happens. Failures are reported
/// and counted; they only end the run with `bail`.
pub async fn run(
    collection: &Collection,
    variables: &mut Variables,
    options: &RunOptions,
    mut report: impl FnMut(Event),
) -> Result<Summary, RunError> {
    let mut steps = plan(collection, &options.folders)?;
    if let Some(wanted) = &options.requests {
        let items = collection.requests();
        steps.retain(|step| {
            wanted.iter().any(|&index| {
                items
                    .get(index)
                    .is_some_and(|item| ptr::eq(*item, step.item))
            })
        });
    }
    let iterations = options.iterations.unwrap_or(options.data.len().max(1));
    let started = Instant::now();
    let engine = ScriptEngine::default();
    let mut run = Run {
        collection: collection.name(),
        iterations,
        variables,
        options,
        client: Client::with_cookies(options.client.clone(), options.cookies.clone()),
        engine: &engine,
        user: 1,
        stop: None,
        first: true,
        summary: Summary::default(),
        script_times: ScriptTimes::default(),
        report: &mut report,
    };
    for number in 1..=iterations {
        run.variables.data = options
            .data
            .get(number - 1)
            .or(options.data.last())
            .cloned()
            .unwrap_or_default();
        if !run.iteration(&steps, number).await? {
            break;
        }
    }
    run.summary.duration = started.elapsed();
    Ok(run.summary)
}

/// Send one request of a collection, scripts included. `item` must be part of
/// `collection`, which provides inherited auth, scripts and settings.
pub async fn send(
    collection: &Collection,
    item: &RequestItem,
    variables: &mut Variables,
    options: &RunOptions,
    mut report: impl FnMut(Event),
) -> Result<Summary, RunError> {
    let step = &step_for(collection, item)
        .ok_or_else(|| UnknownFolder(item.name.clone().unwrap_or_default()))?;
    let started = Instant::now();
    let engine = ScriptEngine::default();
    let mut run = Run {
        collection: collection.name(),
        iterations: 1,
        variables,
        options,
        client: Client::with_cookies(options.client.clone(), options.cookies.clone()),
        engine: &engine,
        user: 1,
        stop: None,
        first: true,
        summary: Summary {
            iterations: 1,
            ..Summary::default()
        },
        script_times: ScriptTimes::default(),
        report: &mut report,
    };
    run.step(step, 1).await?;
    run.summary.duration = started.elapsed();
    Ok(run.summary)
}

/// Where `setNextRequest` leads.
enum Next {
    InOrder,
    Named(String),
    Stop,
}

impl Next {
    /// What a finished script asked for, if anything.
    fn from_context(context: &Value) -> Option<Self> {
        match context.get("return")?.get("nextRequest")? {
            Value::Null => Some(Self::Stop),
            Value::String(name) => Some(Self::Named(name.clone())),
            other => Some(Self::Named(other.to_string())),
        }
    }
}

/// Ids win over names, and the last of several equal names wins, as in Postman.
fn find(steps: &[Step], wanted: &str) -> Option<usize> {
    steps
        .iter()
        .rposition(|step| step.item.id.as_deref() == Some(wanted))
        .or_else(|| steps.iter().rposition(|step| step.name() == wanted))
}

/// Runs scripts, for one user after another. Started by the first script.
#[derive(Default)]
pub(crate) struct ScriptEngine {
    sandbox: tokio::sync::Mutex<Option<Sandbox>>,
}

/// Time a user's scripts took.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScriptTimes {
    /// Until the engine was free.
    pub(crate) waited: Duration,
    pub(crate) ran: Duration,
}

impl ScriptEngine {
    /// Start now, so that the first script does not have to wait.
    pub(crate) async fn start(&self) -> Result<(), SandboxError> {
        *self.sandbox.lock().await = Some(Sandbox::new()?);
        Ok(())
    }

    pub(crate) async fn forget_user(&self, user: u32) {
        if let Some(sandbox) = &mut *self.sandbox.lock().await {
            sandbox.forget_user(user);
        }
    }

    async fn execute(
        &self,
        user: u32,
        script: &Script,
        host: &mut ScriptHost<'_>,
        times: &mut ScriptTimes,
    ) -> Result<Outcome, SandboxError> {
        let asked = Instant::now();
        let mut sandbox = self.sandbox.lock().await;
        let started = Instant::now();
        times.waited += started - asked;
        let sandbox = match &mut *sandbox {
            Some(sandbox) => sandbox,
            empty => empty.insert(Sandbox::new()?),
        };
        sandbox.switch_user(user);
        let outcome = sandbox.execute(script, host).await;
        times.ran += started.elapsed();
        outcome
    }
}

/// Tells users of a load test to come to an end.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<watch::Sender<bool>>);

impl Stop {
    pub fn set(&self) {
        self.0.send_replace(true);
    }

    pub fn is_set(&self) -> bool {
        *self.0.borrow()
    }

    pub async fn wait(&self) {
        // Fails only without a sender, but `self` is one.
        let _ = self.0.subscribe().wait_for(|&stop| stop).await;
    }
}

/// One user going through a collection.
pub(crate) struct Run<'a> {
    pub(crate) collection: &'a str,
    pub(crate) iterations: usize,
    pub(crate) variables: &'a mut Variables,
    pub(crate) options: &'a RunOptions,
    pub(crate) client: Client,
    pub(crate) engine: &'a ScriptEngine,
    /// Tells users of the engine apart.
    pub(crate) user: u32,
    /// Checked before every request.
    pub(crate) stop: Option<&'a Stop>,
    /// Nothing was sent yet.
    pub(crate) first: bool,
    pub(crate) summary: Summary,
    pub(crate) script_times: ScriptTimes,
    pub(crate) report: &'a mut dyn FnMut(Event<'_>),
}

impl Run<'_> {
    /// Go through the requests once. False if the run ends here.
    pub(crate) async fn iteration(
        &mut self,
        steps: &[Step<'_>],
        number: usize,
    ) -> Result<bool, SandboxError> {
        self.summary.iterations += 1;
        (self.report)(Event::IterationStarted {
            number,
            of: self.iterations,
        });
        let mut position = 0;
        while let Some(step) = steps.get(position) {
            if !self.first && !self.pause(self.options.delay).await {
                return Ok(false);
            }
            self.first = false;
            let failures = self.summary.failures();
            let next = self.step(step, number).await?;
            if self.options.bail && self.summary.failures() > failures {
                return Ok(false);
            }
            position = match next {
                Next::InOrder => position + 1,
                // An unknown name ends the iteration, as `null` does.
                Next::Named(name) => find(steps, &name).unwrap_or(steps.len()),
                Next::Stop => steps.len(),
            };
        }
        Ok(true)
    }

    /// Wait. False if it is time to stop.
    pub(crate) async fn pause(&self, duration: Duration) -> bool {
        let Some(stop) = self.stop else {
            if !duration.is_zero() {
                tokio::time::sleep(duration).await;
            }
            return true;
        };
        if duration.is_zero() {
            // Requests may all be skipped, which never waits for anything.
            tokio::task::yield_now().await;
        } else if !stop.is_set() {
            tokio::select! {
                () = tokio::time::sleep(duration) => {}
                () = stop.wait() => {}
            }
        }
        !stop.is_set()
    }

    async fn step(&mut self, step: &Step<'_>, iteration: usize) -> Result<Next, SandboxError> {
        (self.report)(Event::RequestStarted { step });
        let scripts = self.script_times.ran;
        // Pre-request scripts change this copy.
        let mut item = step.item.clone();
        let mut next = Next::InOrder;

        let mut request = scripts::request_json(&item.request);
        let before = self
            .scripts(step, "prerequest", iteration, &mut request, None, &mut next)
            .await?;
        if before.skipped {
            (self.report)(Event::Skipped);
            (self.report)(Event::RequestFinished {
                scripts: self.script_times.ran - scripts,
            });
            return Ok(next);
        }
        if before.ran
            && let Err(message) = scripts::update_request(&mut item, &request)
        {
            let failure = ScriptFailure {
                kind: "Error".into(),
                message,
            };
            self.script_failed("prerequest", &failure);
        }

        self.summary.requests += 1;
        let changed = Step {
            item: &item,
            ..step.clone()
        };
        let outcome = self.send(&changed).await;
        let response = match &outcome {
            Ok((_, response)) => {
                self.summary.received += response.transferred;
                self.summary.response_time += response.timings.total;
                (self.report)(Event::Received { response });
                Some(response)
            }
            Err(failure) => {
                self.summary.requests_failed += 1;
                (self.report)(Event::Failed { failure });
                None
            }
        };
        // Tests run even without a response, so that they are seen to fail.
        let mut request = match &outcome {
            Ok((sent, _)) => scripts::sent_json(&item, sent, self.variables),
            Err(_) => scripts::request_json(&item.request),
        };
        self.scripts(step, "test", iteration, &mut request, response, &mut next)
            .await?;
        (self.report)(Event::RequestFinished {
            scripts: self.script_times.ran - scripts,
        });
        Ok(next)
    }

    async fn send(&mut self, step: &Step<'_>) -> Result<(PreparedRequest, Response), Failure> {
        let tokens = &self.options.tokens;
        let auth = ensure_token(step.auth, self.variables, &mut self.client, tokens).await?;
        let step = &Step {
            auth: auth.as_ref().or(step.auth),
            ..step.clone()
        };
        let mut request = prepare(step, self.variables, &self.options.working_dir)?;
        (self.report)(Event::Sending { request: &request });
        let report = &mut *self.report;
        let summary = &mut self.summary;
        let answering = |request: &PreparedRequest, challenge: &Response| {
            // Newman counts the repeated request, too.
            summary.requests += 1;
            summary.received += challenge.transferred;
            summary.response_time += challenge.timings.total;
            report(Event::Answering { request, challenge });
        };
        let response = digest::send(
            &mut self.client,
            &mut request,
            step,
            self.variables,
            answering,
        )
        .await?;
        Ok((request, response))
    }

    /// Run the scripts for one phase, outermost first, passing the request from
    /// one to the next.
    async fn scripts(
        &mut self,
        step: &Step<'_>,
        listen: &str,
        iteration: usize,
        request: &mut Value,
        response: Option<&Response>,
        next: &mut Next,
    ) -> Result<Phase, SandboxError> {
        let mut phase = Phase::default();
        for &(owner, event) in &step.events {
            let source = match &event.script {
                Some(script) if event.listen == listen && !event.disabled => script.source(),
                _ => continue,
            };
            if source.trim().is_empty() {
                continue;
            }
            let mut context = scripts::context(self.variables, request.clone());
            if let Some(response) = response {
                context["response"] = scripts::response_json(response);
                context["cookies"] = cookies::for_url(&self.client.cookies.lock(), &response.url);
            }
            let script = Script {
                listen: listen.into(),
                source,
                context,
                cursor: json!({"iteration": iteration - 1, "cycles": self.iterations}),
                item_id: item_id(step.item),
                item_name: step.name().into(),
                item_path: [self.collection]
                    .into_iter()
                    .chain(step.folders.iter().copied())
                    .chain([step.name()])
                    .map(str::to_owned)
                    .collect(),
                owner: owner.into(),
                timeout: self.options.script_timeout,
            };
            let mut host = ScriptHost {
                client: &mut self.client,
                summary: &mut self.summary,
                report: &mut *self.report,
            };
            let (user, times) = (self.user, &mut self.script_times);
            let outcome = self.engine.execute(user, &script, &mut host, times).await?;
            for failure in &outcome.failures {
                self.script_failed(listen, failure);
            }
            scripts::update_variables(self.variables, &outcome.context);
            if let Some(requested) = Next::from_context(&outcome.context) {
                *next = requested;
            }
            if let Some(changed) = outcome.context.get("request") {
                *request = changed.clone();
                phase.ran = true;
            }
            if outcome.skipped {
                phase.skipped = true;
                break;
            }
        }
        Ok(phase)
    }

    fn script_failed(&mut self, listen: &str, failure: &ScriptFailure) {
        self.summary.scripts_failed += 1;
        (self.report)(Event::ScriptFailed { listen, failure });
    }
}

#[derive(Default)]
struct Phase {
    /// At least one script ran and returned the request.
    ran: bool,
    skipped: bool,
}

/// Exports often leave out ids; the name still tells requests apart.
fn item_id(item: &RequestItem) -> String {
    item.id
        .clone()
        .or_else(|| item.name.clone())
        .unwrap_or_default()
}
