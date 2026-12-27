//! The `restman load` command, in the terminal and controlled by the app.
use restman_test_server::{Reply, Server};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

fn command(directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_restman"));
    command.current_dir(directory).arg("load").args(args);
    command
}

fn restman(directory: &Path, args: &[&str]) -> Output {
    command(directory, args).output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn server() -> Server {
    Server::start(|request| match request.target.as_str() {
        target if target.starts_with("/busy") => Reply::new("503 Service Unavailable", "busy"),
        "/slow" => {
            thread::sleep(Duration::from_millis(50));
            Reply::new("200 OK", "slow")
        }
        _ => Reply::new("200 OK", "ok"),
    })
}

fn shop() -> Value {
    let test = "pm.test('is ok', () => pm.response.to.have.status(200));";
    json!({
        "info": {"name": "Shop", "schema": SCHEMA},
        "item": [
            {"name": "Account", "item": [{"name": "Log in", "request": "{{base}}/login"}]},
            {"name": "Slow", "request": "{{base}}/slow"},
            {"name": "Busy", "request": "{{base}}/busy"},
            {"name": "Checked", "request": "{{base}}/busy?token=abc",
             "event": [{"listen": "test", "script": {"exec": [test]}}]},
        ],
    })
}

fn write(directory: &Path, name: &str, content: &Value) {
    fs::write(directory.join(name), content.to_string()).unwrap();
}

fn report(directory: &Path) -> Value {
    let text = fs::read_to_string(directory.join("result.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Writes a collection and a `load.yaml` for it, and a folder to start from.
fn configure(path: &Path, server: &Server) {
    write(path, "shop.json", &shop());
    let config = format!(
        "collection: shop.json\nenv-var:\n  base: {}\nusers: 3\niteration-count: 5\n\
         fail-if:\n  - failed>25%\n  - p95[Slow]>10s\nreport: result.json\n",
        server.url()
    );
    fs::create_dir(path.join("elsewhere")).unwrap();
    fs::write(path.join("load.yaml"), config).unwrap();
}

#[test]
fn a_dry_run_shows_the_settings_and_sends_nothing() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    configure(path, &server);
    let args = ["--config", "../load.yaml", "-n", "20", "--dry-run"];
    let output = restman(&path.join("elsewhere"), &args);
    let shown = text(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(shown.contains("iteration-count  20"), "{shown}");
    assert!(
        shown.contains("base=(hidden)") && shown.contains("Account / Log in"),
        "{shown}"
    );
    assert!(server.received().is_empty() && !path.join("result.json").exists());
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_configuration_file_and_switches_make_a_test() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    configure(path, &server);
    let args = ["--config", "../load.yaml", "-n", "20"];
    let output = restman(&path.join("elsewhere"), &args);
    let shown = text(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{shown}\n{}",
        text(&output.stderr)
    );
    for expected in [
        "Shop · 3 users, 20 iterations · 127.0.0.1:",
        "200 × 40   503 × 40",
        "20 × Checked · is ok: expected response to have status",
        "ok      failed>25%",
        "Passed",
    ] {
        assert!(shown.contains(expected), "{expected}\n{shown}");
    }
    assert_eq!(server.received().len(), 80);
    let report = report(path);
    assert_eq!(
        (&report["version"], &report["passed"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(report["total"]["count"], 80);
    assert_eq!(report["total"]["failed"], 20);
    assert_eq!(
        report["requests"][2]["failed"], 0,
        "a 503 alone is no failure"
    );
    assert_eq!(report["requests"][3]["tests"][0]["failed"], 20);
    assert_eq!(report["settings"]["users"], 3);
    assert_eq!(report["limits"][0]["measured"], "25%");
    let all = report.to_string();
    assert!(!all.contains("token=abc"), "queries may hold secrets");
}

/// Runs small tests, and compares the exit code and a part of the output.
fn expect(cases: &[(&[&str], i32, &str)]) {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write(path, "shop.json", &shop());
    let base = format!("base={}", server.url());
    for (more, code, expected) in cases {
        let args = [&["shop.json", "--env-var", &base, "-n", "4"], *more].concat();
        let output = restman(path, &args);
        let texts = text(&output.stdout) + &text(&output.stderr);
        assert_eq!(output.status.code(), Some(*code), "{more:?}\n{texts}");
        assert!(texts.contains(expected), "{more:?}: {expected}\n{texts}");
    }
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn the_exit_code_tells_whether_it_passed() {
    expect(&[
        (&["--folder", "Busy"], 0, "Passed"),
        (
            &["--folder", "Checked"],
            1,
            "Failed: 4 of 4 requests failed",
        ),
        (
            &["--folder", "Checked", "--fail-if", "failed>100%"],
            0,
            "Passed",
        ),
        (
            &["--folder", "Busy", "--fail-if", "p95<1h"],
            1,
            "Failed: 1 limit broken",
        ),
        (
            &["--folder", "Busy", "--env-var", "base=http://127.0.0.1:1"],
            1,
            "cannot connect to",
        ),
        (
            &["--rate", "5", "--folder", "Busy"],
            0,
            "5 iterations/s, 4 iterations, at most 100 users",
        ),
    ]);
}

#[test]
fn impossible_tests_do_not_start() {
    expect(&[
        (
            &["--folder", "Nowhere"],
            2,
            "no folder or request is named \"Nowhere\"",
        ),
        (
            &["--fail-if", "p95[Nope]>1s"],
            2,
            "which is not part of the test",
        ),
        (
            &["--setup", "Checked"],
            2,
            "Checked · is ok: expected response to have status",
        ),
        (&["--report", "missing/result.json"], 2, "cannot write"),
        (
            &["--duration", "5s", "--ramp-up", "6s"],
            2,
            "the ramps are longer than the test",
        ),
        (&["--stage", "5s"], 2, "expected TIME:USERS"),
        (&["--stage", "5s:1001"], 2, "at most 1000 users"),
        (&["--users", "1001"], 2, "1001 is not in 1..=1000"),
        (&["--rate", "5/d"], 2, "\"/d\" is not a unit"),
        (&["--rate", "1001/s"], 2, "at most 1000 iterations a second"),
        (
            &["--rate", "5/s", "--delay-iteration", "1s"],
            2,
            "cannot be used with",
        ),
        (&["--abort-if", "p95[Nope]>1s"], 2, "not part of the test"),
        (&["--html", "missing/result.html"], 2, "cannot write"),
    ]);
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_rate_starts_iterations_in_time() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write(path, "shop.json", &shop());
    let base = format!("base={}", server.url());
    let common = ["shop.json", "--env-var", &base, "--folder", "Slow"];
    let more = [
        "--rate",
        "40/s",
        "--duration",
        "1s",
        "--report",
        "result.json",
        "--html",
        "result.html",
    ];
    let output = restman(path, &[&common[..], &more].concat());
    let shown = text(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{shown}");
    let expected = "Shop · 40 iterations/s for 1s, at most 100 users · 127.0.0.1:";
    assert!(shown.contains(expected), "{shown}");
    assert!(shown.contains(" of 40 started, "), "{shown}");
    let report = report(path);
    assert_eq!(report["pace"]["planned"], 40);
    assert_eq!(report["pace"]["started"], report["total"]["count"]);
    let page = fs::read_to_string(path.join("result.html")).unwrap();
    assert!(page.starts_with("<!DOCTYPE html>") && page.ends_with("</html>\n"));
    for expected in ["Shop <span class=\"badge good\">Passed", "40 iterations/s"] {
        assert!(page.contains(expected), "{expected}");
    }

    // One user cannot start 100 requests of 50 ms in a second.
    let more = ["--rate", "100/s", "--duration", "1s", "--users", "1"];
    let output = restman(path, &[&common[..], &more].concat());
    let shown = text(&output.stdout);
    let expected = "The rate was not kept with at most 1 user: ";
    assert!(shown.contains(expected), "{shown}");
    // Nothing failed, after all.
    assert_eq!(output.status.code(), Some(0), "{shown}");
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_hopeless_test_ends_early() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write(path, "shop.json", &shop());
    let base = format!("base={}", server.url());
    let started = Instant::now();
    let args = [
        "shop.json",
        "--env-var",
        &base,
        "--folder",
        "Slow",
        "--duration",
        "5m",
        "--users",
        "2",
        "--abort-if",
        "p50>20ms",
        "--fail-if",
        "failed>1%",
        "--report",
        "result.json",
    ];
    let output = restman(path, &args);
    let shown = text(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{shown}");
    assert!(started.elapsed() < Duration::from_secs(60));
    for expected in [
        "ok      failed>1%",
        "broken  p50>20ms",
        "Failed, ended early: 1 limit",
    ] {
        assert!(shown.contains(expected), "{expected}\n{shown}");
    }
    let report = report(path);
    assert_eq!(report["aborted"], "p50>20ms");
    assert_eq!(
        (&report["stopped"], &report["passed"]),
        (&json!(false), &json!(false))
    );
    assert!(report["seconds"].as_f64().unwrap() >= 4.5);
}

/// Starts a test that would go on for minutes.
fn start(directory: &Path, args: &[&str], server: &Server) -> Child {
    write(directory, "shop.json", &shop());
    let base = format!("base={}", server.url());
    let common = [
        "shop.json",
        "--folder",
        "Slow",
        "--duration",
        "5m",
        "--report",
        "result.json",
    ];
    command(
        directory,
        &[&common[..], &["--env-var", &base], args].concat(),
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap()
}

fn wait_for_requests(server: &Server) {
    let started = Instant::now();
    while server.received().len() < 5 {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "nothing was sent"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
#[test]
#[ignore = "a load test, run by make load-tests"]
fn ctrl_c_ends_the_test_with_a_report() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let test = start(directory.path(), &[], &server);
    wait_for_requests(&server);
    let id = test.id().to_string();
    let interrupt = Command::new("kill").args(["-INT", &id]).status();
    assert!(interrupt.unwrap().success());
    let output = test.wait_with_output().unwrap();
    let shown = text(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{shown}");
    assert!(shown.contains("Passed, stopped early"), "{shown}");
    let report = report(directory.path());
    assert_eq!(report["stopped"], true);
    assert_eq!(report["total"]["unfinished"], 0);
}

/// Starts a test the way the app does.
fn controlled(directory: &Path, server: &Server, settings: Value) -> Child {
    let mut test = command(directory, &["--controlled"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let environment = json!({"name": "Dev", "values": [
        {"key": "base", "value": server.url(), "enabled": true}]});
    let job = json!({"settings": settings, "collection": shop(), "environment": environment});
    writeln!(test.stdin.as_mut().unwrap(), "{job}").unwrap();
    test
}

fn messages(test: &mut Child) -> impl Iterator<Item = Value> + use<> {
    let out = BufReader::new(test.stdout.take().unwrap());
    out.lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn the_app_can_follow_and_stop_a_test() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    let report_file = directory.path().join("result.json");
    let settings = json!({
        "folder": ["Slow"], "users": 2, "duration": "5m",
        "report": report_file.to_str().unwrap(),
    });
    // By a command, and by the app going away.
    for by_command in [true, false] {
        let _ = fs::remove_file(&report_file);
        let mut test = controlled(directory.path(), &server, settings.clone());
        let mut messages = messages(&mut test);
        let started = messages.next().unwrap();
        assert_eq!(started["event"], "started");
        assert_eq!(started["report"]["requests"][0]["name"], "Slow");
        assert_eq!(started["report"]["plannedSeconds"], 300.0);
        let progress = messages.next().unwrap();
        assert_eq!(
            (&progress["event"], &progress["users"]),
            (&json!("progress"), &json!(2))
        );
        assert!(progress["total"]["count"].as_u64() > Some(0));
        let mut input = test.stdin.take().unwrap();
        if by_command {
            writeln!(input, "stop").unwrap();
        } else {
            drop(input);
        }
        let last = messages.last().unwrap();
        assert_eq!(last["event"], "finished");
        assert_eq!(last["report"]["stopped"], true);
        assert_eq!(test.wait().unwrap().code(), Some(0));
        assert_eq!(report(directory.path()), last["report"]);
    }
}

#[test]
fn the_app_hears_why_a_test_cannot_start() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    for (settings, expected) in [
        (
            json!({"folder": ["Nowhere"]}),
            "no folder or request is named",
        ),
        (json!({"user": 1}), "\"user\" is not a setting"),
        (json!({"setup": "Checked"}), "the setup failed"),
    ] {
        let mut test = controlled(directory.path(), &server, settings);
        let last = messages(&mut test).last().unwrap();
        assert_eq!(last["event"], "error");
        assert!(
            last["message"].as_str().unwrap().contains(expected),
            "{last}"
        );
        assert_eq!(test.wait().unwrap().code(), Some(2));
    }
}

/// Systems differ in how many connections they allow.
#[test]
#[ignore = "a load test, run by make load-tests"]
fn two_hundred_users_are_no_problem() {
    let server = server();
    let directory = tempfile::tempdir().unwrap();
    write(directory.path(), "shop.json", &shop());
    let base = format!("base={}", server.url());
    let args = [
        "shop.json",
        "-u",
        "200",
        "--iterations-per-user",
        "3",
        "--env-var",
        &base,
    ];
    let more = [
        "--folder",
        "Slow",
        "--report",
        "result.json",
        "--progress",
        "none",
    ];
    let output = restman(directory.path(), &[&args[..], &more].concat());
    let shown = text(&output.stdout) + &text(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{shown}");
    let report = report(directory.path());
    assert_eq!(
        (&report["total"]["count"], &report["total"]["connections"]),
        (&json!(600), &json!(200))
    );
}
