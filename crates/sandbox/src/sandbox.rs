use crate::{
    console,
    native::{Shared, install},
};
use rquickjs::{CatchResultExt, Context, Function, Persistent, Runtime, context::EvalOptions};
use serde_json::{Value, json};
use std::{
    fmt,
    future::Future,
    rc::Rc,
    time::{Duration, Instant},
};

const BUNDLE: &str = include_str!("../vendor/postman-sandbox.js");
const HOST: &str = include_str!("../js/host.js");
const MEMORY_LIMIT: usize = 512 << 20;
/// Below the 2 MB a spawned thread has by default.
const STACK_LIMIT: usize = 1 << 20;
/// Extra time for the sandbox to report an asynchronous timeout by itself.
const GRACE: Duration = Duration::from_millis(250);

#[derive(Debug, thiserror::Error)]
#[error("cannot start the script engine: {0}")]
pub struct SandboxError(String);

/// A script to run, with what it can see.
#[derive(Clone, Debug)]
pub struct Script {
    /// `prerequest` or `test`.
    pub listen: String,
    pub source: String,
    /// `request`, `response`, `environment`, `globals`… in Postman's JSON form.
    pub context: Value,
    /// Position in the run: `iteration`, `cycles`.
    pub cursor: Value,
    pub item_id: String,
    pub item_name: String,
    /// Names from the collection down to the request.
    pub item_path: Vec<String>,
    /// Name of the collection, folder or request the script belongs to.
    pub owner: String,
    /// Limit for the script, including requests it waits for.
    pub timeout: Option<Duration>,
}

/// The result of one `pm.test`.
#[derive(Clone, Debug, PartialEq)]
pub struct Assertion {
    pub name: String,
    pub skipped: bool,
    /// None when it passed or was skipped.
    pub failure: Option<ScriptFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptFailure {
    pub kind: String,
    pub message: String,
}

impl fmt::Display for ScriptFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.message)
    }
}

/// An answer to `pm.sendRequest`.
pub struct HostReply {
    pub response: Value,
    pub cookies: Value,
}

/// What a script can reach outside the engine.
pub trait Host {
    fn console(&mut self, level: &str, text: &str);
    fn assertion(&mut self, assertion: Assertion);
    /// Send a request given in Postman's JSON form.
    fn send(&mut self, request: Value) -> impl Future<Output = Result<HostReply, String>>;
    /// Run a tough-cookie store method such as `findCookies`.
    fn cookies(&mut self, method: &str, arguments: &[Value]) -> Result<Value, String>;
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// The context after the script: changed variables, `request` and `return`.
    /// Null when the script had to be stopped.
    pub context: Value,
    /// Uncaught errors, in order.
    pub failures: Vec<ScriptFailure>,
    /// `pm.execution.skipRequest()` was called.
    pub skipped: bool,
}

/// A script engine, reused for all scripts of a run because loading Postman's
/// libraries takes a noticeable moment.
///
/// Several users can take turns with one. Globals that a script creates by
/// assigning to an undeclared name are only seen by later scripts of the same
/// user.
pub struct Sandbox {
    // Dropped in this order: functions must go before their runtime.
    entry: Option<Entry>,
    executions: u64,
    user: u32,
}

struct Entry {
    dispatch: Persistent<Function<'static>>,
    fire: Persistent<Function<'static>>,
    switch_user: Persistent<Function<'static>>,
    forget: Persistent<Function<'static>>,
    context: Context,
    _runtime: Runtime,
    shared: Rc<Shared>,
}

impl Sandbox {
    pub fn new() -> Result<Self, SandboxError> {
        Ok(Self {
            entry: Some(Entry::new()?),
            executions: 0,
            user: 0,
        })
    }

    /// Whose scripts come next. An engine starts out with user 0, whose globals
    /// are dropped when another one takes over.
    pub fn switch_user(&mut self, user: u32) {
        self.user = user;
    }

    /// Drop the globals of a user.
    pub fn forget_user(&mut self, user: u32) {
        if let Some(entry) = &self.entry {
            entry.enter(&entry.forget, user);
        }
    }

    pub async fn execute(
        &mut self,
        script: &Script,
        host: &mut impl Host,
    ) -> Result<Outcome, SandboxError> {
        self.executions += 1;
        let id = format!("execution-{}", self.executions);
        let entry = match self.entry.take() {
            Some(entry) => entry,
            None => Entry::new()?,
        };
        entry.enter(&entry.switch_user, self.user);
        let (outcome, intact) = entry.execute(&id, script, host).await;
        // An interrupted engine may be left half way through anything.
        if intact {
            self.entry = Some(entry);
        }
        Ok(outcome)
    }
}

impl Entry {
    fn new() -> Result<Self, SandboxError> {
        let shared = Rc::new(Shared::default());
        let engine_error = |error: rquickjs::Error| SandboxError(error.to_string());
        let runtime = Runtime::new().map_err(engine_error)?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let state = shared.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || state.must_stop())));
        let context = Context::full(&runtime).map_err(engine_error)?;
        let [fire, dispatch, switch_user, forget] = context
            .with(|ctx| {
                let start = || {
                    let install_host: Function = ctx.eval(HOST)?;
                    let functions: Vec<Function> = install_host.call((install(&ctx, &shared)?,))?;
                    let mut sloppy = EvalOptions::default();
                    sloppy.strict = false;
                    ctx.eval_with_options::<(), _>(BUNDLE, sloppy)?;
                    Ok::<_, rquickjs::Error>(functions)
                };
                let mut functions = start().catch(&ctx).map_err(|error| error.to_string())?;
                let mut save = || {
                    functions
                        .pop()
                        .map(|function| Persistent::save(&ctx, function))
                        .ok_or("the host script returned too little".to_owned())
                };
                Ok([save()?, save()?, save()?, save()?])
            })
            .map_err(SandboxError)?;
        let entry = Self {
            dispatch,
            fire,
            switch_user,
            forget,
            context,
            _runtime: runtime,
            shared,
        };
        entry.dispatch(&json!(["initialize", {}]));
        entry.enter(&entry.switch_user, 0_u32);
        entry.shared.outbox.borrow_mut().clear();
        Ok(entry)
    }

    /// Returns the outcome and whether the engine can be used again.
    async fn execute(&self, id: &str, script: &Script, host: &mut impl Host) -> (Outcome, bool) {
        let shared = &self.shared;
        let started = Instant::now();
        let hard_limit = script.timeout.map(|timeout| started + timeout + GRACE);
        shared.interrupted.set(false);
        shared.deadline.set(hard_limit);
        let mut outcome = Outcome::default();
        self.dispatch(&json!([
            "execute",
            id,
            {"listen": script.listen, "script": {"exec": script.source}},
            script.context,
            {
                "cursor": script.cursor,
                "timeout": script.timeout.map(|timeout| timeout.as_millis() as u64),
                "disabledAPIs": ["execution.runRequest", "datasets", "vault"],
                "legacy": {
                    "_itemId": script.item_id,
                    "_itemName": script.item_name,
                    "_itemPath": script.item_path,
                    "_eventItemName": script.owner,
                },
            },
        ]));
        let stopped = |outcome: &mut Outcome, message: String| {
            outcome.context = Value::Null;
            outcome.failures.push(ScriptFailure {
                kind: "Error".into(),
                message,
            });
        };
        let finished = loop {
            if shared.interrupted.get() {
                let limit = script.timeout.unwrap_or_default().as_millis();
                stopped(&mut outcome, format!("script stopped after {limit} ms"));
                break false;
            }
            let message = shared.outbox.borrow_mut().pop_front();
            if let Some(message) = message {
                if self.handle(id, &message, &mut outcome, host).await {
                    break true;
                }
                continue;
            }
            match shared.next_due() {
                Some(due) => {
                    tokio::time::sleep_until(due.into()).await;
                    if let Some(timer) = shared.take_due(Instant::now()) {
                        self.enter(&self.fire, timer);
                    }
                }
                // Nothing left that could wake the script up.
                None => {
                    stopped(
                        &mut outcome,
                        "the script engine stopped unexpectedly".into(),
                    );
                    break false;
                }
            }
        };
        shared.deadline.set(None);
        shared.clear_timers();
        shared.outbox.borrow_mut().clear();
        (outcome, finished)
    }

    /// Act on one bridge message; true when it was the script's result.
    async fn handle(
        &self,
        id: &str,
        message: &str,
        outcome: &mut Outcome,
        host: &mut impl Host,
    ) -> bool {
        let Ok(Value::Array(mut message)) = serde_json::from_str(message) else {
            return false;
        };
        if message.is_empty() {
            return false;
        }
        let name = message.remove(0);
        let mut arguments = message;
        let name = name.as_str().unwrap_or_default();
        let mut take = |index: usize| {
            arguments
                .get_mut(index)
                .map(Value::take)
                .unwrap_or_default()
        };
        // Each event also exists without the id; those are duplicates.
        match name.strip_suffix(id).unwrap_or(name) {
            "execution.result." => {
                outcome.context = take(1);
                return true;
            }
            "execution.assertion." => {
                for assertion in take(1).as_array().into_iter().flatten() {
                    host.assertion(read_assertion(assertion));
                }
            }
            "execution.error." => outcome.failures.push(read_failure(&take(1))),
            "execution.skipRequest." => outcome.skipped = true,
            "execution.console" => {
                let level = take(1);
                let encoded = take(2);
                let encoded = encoded.as_str().unwrap_or_default();
                let text = console::text(encoded).unwrap_or_else(|| encoded.to_owned());
                host.console(level.as_str().unwrap_or("log"), &text);
            }
            "execution.request." => {
                let (event, request) = (take(2), take(3));
                let answer = match host.send(request).await {
                    Ok(reply) => json!([event, null, reply.response, {"cookies": reply.cookies}]),
                    Err(message) => json!([event, {"name": "Error", "message": message}]),
                };
                self.answer("execution.response.", id, answer);
            }
            "execution.cookies." => {
                let (event, method, list) = (take(0), take(2), take(3));
                let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
                let answer = match host.cookies(method.as_str().unwrap_or_default(), list) {
                    Ok(value) => json!([event, null, value]),
                    Err(message) => json!([event, message]),
                };
                self.answer("execution.cookies.", id, answer);
            }
            _ => {}
        }
        false
    }

    fn answer(&self, event: &str, id: &str, arguments: Value) {
        let mut message = vec![Value::String(format!("{event}{id}"))];
        if let Value::Array(arguments) = arguments {
            message.extend(arguments);
        }
        self.dispatch(&Value::Array(message));
    }

    fn dispatch(&self, message: &Value) {
        self.enter(&self.dispatch, message.to_string());
    }

    /// Call into JavaScript and let everything it queued run. Errors here come
    /// from detached callbacks; Postman's sandbox reports the ones that matter.
    fn enter<T>(&self, function: &Persistent<Function<'static>>, argument: T)
    where
        T: for<'js> rquickjs::IntoJs<'js>,
    {
        self.context.with(|ctx| {
            if let Ok(function) = function.clone().restore(&ctx)
                && function.call::<_, ()>((argument,)).is_err()
            {
                ctx.catch();
            }
            while ctx.drain_jobs().is_err() && !self.shared.interrupted.get() {}
        });
    }
}

fn read_assertion(value: &Value) -> Assertion {
    let flag = |name: &str| value.get(name).and_then(Value::as_bool) == Some(true);
    let skipped = flag("skipped");
    Assertion {
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        skipped,
        failure: (!skipped && !flag("passed"))
            .then(|| read_failure(value.get("error").unwrap_or(&Value::Null))),
    }
}

/// Scripts can throw anything, not only `Error` objects.
fn read_failure(value: &Value) -> ScriptFailure {
    let field = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    ScriptFailure {
        kind: field("name").unwrap_or_else(|| "Error".into()),
        message: field("message").unwrap_or_else(|| match value {
            Value::String(text) => text.clone(),
            Value::Null => "unknown error".into(),
            other => other.to_string(),
        }),
    }
}
