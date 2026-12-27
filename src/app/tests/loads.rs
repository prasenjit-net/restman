//! The Load tab, with real tests in processes of their own.
use super::*;
use crate::load::{
    process,
    report::{Failure, Kind, Limited, Moment, Reason, Report, Request as Measured, Test, VERSION},
    sessions::{Section as Part, State as Stage},
};

const LIMIT: Duration = Duration::from_secs(20);

fn load(harness: &mut Harness<'_, RestmanApp>, command: LoadCommand) {
    let ctx = harness.ctx.clone();
    harness.state_mut().apply(Command::Load(command), &ctx);
    harness.run_steps(3);
}

/// A window for the collection in this file, whose tests run in processes
/// started from the test program.
fn testing(path: &Path) -> Harness<'static, RestmanApp> {
    let mut harness = opened(path);
    let loads = &mut harness.state_mut().loads;
    loads.use_program(process::tests::program());
    harness
}

fn until(harness: &mut Harness<'_, RestmanApp>, done: impl Fn(&RestmanApp) -> bool) {
    let started = Instant::now();
    while !done(harness.state()) {
        assert!(started.elapsed() < LIMIT, "it takes too long");
        std::thread::sleep(Duration::from_millis(10));
        harness.step();
    }
    harness.run_steps(3);
}

fn form<'a>(harness: &'a mut Harness<'_, RestmanApp>) -> &'a mut crate::load::form::Form {
    harness.state_mut().loads.form.as_mut().unwrap()
}

/// A long test of a shop, with everything a report can have.
fn sample(name: &str, passed: bool) -> Report {
    let wave = |index: u32, speed: f64| (f64::from(index) * speed).sin();
    let timeline: Vec<_> = (0..390)
        .map(|index| {
            let users = match index {
                0..60 => (index as usize * 50).div_ceil(60),
                60..360 => 50,
                _ => (390 - index as usize) * 50 / 30,
            };
            let busy = if (200..235).contains(&index) {
                1.9
            } else {
                1.0
            };
            let count = users as f64 * (8.2 + wave(index, 0.35) * 0.4) / busy;
            Moment {
                seconds: f64::from(index + 1),
                length: 1.0,
                users,
                count: count as u64,
                failed: if busy > 1.0 && !passed {
                    (count * 0.09) as u64
                } else {
                    0
                },
                p50: (84.0 + users as f64 * 0.3 + wave(index, 0.9) * 5.0) * busy,
                p95: (180.0 + users as f64 + wave(index, 0.5) * 22.0) * busy * busy,
            }
        })
        .collect();
    let request = |name: &str, method: &str, count: u64, failed: u64, p50: f64| Measured {
        name: name.into(),
        method: method.into(),
        count,
        failed,
        no_response: failed / 4,
        per_second: count as f64 / 390.0,
        received: count * 2140,
        statuses: [(200, count - failed), (503, failed - failed / 4)]
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .collect(),
        average: p50 * 1.2,
        max: p50 * 9.0,
        percentiles: [("p50", 1.0), ("p90", 1.9), ("p95", 2.3), ("p99", 3.3)]
            .map(|(name, times)| (name.to_owned(), p50 * times))
            .into(),
        connections: 50,
        connecting: 14.2,
        scripts: 1.8,
        // As if half took no longer than p50, and 95% than 2.3 times that.
        distribution: (-90..100)
            .map(|step| {
                let end = 10_f64.powf(f64::from(step) / 48.0);
                let share = (-(end.ln() / 0.506).powi(2) / 2.0).exp() * 0.0379;
                (end * p50, (share * (count - failed / 4) as f64) as u64)
            })
            .collect(),
        ..Measured::default()
    };
    let failed = |number| if passed { 0 } else { number };
    let mut requests = vec![
        request("Orders / List orders", "GET", 49_212, 0, 82.0),
        request("Orders / Create order", "POST", 24_604, failed(1106), 141.0),
        request("Orders / Get order", "GET", 24_603, 0, 64.0),
        request("Orders / Cancel order", "DELETE", 24_601, failed(38), 97.0),
        request("Stock / Check stock", "GET", 24_598, 0, 45.0),
    ];
    for request in &mut requests {
        request.tests = vec![Test {
            name: "Status is 200".into(),
            passed: request.count - request.failed,
            failed: request.failed - request.failed / 4,
            skipped: 0,
        }];
        if request.failed > 0 {
            request.reasons = vec![
                Reason {
                    kind: Kind::Test,
                    test: Some("Status is 200".into()),
                    message: "expected response to have status code 200 but got 503".into(),
                    count: request.failed - request.failed / 4,
                },
                Reason {
                    kind: Kind::NoResponse,
                    test: None,
                    message: "no response within 30000 ms".into(),
                    count: request.failed / 4,
                },
            ];
            request.failures = (0..3)
                .map(|index| Failure {
                    at_seconds: 201.0 + f64::from(index) * 4.0,
                    iteration: 9000 + index as usize * 31,
                    method: request.method.clone(),
                    url: "https://staging.shop.test/v2/orders".into(),
                    status: Some(503),
                    time: Some(812.0),
                    reasons: vec![
                        "Status is 200: expected response to have status code 200 but got 503"
                            .into(),
                    ],
                    body: Some("{\n  \"error\": \"pool exhausted\",\n  \"retry\": true\n}".into()),
                })
                .collect();
        }
    }
    let mut total = request("Total", "", 147_618, failed(1144), 91.0);
    total.per_second = 378.5;
    let settings = json!({
        "collection": "/work/shop/shop.postman_collection.json",
        "stage": ["1m:50", "5m:50", "30s:0"],
        "setup": "Log in",
        "fail-if": ["p95>500ms", "failed>0.5%"],
    });
    Report {
        version: VERSION,
        restman: "0.3.0".into(),
        name: name.into(),
        started: jiff::Timestamp::now() - jiff::SignedDuration::from_mins(9),
        hosts: vec!["staging.shop.test".into()],
        users: 50,
        planned_seconds: Some(390.0),
        seconds: 390.0,
        settings: settings.as_object().unwrap().clone(),
        passed,
        iterations: 24_600,
        limits: [
            ("p95>500ms", "209 ms", false),
            ("failed>0.5%", if passed { "0%" } else { "0.8%" }, !passed),
        ]
        .map(|(limit, measured, broken)| Limited {
            limit: limit.into(),
            measured: measured.into(),
            broken,
        })
        .into(),
        total,
        requests,
        timeline,
        ..Report::default()
    }
}

/// A window with these reports open, the last one on top.
fn reading(reports: &[Report], size: [f32; 2]) -> Harness<'static, RestmanApp> {
    let directory = tempfile::tempdir().unwrap();
    let mut app = RestmanApp::default();
    app.open(SHOP.into());
    for (index, report) in reports.iter().enumerate() {
        let path = directory.path().join(format!("{index}.json"));
        fs::write(&path, serde_json::to_string(report).unwrap()).unwrap();
        app.loads.open(path).unwrap();
    }
    app.show_subject(Subject::Load, false);
    let mut harness = sized_window(app, size);
    wait(&mut harness);
    harness
}

fn scroll(harness: &mut Harness<'_, RestmanApp>, by: f32) {
    let size = harness.ctx.content_rect();
    harness.hover_at(size.center() + egui::vec2(120.0, 60.0));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -by),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(30);
}

#[test]
fn a_report_shows_what_went_wrong() {
    let mut earlier = sample("Shop API", true);
    earlier.started -= jiff::SignedDuration::from_hours(26);
    let reports = [earlier, sample("Shop API", false)];
    let mut harness = reading(&reports, [1440.0, 900.0]);
    harness.get_by_label("1 of 2 limits was broken. 1,144 of 147,618 requests failed.");
    harness.get_by_label("Failed: 0.8%");
    harness.get_by_label("failed>0.5%, 0.8%, broken");
    harness.get_by_label("Throughput: 379 req/s");
    screenshot(&mut harness, "load-report");
    // The charts tell about the moment under the pointer.
    let chart = harness.get_by_label_contains("Response time: ").rect();
    harness.hover_at(chart.center() + egui::vec2(40.0, 0.0));
    harness.run_steps(40);
    screenshot(&mut harness, "load-hover");
    assert!(harness.state().loads.view.moment.is_some());

    scroll(&mut harness, 5000.0);
    screenshot(&mut harness, "load-failures");
    harness
        .get_all_by_label("DELETE https://staging.shop.test/v2/orders")
        .next()
        .unwrap();
    click(&mut harness, "Orders / Create order");
    assert_eq!(harness.state().loads.view.request, Some(1));
    harness.get_by_label("Show all requests");
    let mut examples = harness.get_all_by_label("POST https://staging.shop.test/v2/orders");
    examples.next().unwrap().click();
    drop(examples);
    harness.run_steps(3);
    scroll(&mut harness, 5000.0);
    screenshot(&mut harness, "load-example");
    harness.get_by_label_contains("pool exhausted");
    for (heading, part) in [
        ("Tests", Part::Tests),
        ("Status codes", Part::Statuses),
        ("Response times", Part::Times),
        ("Settings", Part::Settings),
    ] {
        let mut headings = harness.get_all_by_label(heading);
        headings.next_back().unwrap().click();
        drop(headings);
        harness.run_steps(3);
        assert_eq!(harness.state().loads.view.section, part);
        scroll(&mut harness, 5000.0);
        screenshot(&mut harness, &format!("load-{}", heading.to_lowercase()));
    }
    // Clicking the headings of the table sorts it.
    click(&mut harness, "Sort by p95");
    let tops = |harness: &Harness<'_, RestmanApp>, name: &str| {
        let rows = harness.get_all_by_label(name);
        rows.map(|row| row.rect().top()).fold(f32::MAX, f32::min)
    };
    let slow = tops(&harness, "Orders / Create order");
    assert!(slow < tops(&harness, "Orders / List orders"));
}

#[test]
fn a_report_fits_every_window_and_theme() {
    let reports = [sample("Shop API", true)];
    let mut harness = reading(&reports, [1440.0, 900.0]);
    click(&mut harness, "Switch theme");
    wait(&mut harness);
    screenshot(&mut harness, "load-light");
    harness.get_by_label("Both limits were kept. No request failed out of 147,618.");
    scroll(&mut harness, 5000.0);
    screenshot(&mut harness, "load-light-end");
    let mut harness = reading(&reports, [760.0, 640.0]);
    screenshot(&mut harness, "load-small");
    // The list gives way to a menu.
    let row = harness.query_by_label_contains("Shop API, passed, today");
    assert!(row.is_none());
    harness.get_by_label("Load test");
}

#[test]
fn a_report_is_compared_with_an_earlier_one() {
    let mut earlier = sample("Shop API", true);
    earlier.started -= jiff::SignedDuration::from_hours(26);
    earlier.settings.insert("users".into(), 20.into());
    for moment in &mut earlier.timeline {
        moment.p95 *= 0.8;
    }
    for request in earlier.requests.iter_mut().chain([&mut earlier.total]) {
        request.per_second *= 0.97;
        for time in request.percentiles.values_mut() {
            *time *= 0.8;
        }
    }
    earlier.requests[4].name = "Stock / Count stock".into();
    let mut other = sample("Another API", true);
    other.started -= jiff::SignedDuration::from_hours(1);
    let reports = [earlier, other, sample("Shop API", false)];
    let mut harness = reading(&reports, [1440.0, 900.0]);
    click(&mut harness, "Compare");
    // It begins with the one before of the same collection.
    let app = harness.state();
    let compared = app.loads.view.compared.unwrap();
    assert!(app.loads.session(compared).unwrap().report.settings["users"] == 20);
    harness.get_by_label_contains("Changed settings: users 20 \u{2192} none");
    screenshot(&mut harness, "load-compare");
    scroll(&mut harness, 420.0);
    screenshot(&mut harness, "load-compare-table");
    assert_eq!(
        harness.query_all_by_label("p95 before").count(),
        1,
        "the chart has its line"
    );
    click(&mut harness, "Sort by p95");
    scroll(&mut harness, -5000.0);
    click(&mut harness, "Switch theme");
    wait(&mut harness);
    screenshot(&mut harness, "load-compare-light");
    click(&mut harness, "Stop comparing");
    assert!(harness.state().loads.view.compared.is_none());
    assert!(harness.query_by_label("p95 before").is_none());

    // The menu has it where there is no room.
    let mut harness = reading(&reports, [760.0, 640.0]);
    if let Some(folder) = std::env::var_os("RESTMAN_SCREENSHOTS") {
        let page = crate::load::html::page(&reports[2]);
        fs::write(Path::new(&folder).join("load-report.html"), page).unwrap();
    }
    click(&mut harness, "More for this test");
    click(&mut harness, "Compare");
    assert!(harness.state().loads.view.compared.is_some());
    screenshot(&mut harness, "load-compare-small");
}

/// Two requests, one with a test, to a server that takes some time.
fn slow_project(directory: &Path) -> (Server, PathBuf) {
    let server = Server::start(|_| {
        std::thread::sleep(Duration::from_millis(4));
        Reply::new("200 OK", "{}")
    });
    let tests = "pm.test('Status is 200', () => pm.response.to.have.status(200));";
    let items = json!([
        {"name": "Orders", "item": [
            {"name": "List", "request": "{{base}}/orders", "event": [script("test", tests)]},
            {"name": "Create", "request": {"method": "POST", "url": "{{base}}/orders"}}
        ]},
        {"name": "Stock", "request": "{{base}}/stock"}
    ]);
    let path = project(directory, &server.url(), items);
    (server, path)
}

fn settled(app: &RestmanApp) -> bool {
    app.loads.is_settled()
}

/// A form for one of the folders, for three users.
fn set_up(path: &Path) -> Harness<'static, RestmanApp> {
    let mut harness = testing(path);
    harness.get_by_label("Orders").click_secondary();
    harness.run_steps(3);
    click(&mut harness, "Load test…");
    assert_eq!(form(&mut harness).folders, ["Orders"]);
    form(&mut harness).users = 3;
    form(&mut harness).duration = "1m".into();
    harness.run_steps(3);
    harness
}

#[test]
fn a_test_is_set_up() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let mut harness = set_up(&path);
    form(&mut harness).duration = "oops".into();
    harness.run_steps(3);
    harness.get_by_label_contains("is not a");
    click(&mut harness, "Start test");
    assert!(harness.state().loads.sessions.is_empty());
    form(&mut harness).duration = "1m".into();
    harness.run_steps(3);
    harness.get_by_label_contains("3 users for 1m  ·  2 requests in each iteration");
    screenshot(&mut harness, "load-form");
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_test_is_watched_and_read() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let mut harness = set_up(&path);
    // The server is on this computer, so nobody is asked.
    click(&mut harness, "Start test");
    assert!(harness.state().dialog.is_none());
    assert_eq!(harness.state().loads.active(), 1);
    until(&mut harness, |app| {
        app.loads.sessions[0].report.timeline.len() > 1
    });
    harness.get_by_label("Users now: 3");
    harness.get_by_label("Stop");
    screenshot(&mut harness, "load-running");

    // The end is reported where people are.
    click(&mut harness, "Stock");
    let id = harness.state().loads.sessions[0].id;
    load(&mut harness, LoadCommand::Stop(id));
    until(&mut harness, settled);
    harness.get_by_label_contains("Load test of API: Passed, stopped early");
    load(&mut harness, LoadCommand::SetUp(at(&[1])));
    let row = harness.get_by_label_contains("API, passed, today");
    row.click();
    harness.run_steps(3);
    let app = harness.state();
    let report = &app.loads.sessions[0].report;
    assert_eq!(app.loads.shown, Some(app.loads.sessions[0].id));
    assert!(report.passed && report.total.count > 0);
    assert_eq!(report.requests.len(), 2);
    harness.get_by_label("Passed");
    screenshot(&mut harness, "load-done");
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn several_tests_run_at_once_and_end_with_the_app() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let mut harness = testing(&path);
    load(&mut harness, LoadCommand::SetUp(at(&[])));
    form(&mut harness).users = 2;
    form(&mut harness).duration = "1m".into();
    click(&mut harness, "Start test");
    click(&mut harness, "New load test");
    harness.get_by_label_contains("Another test is running.");
    // The keyboard starts it as well.
    command(&mut harness, Key::Enter);
    let begun = |app: &RestmanApp| {
        let mut sessions = app.loads.sessions.iter();
        sessions.all(|session| session.report.total.count > 0)
    };
    until(&mut harness, begun);
    let ids: Vec<_> = harness
        .state()
        .loads
        .sessions
        .iter()
        .map(|session| session.id)
        .collect();
    assert_eq!((ids.len(), harness.state().loads.active()), (2, 2));

    // Stopping one leaves the other alone.
    click(&mut harness, "Stop");
    harness.get_by_label("Stopping…");
    until(&mut harness, |app| {
        !app.loads.session(ids[0]).unwrap().is_running()
    });
    let stopped = &harness.state().loads.session(ids[0]).unwrap().report;
    assert!(stopped.stopped && stopped.passed && stopped.total.count > 0);
    harness.get_by_label_contains("stopped after 0:0");
    assert_eq!(harness.state().loads.active(), 1);

    let ctx = harness.ctx.clone();
    harness.state_mut().apply(Command::Quit, &ctx);
    harness.run_steps(3);
    assert!(!harness.state().quitting);
    screenshot(&mut harness, "load-quit");
    click(&mut harness, "Stop and quit");
    assert!(harness.state().quitting);
    assert_eq!(harness.state().loads.active(), 0);
    until(&mut harness, settled);
}

/// Asks for a test of a server that is not on this computer.
fn elsewhere(directory: &Path) -> Harness<'static, RestmanApp> {
    // A name that never exists.
    let items = json!([{"name": "A", "request": "{{base}}/a"}]);
    let path = project(directory, "http://load.invalid", items);
    let mut harness = testing(&path);
    load(&mut harness, LoadCommand::SetUp(at(&[])));
    let form = form(&mut harness);
    (form.users, form.iterations, form.duration) = (2, "4".into(), String::new());
    harness.run_steps(3);
    click(&mut harness, "Start test");
    harness
}

#[test]
fn servers_elsewhere_are_asked_about() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = elsewhere(directory.path());
    harness.get_by_label("Restman will send requests to load.invalid as 2 users.");
    screenshot(&mut harness, "load-question");
    click(&mut harness, "Cancel");
    assert!(harness.state().loads.sessions.is_empty());
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn servers_elsewhere_are_asked_about_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = elsewhere(directory.path());
    click(&mut harness, "Start");
    until(&mut harness, settled);
    // Without a response, a request has failed, whatever the scripts say.
    let report = &harness.state().loads.sessions[0].report;
    assert_eq!(
        (report.passed, report.total.failed, report.total.no_response),
        (false, 4, 4)
    );
    harness.get_by_label("4 of 4 requests failed.");
    screenshot(&mut harness, "load-unanswered");
    click(&mut harness, "Run again");
    assert!(harness.state().dialog.is_none());
    assert_eq!(harness.state().loads.sessions.len(), 2);
    until(&mut harness, settled);
}

#[test]
fn a_test_that_breaks_off_says_why() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let mut harness = testing(&path);
    let broken = process::Program {
        arguments: vec!["--no-such-option".into()],
        ..process::tests::program()
    };
    harness.state_mut().loads.use_program(broken);
    load(&mut harness, LoadCommand::SetUp(at(&[])));
    click(&mut harness, "Start test");
    until(&mut harness, settled);
    let session = &harness.state().loads.sessions[0];
    let Stage::Broken(reason) = &session.state else {
        panic!("it has a report")
    };
    assert!(reason.contains("no-such-option"), "{reason}");
    harness.get_by_label("The test did not take place");
    screenshot(&mut harness, "load-broken");
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn reports_are_kept_and_can_be_repeated() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let data = directory.path().join("data");
    let start = || {
        let mut app = RestmanApp::restored(Storage::new(data.clone()), None);
        app.loads.use_program(process::tests::program());
        app
    };
    let mut app = start();
    app.open(path);
    let mut harness = window(app);
    load(&mut harness, LoadCommand::SetUp(at(&[])));
    let form = form(&mut harness);
    (form.users, form.iterations, form.duration) = (2, "6".into(), String::new());
    form.limits.push(crate::load::form::LimitRow::new("p95"));
    form.limits[0].value = "0.001ms".into();
    click(&mut harness, "Start test");
    until(&mut harness, settled);
    harness.get_by_label_contains("The limit was broken. No request failed out of 18.");
    drop(harness);

    let mut harness = window(start());
    load(&mut harness, LoadCommand::SetUp(at(&[])));
    until(&mut harness, settled);
    let row = harness.get_by_label_contains("API, failed, today");
    row.click();
    harness.run_steps(3);
    let first = harness.state().loads.sessions[0].report.clone();
    assert_eq!((first.iterations, first.total.count), (6, 18));

    // Its settings are filled in again, and another test is just like it.
    let id = harness.state().loads.sessions[0].id;
    load(&mut harness, LoadCommand::Edit(id));
    let limits = super::loads::form(&mut harness).limits.clone();
    assert_eq!(limits[0].text(), "p95>0.001ms");
    click(&mut harness, "Start test");
    until(&mut harness, settled);
    let sessions = &harness.state().loads.sessions;
    assert_eq!((sessions.len(), sessions[0].report.iterations), (2, 6));

    let kept = || fs::read_dir(data.join("load-tests")).unwrap().count();
    assert_eq!(kept(), 2);
    // They may hold responses.
    #[cfg(unix)]
    for file in fs::read_dir(data.join("load-tests")).unwrap() {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.unwrap().metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    click(&mut harness, "More for this test");
    screenshot(&mut harness, "load-menu");
    click(&mut harness, "Delete…");
    click(&mut harness, "Delete");
    assert_eq!((harness.state().loads.sessions.len(), kept()), (1, 1));
}

/// A form for a fixed rate that ends early if requests fail.
fn rated(path: &Path) -> Harness<'static, RestmanApp> {
    let mut harness = testing(path);
    load(&mut harness, LoadCommand::SetUp(at(&[])));
    click(&mut harness, "For a fixed rate");
    let form = form(&mut harness);
    form.limits.push(crate::load::form::LimitRow::new("p95"));
    form.limits[0].value = "30s".into();
    (form.rate, form.most_users) = ("60/s".into(), 40);
    (form.duration, form.ramp_up) = ("2s".into(), "1s".into());
    form.limits.push(crate::load::form::LimitRow::new("failed"));
    form.limits[1].ends = true;
    harness.run_steps(3);
    let expected = "60 iterations per second for 2s, up to 40 users  ·  3 requests in each";
    harness.get_by_label_contains(expected);
    harness.get_by_label("At most");
    screenshot(&mut harness, "load-rate");
    scroll(&mut harness, 5000.0);
    screenshot(&mut harness, "load-limits");
    harness
}

#[test]
fn a_rate_and_an_early_end_are_set_up() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    rated(&path);
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_rate_is_kept() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let mut harness = rated(&path);
    click(&mut harness, "Start test");
    until(&mut harness, settled);
    let report = &harness.state().loads.sessions[0].report;
    let pace = report.pace.unwrap();
    // The rate grows for one second and stays for another.
    assert_eq!(pace.planned, 90);
    assert_eq!(report.settings["abort-if"][0], "failed>1%");
    assert_eq!(report.limits.len(), 2);
    harness.get_by_label_contains("60 iterations/s for 2s, at most 40 users");
    screenshot(&mut harness, "load-rate-done");
}

#[test]
fn the_form_becomes_a_command() {
    let directory = tempfile::tempdir().unwrap();
    let (_server, path) = slow_project(directory.path());
    let mut harness = testing(&path);
    load(&mut harness, LoadCommand::SetUp(at(&[0, 1])));
    let form = form(&mut harness);
    form.amount = crate::load::form::Amount::Stages;
    form.keep_user = true;
    form.advanced = true;
    harness.run_steps(3);
    screenshot(&mut harness, "load-stages");
    click(&mut harness, "More for these settings");
    harness.get_by_label("Copy command").click();
    harness.step();
    let commands = &harness.output().platform_output.commands;
    let copied = commands.iter().find_map(|command| match command {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    let copied = copied.unwrap();
    assert!(copied.starts_with("restman load "), "{copied}");
    for part in [
        "api.json",
        "--folder=Create",
        "--stage=30s:10",
        "--keep=user",
    ] {
        assert!(copied.contains(part), "{part}: {copied}");
    }
}
