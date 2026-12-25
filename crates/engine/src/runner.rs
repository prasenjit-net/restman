use crate::{
    Client, ClientOptions, PrepareError, PreparedRequest, Response, SendError, Step, UnknownFolder,
    Variables, plan, prepare,
};
use restman_collection::Collection;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct RunOptions {
    pub client: ClientOptions,
    pub iterations: usize,
    /// Names or ids of folders and requests to run; empty runs everything.
    pub folders: Vec<String>,
    /// Stop at the first failure.
    pub bail: bool,
    /// Pause between requests.
    pub delay: Duration,
    /// Where relative file paths in request bodies start.
    pub working_dir: PathBuf,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            client: ClientOptions::default(),
            iterations: 1,
            folders: Vec::new(),
            bail: false,
            delay: Duration::ZERO,
            working_dir: PathBuf::from("."),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error(transparent)]
    Prepare(#[from] PrepareError),
    #[error(transparent)]
    Send(#[from] SendError),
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
    Received {
        response: &'a Response,
    },
    Failed {
        failure: &'a Failure,
    },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Summary {
    pub iterations: usize,
    pub requests: usize,
    pub failed: usize,
    pub duration: Duration,
    /// Body bytes received, as transferred.
    pub received: usize,
    /// Sum over successful requests.
    pub response_time: Duration,
}

/// Run a collection, reporting each event as it happens. A failed request is
/// reported and counted; it only ends the run with `bail`.
pub async fn run(
    collection: &Collection,
    variables: &mut Variables,
    options: &RunOptions,
    mut report: impl FnMut(Event),
) -> Result<Summary, UnknownFolder> {
    let steps = plan(collection, &options.folders)?;
    let started = Instant::now();
    let mut client = Client::new(options.client.clone());
    let mut summary = Summary::default();
    'run: for number in 1..=options.iterations {
        summary.iterations = number;
        report(Event::IterationStarted {
            number,
            of: options.iterations,
        });
        for step in &steps {
            if summary.requests > 0 && !options.delay.is_zero() {
                tokio::time::sleep(options.delay).await;
            }
            summary.requests += 1;
            report(Event::RequestStarted { step });
            let outcome = async {
                let request = prepare(step, variables, &options.working_dir)?;
                report(Event::Sending { request: &request });
                Ok::<_, Failure>(client.send(&request, &step.behavior).await?)
            }
            .await;
            match outcome {
                Ok(response) => {
                    summary.received += response.transferred;
                    summary.response_time += response.timings.total;
                    report(Event::Received {
                        response: &response,
                    });
                }
                Err(failure) => {
                    summary.failed += 1;
                    report(Event::Failed { failure: &failure });
                    if options.bail {
                        break 'run;
                    }
                }
            }
        }
    }
    summary.duration = started.elapsed();
    Ok(summary)
}
