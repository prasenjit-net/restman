//! Collection runs with scripts.
use restman_collection::Collection;
use restman_engine::*;
use restman_test_server::{Reply, Server};
use serde_json::{Value, json};

fn script(listen: &str, source: &str) -> Value {
    json!({"listen": listen, "script": {"exec": source.lines().collect::<Vec<_>>()}})
}

fn collection(base: &str, events: Value, items: Value) -> Collection {
    serde_json::from_value(json!({
        "info": {"name": "Suite", "schema": "s"}, "event": events, "item": items,
        "variable": [{"key": "base", "value": base}]
    }))
    .unwrap()
}

/// Run and describe the interesting events in order.
async fn log(collection: &Collection, options: &RunOptions) -> (Vec<String>, Summary) {
    let mut log = Vec::new();
    let mut variables = Variables {
        collection: Variables::collection_scope(&collection.variable),
        ..Variables::default()
    };
    let summary = run(collection, &mut variables, options, |event| match event {
        Event::RequestStarted { step } => log.push(format!("start {}", step.name())),
        Event::Console { text, .. } => log.push(format!("log {text}")),
        Event::Test { assertion } => log.push(match &assertion.failure {
            Some(failure) => format!("fail {}: {}", assertion.name, failure.message),
            None => format!("pass {}", assertion.name),
        }),
        Event::ScriptFailed { listen, failure } => log.push(format!("error {listen}: {failure}")),
        Event::Failed { failure } => log.push(format!("failed {failure}")),
        Event::Skipped => log.push("skipped".into()),
        Event::ScriptRequest { request, .. } => log.push(format!("sent {}", request.url.path())),
        _ => {}
    })
    .await
    .unwrap();
    (log, summary)
}

#[tokio::test]
async fn scripts_run_outside_in_and_share_state() {
    let server = Server::start(|request| {
        Reply::new("200 OK", format!("{{\"path\": \"{}\"}}", request.target))
            .header("Content-Type", "application/json")
            .header("Set-Cookie", "sid=42; Path=/")
    });
    let suite = collection(
        &server.url(),
        json!([
            script("prerequest", "pm.collectionVariables.set('order', 'c');"),
            script("test", "console.log('collection test');")
        ]),
        json!([{"name": "Folder",
            "event": [script("prerequest", "pm.variables.set('order', pm.variables.get('order') + 'f');")],
            "item": [{"name": "Get", "event": [
                script("prerequest", "pm.variables.set('order', pm.variables.get('order') + 'r');\n\
                    pm.request.headers.upsert({key: 'X-Order', value: '{{order}}'});\n\
                    pm.request.body.raw = 'changed {{order}}';"),
                script("test", "pm.test('response', () => {\n\
                      pm.expect(pm.response.json().path).to.eql('/x');\n\
                      pm.expect(pm.cookies.get('sid')).to.eql('42');\n\
                      pm.expect(pm.request.body.raw).to.eql('changed cfr');\n\
                      pm.expect(pm.request.url.getPath()).to.eql('/x');\n\
                      pm.expect(pm.request.headers.get('x-order')).to.eql('cfr');\n\
                    });\n\
                    const extra = await pm.sendRequest(pm.collectionVariables.get('base') + '/extra');\n\
                    pm.test('extra', () => pm.expect(extra).to.have.status(200));")
            ], "request": {"method": "POST", "url": "{{base}}/x", "body": {"mode": "raw", "raw": "old"}}}]}]),
    );
    let (log, summary) = log(&suite, &RunOptions::default()).await;
    assert_eq!(
        log,
        [
            "start Get",
            "log collection test",
            "pass response",
            "sent /extra",
            "pass extra"
        ]
    );
    assert_eq!(
        (summary.tests, summary.failures(), summary.requests),
        (2, 0, 2)
    );
    let received = &server.received()[0];
    assert_eq!(received.header("x-order"), Some("cfr"));
    assert_eq!(received.text(), "changed cfr");
}

#[tokio::test]
async fn scripts_steer_the_run() {
    let server = Server::accepting();
    let next = |name: &str| script("test", &format!("pm.execution.setNextRequest({name});"));
    let suite = collection(
        &server.url(),
        json!([]),
        json!([
            {"name": "A", "request": "{{base}}/a", "event": [next("'C'")]},
            {"name": "B", "request": "{{base}}/b"},
            {"name": "C", "request": "{{base}}/c", "event": [script("prerequest", "pm.execution.skipRequest();")]},
            {"name": "D", "request": "{{base}}/d", "event": [next("null")]},
            {"name": "E", "request": "{{base}}/e"}
        ]),
    );
    let (log, summary) = log(&suite, &RunOptions::default()).await;
    assert_eq!(log, ["start A", "start C", "skipped", "start D"]);
    assert_eq!(summary.requests, 2);
}

#[tokio::test]
async fn failures_are_counted_and_bail_stops() {
    let server = Server::accepting();
    let suite = collection(
        &server.url(),
        json!([]),
        json!([
            {"name": "A", "request": "{{base}}/a", "event": [
                script("prerequest", "missing();"),
                script("test", "pm.test('no', () => pm.expect(1).to.eql(2));")]},
            {"name": "B", "request": "{{gone}}/b", "event": [
                script("test", "pm.test('status', () => pm.response.to.have.status(200));")]}
        ]),
    );
    let (entries, summary) = log(&suite, &RunOptions::default()).await;
    assert_eq!(
        entries[..3],
        [
            "start A",
            "error prerequest: ReferenceError: missing is not defined",
            "fail no: expected 1 to deeply equal 2"
        ]
    );
    assert!(entries[5].starts_with("fail status"), "{entries:?}");
    assert_eq!(
        (
            summary.scripts_failed,
            summary.tests_failed,
            summary.requests_failed
        ),
        (1, 2, 1)
    );
    let options = RunOptions {
        bail: true,
        ..Default::default()
    };
    let (_, summary) = log(&suite, &options).await;
    assert_eq!(summary.requests, 1);
}

#[tokio::test]
async fn data_rows_drive_iterations() {
    let server = Server::accepting();
    let suite = collection(
        &server.url(),
        json!([]),
        json!([{"name": "A", "request": "{{base}}/{{name}}", "event": [
            script("test", "console.log(pm.info.iteration, pm.iterationData.get('n') + 1);")]}]),
    );
    let mut options = RunOptions {
        data: parse_data("name,n\nada,1\nbob,2\n").unwrap(),
        ..Default::default()
    };
    let (entries, _) = log(&suite, &options).await;
    assert_eq!(entries, ["start A", "log 0 2", "start A", "log 1 3"]);
    options.iterations = Some(3);
    log(&suite, &options).await;
    let paths: Vec<_> = server
        .received()
        .iter()
        .map(|request| request.target.clone())
        .collect();
    assert_eq!(paths, ["/ada", "/bob", "/ada", "/bob", "/bob"]);
}

#[tokio::test]
async fn scripts_can_manage_cookies_but_not_upload_files() {
    let server = Server::accepting();
    let suite = collection(
        &server.url(),
        json!([]),
        json!([{"name": "A", "request": "{{base}}/a", "event": [script("prerequest", "\
            const jar = pm.cookies.jar(), base = pm.variables.get('base');\n\
            await new Promise(done => jar.set(base, 'made', 'here', done));\n\
            await new Promise(done => jar.getAll(base, (error, list) => { console.log(list.map(c => c.name).join()); done(); }));\n\
            await pm.sendRequest({url: base + '/up', method: 'POST', body: {mode: 'file', file: {src: '/etc/hosts'}}});")]}]),
    );
    let (log, summary) = log(&suite, &RunOptions::default()).await;
    assert_eq!(
        log,
        [
            "start A",
            "log made",
            "log uploading files from scripts is not allowed",
            "sent /up"
        ]
    );
    assert_eq!(summary.failures(), 0);
    let received = server.received();
    assert!(received[0].body.is_empty());
    assert_eq!(received[1].header("cookie"), Some("made=here"));
}

#[tokio::test]
async fn single_sends_share_cookies_and_inherit_scripts() {
    let server = Server::start(|_| Reply::new("200 OK", "").header("Set-Cookie", "a=1; Path=/"));
    let suite = collection(
        &server.url(),
        json!([script(
            "prerequest",
            "pm.environment.set('seen', pm.info.requestName);"
        )]),
        json!([{"name": "Same", "request": "{{base}}/1"}, {"name": "Same", "request": "{{base}}/2"}]),
    );
    let jar = CookieJar::default();
    let mut variables = Variables {
        collection: Variables::collection_scope(&suite.variable),
        ..Variables::default()
    };
    let items = suite.requests();
    for item in [items[1], items[0]] {
        let options = RunOptions {
            cookies: jar.clone(),
            ..Default::default()
        };
        let summary = send(&suite, item, &mut variables, &options, |_| {}).await;
        assert_eq!(summary.unwrap().failures(), 0);
    }
    assert_eq!(variables.environment["seen"], json!("Same"));
    let received = server.received();
    assert_eq!(received[0].target, "/2");
    assert_eq!(received[1].header("cookie"), Some("a=1"));
    let url = server.url().parse().unwrap();
    let cookies = jar.matching(&url);
    assert_eq!(cookies[0].name, "a");
    jar.remove(&cookies[0]);
    assert!(jar.matching(&url).is_empty());
}
