//! Load tests: many users going through a collection at once.
//!
//! Users live on script threads, because script engines cannot move between
//! threads. Their requests are sent and timed on network threads, so that a
//! script never makes a response look slow.
use crate::{
    Client, Event, RequestStats, RunError, RunOptions, Stop, Summary, Times, UnknownFolder,
    Variables,
    load_stats::{Shared, Tracker},
    plan,
    runner::{Run, ScriptEngine, ScriptTimes},
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use restman_collection::Collection;
use restman_sandbox::SandboxError;
use std::{
    cell::RefCell,
    ops::RangeInclusive,
    ptr,
    sync::{
        Barrier, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// How often progress is reported.
const TICK: Duration = Duration::from_secs(1);
/// The longest delay in noticing that the caller wants to stop.
const NAP: Duration = Duration::from_millis(100);
/// Neighbors are joined when there are more, so the timeline stays small.
const POINTS: usize = 3600;

/// Go from the number of users before to this one, in this time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    pub duration: Duration,
    pub users: usize,
}

/// How many users there are at which time, or how many iterations start in a
/// second.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// Joined by straight lines. The last one lasts until the end.
    points: Vec<(Duration, f64)>,
    end: Option<Duration>,
}

impl Profile {
    /// Users arrive one after another, stay, and leave the same way. Without a
    /// duration, they stay until something else ends the test.
    pub fn ramps(users: usize, up: Duration, down: Duration, duration: Option<Duration>) -> Self {
        Self::rate(users as f64, up, down, duration)
    }

    /// The same for a number of iterations per second.
    pub fn rate(level: f64, up: Duration, down: Duration, duration: Option<Duration>) -> Self {
        let mut points = vec![(Duration::ZERO, 0.0), (up, level)];
        if let Some(duration) = duration {
            points.push((duration.saturating_sub(down).max(up), level));
            points.push((duration, if down.is_zero() { level } else { 0.0 }));
        }
        Self {
            points,
            end: duration,
        }
    }

    pub fn stages(stages: &[Stage]) -> Self {
        let mut points = vec![(Duration::ZERO, 0.0)];
        let mut at = Duration::ZERO;
        for stage in stages {
            at += stage.duration;
            points.push((at, stage.users as f64));
        }
        Self {
            points,
            end: Some(at),
        }
    }

    pub fn users(&self) -> usize {
        self.points
            .iter()
            .map(|(_, users)| *users as usize)
            .max()
            .unwrap_or_default()
    }

    /// None if only a number of iterations or the caller ends the test.
    pub fn duration(&self) -> Option<Duration> {
        self.end
    }

    /// How many users there are at which time, in between on a straight line.
    /// The last number lasts until the end.
    pub fn points(&self) -> &[(Duration, f64)] {
        &self.points
    }

    /// When a user, counted from 0, is wanted next: now, later or never.
    fn wanted(&self, user: usize, now: Duration) -> Option<Duration> {
        let user = user as f64;
        for pair in self.points.windows(2) {
            let ((start, before), (end, after)) = (pair[0], pair[1]);
            if end <= now || start == end {
                continue;
            }
            let from = start.max(now);
            let share = (from - start).as_secs_f64() / (end - start).as_secs_f64();
            if before + (after - before) * share > user {
                return Some(from);
            }
            if after > user {
                let share = (user - before) / (after - before);
                return Some((start + (end - start).mul_f64(share.max(0.0))).max(now));
            }
        }
        let &(last, users) = self.points.last()?;
        (self.end.is_none() && users > user).then(|| last.max(now))
    }

    /// When an iteration, counted from 0, has to start. None if the test is
    /// over by then.
    fn due(&self, iteration: usize) -> Option<Duration> {
        let mut left = iteration as f64;
        for pair in self.points.windows(2) {
            let ((start, before), (end, after)) = (pair[0], pair[1]);
            let length = (end - start).as_secs_f64();
            let within = (before + after) / 2.0 * length;
            if left < within {
                // Solved for the time, in the form that also works for a
                // steady rate.
                let slope = (after - before) / length;
                let root = (before * before + 2.0 * slope * left).max(0.0).sqrt();
                let time = if left > 0.0 {
                    2.0 * left / (before + root)
                } else {
                    0.0
                };
                return Some(start + Duration::from_secs_f64(time.min(length)));
            }
            left -= within;
        }
        let &(last, rate) = self.points.last()?;
        let goes_on = self.end.is_none() && rate > 0.0;
        goes_on.then(|| last + Duration::from_secs_f64(left / rate))
    }

    /// How many iterations have to start before this time.
    fn planned(&self, until: Duration) -> u64 {
        let mut sum = 0.0;
        for pair in self.points.windows(2) {
            let ((start, before), (end, after)) = (pair[0], pair[1]);
            let length = (end - start).as_secs_f64();
            let part = until.saturating_sub(start).as_secs_f64().min(length);
            if part > 0.0 {
                let level = before + (after - before) * part / length;
                sum += (before + level) / 2.0 * part;
            }
        }
        if let (None, Some(&(last, rate))) = (self.end, self.points.last()) {
            sum += rate * until.saturating_sub(last).as_secs_f64();
        }
        // Without what is only there because computers round.
        (sum - 1e-6).ceil().max(0.0) as u64
    }
}

/// What users keep when they start over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keep {
    /// Every iteration starts with the same variables and cookies.
    #[default]
    Iteration,
    /// Each user goes on with their own.
    User,
}

#[derive(Clone, Debug)]
pub struct LoadOptions {
    /// As for an ordinary run. `iterations`, `bail` and `requests` have no
    /// effect. Data rows are handed out in turn and reused when used up.
    pub run: RunOptions,
    pub profile: Profile,
    /// Start this many iterations a second, however slow the server is. Users
    /// then only do what is due, and `iterations_per_user` and `pause` have no
    /// effect.
    pub rate: Option<Profile>,
    /// For all users together.
    pub iterations: Option<usize>,
    pub iterations_per_user: Option<usize>,
    /// How long users rest between iterations; a random time in this range.
    pub pause: RangeInclusive<Duration>,
    /// How long requests may take after the end.
    pub grace: Duration,
    /// A folder or request to run once before. It is not part of the test, but
    /// everyone starts with the variables and cookies it leaves behind.
    pub setup: Option<String>,
    pub keep: Keep,
    /// Pick data rows at random.
    pub random_data: bool,
    /// More than one for each script thread helps if scripts wait for requests
    /// of their own.
    pub script_engines: Option<usize>,
    /// Keep the beginning of failed responses.
    pub keep_bodies: bool,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            run: RunOptions::default(),
            profile: Profile::ramps(1, Duration::ZERO, Duration::ZERO, None),
            rate: None,
            iterations: Some(1),
            iterations_per_user: None,
            pause: Duration::ZERO..=Duration::ZERO,
            grace: Duration::from_secs(10),
            setup: None,
            keep: Keep::default(),
            random_data: false,
            script_engines: None,
            keep_bodies: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    UnknownFolder(#[from] UnknownFolder),
    #[error(transparent)]
    Sandbox(#[from] SandboxError),
    #[error("there are no requests to send")]
    Nothing,
    #[error("cannot start: {0}")]
    Threads(std::io::Error),
    #[error("the setup failed, so the test was not started")]
    Setup,
    #[error("stopped during the setup")]
    Stopped,
}

impl From<RunError> for LoadError {
    fn from(error: RunError) -> Self {
        match error {
            RunError::UnknownFolder(error) => error.into(),
            RunError::Sandbox(error) => error.into(),
        }
    }
}

/// One moment of the test, usually a second long.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    /// When it ended.
    pub at: Duration,
    pub length: Duration,
    /// The most there were.
    pub users: usize,
    pub count: u64,
    pub failed: u64,
    pub median: Duration,
    pub p95: Duration,
}

/// Where a test is.
#[derive(Debug)]
pub struct LoadProgress<'a> {
    pub elapsed: Duration,
    pub users: usize,
    /// The latest part of the timeline.
    pub point: &'a Point,
    /// In the order of [`LoadResult::requests`].
    pub requests: &'a [RequestStats],
    pub total: &'a RequestStats,
    /// Requests sent by scripts, which are in no other number.
    pub by_scripts: &'a RequestStats,
}

#[derive(Debug, Default)]
pub struct LoadResult {
    /// Without the time that requests took after the end.
    pub duration: Duration,
    /// The caller ended the test.
    pub stopped: bool,
    pub iterations: u64,
    /// One for each request of the collection that belongs to the test, in
    /// order. See [`load_steps`].
    pub requests: Vec<RequestStats>,
    pub total: RequestStats,
    pub by_scripts: RequestStats,
    pub timeline: Vec<Point>,
    /// How well a fixed rate was kept.
    pub pace: Option<Pace>,
    /// The share of their time that users waited for scripts of others.
    pub waited: f64,
    /// What this computer ran out of.
    pub limit: Option<&'static str>,
}

/// How a fixed rate of iterations worked out.
#[derive(Clone, Debug, Default)]
pub struct Pace {
    /// How many iterations were due before the end.
    pub planned: u64,
    pub started: u64,
    /// How many of those were more than [`LATE`] behind their time, because no
    /// user was free.
    pub late: u64,
    /// By how much, for all that started.
    pub delays: Times,
}

/// What nobody notices. Timers are not exact either.
pub const LATE: Duration = Duration::from_millis(50);

/// What all users have in common.
struct Common<'a> {
    collection: &'a Collection,
    steps: &'a [crate::Step<'a>],
    options: &'a LoadOptions,
    variables: Variables,
    client: Client,
    /// Users stop before their next request.
    stop: &'a Stop,
    /// Requests under way are given up.
    abandon: Stop,
    begun: OnceLock<Instant>,
    iterations: AtomicUsize,
    users: Attendance,
    failed: Mutex<Option<SandboxError>>,
}

/// The requests of a load test in the order of its results, without those of
/// the setup.
pub fn load_steps<'a>(
    collection: &'a Collection,
    options: &LoadOptions,
) -> Result<Vec<crate::Step<'a>>, LoadError> {
    let mut steps = plan(collection, &options.run.folders)?;
    if let Some(setup) = &options.setup {
        let setup = plan(collection, std::slice::from_ref(setup))?;
        steps.retain(|step| !setup.iter().any(|other| ptr::eq(other.item, step.item)));
    }
    if steps.is_empty() {
        return Err(LoadError::Nothing);
    }
    Ok(steps)
}

/// Test, and return when it is over. `setup` is told what the setup does.
/// `progress` is called about once a second.
pub fn load(
    collection: &Collection,
    variables: &Variables,
    options: &LoadOptions,
    stop: &Stop,
    setup: impl FnMut(Event),
    mut progress: impl FnMut(&LoadProgress),
) -> Result<LoadResult, LoadError> {
    let steps = load_steps(collection, options)?;
    let cores = thread::available_parallelism().map_or(4, usize::from);
    let network_threads = (cores / 4).max(1);
    let threads = cores.saturating_sub(network_threads).max(1);
    let network = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(network_threads)
        .thread_name("network")
        .enable_all()
        .build()
        .map_err(LoadError::Threads)?;
    let client = Client::with_cookies(options.run.client.clone(), options.run.cookies.separate())
        .on(network.handle().clone());
    let mut common = Common {
        collection,
        steps: &steps,
        options,
        variables: variables.clone(),
        client,
        stop,
        abandon: Stop::default(),
        begun: OnceLock::new(),
        iterations: AtomicUsize::new(0),
        users: Attendance::default(),
        failed: Mutex::default(),
    };
    if let Some(name) = &options.setup {
        network.block_on(async {
            tokio::select! {
                outcome = prepare(&mut common, name, setup) => outcome,
                () = stop.wait() => Err(LoadError::Stopped),
            }
        })?;
    }

    let threads = threads.min(options.profile.users()).max(1);
    let stats: Vec<_> = (0..threads).map(|_| Shared::default()).collect();
    let ready = Barrier::new(threads + 1);
    let (done, ended) = mpsc::channel::<()>();
    let mut result = LoadResult::default();
    thread::scope(|scope| {
        for (index, stats) in stats.iter().enumerate() {
            let (common, ready, done) = (&common, &ready, done.clone());
            let work = move || {
                let _done = done;
                script_thread(common, index, threads, stats, ready);
            };
            thread::Builder::new()
                .name("scripts".into())
                .spawn_scoped(scope, work)
                .expect("the system can start a thread");
        }
        drop(done);
        ready.wait();
        let begun = *common.begun.get_or_init(Instant::now);
        // Lets the threads go on.
        ready.wait();
        collect(&common, begun, &stats, &ended, &mut result, &mut progress);
    });
    match common
        .failed
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
    {
        Some(error) => Err(error.into()),
        None => Ok(result),
    }
}

/// Run the setup and make its outcome everyone's starting point.
async fn prepare(
    common: &mut Common<'_>,
    name: &str,
    mut report: impl FnMut(Event),
) -> Result<(), LoadError> {
    let steps = plan(common.collection, &[name.to_owned()])?;
    let engine = ScriptEngine::default();
    let run_options = RunOptions {
        bail: true,
        ..common.options.run.clone()
    };
    let client = common.client.separate();
    let mut run = Run {
        collection: common.collection.name(),
        iterations: 1,
        variables: &mut common.variables,
        options: &run_options,
        client,
        engine: &engine,
        user: 1,
        stop: None,
        first: true,
        summary: Summary::default(),
        script_times: ScriptTimes::default(),
        report: &mut report,
    };
    run.iteration(&steps, 1).await?;
    if run.summary.failures() > 0 {
        return Err(LoadError::Setup);
    }
    common.client.cookies = run.client.cookies.separate();
    Ok(())
}

/// Look after every user whose number leaves `index` when divided.
fn script_thread(common: &Common, index: usize, threads: usize, stats: &Shared, ready: &Barrier) {
    let fail = |error| {
        *common.failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
        common.stop.set();
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("the system can wait for timers");
    let wanted = common.options.script_engines.unwrap_or(threads);
    let engines: Vec<_> = (0..wanted.div_ceil(threads))
        .map(|_| ScriptEngine::default())
        .collect();
    let scripted = common.steps.iter().any(|step| !step.events.is_empty());
    if scripted {
        for engine in &engines {
            if let Err(error) = runtime.block_on(engine.start()) {
                fail(error);
            }
        }
    }
    ready.wait();
    ready.wait();
    let begun = *common.begun.get().expect("set before the second wait");
    runtime.block_on(async {
        let mut users: FuturesUnordered<_> = (index..common.options.profile.users())
            .step_by(threads)
            .enumerate()
            .map(|(place, number)| {
                let user = User {
                    number,
                    begun,
                    stats,
                    engine: &engines[place % engines.len()],
                };
                user.live(common)
            })
            .collect();
        loop {
            tokio::select! {
                next = users.next() => match next {
                    Some(Ok(())) => {}
                    Some(Err(error)) => fail(error),
                    None => break,
                },
                () = common.abandon.wait() => break,
            }
        }
    });
}

struct User<'a> {
    /// Counted from 0, over all threads.
    number: usize,
    begun: Instant,
    stats: &'a Shared,
    engine: &'a ScriptEngine,
}

#[derive(Default)]
struct Attendance {
    now: AtomicUsize,
    /// Since the last look.
    peak: AtomicUsize,
}

impl Attendance {
    fn look(&self) -> usize {
        let now = self.now.load(Ordering::Relaxed);
        self.peak.swap(now, Ordering::Relaxed).max(now)
    }
}

/// Counts a user for as long as they are active.
struct Present<'a>(&'a Attendance);

impl<'a> Present<'a> {
    fn new(users: &'a Attendance) -> Self {
        let now = users.now.fetch_add(1, Ordering::Relaxed) + 1;
        users.peak.fetch_max(now, Ordering::Relaxed);
        Self(users)
    }
}

impl Drop for Present<'_> {
    fn drop(&mut self) {
        self.0.now.fetch_sub(1, Ordering::Relaxed);
    }
}

impl User<'_> {
    async fn live(self, common: &Common<'_>) -> Result<(), SandboxError> {
        let options = common.options;
        let mut present = None;
        // Most users of a long ramp wait here, without needing any memory.
        if options.rate.is_none() && !self.wait(common, &mut present).await {
            return Ok(());
        }
        let run_options = RunOptions {
            bail: false,
            ..options.run.clone()
        };
        let mut variables = common.variables.clone();
        let tracker = RefCell::new(Tracker::new(
            common.steps,
            self.stats,
            self.begun,
            options.keep_bodies,
        ));
        let mut report = |event: Event| tracker.borrow_mut().event(&event);
        let id = u32::try_from(self.number + 1).unwrap_or(u32::MAX);
        let mut run = Run {
            collection: common.collection.name(),
            iterations: options.iterations.unwrap_or_default(),
            variables: &mut variables,
            options: &run_options,
            client: common.client.separate(),
            engine: self.engine,
            user: id,
            stop: Some(common.stop),
            first: true,
            summary: Summary::default(),
            script_times: ScriptTimes::default(),
            report: &mut report,
        };
        let own_limit = options
            .iterations_per_user
            .filter(|_| options.rate.is_none());
        for own in 0..own_limit.unwrap_or(usize::MAX) {
            if options.rate.is_none()
                && (own > 0 && !run.pause(random(&options.pause)).await
                    || !self.wait(common, &mut present).await)
            {
                break;
            }
            let number = common.iterations.fetch_add(1, Ordering::Relaxed);
            if options.iterations.is_some_and(|limit| number >= limit) {
                break;
            }
            if let Some(rate) = &options.rate {
                // Who has nothing to do does not count as a user.
                drop(present.take());
                if !self.wait_turn(common, rate, number).await {
                    break;
                }
                present = Some(Present::new(&common.users));
            }
            if own > 0 && options.keep == Keep::Iteration {
                run.variables.clone_from(&common.variables);
                run.client.cookies = common.client.cookies.separate();
                self.engine.forget_user(id).await;
            }
            let rows = &options.run.data;
            if !rows.is_empty() {
                let row = if options.random_data {
                    fastrand::usize(..rows.len())
                } else {
                    number % rows.len()
                };
                run.variables.data.clone_from(&rows[row]);
            }
            let completed = run.iteration(common.steps, number + 1).await?;
            let mut stats = self.stats.lock();
            stats.iterations += u64::from(completed);
            stats.waited += std::mem::take(&mut run.client.delayed);
            stats.waited += std::mem::take(&mut run.script_times.waited);
        }
        self.engine.forget_user(id).await;
        Ok(())
    }

    /// Until this user is wanted. False if that will not happen any more.
    async fn wait<'a>(&self, common: &'a Common<'_>, present: &mut Option<Present<'a>>) -> bool {
        while !common.stop.is_set() {
            let now = self.begun.elapsed();
            let Some(at) = common.options.profile.wanted(self.number, now) else {
                break;
            };
            if at <= now {
                present.get_or_insert_with(|| Present::new(&common.users));
                return true;
            }
            *present = None;
            tokio::select! {
                () = tokio::time::sleep_until((self.begun + at).into()) => {}
                () = common.stop.wait() => {}
            }
        }
        *present = None;
        false
    }
}

impl User<'_> {
    /// Until an iteration is due. False if it will not take place.
    async fn wait_turn(&self, common: &Common<'_>, rate: &Profile, number: usize) -> bool {
        let Some(due) = rate.due(number) else {
            return false;
        };
        if due > self.begun.elapsed() {
            tokio::select! {
                () = tokio::time::sleep_until((self.begun + due).into()) => {}
                () = common.stop.wait() => {}
            }
        }
        if common.stop.is_set() {
            return false;
        }
        let delay = self.begun.elapsed().saturating_sub(due);
        let mut stats = self.stats.lock();
        stats.delays.record(delay);
        stats.late += u64::from(delay > LATE);
        true
    }
}

fn random(range: &RangeInclusive<Duration>) -> Duration {
    let (from, to) = (*range.start(), *range.end());
    from + to.saturating_sub(from).mul_f64(fastrand::f64())
}

/// Gather what the threads record until they are done, and end the test in
/// time.
fn collect(
    common: &Common,
    begun: Instant,
    stats: &[Shared],
    ended: &mpsc::Receiver<()>,
    result: &mut LoadResult,
    progress: &mut impl FnMut(&LoadProgress),
) {
    let mut timeline = Timeline::default();
    let mut waited = Duration::ZERO;
    let mut pace = Pace::default();
    let mut stopped_at = None;
    let end = common.options.profile.duration();
    let mut next = TICK;
    let mut running = true;
    result
        .requests
        .resize_with(common.steps.len(), Default::default);
    while running {
        let now = begun.elapsed();
        let due = [Some(next), end.filter(|_| stopped_at.is_none())];
        let due = due.into_iter().flatten().min().unwrap_or(next);
        let nap = due.saturating_sub(now).clamp(Duration::from_millis(1), NAP);
        running = ended.recv_timeout(nap) == Err(mpsc::RecvTimeoutError::Timeout);

        let now = begun.elapsed();
        if stopped_at.is_none() {
            if common.stop.is_set() {
                result.stopped = true;
                stopped_at = Some(now);
            } else if end.is_some_and(|end| now >= end) {
                common.stop.set();
                stopped_at = end;
            }
        }
        if stopped_at.is_some_and(|at| now >= at + common.options.grace) {
            common.abandon.set();
        }
        if now < next && running {
            continue;
        }
        while next <= now {
            next += TICK;
        }
        let mut interval = RequestStats::default();
        for stats in stats {
            let stats = std::mem::take(&mut *stats.lock());
            result.iterations += stats.iterations;
            result.limit = stats.limit.or(result.limit);
            waited += stats.waited;
            pace.late += stats.late;
            pace.delays.merge(&stats.delays);
            for (index, request) in stats.requests.iter().enumerate() {
                match result.requests.get_mut(index) {
                    Some(all) => {
                        all.merge(request);
                        interval.merge(request);
                    }
                    None => result.by_scripts.merge(request),
                }
            }
        }
        result.total.merge(&interval);
        let users = common.users.look();
        timeline.add(now, users, &interval);
        progress(&LoadProgress {
            elapsed: now,
            users,
            point: timeline.points.last().expect("just added"),
            requests: &result.requests,
            total: &result.total,
            by_scripts: &result.by_scripts,
        });
    }
    result.duration = stopped_at.unwrap_or_else(|| begun.elapsed());
    result.pace = common.options.rate.as_ref().map(|rate| {
        let most = common
            .options
            .iterations
            .map_or(u64::MAX, |most| most as u64);
        Pace {
            planned: rate.planned(result.duration).min(most),
            started: pace.delays.count(),
            ..pace
        }
    });
    let present: f64 = timeline
        .points
        .iter()
        .map(|point| point.users as f64 * point.length.as_secs_f64())
        .sum();
    if present > 0.0 {
        result.waited = waited.as_secs_f64() / present;
    }
    result.timeline = timeline.points;
}

/// What happened when, in at most [`POINTS`] parts.
#[derive(Default)]
struct Timeline {
    points: Vec<Point>,
    /// How many ticks make a point.
    every: usize,
    /// Those of the last point, while it is incomplete.
    ticks: usize,
    times: Times,
}

impl Timeline {
    fn add(&mut self, now: Duration, users: usize, interval: &RequestStats) {
        self.every = self.every.max(1);
        // The end of a test may be only a few milliseconds long. As a point of
        // its own, it would say nothing.
        let last = self.points.last();
        let short = last.is_some_and(|last| now - last.at < TICK / 2);
        if !short && (self.ticks == 0 || self.ticks >= self.every) {
            if self.points.len() >= POINTS {
                self.halve();
            }
            self.ticks = 0;
            self.times = Times::default();
            self.points.push(Point {
                at: self.points.last().map_or(Duration::ZERO, |point| point.at),
                ..Point::default()
            });
        }
        self.ticks += usize::from(!short);
        self.times.merge(&interval.times);
        let point = self.points.last_mut().expect("just added");
        point.length += now - point.at;
        point.at = now;
        point.users = if short { point.users.max(users) } else { users };
        point.count += interval.count;
        point.failed += interval.failed;
        point.median = self.times.percentile(50.0);
        point.p95 = self.times.percentile(95.0);
    }

    fn halve(&mut self) {
        self.every *= 2;
        let pairs = self.points.chunks(2);
        self.points = pairs
            .map(|pair| {
                let [first, second] = pair else {
                    return pair[0].clone();
                };
                // The measurements are gone, so percentiles can only be
                // weighed against each other.
                let all = (first.count + second.count).max(1) as f64;
                let weigh = |of: fn(&Point) -> Duration| {
                    (of(first).mul_f64(first.count as f64 / all))
                        + (of(second).mul_f64(second.count as f64 / all))
                };
                Point {
                    at: second.at,
                    length: first.length + second.length,
                    users: second.users,
                    count: first.count + second.count,
                    failed: first.failed + second.failed,
                    median: weigh(|point| point.median),
                    p95: weigh(|point| point.p95),
                }
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(seconds: f64) -> Duration {
        Duration::from_secs_f64(seconds)
    }

    #[test]
    fn users_arrive_and_leave_one_after_another() {
        let profile = Profile::ramps(10, seconds(10.0), seconds(5.0), Some(seconds(60.0)));
        assert_eq!(profile.users(), 10);
        assert_eq!(profile.wanted(0, seconds(0.0)), Some(seconds(0.0)));
        assert_eq!(profile.wanted(5, seconds(1.0)), Some(seconds(5.0)));
        assert_eq!(profile.wanted(5, seconds(30.0)), Some(seconds(30.0)));
        // Half of them are left half way through the end.
        assert_eq!(profile.wanted(4, seconds(57.4)), Some(seconds(57.4)));
        assert_eq!(profile.wanted(5, seconds(57.6)), None);
        assert_eq!(profile.wanted(0, seconds(60.0)), None);

        let sudden = Profile::ramps(3, Duration::ZERO, Duration::ZERO, None);
        assert_eq!(sudden.wanted(2, seconds(0.0)), Some(seconds(0.0)));
        assert_eq!(sudden.wanted(2, seconds(1e6)), Some(seconds(1e6)));
        assert_eq!(sudden.wanted(3, seconds(0.0)), None);
    }

    #[test]
    fn stages_follow_each_other() {
        let stage = |duration, users| Stage {
            duration: seconds(duration),
            users,
        };
        let profile = Profile::stages(&[
            stage(0.0, 5),
            stage(10.0, 5),
            stage(10.0, 0),
            stage(0.0, 20),
            stage(10.0, 20),
        ]);
        assert_eq!(profile.users(), 20);
        assert_eq!(profile.duration(), Some(seconds(30.0)));
        assert_eq!(profile.wanted(4, seconds(0.0)), Some(seconds(0.0)));
        assert_eq!(profile.wanted(10, seconds(0.0)), Some(seconds(20.0)));
        // Gone for a while, and then back.
        assert_eq!(profile.wanted(4, seconds(15.0)), Some(seconds(20.0)));
        assert_eq!(profile.wanted(4, seconds(30.0)), None);
    }

    #[test]
    fn iterations_are_due_at_a_rate() {
        let steady = Profile::rate(4.0, Duration::ZERO, Duration::ZERO, Some(seconds(2.0)));
        let due = |profile: &Profile, number| profile.due(number).map(|at| at.as_secs_f64());
        assert_eq!(due(&steady, 0), Some(0.0));
        assert_eq!(due(&steady, 5), Some(1.25));
        assert_eq!((due(&steady, 7), due(&steady, 8)), (Some(1.75), None));
        assert_eq!(steady.planned(seconds(1.0)), 4);
        assert_eq!(steady.planned(seconds(9.0)), 8);

        // Up to 10 a second within 10 seconds are 50 iterations, then 100 more,
        // and 50 while it slows down.
        let ramps = Profile::rate(10.0, seconds(10.0), seconds(10.0), Some(seconds(30.0)));
        assert_eq!(ramps.planned(seconds(30.0)), 200);
        let half = due(&ramps, 50).unwrap();
        assert!((half - 10.0).abs() < 1e-6, "{half}");
        let times: Vec<_> = (0..200)
            .map(|number| due(&ramps, number).unwrap())
            .collect();
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
        assert!((times[12] - 24.0_f64.sqrt()).abs() < 1e-6, "{}", times[12]);
        assert_eq!(due(&ramps, 200), None);

        let endless = Profile::rate(2.0, Duration::ZERO, Duration::ZERO, None);
        assert_eq!(due(&endless, 100), Some(50.0));
        assert_eq!(endless.planned(seconds(3.0)), 6);
        assert_eq!(
            due(&Profile::rate(0.0, Duration::ZERO, Duration::ZERO, None), 1),
            None
        );
    }

    #[test]
    fn the_last_milliseconds_belong_to_the_point_before() {
        let mut timeline = Timeline::default();
        for (at, users) in [(1.0, 4), (2.0, 4), (2.006, 1)] {
            let interval = RequestStats {
                count: 10,
                ..RequestStats::default()
            };
            timeline.add(seconds(at), users, &interval);
        }
        let points = timeline.points.iter();
        let points: Vec<_> = points
            .map(|point| (point.at, point.users, point.count))
            .collect();
        assert_eq!(points, [(seconds(1.0), 4, 10), (seconds(2.006), 4, 20)]);
    }

    #[test]
    fn long_tests_have_a_short_timeline() {
        let mut timeline = Timeline::default();
        let mut interval = RequestStats {
            count: 10,
            failed: 1,
            ..RequestStats::default()
        };
        for _ in 0..10 {
            interval.times.record(Duration::from_millis(20));
        }
        for second in 1..=10_000 {
            timeline.add(Duration::from_secs(second), 7, &interval);
        }
        let points = &timeline.points;
        assert!((POINTS / 2..=POINTS).contains(&points.len()));
        assert_eq!(points.iter().map(|point| point.count).sum::<u64>(), 100_000);
        assert_eq!(points.iter().map(|point| point.failed).sum::<u64>(), 10_000);
        let length: Duration = points.iter().map(|point| point.length).sum();
        assert_eq!(length, Duration::from_secs(10_000));
        assert_eq!(points.last().unwrap().at, Duration::from_secs(10_000));
        assert!(points.iter().all(|point| point.p95.as_millis() == 20));
    }
}
