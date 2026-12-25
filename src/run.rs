//! Running a collection from the app.
use crate::{
    model::{ItemPath, request_paths},
    report::Report,
    sender::{Background, Changes, Exchange, Poll, changes},
};
use restman_collection::Collection;
use restman_engine::{CookieJar, Event, RunOptions, Scope, Summary, Variables, parse_data, run};
use std::{
    cell::RefCell,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Response bodies kept from one run; those of failed requests come on top.
const BODY_BUDGET: usize = 64 << 20;

pub(crate) struct DataFile {
    pub(crate) path: PathBuf,
    pub(crate) rows: Vec<Scope>,
}

/// Settings and results of the runner tab.
pub(crate) struct Runner {
    /// The folder to run; empty for the whole collection.
    pub(crate) scope: ItemPath,
    /// Requests in the scope that are left out.
    pub(crate) skipped: HashSet<ItemPath>,
    pub(crate) iterations: usize,
    pub(crate) delay: u64,
    pub(crate) bail: bool,
    pub(crate) data: Option<DataFile>,
    pub(crate) state: State,
    pub(crate) only_failed: bool,
    pub(crate) selected: Option<usize>,
}

pub(crate) enum State {
    /// Choosing what to run.
    Setup,
    Running(Running),
    Done(Results),
}

pub(crate) struct Running {
    pub(crate) started: Instant,
    pub(crate) environment: Option<u64>,
    pub(crate) results: Results,
    work: Background<Message>,
}

#[derive(Default)]
pub(crate) struct Results {
    pub(crate) executions: Vec<Execution>,
    /// None if the run was stopped or could not start.
    pub(crate) finished: Option<Finished>,
    pub(crate) error: Option<String>,
}

pub(crate) struct Finished {
    pub(crate) summary: Summary,
    pub(crate) report: Report,
}

pub(crate) struct Execution {
    pub(crate) iteration: usize,
    pub(crate) method: String,
    /// Folders and name, joined with ` / `.
    pub(crate) name: String,
    pub(crate) exchange: Exchange,
}

impl Execution {
    pub(crate) fn failed(&self) -> bool {
        self.exchange.error.is_some() || self.exchange.failed_tests() > 0
    }
}

enum Message {
    Execution(Box<Execution>),
    Finished(Box<Finished>, RunChanges),
    Error(String),
}

/// What the scripts of a run left behind.
pub(crate) struct RunChanges {
    pub(crate) environment: Changes,
    pub(crate) collection: Changes,
    pub(crate) globals: Changes,
}

/// News from a run.
pub(crate) enum News {
    /// The result with this index has arrived.
    Execution(usize),
    Changes(Option<u64>, RunChanges),
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            scope: ItemPath::new(),
            skipped: HashSet::new(),
            iterations: 1,
            delay: 0,
            bail: false,
            data: None,
            state: State::Setup,
            only_failed: false,
            selected: None,
        }
    }
}

impl Runner {
    pub(crate) fn load_data(&mut self, path: PathBuf) -> Result<(), String> {
        let rows = fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| parse_data(&text).map_err(|error| error.to_string()))
            .map_err(|error| format!("cannot use {}: {error}", path.display()))?;
        self.iterations = rows.len().max(1);
        self.data = Some(DataFile { path, rows });
        Ok(())
    }

    /// Requests in the scope with their position in the run order.
    pub(crate) fn choices(&self, collection: &Collection) -> Vec<(usize, ItemPath)> {
        request_paths(&collection.item)
            .into_iter()
            .enumerate()
            .filter(|(_, path)| path.starts_with(&self.scope))
            .collect()
    }

    pub(crate) fn start(
        &mut self,
        collection: Collection,
        variables: Variables,
        environment: Option<u64>,
        cookies: CookieJar,
        working_dir: PathBuf,
        wake: impl Fn() + Clone + Send + 'static,
    ) {
        let requests = self
            .choices(&collection)
            .into_iter()
            .filter(|(_, path)| !self.skipped.contains(path))
            .map(|(index, _)| index)
            .collect();
        let options = RunOptions {
            cookies,
            iterations: Some(self.iterations),
            data: self
                .data
                .as_ref()
                .map(|data| data.rows.clone())
                .unwrap_or_default(),
            requests: Some(requests),
            bail: self.bail,
            delay: Duration::from_millis(self.delay),
            working_dir,
            ..RunOptions::default()
        };
        self.selected = None;
        self.state = State::Running(Running {
            started: Instant::now(),
            environment,
            results: Results::default(),
            work: Background::start(wake, async move |report| {
                perform(collection, variables, options, report).await;
            }),
        });
    }

    /// Stop a run, keeping what has arrived.
    pub(crate) fn stop(&mut self) {
        if let State::Running(running) = &mut self.state {
            let mut results = std::mem::take(&mut running.results);
            results.error = Some("The run was stopped.".into());
            self.state = State::Done(results);
        }
    }

    /// Pick up results.
    pub(crate) fn receive(&mut self) -> Vec<News> {
        let mut news = Vec::new();
        while let State::Running(running) = &mut self.state {
            let results = &mut running.results;
            match running.work.poll() {
                Poll::Nothing => break,
                Poll::Ready(Message::Execution(execution)) => {
                    results.executions.push(*execution);
                    news.push(News::Execution(results.executions.len() - 1));
                    continue;
                }
                Poll::Ready(Message::Finished(finished, changes)) => {
                    results.finished = Some(*finished);
                    news.push(News::Changes(running.environment, changes));
                }
                Poll::Ready(Message::Error(error)) => results.error = Some(error),
                Poll::Ended => {
                    let error = "the run ended unexpectedly; this is a bug in Restman";
                    results.error = Some(error.into());
                }
            }
            let results = std::mem::take(results);
            self.state = State::Done(results);
        }
        news
    }

    pub(crate) fn results(&self) -> Option<&Results> {
        match &self.state {
            State::Setup => None,
            State::Running(running) => Some(&running.results),
            State::Done(results) => Some(results),
        }
    }

    pub(crate) fn selected(&self) -> Option<&Execution> {
        self.results()?.executions.get(self.selected?)
    }
}

async fn perform(
    collection: Collection,
    mut variables: Variables,
    options: RunOptions,
    send: Box<dyn Fn(Message)>,
) {
    let before = variables.clone();
    let mut report = Report::new(collection.name());
    let current: RefCell<Option<Execution>> = RefCell::new(None);
    let mut iteration = 0;
    let mut kept = 0;
    let outcome = run(&collection, &mut variables, &options, |event| {
        report.event(&event);
        let mut current = current.borrow_mut();
        match &event {
            Event::IterationStarted { number, .. } => iteration = *number,
            Event::RequestStarted { step } => {
                let mut name = step.folders.clone();
                name.push(step.name());
                *current = Some(Execution {
                    iteration,
                    method: step.item.request.method().to_owned(),
                    name: name.join(" / "),
                    exchange: Exchange::default(),
                });
            }
            Event::RequestFinished => {
                if let Some(mut execution) = current.take() {
                    if !execution.failed() && !fits(&mut kept, &execution.exchange) {
                        execution.exchange.drop_body();
                    }
                    send(Message::Execution(Box::new(execution)));
                }
            }
            event => {
                if let Some(execution) = &mut *current {
                    execution.exchange.event(event);
                }
            }
        }
    })
    .await;
    send(match outcome {
        Ok(summary) => Message::Finished(
            Box::new(Finished { summary, report }),
            RunChanges {
                environment: changes(&before.environment, &variables.environment),
                collection: changes(&before.collection, &variables.collection),
                globals: changes(&before.globals, &variables.globals),
            },
        ),
        Err(error) => Message::Error(error.to_string()),
    });
}

fn fits(kept: &mut usize, exchange: &Exchange) -> bool {
    let size = exchange
        .response
        .as_ref()
        .map_or(0, |response| response.body.len());
    if *kept + size > BODY_BUDGET {
        return false;
    }
    *kept += size;
    true
}

/// The folder where files named by a collection are looked up.
pub(crate) fn working_dir(collection: Option<&Path>) -> PathBuf {
    match collection.and_then(Path::parent) {
        Some(directory) if !directory.as_os_str().is_empty() => directory.to_path_buf(),
        _ => PathBuf::from("."),
    }
}
