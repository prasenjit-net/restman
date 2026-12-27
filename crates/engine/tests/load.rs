//! Many users at once: how many, for how long, and what they share.
use restman_collection::Collection;
use restman_engine::*;
use restman_test_server::{Received, Reply, Server};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    thread,
    time::{Duration, Instant},
};

fn collection(items: Value) -> Collection {
    let info = json!({"name": "Load", "schema": ""});
    serde_json::from_value(json!({"info": info, "item": items})).unwrap()
}

fn script(listen: &str, source: &str) -> Value {
    json!({"listen": listen, "script": {"exec": source}})
}

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn users(count: usize) -> Profile {
    Profile::ramps(count, Duration::ZERO, Duration::ZERO, None)
}

fn users_for(count: usize, duration: Duration) -> LoadOptions {
    LoadOptions {
        profile: Profile::ramps(count, Duration::ZERO, Duration::ZERO, Some(duration)),
        iterations: None,
        ..LoadOptions::default()
    }
}

fn test(items: Value, options: &LoadOptions) -> LoadResult {
    let collection = collection(items);
    let variables = Variables::default();
    load(
        &collection,
        &variables,
        options,
        &Stop::default(),
        |_| {},
        |_| {},
    )
    .unwrap()
}

/// Answers after 50 ms, or as many as the address says.
fn slow() -> Server {
    Server::start(|request| {
        let wait = request.target.trim_start_matches('/').parse();
        thread::sleep(millis(wait.unwrap_or(50)));
        Reply::new("200 OK", "ok")
    })
}

fn header(request: &Received, name: &str) -> String {
    request.header(name).unwrap_or_default().to_owned()
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn users_work_at_the_same_time_and_share_the_iterations() {
    let server = slow();
    let options = LoadOptions {
        profile: users(20),
        iterations: Some(100),
        ..LoadOptions::default()
    };
    let started = Instant::now();
    let result = test(json!([{"name": "a", "request": server.url()}]), &options);
    // One after another, these would take 5 seconds.
    assert!(started.elapsed() < millis(3000), "{:?}", started.elapsed());
    assert_eq!((result.total.count, result.iterations), (100, 100));
    assert_eq!((result.total.failed, result.stopped), (0, false));
    assert_eq!(server.received().len(), 100);
    assert_eq!(result.total.statuses[&200], 100);
    assert_eq!(result.total.received, 200);
    assert!(result.total.times.percentile(50.0) >= millis(50));
    // Each user opened a connection and kept it.
    let connections: HashSet<_> = server.received().iter().map(|r| r.connection).collect();
    assert_eq!(connections.len(), 20);
    assert_eq!(result.total.connecting.count(), 20);
    let counted: u64 = result.timeline.iter().map(|point| point.count).sum();
    assert_eq!(counted, 100);
    assert_eq!(result.timeline[0].users, 20);
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn tests_end_by_time_by_iterations_of_each_user_and_on_request() {
    let server = slow();
    let items = json!([{"name": "a", "request": server.url()}]);

    let result = test(items.clone(), &users_for(4, millis(1200)));
    assert_eq!(result.duration, millis(1200));
    assert!(
        (20..=96).contains(&result.total.count),
        "{}",
        result.total.count
    );
    assert_eq!(
        result.total.unfinished, 0,
        "the grace period is long enough"
    );
    assert!(!result.stopped);

    let options = LoadOptions {
        profile: users(3),
        iterations: None,
        iterations_per_user: Some(4),
        ..LoadOptions::default()
    };
    assert_eq!(test(items.clone(), &options).total.count, 12);

    let stop = Stop::default();
    let mut reports = 0;
    let result = load(
        &collection(items),
        &Variables::default(),
        &users_for(2, Duration::from_secs(600)),
        &stop,
        |_| {},
        |progress| {
            reports += 1;
            assert_eq!(progress.users, 2);
            assert!(progress.total.count > 0);
            stop.set();
        },
    )
    .unwrap();
    assert!(result.stopped && reports >= 1);
    assert!(result.duration < Duration::from_secs(5));
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn requests_that_take_too_long_after_the_end_are_given_up() {
    let server = slow();
    let options = LoadOptions {
        grace: millis(200),
        ..users_for(3, millis(300))
    };
    let started = Instant::now();
    let url = format!("{}/3000", server.url());
    let result = test(json!([{"name": "a", "request": url}]), &options);
    assert!(started.elapsed() < millis(2500));
    assert_eq!((result.total.count, result.total.unfinished), (0, 3));
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn loops_and_skipped_requests_do_not_outlast_the_test() {
    let server = Server::accepting();
    let next = script("test", "pm.execution.setNextRequest('again');");
    let skip = script("prerequest", "pm.execution.skipRequest();");
    for (event, sends) in [(next, true), (skip, false)] {
        let items = json!([{"name": "again", "request": server.url(), "event": [event]}]);
        let started = Instant::now();
        let result = test(items, &users_for(2, millis(500)));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(result.total.count > 0, sends);
    }
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn users_come_and_go_as_the_stages_say() {
    let server = slow();
    let stage = |time, users| Stage {
        duration: millis(time),
        users,
    };
    let options = LoadOptions {
        profile: Profile::stages(&[stage(1000, 10), stage(1000, 10), stage(1000, 0)]),
        iterations: None,
        ..LoadOptions::default()
    };
    let result = test(json!([{"name": "a", "request": server.url()}]), &options);
    let users: Vec<_> = result.timeline.iter().map(|point| point.users).collect();
    assert_eq!(users.iter().max(), Some(&10));
    let counts: Vec<_> = result.timeline.iter().map(|point| point.count).collect();
    assert!(counts[0] < counts[1] && counts[2] < counts[1], "{counts:?}");
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn only_missing_answers_and_scripts_make_a_request_fail() {
    let server = Server::start(|request| match request.target.as_str() {
        "/none" => Reply::none(),
        _ => Reply::new("503 Service Unavailable", "busy"),
    });
    let url = |path: &str| format!("{}{path}", server.url());
    let failing = "pm.test('is fine', () => pm.response.to.have.status(200));
                   pm.test('is here', () => {}); pm.test.skip('later', () => {});";
    let items = json!([
        {"name": "status", "request": url("/")},
        {"name": "test", "request": url("/secret?token=1"), "event": [script("test", failing)]},
        {"name": "error", "request": url("/"), "event": [script("test", "missing.call();")]},
        {"name": "before", "request": url("/"), "event": [script("prerequest", "missing.call();")]},
        {"name": "none", "request": url("/none"), "event": [script("test", failing)]},
        {"name": "refused", "request": "http://127.0.0.1:1/"},
        {"name": "by script", "request": url("/"),
         "event": [script("test", &format!("pm.sendRequest('{}');", url("/")))]},
    ]);
    let options = LoadOptions {
        profile: users(2),
        iterations: Some(30),
        keep_bodies: true,
        ..LoadOptions::default()
    };
    let result = test(items, &options);
    let failed: Vec<_> = result
        .requests
        .iter()
        .map(|request| request.failed)
        .collect();
    assert_eq!(failed, [0, 30, 30, 0, 30, 30, 0]);
    let missing = result.requests.iter().map(|request| request.no_response);
    assert_eq!(missing.collect::<Vec<_>>(), [0, 0, 0, 0, 30, 30, 0]);
    assert_eq!((result.total.count, result.total.failed), (210, 120));
    assert_eq!(result.total.statuses[&503], 150);
    assert_eq!(result.by_scripts.count, 30);
    assert_eq!(result.requests[3].script_errors, 30);

    let test = &result.requests[1];
    let count = |name: &str, passed, failed, skipped| TestStats {
        name: name.into(),
        passed,
        failed,
        skipped,
    };
    assert_eq!(
        test.tests,
        [
            count("is fine", 0, 30, 0),
            count("is here", 30, 0, 0),
            count("later", 0, 0, 30)
        ]
    );
    assert_eq!(test.reasons.len(), 1);
    assert_eq!(test.reasons[0].test.as_deref(), Some("is fine"));
    assert_eq!(test.failures.len(), 20, "examples are limited");
    let example = &test.failures[0];
    assert_eq!(example.url, url("/secret"), "the query may hold secrets");
    assert_eq!(
        (example.status, example.body.as_deref()),
        (Some(503), Some("busy"))
    );
    assert!(example.reasons[0].starts_with("is fine: expected response to have status"));
    // The scripts failed as well, but the cause is what counts.
    assert_eq!(result.requests[4].reasons.len(), 1);
    assert_eq!(result.requests[4].reasons[0].kind, ReasonKind::NoResponse);
    assert_eq!(result.requests[2].reasons[0].kind, ReasonKind::Script);
}

/// Sets a variable, a cookie and a global, and sends what it finds.
fn leaky(server: &Server) -> Value {
    let before = "pm.variables.set('seen', [
        typeof leaked, pm.environment.get('mine') || '-', pm.globals.get('mine') || '-',
        pm.collectionVariables.get('mine') || '-', pm.variables.get('own') || '-',
    ].join());";
    let after = "leaked = 1; pm.variables.set('own', 'x');
        for (const scope of [pm.environment, pm.globals, pm.collectionVariables]) scope.set('mine', 'x');";
    let request = |name: &str| {
        json!({"name": name,
               "request": {"url": server.url(), "header": [{"key": "Seen", "value": "{{seen}}"}]},
               "event": [script("prerequest", before), script("test", after)]})
    };
    json!([request("first"), request("second")])
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn iterations_start_clean_unless_users_keep_their_things() {
    let clean = "undefined,-,-,-,-";
    let full = "number,x,x,x,x";
    for (keep, first) in [(Keep::Iteration, clean), (Keep::User, full)] {
        let server =
            Server::start(|_| Reply::new("200 OK", "").header("Set-Cookie", "sid=1; Path=/"));
        // Several users on every engine.
        let options = LoadOptions {
            profile: users(40),
            iterations: None,
            iterations_per_user: Some(3),
            keep,
            ..LoadOptions::default()
        };
        let result = test(leaky(&server), &options);
        assert_eq!((result.total.count, result.total.failed), (240, 0));
        // A user has one connection, so it tells whose request it was.
        let mut positions = std::collections::HashMap::new();
        for request in server.received() {
            let position = positions.entry(request.connection).or_insert(0);
            let expected = match *position {
                0 => clean,
                position if position % 2 == 1 => full,
                _ => first,
            };
            assert_eq!(header(&request, "seen"), expected, "{keep:?} {position}");
            let cookie = if expected == clean { "" } else { "sid=1" };
            assert_eq!(header(&request, "cookie"), cookie);
            *position += 1;
        }
        assert_eq!(positions.len(), 40);
    }
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_setup_runs_once_and_everyone_builds_on_it() {
    let server = Server::start(|request| match request.target.as_str() {
        "/login" => Reply::new("200 OK", "secret").header("Set-Cookie", "sid=7; Path=/"),
        "/broken" => Reply::new("500 Oops", ""),
        _ => Reply::new("200 OK", ""),
    });
    let url = |path: &str| format!("{}{path}", server.url());
    let items = json!([
        {"name": "Log in", "item": [{"name": "get token", "request": url("/login"),
            "event": [script("test", "pm.environment.set('token', pm.response.text());")]}]},
        {"name": "Broken", "request": url("/broken"),
         "event": [script("test", "pm.test('works', () => pm.response.to.have.status(200));")]},
        {"name": "Use", "request": {"url": url("/use"),
            "header": [{"key": "Token", "value": "{{token}}"}]}},
    ]);
    let mut options = LoadOptions {
        profile: users(5),
        iterations: Some(20),
        setup: Some("Log in".into()),
        ..LoadOptions::default()
    };
    options.run.folders = vec!["Log in".into(), "Use".into()];
    let result = test(items.clone(), &options);
    assert_eq!((result.requests.len(), result.total.count), (1, 20));
    let received = server.received();
    assert_eq!(received.len(), 21);
    for request in &received[1..] {
        assert_eq!(request.target, "/use");
        assert_eq!(header(request, "token"), "secret");
        assert_eq!(header(request, "cookie"), "sid=7");
    }

    options.setup = Some("Broken".into());
    let mut failures = 0;
    let outcome = load(
        &collection(items),
        &Variables::default(),
        &options,
        &Stop::default(),
        |event| {
            failures += usize::from(
                matches!(event, Event::Test { assertion } if assertion.failure.is_some()),
            )
        },
        |_| {},
    );
    assert!(matches!(outcome, Err(LoadError::Setup)));
    assert_eq!((failures, server.received().len()), (1, 22));
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn data_rows_are_handed_out_in_turn() {
    let server = Server::accepting();
    let item = json!([{"name": "a", "request": {"url": server.url(),
        "header": [{"key": "Row", "value": "{{row}}"}]},
        "event": [script("prerequest", "pm.request.headers.add({key: 'Number', value: String(pm.info.iteration)});")]}]);
    let mut options = LoadOptions {
        profile: users(4),
        iterations: Some(20),
        ..LoadOptions::default()
    };
    options.run.data = (0..10)
        .map(|row| Scope::from([("row".to_owned(), json!(row))]))
        .collect();
    test(item, &options);
    let mut rows: Vec<_> = server.received().iter().map(|r| header(r, "row")).collect();
    let numbers: HashSet<_> = server
        .received()
        .iter()
        .map(|r| header(r, "number"))
        .collect();
    rows.sort();
    let expected: Vec<_> = (0..20).map(|row| (row / 2).to_string()).collect();
    assert_eq!(rows, expected);
    assert_eq!(numbers.len(), 20, "every iteration has its own number");
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn one_token_is_fetched_for_everyone() {
    let server = Server::start(|request| match request.target.as_str() {
        "/token" => {
            thread::sleep(millis(100));
            Reply::new("200 OK", r#"{"access_token": "abc", "expires_in": 3600}"#)
        }
        _ => Reply::new("200 OK", ""),
    });
    let param = |key: &str, value: &str| json!({"key": key, "value": value, "type": "string"});
    let auth = json!({"type": "oauth2", "oauth2": [
        param("grant_type", "client_credentials"),
        param("accessTokenUrl", &format!("{}/token", server.url())),
        param("clientId", "id"), param("clientSecret", "secret"),
    ]});
    let items = json!([{"name": "a", "request": {"url": server.url(), "auth": auth}}]);
    let options = LoadOptions {
        profile: users(30),
        iterations: Some(60),
        ..LoadOptions::default()
    };
    let result = test(items, &options);
    assert_eq!((result.total.count, result.total.failed), (60, 0));
    let received = server.received();
    let tokens = received.iter().filter(|r| r.target == "/token").count();
    assert_eq!((tokens, received.len()), (1, 61));
    assert!(
        received
            .iter()
            .skip(1)
            .all(|r| header(r, "authorization") == "Bearer abc")
    );
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn busy_scripts_do_not_make_responses_look_slow() {
    let server = Server::accepting();
    let busy = "const end = Date.now() + 40; while (Date.now() < end);";
    let items = json!([{"name": "a", "request": server.url(), "event": [script("test", busy)]}]);
    // More users than engines, so that answers have to wait.
    let result = test(items, &users_for(60, millis(2000)));
    assert!(result.total.count > 10);
    let median = result.total.times.percentile(50.0);
    assert!(median < millis(25), "{median:?}");
    assert!(result.total.scripts >= millis(40) * result.total.count as u32);
    assert!(result.waited > 0.1, "{}", result.waited);
}

#[test]
#[ignore = "a load test, run by make load-tests"]
fn a_fixed_rate_does_not_depend_on_the_server() {
    let server = slow();
    let at_rate = |per_second, users| LoadOptions {
        rate: Some(Profile::rate(
            per_second,
            Duration::ZERO,
            Duration::ZERO,
            Some(millis(1000)),
        )),
        ..users_for(users, millis(1000))
    };
    let items = json!([{"name": "a", "request": server.url()}]);
    let result = test(items, &at_rate(40.0, 100));
    let pace = result.pace.unwrap();
    assert_eq!(pace.planned, 40);
    // A busy computer may be too late for the last ones.
    assert!((36..=40).contains(&pace.started), "{}", pace.started);
    assert_eq!(result.iterations, pace.started);
    // Two or three are busy, more on a slow computer. Idle ones do not count.
    let busy = result.timeline.iter().map(|point| point.users).max();
    assert!(busy <= Some(40), "{busy:?}");

    // Two users cannot keep up, which is not blamed on the responses.
    let items = json!([{"name": "a", "request": format!("{}/300", server.url())}]);
    let result = test(items, &at_rate(20.0, 2));
    let pace = result.pace.unwrap();
    assert_eq!(pace.planned, 20);
    assert!((2..=8).contains(&pace.started), "{}", pace.started);
    assert!(pace.late > 0 && pace.late < pace.started, "{}", pace.late);
    assert!(pace.delays.max() > millis(200), "{:?}", pace.delays.max());
    assert_eq!(result.total.count, pace.started);

    // The number of iterations may end it first.
    let options = LoadOptions {
        iterations: Some(5),
        ..at_rate(50.0, 10)
    };
    let items = json!([{"name": "a", "request": server.url()}]);
    let pace = test(items, &options).pace.unwrap();
    assert_eq!((pace.planned, pace.started), (5, 5));
}
