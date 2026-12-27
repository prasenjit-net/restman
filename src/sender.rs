//! Sends single requests in the background, each on a thread of its own so
//! that a slow server or script holds up neither the window nor other requests.
use crate::{
    format::BodyText,
    model::{ItemPath, item_at},
};
use restman_collection::{Collection, Item, RequestItem};
use restman_engine::{
    Assertion, Event, PreparedRequest, Response, RunOptions, Scope, Variables, send, step_for,
};
use serde_json::Value;
use std::{sync::mpsc, thread, time::Instant};
use tokio::sync::oneshot;

pub(crate) struct Job {
    pub(crate) collection: Collection,
    pub(crate) path: ItemPath,
    pub(crate) variables: Variables,
    pub(crate) options: RunOptions,
}

/// Work under way on a thread of its own. Dropping it cancels the work.
pub(crate) struct Background<T> {
    receiver: mpsc::Receiver<T>,
    _cancel: oneshot::Sender<()>,
}

pub(crate) enum Poll<T> {
    Ready(T),
    Nothing,
    /// The work has ended, and everything it reported was picked up.
    Ended,
}

impl<T: Send + 'static> Background<T> {
    /// `work` reports through the sender it is given. `wake` is called when
    /// there is something to pick up.
    pub(crate) fn start<Work>(
        wake: impl Fn() + Clone + Send + 'static,
        work: impl FnOnce(Reporter<T>) -> Work + Send + 'static,
    ) -> Self
    where
        Work: Future<Output = ()>,
    {
        let (sender, receiver) = mpsc::channel();
        let (cancel, cancelled) = oneshot::channel();
        let report = {
            let wake = wake.clone();
            move |message| {
                // Nobody listens any more if the tab was closed.
                let _ = sender.send(message);
                wake();
            }
        };
        thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            if let Ok(runtime) = runtime {
                runtime.block_on(async {
                    tokio::select! {
                        () = work(Box::new(report)) => {}
                        _ = cancelled => {}
                    }
                });
            }
            wake();
        });
        Self {
            receiver,
            _cancel: cancel,
        }
    }

    pub(crate) fn poll(&self) -> Poll<T> {
        match self.receiver.try_recv() {
            Ok(message) => Poll::Ready(message),
            Err(mpsc::TryRecvError::Empty) => Poll::Nothing,
            Err(mpsc::TryRecvError::Disconnected) => Poll::Ended,
        }
    }
}

pub(crate) type Reporter<T> = Box<dyn Fn(T)>;

/// Whose variables were used, which is where scripts' changes go.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Origin {
    pub(crate) collection: Option<u64>,
    pub(crate) environment: Option<u64>,
}

/// A request under way.
pub(crate) struct Pending {
    pub(crate) started: Instant,
    pub(crate) origin: Origin,
    /// The request as it was, with inherited auth written out.
    pub(crate) item: RequestItem,
    work: Background<Exchange>,
}

#[derive(Clone)]
pub(crate) struct ConsoleLine {
    /// `sent` for the request itself, `request` for those sent by scripts,
    /// otherwise the console method used.
    pub(crate) level: String,
    pub(crate) text: String,
    /// Names and values, such as headers, to show on demand.
    pub(crate) details: Vec<(String, String)>,
}

/// Everything that came of sending a request.
#[derive(Default)]
pub(crate) struct Exchange {
    pub(crate) request: Option<PreparedRequest>,
    pub(crate) response: Option<Response>,
    pub(crate) body: BodyText,
    pub(crate) body_dropped: bool,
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
pub(crate) fn start(job: Job, origin: Origin, wake: impl Fn() + Clone + Send + 'static) -> Pending {
    let mut item = match item_at(&job.collection.item, &job.path) {
        Some(Item::Request(item)) => (**item).clone(),
        _ => RequestItem::default(),
    };
    item.response.clear();
    let auth = match item_at(&job.collection.item, &job.path) {
        Some(Item::Request(item)) => {
            step_for(&job.collection, item).and_then(|step| step.auth.cloned())
        }
        _ => None,
    };
    if auth.is_some() {
        item.request.full_mut().auth = auth;
    }
    Pending {
        started: Instant::now(),
        origin,
        item,
        work: Background::start(wake, async move |report| report(perform(job).await)),
    }
}

impl Pending {
    /// The outcome, once there is one.
    pub(crate) fn poll(&self) -> Option<Exchange> {
        match self.work.poll() {
            Poll::Ready(exchange) => Some(exchange),
            Poll::Nothing => None,
            Poll::Ended => Some(Exchange::failed(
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

    /// Forget the response's body, which `body_dropped` then tells.
    pub(crate) fn drop_body(&mut self) {
        if let Some(response) = &mut self.response {
            self.body_dropped = !response.body.is_empty();
            response.body = Vec::new();
            self.body = BodyText::default();
        }
    }

    pub(crate) fn failed_tests(&self) -> usize {
        self.tests
            .iter()
            .filter(|test| test.failure.is_some())
            .count()
            + self.script_errors.len()
    }

    pub(crate) fn event(&mut self, event: &Event) {
        match event {
            Event::Sending { request } | Event::Answering { request, .. } => {
                self.request = Some((*request).clone())
            }
            Event::Received { response } => {
                self.body = BodyText::new(response.header("content-type"), &response.body);
                self.response = Some((*response).clone());
                let time = response.timings.total.as_millis();
                self.sent(format!(
                    "{} {} · {time} ms",
                    response.status, response.reason
                ));
            }
            Event::Failed { failure } => {
                self.error = Some(failure.to_string());
                self.sent(failure.to_string());
            }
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
            | Event::RequestFinished { .. } => {}
        }
    }

    /// Log the request itself with how it went.
    fn sent(&mut self, outcome: String) {
        let mut details = Vec::new();
        let mut text = outcome;
        if let Some(request) = &self.request {
            text = format!("{} {} → {text}", request.method, request.url);
            details.extend(prefixed("> ", &request.headers));
            if let Some(body) = &request.body {
                details.push(("> body".into(), excerpt(body)));
            }
        }
        if let Some(response) = &self.response {
            details.extend(prefixed("< ", &response.headers));
            if !self.body.binary && !response.body.is_empty() {
                details.push(("< body".into(), excerpt(&response.body)));
            }
        }
        self.console.push(ConsoleLine {
            level: "sent".into(),
            text,
            details,
        });
    }

    fn log(&mut self, level: &str, text: String) {
        self.console.push(ConsoleLine {
            level: level.into(),
            text,
            details: Vec::new(),
        });
    }
}

fn prefixed<'a>(
    prefix: &'a str,
    headers: &'a [(String, String)],
) -> impl Iterator<Item = (String, String)> + 'a {
    headers
        .iter()
        .map(move |(name, value)| (format!("{prefix}{name}"), value.clone()))
}

/// The start of a body, enough to recognize it.
pub(crate) fn excerpt(body: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(&body[..body.len().min(4000)]).into_owned();
    if body.len() > 4000 {
        text.push('…');
    }
    text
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
