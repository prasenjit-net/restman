//! The load tests the app knows: running ones, and reports of earlier ones.
use super::{
    control::{Job, Message},
    form::Form,
    process::{News, Process, Program},
    report::{Report, VERSION},
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// Older reports are deleted.
const KEPT: usize = 100;
/// How long after the grace period a stopped test may take to end.
const PATIENCE: Duration = Duration::from_secs(5);

/// Everything in the Load tab.
#[derive(Default)]
pub(crate) struct Loads {
    /// None until the tab is first used.
    pub(crate) form: Option<Form>,
    /// The latest first.
    pub(crate) sessions: Vec<Session>,
    /// The session being looked at. None for the form.
    pub(crate) shown: Option<u64>,
    pub(crate) view: View,
    /// Where reports are kept. None keeps them only while the app is open.
    directory: Option<PathBuf>,
    /// Reports from before, on their way from the disk.
    earlier: Option<mpsc::Receiver<Session>>,
    /// Servers the user has agreed to test.
    agreed: BTreeSet<String>,
    program: Option<Program>,
    last_id: u64,
}

pub(crate) struct Session {
    pub(crate) id: u64,
    /// As far as it is known.
    pub(crate) report: Report,
    pub(crate) state: State,
    /// The file it is kept in, or was opened from.
    pub(crate) file: Option<PathBuf>,
    /// It was opened from elsewhere, so it is not the app's to delete.
    pub(crate) foreign: bool,
    /// What it was started with.
    pub(crate) form: Option<Form>,
}

pub(crate) enum State {
    Running(Running),
    Done,
    /// It ended without a report, for this reason.
    Broken(String),
}

pub(crate) struct Running {
    process: Process,
    /// The first message has arrived.
    pub(crate) begun: bool,
    pub(crate) stopping: Option<Instant>,
    /// Why there is no test, as said by the command.
    error: Option<String>,
    grace: Duration,
}

/// How a report is looked at.
#[derive(Default)]
pub(crate) struct View {
    pub(crate) section: Section,
    /// The request whose details are shown. None for all of them.
    pub(crate) request: Option<usize>,
    /// By which column the requests are sorted, and whether from the highest.
    pub(crate) sort: Option<(Column, bool)>,
    /// The time under the pointer, in seconds.
    pub(crate) moment: Option<f64>,
    /// The session this one is compared with.
    pub(crate) compared: Option<u64>,
    /// The failure that is unfolded.
    pub(crate) failure: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Failures,
    Tests,
    Statuses,
    Times,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    Name,
    Count,
    Rate,
    Failed,
    Average,
    Median,
    P95,
    P99,
    Max,
}

impl Session {
    pub(crate) fn is_running(&self) -> bool {
        matches!(self.state, State::Running(_))
    }
}

impl Running {
    /// It was told to stop and should have ended by now.
    pub(crate) fn is_stuck(&self) -> bool {
        self.left() == Some(Duration::ZERO)
    }

    /// How long a stopped test may still take.
    pub(crate) fn left(&self) -> Option<Duration> {
        let limit = self.grace + PATIENCE;
        Some(limit.saturating_sub(self.stopping?.elapsed()))
    }
}

/// What a session can be compared with: first those of the same collection
/// before it, from the latest on, then later ones, and then everything else.
pub(crate) fn rivals(sessions: &[Session], id: u64) -> Vec<&Session> {
    let Some(this) = sessions.iter().find(|session| session.id == id) else {
        return Vec::new();
    };
    let others = sessions.iter().filter(|session| {
        let done = matches!(session.state, State::Done);
        session.id != id && done && session.report.total.count > 0
    });
    let mut others: Vec<_> = others.collect();
    others.sort_by_key(|other| {
        let same = other.report.name == this.report.name;
        (!same, other.report.started > this.report.started)
    });
    others
}

impl Loads {
    /// Keep reports in this folder, and look for those that are there.
    pub(crate) fn restored(directory: PathBuf) -> Self {
        let (sender, earlier) = mpsc::channel();
        let from = directory.clone();
        thread::spawn(move || {
            for file in saved(&from).into_iter().take(KEPT) {
                if let Ok(report) = read(&file)
                    && sender.send(Session::kept(report, file)).is_err()
                {
                    return;
                }
            }
        });
        Self {
            directory: Some(directory),
            earlier: Some(earlier),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn use_program(&mut self, program: Program) {
        self.program = Some(program);
    }

    pub(crate) fn session(&self, id: u64) -> Option<&Session> {
        self.sessions.iter().find(|session| session.id == id)
    }

    fn session_mut(&mut self, id: u64) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }

    pub(crate) fn show(&mut self, id: Option<u64>) {
        if self.shown != id {
            let section = self.view.section;
            self.view = View {
                section,
                ..View::default()
            };
        }
        self.shown = id;
    }

    /// Compare what is shown with the test before it, or stop comparing.
    pub(crate) fn compare(&mut self) {
        let others = self.shown.map(|id| rivals(&self.sessions, id));
        let first = others.and_then(|others| others.first().map(|other| other.id));
        self.view.compared = match self.view.compared {
            Some(_) => None,
            None => first,
        };
    }

    /// Tests that go on until somebody stops them.
    pub(crate) fn active(&self) -> usize {
        let running = self.sessions.iter().filter(|session| {
            matches!(&session.state, State::Running(running) if running.stopping.is_none())
        });
        running.count()
    }

    /// The servers the user has not agreed to yet.
    pub(crate) fn new_hosts(&self, hosts: &BTreeSet<String>) -> Vec<String> {
        let new = hosts.iter().filter(|host| !is_local(host));
        let new = new.filter(|host| !self.agreed.contains(*host));
        new.cloned().collect()
    }

    pub(crate) fn agree(&mut self, hosts: Vec<String>) {
        self.agreed.extend(hosts);
    }

    /// Start a process with this job and show it. `name` is what is tested.
    pub(crate) fn start(
        &mut self,
        mut job: Job,
        form: Form,
        grace: Duration,
        wake: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        let program = match &self.program {
            Some(program) => program.clone(),
            None => Program::own()?,
        };
        let started = jiff::Timestamp::now();
        let file = match &self.directory {
            Some(directory) => {
                fs::create_dir_all(directory)
                    .map_err(|error| format!("cannot use {}: {error}", directory.display()))?;
                for old in saved(directory).iter().skip(KEPT - 1) {
                    // Another one next time, if this one cannot be deleted.
                    let _ = fs::remove_file(old);
                }
                let time = started.strftime("%Y-%m-%dT%H-%M-%S");
                let number = format!("{}-{}", std::process::id(), self.last_id);
                Some(directory.join(format!("{time}-{number}.json")))
            }
            None => None,
        };
        if let Some(file) = &file {
            let path = file.to_string_lossy();
            job.settings.insert("report".into(), path.into());
        }
        let process = Process::start(&program, &job, wake)?;
        let id = self.new_id();
        let report = Report {
            version: VERSION,
            name: job.collection.name().into(),
            started,
            ..Report::default()
        };
        let session = Session {
            id,
            report,
            state: State::Running(Running {
                process,
                begun: false,
                stopping: None,
                error: None,
                grace,
            }),
            file,
            foreign: false,
            form: Some(form),
        };
        self.sessions.insert(0, session);
        self.show(Some(id));
        Ok(())
    }

    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    pub(crate) fn stop(&mut self, id: u64) {
        if let Some(session) = self.session_mut(id)
            && let State::Running(running) = &mut session.state
        {
            running.stopping.get_or_insert_with(Instant::now);
            running.process.stop();
        }
    }

    pub(crate) fn stop_all(&mut self) {
        let running = self.sessions.iter().filter(|session| session.is_running());
        for id in running.map(|session| session.id).collect::<Vec<_>>() {
            self.stop(id);
        }
    }

    pub(crate) fn kill(&mut self, id: u64) {
        if let Some(session) = self.session_mut(id)
            && let State::Running(running) = &mut session.state
        {
            running.process.kill();
        }
    }

    /// Show a report from anywhere.
    pub(crate) fn open(&mut self, file: PathBuf) -> Result<(), String> {
        let mut open = self.sessions.iter();
        let known = open.find(|session| session.file.as_ref() == Some(&file));
        if let Some(id) = known.map(|session| session.id) {
            self.show(Some(id));
            return Ok(());
        }
        let report =
            read(&file).map_err(|error| format!("cannot open {}: {error}", file.display()))?;
        let id = self.add(Session {
            foreign: true,
            ..Session::kept(report, file)
        });
        self.show(Some(id));
        Ok(())
    }

    /// Put a finished one where it belongs by its time.
    fn add(&mut self, mut session: Session) -> u64 {
        session.id = self.new_id();
        let id = session.id;
        let started = session.report.started;
        let later = |other: &Session| other.is_running() || other.report.started > started;
        let at = self.sessions.iter().position(|other| !later(other));
        let at = at.unwrap_or(self.sessions.len());
        self.sessions.insert(at, session);
        id
    }

    /// Forget a session, and delete its report if the app has kept it.
    pub(crate) fn delete(&mut self, id: u64) -> Result<(), String> {
        let Some(index) = self.sessions.iter().position(|session| session.id == id) else {
            return Ok(());
        };
        let session = &self.sessions[index];
        if let Some(file) = session.file.as_ref().filter(|_| !session.foreign)
            && file.exists()
        {
            fs::remove_file(file)
                .map_err(|error| format!("cannot delete {}: {error}", file.display()))?;
        }
        self.sessions.remove(index);
        self.view.compared = self.view.compared.filter(|compared| *compared != id);
        if self.shown == Some(id) {
            self.show(None);
        }
        Ok(())
    }

    /// Pick up what the tests say. Returns what is worth a message.
    pub(crate) fn receive(&mut self) -> Vec<String> {
        while let Some(earlier) = &self.earlier {
            match earlier.try_recv() {
                Ok(session) => drop(self.add(session)),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.earlier = None,
            }
        }
        let mut messages = Vec::new();
        for session in &mut self.sessions {
            messages.extend(session.receive());
        }
        messages
    }

    /// Whether everything that was asked for is here.
    #[cfg(test)]
    pub(crate) fn is_settled(&self) -> bool {
        self.earlier.is_none() && !self.sessions.iter().any(Session::is_running)
    }
}

impl Session {
    fn kept(report: Report, file: PathBuf) -> Self {
        Self {
            id: 0,
            report,
            state: State::Done,
            file: Some(file),
            foreign: false,
            form: None,
        }
    }

    /// Returns what came of the test when it is over.
    fn receive(&mut self) -> Option<String> {
        while let State::Running(running) = &mut self.state {
            match running.process.poll()? {
                News::Message(Message::Started { report }) => {
                    if report.version != VERSION {
                        let error = "Restman was updated while it was open. Restart it first.";
                        running.error = Some(error.into());
                        running.process.stop();
                        continue;
                    }
                    running.begun = true;
                    self.report = *report;
                }
                News::Message(Message::Progress(progress)) => self.report.go_on(*progress),
                News::Message(Message::Finished { report }) => {
                    self.report = *report;
                    self.state = State::Done;
                    let verdict = self.report.verdict();
                    return Some(format!("Load test of {}: {verdict}", self.report.name));
                }
                News::Message(Message::Error { message }) => running.error = Some(message),
                News::Ended { status, last_words } => {
                    let reason = match running.error.take() {
                        Some(error) => error,
                        None if running.stopping.is_some() && last_words.is_empty() => {
                            "The test was ended by force, so there is no report.".into()
                        }
                        None => format!("The test ended unexpectedly ({status}). {last_words}"),
                    };
                    self.state = State::Broken(reason.trim().into());
                    return Some(format!("The load test of {} broke off", self.report.name));
                }
            }
        }
        None
    }
}

/// Reports in a folder, the latest first.
fn saved(directory: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(directory).into_iter().flatten().flatten();
    let files = files.map(|entry| entry.path());
    let mut files: Vec<_> = files
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files
}

fn read(file: &Path) -> Result<Report, String> {
    #[derive(serde::Deserialize)]
    struct Kind {
        version: u32,
        restman: String,
    }
    let text = fs::read_to_string(file).map_err(|error| error.to_string())?;
    let kind: Kind =
        serde_json::from_str(&text).map_err(|_| "this is not a report of a load test")?;
    if kind.version > VERSION {
        return Err(format!(
            "the report is from Restman {}, which is newer than this one",
            kind.restman
        ));
    }
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

/// Whether a host, with or without a port, is this computer.
fn is_local(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.parse::<u16>().is_ok() => name,
        _ => host,
    };
    let name = name.trim_matches(['[', ']']);
    let address = name.parse::<std::net::IpAddr>();
    name == "localhost"
        || name.ends_with(".localhost")
        || address.is_ok_and(|address| address.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_needs_no_agreement() {
        for local in [
            "localhost",
            "localhost:81",
            "api.localhost",
            "127.0.0.1:8080",
            "[::1]:3",
            "[::1]",
        ] {
            assert!(is_local(local), "{local}");
        }
        for remote in [
            "example.com",
            "localhost.example.com",
            "10.0.0.7:80",
            "[2001:db8::1]:443",
            "?",
        ] {
            assert!(!is_local(remote), "{remote}");
        }
        let mut loads = Loads::default();
        let hosts = BTreeSet::from(["a.test".to_owned(), "b.test".into(), "localhost:1".into()]);
        assert_eq!(loads.new_hosts(&hosts), ["a.test", "b.test"]);
        loads.agree(vec!["a.test".into()]);
        assert_eq!(loads.new_hosts(&hosts), ["b.test"]);
    }

    fn report(name: &str, minute: i64) -> Report {
        Report {
            version: VERSION,
            name: name.into(),
            started: jiff::Timestamp::from_second(1_800_000_000 + minute * 60).unwrap(),
            ..Report::default()
        }
    }

    #[test]
    fn reports_come_back_in_order_and_can_be_deleted() {
        let directory = tempfile::tempdir().unwrap();
        let write = |folder: &Path, name: &str, report: &Report| {
            fs::create_dir_all(folder).unwrap();
            let path = folder.join(name);
            fs::write(&path, serde_json::to_string(report).unwrap()).unwrap();
            path
        };
        let kept = directory.path().join("kept");
        let first = write(&kept, "1.json", &report("first", 1));
        write(&kept, "3.json", &report("third", 3));
        fs::write(kept.join("2.json"), "damaged").unwrap();
        fs::write(kept.join("notes.txt"), "not a report").unwrap();
        let elsewhere = write(directory.path(), "second.json", &report("second", 2));

        let mut loads = Loads::restored(kept);
        while !loads.is_settled() {
            assert!(loads.receive().is_empty());
            thread::sleep(Duration::from_millis(5));
        }
        loads.open(elsewhere.clone()).unwrap();
        let names = |loads: &Loads| {
            let sessions = loads.sessions.iter();
            sessions
                .map(|session| session.report.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&loads), ["third", "second", "first"]);
        let second = loads.shown.unwrap();
        // It is only opened once.
        loads.open(elsewhere.clone()).unwrap();
        assert_eq!((loads.sessions.len(), loads.shown), (3, Some(second)));

        // A report from elsewhere is only taken off the list.
        loads.delete(second).unwrap();
        assert_eq!(loads.shown, None);
        assert!(elsewhere.exists());
        loads.delete(loads.sessions[1].id).unwrap();
        assert!(!first.exists());
        assert_eq!(names(&loads), ["third"]);
    }

    #[test]
    fn files_that_are_no_reports_are_refused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.json");
        let newer = Report {
            version: VERSION + 1,
            restman: "9.0.0".into(),
            ..report("x", 0)
        };
        for (text, expected) in [
            (
                serde_json::to_string(&newer).unwrap(),
                "Restman 9.0.0, which is newer",
            ),
            ("{\"info\": {}}".into(), "not a report of a load test"),
        ] {
            fs::write(&path, text).unwrap();
            let error = Loads::default().open(path.clone()).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }
}
