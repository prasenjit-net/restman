//! The result of a load test, written by the command and shown by the app.
use super::{
    console::{count, grouped, time},
    values::duration_text,
};
use restman_engine::{LoadProgress, LoadResult, Point, ReasonKind, RequestStats};
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, time::Duration};

/// Raised when older versions of Restman can no longer read the report.
pub(crate) const VERSION: u32 = 1;

/// Times are in milliseconds unless a name says otherwise.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub(crate) version: u32,
    /// The version of Restman that made it.
    pub(crate) restman: String,
    pub(crate) name: String,
    pub(crate) started: jiff::Timestamp,
    /// Where requests go, as far as that is known without running scripts.
    pub(crate) hosts: Vec<String>,
    pub(crate) users: usize,
    /// None if only a number of iterations ends the test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) planned_seconds: Option<f64>,
    pub(crate) seconds: f64,
    /// By their names on the command line, without secrets.
    pub(crate) settings: Map<String, Value>,
    pub(crate) passed: bool,
    /// Ended early by the user.
    pub(crate) stopped: bool,
    /// The limit that ended it early.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) aborted: Option<String>,
    pub(crate) iterations: u64,
    /// With a fixed rate only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pace: Option<Pace>,
    #[serde(default)]
    pub(crate) limits: Vec<Limited>,
    #[serde(default)]
    pub(crate) warnings: Vec<String>,
    pub(crate) total: Request,
    pub(crate) requests: Vec<Request>,
    /// Sent by scripts, and in no other number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) by_scripts: Option<Request>,
    pub(crate) timeline: Vec<Moment>,
}

/// Whether iterations started when they were due.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pace {
    pub(crate) planned: u64,
    pub(crate) started: u64,
    /// Part of `started`, but noticeably after their time.
    pub(crate) late: u64,
    /// How long after their time they started, on average and at most.
    pub(crate) average: f64,
    pub(crate) max: f64,
}

/// A limit and what came of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Limited {
    pub(crate) limit: String,
    pub(crate) measured: String,
    pub(crate) broken: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    /// Folders and name, joined with ` / `.
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) method: String,
    pub(crate) count: u64,
    pub(crate) failed: u64,
    /// Part of `failed`.
    pub(crate) no_response: u64,
    /// Still under way when the test was over; not part of `count`.
    #[serde(default)]
    pub(crate) unfinished: u64,
    pub(crate) per_second: f64,
    /// Bytes.
    pub(crate) received: u64,
    #[serde(deserialize_with = "by_number")]
    pub(crate) statuses: BTreeMap<u16, u64>,
    pub(crate) average: f64,
    pub(crate) max: f64,
    /// By names such as `p95`.
    pub(crate) percentiles: BTreeMap<String, f64>,
    /// Connections opened, and how long that took on average.
    #[serde(default)]
    pub(crate) connections: u64,
    #[serde(default)]
    pub(crate) connecting: f64,
    /// How long its scripts took on average.
    #[serde(default)]
    pub(crate) scripts: f64,
    #[serde(default)]
    pub(crate) script_errors: u64,
    /// Up to which time, and how many since the one before.
    #[serde(default)]
    pub(crate) distribution: Vec<(f64, u64)>,
    #[serde(default)]
    pub(crate) tests: Vec<Test>,
    #[serde(default)]
    pub(crate) reasons: Vec<Reason>,
    #[serde(default)]
    pub(crate) failures: Vec<Failure>,
}

/// The names in a JSON object are texts. Where a report is part of a message,
/// they are not taken for numbers by themselves.
fn by_number<'de, D: Deserializer<'de>>(input: D) -> Result<BTreeMap<u16, u64>, D::Error> {
    let counts = BTreeMap::<String, u64>::deserialize(input)?;
    let counts = counts.into_iter().map(|(status, count)| {
        let status = status.parse().map_err(D::Error::custom)?;
        Ok((status, count))
    });
    counts.collect()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Test {
    pub(crate) name: String,
    pub(crate) passed: u64,
    pub(crate) failed: u64,
    #[serde(default)]
    pub(crate) skipped: u64,
}

/// Why requests failed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reason {
    pub(crate) kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) test: Option<String>,
    pub(crate) message: String,
    pub(crate) count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    NoResponse,
    Test,
    Script,
}

/// An example of a failed request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Failure {
    /// Since the test began.
    pub(crate) at_seconds: f64,
    pub(crate) iteration: usize,
    pub(crate) method: String,
    /// Without its query.
    pub(crate) url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) time: Option<f64>,
    pub(crate) reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) body: Option<String>,
}

/// Part of the timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Moment {
    /// When it ended.
    pub(crate) seconds: f64,
    /// How long it was.
    pub(crate) length: f64,
    pub(crate) users: usize,
    pub(crate) count: u64,
    pub(crate) failed: u64,
    pub(crate) p50: f64,
    pub(crate) p95: f64,
}

/// What a running test sends every second.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Progress {
    pub(crate) seconds: f64,
    pub(crate) users: usize,
    pub(crate) moment: Moment,
    pub(crate) total: Request,
    pub(crate) requests: Vec<Request>,
    pub(crate) by_scripts: Request,
}

fn millis(duration: Duration) -> f64 {
    // Microseconds are as exact as it gets.
    (duration.as_secs_f64() * 1e6).round() / 1e3
}

fn seconds(duration: Duration) -> f64 {
    millis(duration) / 1e3
}

impl Request {
    pub(crate) fn answered(&self) -> u64 {
        self.count - self.no_response.min(self.count)
    }

    pub(crate) fn percentile(&self, percent: f64) -> f64 {
        let time = self.percentiles.get(&percentile_name(percent));
        time.copied().unwrap_or_default()
    }

    /// Percent of all requests.
    pub(crate) fn failure_rate(&self) -> f64 {
        self.failed as f64 * 100.0 / self.count.max(1) as f64
    }

    /// `p50 91, p99 300 ms`, or with both units where they differ.
    pub(crate) fn spread(&self) -> String {
        let median = time(self.percentile(50.0));
        let slow = time(self.percentile(99.0));
        let median = match (median.split_once(' '), slow.split_once(' ')) {
            (Some((number, unit)), Some((_, other))) if unit == other => number,
            _ => median.as_str(),
        };
        format!("p50 {median}, p99 {slow}")
    }

    fn update(&mut self, stats: &RequestStats, elapsed: Duration) {
        let percents = self.percentiles.keys().filter_map(|name| {
            let percent = name.strip_prefix('p')?.parse().ok()?;
            Some((name.clone(), millis(stats.times.percentile(percent))))
        });
        let sent = stats.count.max(1) as f64;
        *self = Self {
            name: std::mem::take(&mut self.name),
            method: std::mem::take(&mut self.method),
            percentiles: percents.collect(),
            count: stats.count,
            failed: stats.failed,
            no_response: stats.no_response,
            unfinished: stats.unfinished,
            per_second: (stats.count as f64 / elapsed.as_secs_f64().max(0.001) * 100.0).round()
                / 100.0,
            received: stats.received,
            statuses: stats.statuses.clone(),
            average: millis(stats.times.average()),
            max: millis(stats.times.max()),
            connections: stats.connecting.count(),
            connecting: millis(stats.connecting.average()),
            scripts: millis(stats.scripts.div_f64(sent)),
            script_errors: stats.script_errors,
            distribution: stats
                .times
                .distribution()
                .into_iter()
                .map(|(end, count)| (millis(end), count))
                .collect(),
            tests: stats
                .tests
                .iter()
                .map(|test| Test {
                    name: test.name.clone(),
                    passed: test.passed,
                    failed: test.failed,
                    skipped: test.skipped,
                })
                .collect(),
            reasons: stats
                .reasons
                .iter()
                .map(|reason| Reason {
                    kind: match reason.kind {
                        ReasonKind::NoResponse => Kind::NoResponse,
                        ReasonKind::Test => Kind::Test,
                        ReasonKind::Script => Kind::Script,
                    },
                    test: reason.test.clone(),
                    message: reason.message.clone(),
                    count: reason.count,
                })
                .collect(),
            failures: stats
                .failures
                .iter()
                .map(|failure| Failure {
                    at_seconds: seconds(failure.at),
                    iteration: failure.iteration,
                    method: failure.method.clone(),
                    url: failure.url.clone(),
                    status: failure.status,
                    time: failure.time.map(millis),
                    reasons: failure.reasons.clone(),
                    body: failure.body.clone(),
                })
                .collect(),
        };
        self.reasons
            .sort_by_key(|reason| std::cmp::Reverse(reason.count));
    }
}

impl Moment {
    /// Requests per second.
    pub(crate) fn rate(&self) -> f64 {
        self.count as f64 / self.length.max(0.001)
    }
}

impl Reason {
    /// With the name of the test.
    pub(crate) fn text(&self) -> String {
        match &self.test {
            Some(test) => format!("{test}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

impl From<&Point> for Moment {
    fn from(point: &Point) -> Self {
        Self {
            seconds: seconds(point.at),
            length: seconds(point.length),
            users: point.users,
            count: point.count,
            failed: point.failed,
            p50: millis(point.median),
            p95: millis(point.p95),
        }
    }
}

/// `p95`, `p99.9`
pub(crate) fn percentile_name(percent: f64) -> String {
    format!("p{percent}")
}

impl Report {
    /// Every request will have these percentiles.
    pub(crate) fn measure(&mut self, percentiles: impl Iterator<Item = f64>) {
        // The app shows these.
        let percentiles = percentiles.chain([50.0, 90.0, 95.0, 99.0]);
        let names: BTreeMap<_, _> = percentiles
            .map(|percent| (percentile_name(percent), 0.0))
            .collect();
        for request in self.requests.iter_mut().chain([&mut self.total]) {
            request.percentiles.clone_from(&names);
        }
    }

    /// How many users for how long: "50 users for 5m".
    pub(crate) fn outline(&self) -> String {
        let users = count(self.users as u64, "user");
        let mut text = self.rate().unwrap_or_else(|| users.clone());
        let set = |name: &str| self.settings.get(name).and_then(Value::as_u64);
        let ramps = ["ramp-up", "ramp-down", "stage"];
        if ramps.iter().any(|name| self.settings.contains_key(*name)) {
            text = format!("up to {text}");
        }
        if let Some(seconds) = self.planned_seconds {
            let time = duration_text(Duration::from_secs_f64(seconds));
            text.push_str(&format!(" for {time}"));
        }
        if let Some(iterations) = set("iteration-count") {
            text.push_str(&format!(", {}", count(iterations, "iteration")));
        }
        if let Some(iterations) = set("iterations-per-user") {
            text.push_str(&format!(", {} each", count(iterations, "iteration")));
        }
        if self.rate().is_some() {
            text.push_str(&format!(", at most {users}"));
        }
        text
    }

    /// `200 iterations/s`, if the rate was fixed.
    pub(crate) fn rate(&self) -> Option<String> {
        let rate = match self.settings.get("rate")? {
            Value::String(rate) => rate.clone(),
            rate => rate.to_string(),
        };
        let (number, unit) = rate.split_once('/').unwrap_or((&rate, "s"));
        Some(format!("{} iterations/{unit}", number.trim()))
    }

    /// The outcome in a sentence.
    pub(crate) fn verdict(&self) -> String {
        let end = match (&self.aborted, self.stopped) {
            (Some(_), _) => ", ended early",
            (None, true) => ", stopped early",
            (None, false) => "",
        };
        let broken = self.limits.iter().filter(|limit| limit.broken).count();
        if self.passed {
            format!("Passed{end}")
        } else if broken > 0 {
            format!("Failed{end}: {} broken", count(broken as u64, "limit"))
        } else if self.total.count == 0 {
            format!("Failed{end}: no request was completed")
        } else {
            let (failed, all) = (self.total.failed, self.total.count);
            format!(
                "Failed{end}: {} of {} failed",
                grouped(failed),
                count(all, "request")
            )
        }
    }

    /// The outcome and its reason, for people who look at the whole report.
    pub(crate) fn explanation(&self) -> String {
        let total = &self.total;
        let all = count(total.count, "request");
        let failed = match total.failed {
            0 => format!("No request failed out of {}.", grouped(total.count)),
            1 => format!("1 of {all} failed."),
            failed => format!("{} of {all} failed.", grouped(failed)),
        };
        if let Some(limit) = &self.aborted {
            return format!(
                "The test ended early, because {limit} was true for too long. {failed}"
            );
        }
        let broken = self.limits.iter().filter(|limit| limit.broken).count();
        match (self.limits.len(), broken) {
            (0, _) if total.count == 0 => "No request was completed.".into(),
            (0, _) => failed,
            (1, 0) => format!("The limit was kept. {failed}"),
            (2, 0) => format!("Both limits were kept. {failed}"),
            (all, 0) => format!("All {all} limits were kept. {failed}"),
            (1, _) => format!("The limit was broken. {failed}"),
            (all, 1) => format!("1 of {all} limits was broken. {failed}"),
            (all, broken) => format!("{broken} of {all} limits were broken. {failed}"),
        }
    }

    /// Whether it did not take as long as planned.
    pub(crate) fn is_cut(&self) -> bool {
        self.stopped || self.aborted.is_some()
    }

    /// The settings to show, without those that say where results go.
    pub(crate) fn shown_settings(&self) -> impl Iterator<Item = (&String, &Value)> {
        let settings = self.settings.iter();
        settings.filter(|(name, _)| !["report", "html", "progress"].contains(&name.as_str()))
    }

    /// Follow a running test, in the app.
    pub(crate) fn go_on(&mut self, progress: Progress) {
        self.seconds = progress.seconds;
        self.total = progress.total;
        self.requests = progress.requests;
        self.by_scripts = Some(progress.by_scripts).filter(|sent| sent.count > 0);
        // After an hour, a moment is longer than a second. It is sent again
        // and again while it grows.
        let moment = progress.moment;
        let start = moment.seconds - moment.length;
        let before = |last: &Moment| last.seconds <= start + 0.001;
        while self.timeline.last().is_some_and(|last| !before(last)) {
            self.timeline.pop();
        }
        self.timeline.push(moment);
    }

    /// Where the test is now, without what is only needed at the end.
    pub(crate) fn progress(&mut self, progress: &LoadProgress) -> Progress {
        let elapsed = progress.elapsed;
        self.seconds = seconds(elapsed);
        self.total.update(progress.total, elapsed);
        self.total.forget_details();
        for (request, stats) in self.requests.iter_mut().zip(progress.requests) {
            request.update(stats, elapsed);
        }
        let mut by_scripts = Request::scripts(&self.total);
        by_scripts.update(progress.by_scripts, elapsed);
        let light = |request: &Request| Request {
            failures: Vec::new(),
            ..request.clone()
        };
        Progress {
            seconds: self.seconds,
            users: progress.users,
            moment: progress.point.into(),
            total: light(&self.total),
            requests: self.requests.iter().map(light).collect(),
            by_scripts: light(&by_scripts),
        }
    }

    pub(crate) fn finish(&mut self, result: &LoadResult) {
        let elapsed = result.duration;
        self.seconds = seconds(elapsed);
        self.stopped = result.stopped;
        self.iterations = result.iterations;
        self.pace = result.pace.as_ref().map(|pace| Pace {
            planned: pace.planned,
            started: pace.started,
            late: pace.late,
            average: millis(pace.delays.average()),
            max: millis(pace.delays.max()),
        });
        self.total.update(&result.total, elapsed);
        self.total.forget_details();
        for (request, stats) in self.requests.iter_mut().zip(&result.requests) {
            request.update(stats, elapsed);
        }
        if result.by_scripts.count > 0 {
            let mut by_scripts = Request::scripts(&self.total);
            by_scripts.update(&result.by_scripts, elapsed);
            self.by_scripts = Some(by_scripts);
        }
        self.timeline = result.timeline.iter().map(Moment::from).collect();
    }
}

impl Request {
    /// Tests and failures say little without their request.
    fn forget_details(&mut self) {
        self.tests.clear();
        self.reasons.clear();
        self.failures.clear();
    }

    fn scripts(total: &Self) -> Self {
        Self {
            name: "Sent by scripts".into(),
            percentiles: total.percentiles.clone(),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_not_repeated() {
        let mut request = Request {
            percentiles: [("p50".to_owned(), 91.0), ("p99".to_owned(), 300.0)].into(),
            ..Request::default()
        };
        assert_eq!(request.spread(), "p50 91, p99 300 ms");
        request.percentiles.insert("p99".into(), 1300.0);
        assert_eq!(request.spread(), "p50 91 ms, p99 1.3 s");
    }

    #[test]
    fn the_verdict_gives_the_reason() {
        let mut report = Report {
            total: Request {
                count: 1200,
                ..Request::default()
            },
            ..Report::default()
        };
        assert_eq!(report.explanation(), "No request failed out of 1,200.");
        report.total.failed = 3;
        assert_eq!(report.explanation(), "3 of 1,200 requests failed.");
        let limit = |broken| Limited {
            broken,
            ..Limited::default()
        };
        report.limits = vec![limit(true), limit(false)];
        let expected = "1 of 2 limits was broken. 3 of 1,200 requests failed.";
        assert_eq!(report.explanation(), expected);
    }

    #[test]
    fn a_growing_moment_replaces_itself() {
        let mut report = Report::default();
        for (seconds, length) in [(1.0, 1.0), (2.0, 1.0), (3.0, 1.0), (4.0, 2.0), (5.0, 1.0)] {
            report.go_on(Progress {
                moment: Moment {
                    seconds,
                    length,
                    ..Moment::default()
                },
                ..Progress::default()
            });
        }
        let ends: Vec<_> = report
            .timeline
            .iter()
            .map(|moment| moment.seconds)
            .collect();
        assert_eq!(ends, [1.0, 2.0, 4.0, 5.0]);
    }
}
