//! What the app and the command tell each other: one JSON object per line.
use super::{
    config::Settings,
    report::{Progress, Report},
};
use restman_collection::{Collection, Environment};
use restman_engine::Stop;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Write},
    thread,
};

/// The only thing the app says after the job. Closing the pipe, as happens when
/// the app is gone, means the same.
pub(crate) const STOP: &str = "stop";

/// The first line from the app. It is not on the command line, where other
/// programs could read it, and not in a file, as it may hold passwords.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Job {
    pub(crate) settings: Settings,
    /// As it is in the app, which may differ from the file.
    pub(crate) collection: Collection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) environment: Option<Environment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) globals: Option<Environment>,
}

/// Lines from the command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub(crate) enum Message {
    /// With what is known before the first request.
    Started {
        report: Box<Report>,
    },
    Progress(Box<Progress>),
    /// The report is written.
    Finished {
        passed: bool,
        stopped: bool,
    },
    /// The test did not take place.
    Error {
        message: String,
    },
}

pub(crate) fn send(message: &Message) {
    if let Ok(line) = serde_json::to_string(message) {
        let mut out = io::stdout().lock();
        // Nobody may be listening any more.
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }
}

/// Wait for the job, and from then on for the end.
pub(crate) fn receive(stop: &Stop) -> Result<Job, String> {
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|error| format!("cannot read the job: {error}"))?;
    let job =
        serde_json::from_str(&line).map_err(|error| format!("cannot read the job: {error}"))?;
    let stop = stop.clone();
    thread::spawn(move || {
        let lines = io::stdin().lock().lines();
        let _ = lines.map_while(Result::ok).find(|line| line == STOP);
        stop.set();
    });
    Ok(job)
}
