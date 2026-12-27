//! A load test in a process of its own, as the app sees it.
use super::control::{Job, Message, STOP};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStderr, ChildStdin, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::Duration,
};

/// How much of what the command wrote to stderr is kept.
const LAST_WORDS: usize = 4000;
/// How often an ending process is looked at.
const NAP: Duration = Duration::from_millis(20);

/// What to start.
#[derive(Clone, Debug)]
pub(crate) struct Program {
    pub(crate) path: PathBuf,
    pub(crate) arguments: Vec<OsString>,
}

impl Program {
    /// This executable, as `restman load --controlled`.
    pub(crate) fn own() -> Result<Self, String> {
        let path = std::env::current_exe();
        Ok(Self {
            path: path.map_err(|error| format!("cannot find Restman's own program: {error}"))?,
            arguments: vec!["load".into(), "--controlled".into()],
        })
    }
}

/// What comes from a test.
#[derive(Debug)]
pub(crate) enum News {
    Message(Message),
    /// The process is gone. This is the last news.
    Ended {
        /// Its exit code, or the signal that ended it.
        status: String,
        /// The end of what it wrote to stderr.
        last_words: String,
    },
}

/// A running test. Dropping it stops the test as well: it notices that the
/// pipe is closed, ends properly and saves its report.
pub(crate) struct Process {
    child: Arc<Mutex<Child>>,
    /// Dropped to stop.
    orders: Option<mpsc::Sender<()>>,
    news: mpsc::Receiver<News>,
}

impl Process {
    /// `wake` is called when there is news.
    pub(crate) fn start(
        program: &Program,
        job: &Job,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let job = serde_json::to_string(job).map_err(|error| error.to_string())?;
        let mut command = Command::new(&program.path);
        command
            .args(&program.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot start the load test: {error}"))?;
        let (input, output, errors) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(input), Some(output), Some(errors)) = (input, output, errors) else {
            return Err("cannot talk to the load test".into());
        };
        let child = Arc::new(Mutex::new(child));
        let (orders, ordered) = mpsc::channel();
        // A large collection does not fit into the pipe at once.
        thread::spawn(move || give_orders(input, &job, &ordered));
        let last_words = thread::spawn(move || last_words(errors));
        let (sender, news) = mpsc::channel();
        let watched = Arc::clone(&child);
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                // Anything else is not meant for the app.
                if !line.starts_with(r#"{"event""#) {
                    continue;
                }
                let message = serde_json::from_str(&line).unwrap_or_else(|error| Message::Error {
                    message: format!("The load test said something unexpected: {error}"),
                });
                let _ = sender.send(News::Message(message));
                wake();
            }
            let status = wait(&watched);
            let _ = sender.send(News::Ended {
                status,
                last_words: last_words.join().unwrap_or_default(),
            });
            wake();
        });
        Ok(Self {
            child,
            orders: Some(orders),
            news,
        })
    }

    pub(crate) fn poll(&self) -> Option<News> {
        self.news.try_recv().ok()
    }

    /// End the test properly. Requests under way may still finish.
    pub(crate) fn stop(&mut self) {
        self.orders = None;
    }

    /// End the process at once. There will be no report.
    pub(crate) fn kill(&mut self) {
        self.orders = None;
        // It may have ended by itself just now.
        let _ = lock(&self.child).kill();
    }
}

fn lock(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Hand over the job, wait until the test is no longer wanted, and say so.
fn give_orders(mut input: ChildStdin, job: &str, orders: &mpsc::Receiver<()>) {
    // If this fails, the process has ended, which the reader notices.
    if writeln!(input, "{job}")
        .and_then(|()| input.flush())
        .is_ok()
    {
        let _ = orders.recv();
        let _ = writeln!(input, "{STOP}");
    }
}

fn last_words(errors: ChildStderr) -> String {
    let mut errors = BufReader::new(errors);
    let (mut kept, mut part) = (Vec::new(), [0; 1024]);
    while let Ok(length @ 1..) = errors.read(&mut part) {
        kept.extend_from_slice(&part[..length]);
        let excess = kept.len().saturating_sub(LAST_WORDS);
        kept.drain(..excess);
    }
    String::from_utf8_lossy(&kept).trim().to_owned()
}

/// Wait without keeping others from ending it.
fn wait(child: &Mutex<Child>) -> String {
    loop {
        match lock(child).try_wait() {
            Ok(Some(status)) => return describe(status),
            Ok(None) => {}
            Err(error) => return error.to_string(),
        }
        thread::sleep(NAP);
    }
}

fn describe(status: ExitStatus) -> String {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return format!("signal {signal}");
    }
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => status.to_string(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cli::{Cli, Command as Subcommand};
    use clap::Parser;
    use serde_json::json;
    use std::time::Instant;

    /// Tests are no `restman`, but this one can act as `restman load`.
    pub(crate) fn program() -> Program {
        let name = "load::process::tests::acts_as_the_command";
        Program {
            path: std::env::current_exe().unwrap(),
            arguments: [name, "--exact", "--nocapture", "--ignored"]
                .map(Into::into)
                .into(),
        }
    }

    #[test]
    #[ignore = "started by other tests"]
    fn acts_as_the_command() {
        let cli = Cli::parse_from(["restman", "load", "--controlled"]);
        if let Some(Subcommand::Load(args)) = cli.command {
            std::process::exit(crate::load::status(*args).into());
        }
    }

    fn job(script: &str) -> Job {
        serde_json::from_value(json!({
            "settings": {"users": 1, "duration": "1m"},
            "collection": {
                "info": {"name": "c", "schema": "s"},
                "item": [{
                    "name": "a",
                    "event": [{"listen": "prerequest", "script": {"exec": [script]}}],
                    // Nobody answers there.
                    "request": "http://127.0.0.1:9/"
                }]
            }
        }))
        .unwrap()
    }

    fn next(process: &Process) -> News {
        let started = Instant::now();
        loop {
            if let Some(news) = process.poll() {
                return news;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "no news");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "a load test, run by make load-tests"]
    fn a_test_is_stopped_and_reports() {
        let mut process = Process::start(&program(), &job(""), || {}).unwrap();
        assert!(matches!(
            next(&process),
            News::Message(Message::Started { .. })
        ));
        assert!(matches!(
            next(&process),
            News::Message(Message::Progress(_))
        ));
        process.stop();
        let mut report = None;
        let status = loop {
            match next(&process) {
                News::Message(Message::Finished { report: last }) => report = Some(last),
                News::Message(_) => {}
                News::Ended { status, .. } => break status,
            }
        };
        let report = report.unwrap();
        // Nothing listens on this port, and that is a failure.
        assert!(report.stopped && !report.passed);
        assert_eq!(status, "exit code 1");
    }

    #[test]
    #[ignore = "a load test, run by make load-tests"]
    fn a_process_can_be_ended_by_force() {
        let mut process = Process::start(&program(), &job(""), || {}).unwrap();
        assert!(matches!(
            next(&process),
            News::Message(Message::Started { .. })
        ));
        process.kill();
        let status = loop {
            if let News::Ended { status, .. } = next(&process) {
                break status;
            }
        };
        let expected = if cfg!(windows) {
            "exit code 1"
        } else {
            "signal 9"
        };
        assert_eq!(status, expected);
    }

    #[test]
    fn a_program_that_is_something_else_says_why() {
        let program = Program {
            arguments: vec!["--no-such-option".into()],
            ..program()
        };
        let process = Process::start(&program, &job(""), || {}).unwrap();
        let News::Ended { status, last_words } = next(&process) else {
            panic!("it cannot say anything else");
        };
        assert!(status.starts_with("exit code"), "{status}");
        assert!(last_words.contains("no-such-option"), "{last_words}");
        let missing = Program {
            path: "/no/such/program".into(),
            ..program.clone()
        };
        assert!(Process::start(&missing, &job(""), || {}).is_err());
    }
}
