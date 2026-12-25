//! Sends single requests in the background, each on a thread of its own so
//! that a slow server or script holds up neither the window nor other requests.
use crate::{
    format::BodyText,
    model::{ItemPath, item_at},
};
use restman_collection::{Collection, Item};
use restman_engine::{
    Assertion, CookieJar, Event, PreparedRequest, Response, RunOptions, Scope, Variables, send,
};
use serde_json::Value;
use std::{sync::mpsc, thread, time::Instant};
use tokio::sync::oneshot;

pub(crate) struct Job {
    pub(crate) collection: Collection,
    pub(crate) path: ItemPath,
    pub(crate) variables: Variables,
    pub(crate) options: RunOptions,
    pub(crate) cookies: CookieJar,
}

/// A request under way. Dropping it cancels the request.
pub(crate) struct Pending {
    pub(crate) started: Instant,
    /// The environment whose variables were used.
    pub(crate) environment: Option<u64>,
    receiver: mpsc::Receiver<Exchange>,
    _cancel: oneshot::Sender<()>,
}

pub(crate) struct ConsoleLine {
    pub(crate) level: String,
    pub(crate) text: String,
}

/// Everything that came of sending a request.
#[derive(Default)]
pub(crate) struct Exchange {
    pub(crate) request: Option<PreparedRequest>,
    pub(crate) response: Option<Response>,
    pub(crate) body: BodyText,
    /// Why there is no response.
    pub(crate) error: Option<String>,
    pub(crate) skipped: bool,
    pub(crate) tests: Vec<Assertion>,
    pub(crate) script_errors: Vec<String>,
    pub(crate) console: Vec<ConsoleLine>,
    pub(crate) environment_changes: Changes,
    pub(crate) collection_changes: Changes,
    pub(crate) global_changes: Changes,
}

/// New values by variable name; None for removed ones.
pub(crate) type Changes = Vec<(String, Option<Value>)>;

pub(crate) fn changes(before: &Scope, after: &Scope) -> Changes {
    let set = after
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(value))
        .map(|(key, value)| (key.clone(), Some(value.clone())));
    let removed = before
        .keys()
        .filter(|key| !after.contains_key(*key))
        .map(|key| (key.clone(), None));
    set.chain(removed).collect()
}

/// Start sending. `wake` is called once there is something to pick up.
pub(crate) fn start(
    job: Job,
    environment: Option<u64>,
    wake: impl FnOnce() + Send + 'static,
) -> Pending {
    let (done, receiver) = mpsc::channel();
    let (cancel, cancelled) = oneshot::channel();
    thread::spawn(move || {
        let exchange = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map(|runtime| {
                runtime.block_on(async {
                    tokio::select! {
                        exchange = perform(job) => Some(exchange),
                        _ = cancelled => None,
                    }
                })
            })
            .unwrap_or_else(|error| Some(Exchange::failed(format!("cannot start: {error}"))));
        if let Some(exchange) = exchange {
            // Nobody listens any more if the tab was closed.
            let _ = done.send(exchange);
        }
        wake();
    });
    Pending {
        started: Instant::now(),
        environment,
        receiver,
        _cancel: cancel,
    }
}

impl Pending {
    /// The outcome, once there is one.
    pub(crate) fn poll(&self) -> Option<Exchange> {
        match self.receiver.try_recv() {
            Ok(exchange) => Some(exchange),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Exchange::failed(
                "the request ended unexpectedly; this is a bug in Restman".into(),
            )),
        }
    }
}

impl Exchange {
    fn failed(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }

    pub(crate) fn failed_tests(&self) -> usize {
        self.tests
            .iter()
            .filter(|test| test.failure.is_some())
            .count()
            + self.script_errors.len()
    }

    fn event(&mut self, event: &Event) {
        match event {
            Event::Sending { request } => self.request = Some((*request).clone()),
            Event::Received { response } => {
                self.body = BodyText::new(response.header("content-type"), &response.body);
                self.response = Some((*response).clone());
            }
            Event::Failed { failure } => self.error = Some(failure.to_string()),
            Event::Skipped => self.skipped = true,
            Event::Console { level, text } => self.log(level, (*text).to_owned()),
            Event::ScriptRequest { request, outcome } => {
                let line = format!("{} {}", request.method, request.url);
                match outcome {
                    Ok(response) => self.log("request", format!("{line} → {}", response.status)),
                    Err(error) => self.log("error", format!("{line} failed: {error}")),
                }
            }
            Event::Test { assertion } => self.tests.push((*assertion).clone()),
            Event::ScriptFailed { listen, failure } => {
                self.script_errors
                    .push(format!("{listen} script: {failure}"));
            }
            Event::IterationStarted { .. }
            | Event::RequestStarted { .. }
            | Event::RequestFinished => {}
        }
    }

    fn log(&mut self, level: &str, text: String) {
        self.console.push(ConsoleLine {
            level: level.into(),
            text,
        });
    }
}

async fn perform(job: Job) -> Exchange {
    let mut exchange = Exchange::default();
    let Some(Item::Request(item)) = item_at(&job.collection.item, &job.path) else {
        return Exchange::failed("the request no longer exists".into());
    };
    let mut variables = job.variables.clone();
    let outcome = send(
        &job.collection,
        item,
        &mut variables,
        &job.options,
        job.cookies,
        |event| exchange.event(&event),
    )
    .await;
    if let Err(error) = outcome {
        exchange.error = Some(error.to_string());
    }
    let before = &job.variables;
    exchange.environment_changes = changes(&before.environment, &variables.environment);
    exchange.collection_changes = changes(&before.collection, &variables.collection);
    exchange.global_changes = changes(&before.globals, &variables.globals);
    exchange
}
