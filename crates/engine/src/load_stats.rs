//! What a load test counts and measures. Everything here has a fixed size,
//! however long the test takes.
use crate::{Event, Failure, Response, SendError, Step};
use hdrhistogram::Histogram;
use std::{
    collections::BTreeMap,
    io, ptr,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// Longer response times count as this long, except for the maximum.
const LONGEST: Duration = Duration::from_secs(3600);
/// Kept for each request; later ones are only counted.
const FAILURES: usize = 20;
const TESTS: usize = 100;
const REASONS: usize = 50;
const BODY_LIMIT: usize = 64 << 10;

/// How long something took, over and over.
#[derive(Clone, Debug, Default)]
pub struct Times {
    count: u64,
    sum: Duration,
    max: Duration,
    /// In microseconds, within 1% of the true value. Created when needed.
    histogram: Option<Box<Histogram<u32>>>,
}

impl Times {
    pub fn record(&mut self, time: Duration) {
        self.count += 1;
        self.sum += time;
        self.max = self.max.max(time);
        let micros = time.min(LONGEST).as_micros() as u64;
        self.histogram().saturating_record(micros.max(1));
    }

    fn histogram(&mut self) -> &mut Histogram<u32> {
        self.histogram.get_or_insert_with(|| {
            let longest = LONGEST.as_micros() as u64;
            Box::new(Histogram::new_with_bounds(1, longest, 2).expect("the bounds are valid"))
        })
    }

    pub fn merge(&mut self, other: &Self) {
        self.count += other.count;
        self.sum += other.sum;
        self.max = self.max.max(other.max);
        if let Some(other) = &other.histogram {
            let same = self.histogram().add(&**other);
            same.expect("all histograms have the same bounds");
        }
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn average(&self) -> Duration {
        if self.count == 0 {
            return Duration::ZERO;
        }
        self.sum.div_f64(self.count as f64)
    }

    pub fn max(&self) -> Duration {
        self.max
    }

    /// The time that `percent` of the measurements did not exceed.
    pub fn percentile(&self, percent: f64) -> Duration {
        let Some(histogram) = &self.histogram else {
            return Duration::ZERO;
        };
        // The histogram rounds up, but nothing took longer than the maximum.
        Duration::from_micros(histogram.value_at_percentile(percent)).min(self.max)
    }

    /// How many fell into each of a number of ranges between the shortest and
    /// the longest, with the end of each range. Each is 5% wider than the one
    /// before, which makes 48 for every factor of ten.
    pub fn distribution(&self) -> Vec<(Duration, u64)> {
        let Some(histogram) = &self.histogram else {
            return Vec::new();
        };
        const STEPS: f64 = 48.0;
        let step = |micros: u64| ((micros.max(1) as f64).log10() * STEPS).floor() as i32;
        let end = |step: i32| 10_f64.powf(f64::from(step + 1) / STEPS);
        let mut ranges = Vec::new();
        let (first, last) = (step(histogram.min()), step(histogram.max()));
        ranges.extend((first..=last).map(|step| (Duration::from_secs_f64(end(step) / 1e6), 0)));
        for value in histogram.iter_recorded() {
            let index = step(value.value_iterated_to()).clamp(first, last) - first;
            ranges[index as usize].1 += value.count_since_last_iteration();
        }
        ranges
    }
}

/// How often a test passed and failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestStats {
    pub name: String,
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasonKind {
    /// There was no response.
    NoResponse,
    /// A `pm.test` failed.
    Test,
    /// The script itself failed.
    Script,
}

/// Why requests failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    pub kind: ReasonKind,
    /// The test, if it was one.
    pub test: Option<String>,
    /// As it was the first time; tests can fail with changing values.
    pub message: String,
    pub count: u64,
}

impl Reason {
    fn is_same(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.test == other.test
            && (self.kind == ReasonKind::Test || self.message == other.message)
    }
}

/// One failed request, as an example.
#[derive(Clone, Debug)]
pub struct FailedRequest {
    /// Since the test began.
    pub at: Duration,
    pub iteration: usize,
    pub method: String,
    /// Without credentials and query, which may hold secrets.
    pub url: String,
    pub status: Option<u16>,
    pub time: Option<Duration>,
    pub reasons: Vec<String>,
    /// The beginning of the response, if asked for.
    pub body: Option<String>,
}

/// Everything known about one request of the collection.
#[derive(Clone, Debug, Default)]
pub struct RequestStats {
    pub count: u64,
    /// Without a response, or with a failure in a post-response script.
    pub failed: u64,
    pub no_response: u64,
    /// Under way when the test ended; not part of `count`.
    pub unfinished: u64,
    /// Body bytes, as transferred.
    pub received: u64,
    pub statuses: BTreeMap<u16, u64>,
    /// From sending to the last byte, for requests with a response.
    pub times: Times,
    /// Opening connections, for requests that needed a new one.
    pub connecting: Times,
    /// Running scripts, over all requests.
    pub scripts: Duration,
    /// Errors in pre-request scripts, which do not fail the request.
    pub script_errors: u64,
    pub tests: Vec<TestStats>,
    pub reasons: Vec<Reason>,
    pub failures: Vec<FailedRequest>,
}

impl RequestStats {
    pub fn merge(&mut self, other: &Self) {
        self.count += other.count;
        self.failed += other.failed;
        self.no_response += other.no_response;
        self.unfinished += other.unfinished;
        self.received += other.received;
        for (&status, count) in &other.statuses {
            *self.statuses.entry(status).or_default() += count;
        }
        self.times.merge(&other.times);
        self.connecting.merge(&other.connecting);
        self.scripts += other.scripts;
        self.script_errors += other.script_errors;
        for test in &other.tests {
            self.count_test(test);
        }
        for reason in &other.reasons {
            self.count_reason(reason);
        }
        let room = FAILURES.saturating_sub(self.failures.len());
        self.failures
            .extend(other.failures.iter().take(room).cloned());
    }

    fn count_test(&mut self, test: &TestStats) {
        let known = self.tests.iter().position(|known| known.name == test.name);
        let index = known.unwrap_or_else(|| {
            let full = self.tests.len() >= TESTS;
            let name = if full { "Other tests" } else { &test.name };
            if self.tests.last().is_none_or(|last| last.name != name) {
                self.tests.push(TestStats {
                    name: name.into(),
                    ..TestStats::default()
                });
            }
            self.tests.len() - 1
        });
        let known = &mut self.tests[index];
        known.passed += test.passed;
        known.failed += test.failed;
        known.skipped += test.skipped;
    }

    fn count_reason(&mut self, reason: &Reason) {
        if let Some(known) = self.reasons.iter_mut().find(|known| known.is_same(reason)) {
            known.count += reason.count;
        } else if self.reasons.len() < REASONS {
            self.reasons.push(reason.clone());
        } else if let Some(last) = self.reasons.last_mut() {
            if last.message != "Other reasons" {
                last.message = "Other reasons".into();
                last.test = None;
            }
            last.count += reason.count;
        }
    }
}

/// What one thread has recorded since it was last collected.
#[derive(Default)]
pub(crate) struct Stats {
    /// In the order of the steps, then one for requests sent by scripts.
    pub(crate) requests: Vec<RequestStats>,
    pub(crate) iterations: u64,
    /// Time users waited because scripts of others were running.
    pub(crate) waited: Duration,
    /// How long after their time iterations started, if they have one.
    pub(crate) delays: Times,
    pub(crate) late: u64,
    /// A limit of this computer was reached.
    pub(crate) limit: Option<&'static str>,
}

/// Shared between a script thread and the collector. Held only for moments.
#[derive(Default)]
pub(crate) struct Shared(Mutex<Stats>);

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Stats> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Stats {
    pub(crate) fn request(&mut self, index: usize) -> &mut RequestStats {
        if self.requests.len() <= index {
            self.requests.resize_with(index + 1, Default::default);
        }
        &mut self.requests[index]
    }
}

/// Follows one user's events and records each request when it is done.
pub(crate) struct Tracker<'a> {
    pub(crate) steps: &'a [Step<'a>],
    pub(crate) stats: &'a Shared,
    pub(crate) started: Instant,
    pub(crate) keep_bodies: bool,
    iteration: usize,
    current: Option<Current>,
}

#[derive(Default)]
struct Current {
    index: usize,
    sent: bool,
    skipped: bool,
    method: String,
    url: Option<url::Url>,
    /// From an exchange before the final one.
    earlier: Duration,
    status: Option<u16>,
    time: Option<Duration>,
    connecting: Option<Duration>,
    received: u64,
    body: Option<String>,
    script_errors: u64,
    tests: Vec<TestStats>,
    reasons: Vec<Reason>,
    limit: Option<&'static str>,
}

impl<'a> Tracker<'a> {
    pub(crate) fn new(
        steps: &'a [Step<'a>],
        stats: &'a Shared,
        started: Instant,
        keep_bodies: bool,
    ) -> Self {
        Self {
            steps,
            stats,
            started,
            keep_bodies,
            iteration: 0,
            current: None,
        }
    }

    pub(crate) fn event(&mut self, event: &Event) {
        match event {
            Event::IterationStarted { number, .. } => self.iteration = *number,
            Event::RequestStarted { step } => {
                let index = self.steps.iter().position(|known| ptr::eq(known, *step));
                self.current = Some(Current {
                    index: index.unwrap_or_default(),
                    ..Current::default()
                });
            }
            Event::ScriptRequest { outcome, .. } => self.script_request(*outcome),
            Event::RequestFinished { scripts } => self.finish(*scripts),
            event => {
                if let Some(current) = &mut self.current {
                    current.event(event, self.keep_bodies);
                }
            }
        }
    }

    fn script_request(&mut self, outcome: Result<&Response, &SendError>) {
        let mut stats = self.stats.lock();
        let request = stats.request(self.steps.len());
        request.count += 1;
        match outcome {
            Ok(response) => {
                request.received += response.transferred as u64;
                *request.statuses.entry(response.status).or_default() += 1;
                request.times.record(response.timings.http);
                if let Some(time) = connecting(response) {
                    request.connecting.record(time);
                }
            }
            Err(error) => {
                request.failed += 1;
                request.no_response += 1;
                request.count_reason(&Reason {
                    kind: ReasonKind::NoResponse,
                    test: None,
                    message: error.to_string(),
                    count: 1,
                });
            }
        }
    }

    fn finish(&mut self, scripts: Duration) {
        let Some(current) = self.current.take().filter(|current| !current.skipped) else {
            return;
        };
        let mut stats = self.stats.lock();
        if current.limit.is_some() {
            stats.limit = current.limit;
        }
        let request = stats.request(current.index);
        request.count += 1;
        request.received += current.received;
        request.scripts += scripts;
        request.script_errors += current.script_errors;
        match (current.status, current.time) {
            (Some(status), Some(time)) => {
                *request.statuses.entry(status).or_default() += 1;
                request.times.record(time);
            }
            _ => request.no_response += 1,
        }
        if let Some(time) = current.connecting {
            request.connecting.record(time);
        }
        for test in &current.tests {
            request.count_test(test);
        }
        if current.reasons.is_empty() {
            return;
        }
        request.failed += 1;
        for reason in &current.reasons {
            request.count_reason(reason);
        }
        if request.failures.len() < FAILURES {
            request.failures.push(FailedRequest {
                at: self.started.elapsed(),
                iteration: self.iteration,
                method: current.method,
                url: current.url.map(shown).unwrap_or_default(),
                status: current.status,
                time: current.time,
                reasons: current
                    .reasons
                    .into_iter()
                    .map(|reason| match reason.test {
                        Some(test) => format!("{test}: {}", reason.message),
                        None => reason.message,
                    })
                    .collect(),
                body: current.body,
            });
        }
    }
}

impl Drop for Tracker<'_> {
    fn drop(&mut self) {
        if let Some(current) = self.current.take().filter(|current| current.sent) {
            self.stats.lock().request(current.index).unfinished += 1;
        }
    }
}

impl Current {
    fn event(&mut self, event: &Event, keep_body: bool) {
        match event {
            Event::Sending { request } => {
                self.sent = true;
                self.method.clone_from(&request.method);
                self.url = Some(request.url.clone());
            }
            Event::Answering { challenge, .. } => {
                self.earlier += challenge.timings.http;
                self.received += challenge.transferred as u64;
                self.connecting = connecting(challenge);
            }
            Event::Received { response } => {
                self.status = Some(response.status);
                self.time = Some(self.earlier + response.timings.http);
                self.connecting = connecting(response).or(self.connecting);
                self.received += response.transferred as u64;
                self.body = keep_body.then(|| {
                    let end = response.body.len().min(BODY_LIMIT);
                    String::from_utf8_lossy(&response.body[..end]).into_owned()
                });
            }
            Event::Failed { failure } => {
                self.limit = local_limit(failure);
                self.reasons.push(Reason {
                    kind: ReasonKind::NoResponse,
                    test: None,
                    message: failure.to_string(),
                    count: 1,
                });
            }
            Event::Skipped => self.skipped = true,
            Event::Test { assertion } => {
                let failed = assertion.failure.is_some();
                self.tests.push(TestStats {
                    name: assertion.name.clone(),
                    passed: u64::from(!failed && !assertion.skipped),
                    failed: u64::from(failed),
                    skipped: u64::from(assertion.skipped),
                });
                if let Some(failure) = &assertion.failure {
                    self.blame(ReasonKind::Test, Some(&assertion.name), &failure.message);
                }
            }
            Event::ScriptFailed { listen, failure } => {
                if *listen == "test" {
                    self.blame(ReasonKind::Script, None, &failure.to_string());
                } else {
                    self.script_errors += 1;
                }
            }
            _ => {}
        }
    }

    /// Without a response, what scripts make of it is no news.
    fn blame(&mut self, kind: ReasonKind, test: Option<&str>, message: &str) {
        if self.status.is_some() {
            self.reasons.push(Reason {
                kind,
                test: test.map(str::to_owned),
                message: message.into(),
                count: 1,
            });
        }
    }
}

fn connecting(response: &Response) -> Option<Duration> {
    let timings = &response.timings;
    (!timings.reused).then(|| timings.dns + timings.connect + timings.tls)
}

fn shown(mut url: url::Url) -> String {
    url.set_query(None);
    url.set_fragment(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.into()
}

/// Whether this computer is to blame, and not the server.
fn local_limit(failure: &Failure) -> Option<&'static str> {
    let Failure::Send(SendError::Connect { source, .. } | SendError::Dns { source, .. }) = failure
    else {
        return None;
    };
    // "Too many open files", for the process and for the system.
    let files: &[i32] = if cfg!(windows) { &[10024] } else { &[23, 24] };
    if source
        .raw_os_error()
        .is_some_and(|code| files.contains(&code))
    {
        return Some("open files");
    }
    (source.kind() == io::ErrorKind::AddrNotAvailable).then_some("free network ports")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(values: impl IntoIterator<Item = u64>) -> Times {
        let mut times = Times::default();
        for value in values {
            times.record(Duration::from_millis(value));
        }
        times
    }

    #[test]
    fn percentiles_are_within_one_percent() {
        let all = times(1..=1000);
        for (percent, expected) in [(50.0, 500.0), (95.0, 950.0), (99.0, 990.0), (100.0, 1000.0)] {
            let found = all.percentile(percent).as_secs_f64() * 1000.0;
            assert!((found / expected - 1.0).abs() < 0.01, "p{percent}: {found}");
        }
        assert_eq!(all.average(), Duration::from_micros(500_500));
        assert_eq!(all.max(), Duration::from_secs(1));

        // Threads record their own part.
        let mut merged = times(1..=300);
        merged.merge(&times(301..=1000));
        merged.merge(&Times::default());
        assert_eq!(merged.percentile(95.0), all.percentile(95.0));
        assert_eq!(merged.count(), 1000);

        assert_eq!(Times::default().percentile(95.0), Duration::ZERO);
        assert_eq!(times([5_000_000]).max(), Duration::from_secs(5000));
    }

    #[test]
    fn a_distribution_holds_every_measurement() {
        let ranges = times([1, 1, 2, 15, 15, 15, 900]).distribution();
        assert_eq!(ranges.iter().map(|(_, count)| count).sum::<u64>(), 7);
        assert!(ranges.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(ranges[0].1 > 0 && ranges.last().unwrap().1 == 1);
        assert_eq!(times([]).distribution(), []);
    }

    #[test]
    fn changing_names_and_messages_do_not_fill_the_memory() {
        let mut request = RequestStats::default();
        for number in 0..1000 {
            request.count_test(&TestStats {
                name: format!("user {number}"),
                passed: 1,
                ..TestStats::default()
            });
            request.count_reason(&Reason {
                kind: ReasonKind::Script,
                test: None,
                message: format!("no user {number}"),
                count: 1,
            });
        }
        assert_eq!(request.tests.len(), TESTS + 1);
        assert_eq!(request.tests.last().unwrap().passed, 900);
        assert_eq!(request.reasons.len(), REASONS);
        let counted: u64 = request.reasons.iter().map(|reason| reason.count).sum();
        assert_eq!(counted, 1000);
    }
}
