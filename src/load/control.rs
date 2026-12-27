//! What the app and the command tell each other: one JSON object per line.
use super::{
    config::Settings,
    report::{Progress, Report},
};
use crate::settings::Settings as Preferences;
use restman_collection::{Collection, Environment};
use restman_engine::{CookieJar, Stop, Tokens};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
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
    /// How the app connects, unless the settings say otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) preferences: Option<Preferences>,
    /// Where files named by requests are, unless the settings say otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) working_dir: Option<PathBuf>,
    #[serde(default)]
    pub(crate) cookies: CookieJar,
    #[serde(default)]
    pub(crate) tokens: Tokens,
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
    /// The report is complete, and saved if that was asked for.
    Finished {
        report: Box<Report>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::report::Request;

    #[test]
    fn a_report_survives_the_way_to_the_app() {
        let total = Request {
            count: 3,
            statuses: [(200, 2), (503, 1)].into(),
            percentiles: [("p95".to_owned(), 1.5)].into(),
            distribution: vec![(1.0, 2), (2.0, 1)],
            ..Request::default()
        };
        let message = Message::Finished {
            report: Box::new(Report {
                total,
                ..Report::default()
            }),
        };
        let line = serde_json::to_string(&message).unwrap();
        assert!(line.contains(r#"{"200":2,"503":1}"#), "{line}");
        assert_eq!(serde_json::from_str::<Message>(&line).unwrap(), message);
    }
}
