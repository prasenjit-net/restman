use restman_sandbox::*;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Default)]
struct Recorder {
    console: Vec<String>,
    assertions: Vec<Assertion>,
    sent: Vec<Value>,
    cookies: Vec<String>,
}

impl Host for Recorder {
    fn console(&mut self, level: &str, text: &str) {
        self.console.push(format!("{level}: {text}"));
    }

    fn assertion(&mut self, assertion: Assertion) {
        self.assertions.push(assertion);
    }

    async fn send(&mut self, request: Value) -> Result<HostReply, String> {
        self.sent.push(request.clone());
        if request.to_string().contains("refuse") {
            return Err("connection refused".into());
        }
        Ok(HostReply {
            response: json!({"code": 202, "status": "Accepted",
                             "stream": {"type": "Base64", "data": "eyJvayI6dHJ1ZX0="}}),
            cookies: json!([]),
        })
    }

    fn cookies(&mut self, method: &str, _arguments: &[Value]) -> Result<Value, String> {
        self.cookies.push(method.to_owned());
        Ok(json!([{"key": "sid", "value": "1", "domain": "h.test", "path": "/", "hostOnly": true}]))
    }
}

fn script(listen: &str, source: &str) -> Script {
    Script {
        listen: listen.into(),
        source: source.into(),
        context: json!({
            "request": {"url": "http://h.test/x", "method": "GET", "header": []},
            "response": {"code": 200, "status": "OK", "responseTime": 12,
                         "header": [{"key": "Content-Type", "value": "application/json"}],
                         "stream": {"type": "Base64", "data": "eyJhIjoxfQ=="}},
            "environment": {"name": "Dev", "values": [{"key": "e", "value": "old", "type": "any"}]},
            "data": {"row": 7},
        }),
        cursor: json!({"iteration": 1, "cycles": 3}),
        item_id: "id-1".into(),
        item_name: "Item".into(),
        item_path: vec!["Collection".into(), "Item".into()],
        owner: "Item".into(),
        timeout: Some(Duration::from_secs(20)),
    }
}

async fn run(source: &str) -> (Outcome, Recorder) {
    let mut host = Recorder::default();
    let mut sandbox = Sandbox::new().unwrap();
    let outcome = sandbox
        .execute(&script("test", source), &mut host)
        .await
        .unwrap();
    (outcome, host)
}

#[tokio::test]
async fn tests_report_passes_failures_and_skips() {
    let (outcome, host) = run(r#"
        pm.test('passes', () => {
            pm.response.to.have.status(200);
            pm.expect(pm.response.json()).to.eql({a: 1});
            pm.expect(pm.iterationData.get('row')).to.equal(7);
            pm.expect([pm.info.iteration, pm.info.requestName]).to.eql([1, 'Item']);
        });
        pm.test('fails', () => pm.expect(1).to.equal(2));
        pm.test.skip('skipped', () => {});
        pm.test('later', done => setTimeout(() => done(), 5));
        tests['legacy'] = responseCode.code === 200;
    "#)
    .await;
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    let mut summary: Vec<_> = host
        .assertions
        .iter()
        .map(|test| {
            (
                test.name.as_str(),
                test.skipped,
                test.failure.as_ref().map(ToString::to_string),
            )
        })
        .collect();
    summary.sort();
    assert_eq!(
        summary,
        [
            (
                "fails",
                false,
                Some("AssertionError: expected 1 to equal 2".into())
            ),
            ("later", false, None),
            ("legacy", false, None),
            ("passes", false, None),
            ("skipped", true, None),
        ]
    );
}

#[tokio::test]
async fn variables_and_the_next_request_come_back() {
    let (outcome, host) = run(r#"
        pm.environment.set('e', pm.environment.get('e') + pm.environment.name);
        pm.globals.set('g', {deep: [1]});
        pm.variables.set('l', 2);
        pm.execution.setNextRequest('Other');
        console.log('hello', {a: 1}, undefined);
    "#)
    .await;
    let value = |scope: &str| outcome.context[scope]["values"][0]["value"].clone();
    assert_eq!(value("environment"), json!("oldDev"));
    assert_eq!(value("globals"), json!({"deep": [1]}));
    assert_eq!(value("_variables"), json!(2));
    assert_eq!(outcome.context["return"]["nextRequest"], json!("Other"));
    assert_eq!(host.console, [r#"log: hello {"a":1} undefined"#]);
}

#[tokio::test]
async fn requests_and_cookies_go_through_the_host() {
    let (outcome, host) = run(r#"
        const reply = await pm.sendRequest({url: 'http://h.test/y', method: 'POST', body: {mode: 'raw', raw: 'x'}});
        console.log(reply.code, reply.json().ok);
        pm.sendRequest('http://refuse.test', (error, response) => console.log(error.message, response));
        pm.cookies.jar().get('http://h.test/', 'sid', (error, value) => console.log('cookie', value));
    "#)
    .await;
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(host.sent[0]["method"], json!("POST"));
    let mut console = host.console;
    console.sort();
    assert_eq!(
        console,
        [
            "log: 202 true",
            "log: connection refused undefined",
            "log: cookie 1"
        ]
    );
    assert_eq!(host.cookies, ["findCookies"]);
}

#[tokio::test]
async fn bundled_libraries_and_web_apis_work() {
    let (outcome, host) = run(r#"
        const _ = require('lodash'), CryptoJS = require('crypto-js'), cheerio = require('cheerio'),
              moment = require('moment'), csv = require('csv-parse/lib/sync'), uuid = require('uuid');
        const url = new URL('/p?a=1&b=x%20y', 'https://user@h.test:8443/base');
        url.searchParams.append('c', 'é&');
        url.hash = 'top';
        console.log(JSON.stringify([
            _.chunk([1, 2, 3], 2), CryptoJS.SHA256('a').toString().slice(0, 8),
            cheerio.load('<b>x</b>')('b').text(), moment(0).utc().format('YYYY'),
            csv('a,b\n1,2'), uuid.v4().length, crypto.randomUUID().length,
            Buffer.from('aé').toString('base64'), btoa('hi'), atob('aGk='),
            new TextDecoder().decode(new TextEncoder().encode('é')), xml2Json('<a><b>1</b></a>'),
            structuredClone({d: new Date(0)}).d.getTime(),
            url.href, url.host, url.searchParams.get('b'), new URLSearchParams({q: 'a b'}).toString(),
        ]));
    "#)
    .await;
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    let output: Value =
        serde_json::from_str(host.console.last().unwrap().strip_prefix("log: ").unwrap()).unwrap();
    assert_eq!(
        output,
        json!([
            [[1, 2], [3]], "ca978112", "x", "1970", [["a", "b"], ["1", "2"]], 36, 36,
            "YcOp", "aGk=", "hi", "é", {"a": {"b": "1"}}, 0,
            "https://user@h.test:8443/p?a=1&b=x+y&c=%C3%A9%26#top", "h.test:8443", "x y", "q=a+b"
        ])
    );
}

#[tokio::test]
async fn a_script_can_change_or_skip_its_request() {
    let mut host = Recorder::default();
    let mut sandbox = Sandbox::new().unwrap();
    let change = script(
        "prerequest",
        "pm.request.headers.add({key: 'X-New', value: '1'}); pm.request.url.query.add('q=2');",
    );
    let outcome = sandbox.execute(&change, &mut host).await.unwrap();
    assert_eq!(
        outcome.context["request"]["header"][0]["key"],
        json!("X-New")
    );
    assert_eq!(
        outcome.context["request"]["url"]["query"][0]["value"],
        json!("2")
    );
    let skip = script(
        "prerequest",
        "pm.execution.skipRequest(); console.log('unreachable');",
    );
    let outcome = sandbox.execute(&skip, &mut host).await.unwrap();
    assert!(outcome.skipped && outcome.failures.is_empty());
}

#[tokio::test]
async fn errors_and_endless_scripts_do_not_break_the_next_one() {
    let mut host = Recorder::default();
    let mut sandbox = Sandbox::new().unwrap();
    for (source, expected) in [
        ("nope.nope", "ReferenceError: nope is not defined"),
        ("throw 'text'", "Error: text"),
        ("this is not javascript", "SyntaxError"),
    ] {
        let outcome = sandbox
            .execute(&script("test", source), &mut host)
            .await
            .unwrap();
        let failures: Vec<_> = outcome.failures.iter().map(ToString::to_string).collect();
        assert_eq!(failures.len(), 1, "{source}: {failures:?}");
        assert!(failures[0].starts_with(expected), "{source}: {failures:?}");
    }
    for source in [
        "while (true) {}",
        "setInterval(() => {}, 5)",
        "setTimeout(() => { while (true) {} }, 1)",
    ] {
        let mut endless = script("test", source);
        endless.timeout = Some(Duration::from_millis(100));
        let outcome = sandbox.execute(&endless, &mut host).await.unwrap();
        assert_eq!(
            outcome.failures.len(),
            1,
            "{source}: {:?}",
            outcome.failures
        );
    }
    let after = sandbox
        .execute(&script("test", "pm.test('fine', () => {})"), &mut host)
        .await
        .unwrap();
    assert!(after.failures.is_empty());
    assert_eq!(host.assertions.last().unwrap().name, "fine");
}

#[tokio::test]
async fn scripts_cannot_reach_the_host() {
    let (outcome, host) = run(r#"
        const names = ['bridge', 'native', 'process', 'std', 'os', 'fetch', 'XMLHttpRequest', '__uvm_emit'];
        console.log(names.filter(name => { try { return typeof eval(name) !== 'undefined'; } catch (e) { return false; } }).join());
        const root = Function('return this')();
        console.log(typeof root?.bridge, typeof root?.std, typeof root?.os);
        try { console.log(typeof require('fs').readFileSync); } catch (e) { console.log('no fs'); }
    "#)
    .await;
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(
        host.console[1..],
        ["log: undefined undefined undefined", "log: undefined"]
    );
    println!("{}", host.console[0]);
}

#[tokio::test]
async fn users_of_one_engine_do_not_see_each_others_globals() {
    let mut host = Recorder::default();
    let mut sandbox = Sandbox::new().unwrap();
    for (user, source) in [
        (1, "count = 1; helper = () => `helped ${count}`;"),
        (2, "console.log(typeof count, typeof helper); count = 20;"),
        (1, "count += 1; console.log(helper());"),
        (
            2,
            "console.log(count); let own = 1; pm.sendRequest('http://h.test');",
        ),
        (0, "console.log(typeof count, typeof own); count = 5;"),
        (3, "console.log(typeof count);"),
        (0, "console.log(typeof count);"),
        (
            1,
            "console.log(helper(), typeof _, typeof pm, typeof require('lodash').map);",
        ),
        (2, "console.log(count);"),
    ] {
        sandbox.switch_user(user);
        let outcome = sandbox.execute(&script("test", source), &mut host).await;
        let failures = outcome.unwrap().failures;
        assert!(failures.is_empty(), "{failures:?}");
    }
    assert_eq!(
        host.console,
        [
            "log: undefined undefined",
            "log: helped 2",
            "log: 20",
            "log: undefined undefined",
            "log: undefined",
            "log: undefined",
            "log: helped 2 function object function",
            "log: 20",
        ]
    );
    host.console.clear();
    for user in [1, 2] {
        sandbox.forget_user(user);
        sandbox.switch_user(user);
        let source = script("test", "console.log(typeof count);");
        sandbox.execute(&source, &mut host).await.unwrap();
    }
    assert_eq!(host.console, ["log: undefined", "log: undefined"]);
}

#[tokio::test]
async fn checking_agrees_with_running() {
    for source in [
        "",
        "pm.test('a', () => {});",
        "const a = await Promise.resolve(1);",
        "with ({b: 1}) { b; }",
        "let y = 1; { let y = 2; }",
        "missing();",
        "let a; let a;",
        "import x from 'y'",
        "const x;",
        "a b",
        "pm.test('a', () => {",
        "'open",
    ] {
        let (outcome, _) = run(source).await;
        let refused = outcome.failures.iter().any(|f| f.kind == "SyntaxError");
        assert_eq!(check(source).is_some(), refused, "{source}");
    }
}

#[test]
fn syntax_errors_say_where_they_are() {
    // `|` is where the error is.
    for (marked, message) in [
        ("let a = 1;\nlet b = |;\n", "unexpected token"),
        ("let é = '😀'; |= 3", "unexpected token"),
        ("|😀 = 3", "unexpected character"),
        ("let a = 1;\r\nlet b = |'abc\r\nc();", "end of string"),
        ("pm.|", "expecting field name"),
        ("if (x) {\n  y();\n|", "unexpected token"),
    ] {
        let error = check(&marked.replace('|', "")).expect(marked);
        assert_eq!(error.at, marked.find('|').unwrap(), "{marked}: {error:?}");
        assert!(error.message.contains(message), "{error:?}");
    }
}

#[test]
fn checking_never_hangs() {
    let started = std::time::Instant::now();
    assert_eq!(check("}); while (true); (function () {"), None);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(check("let b = ;").is_some(), "it still works afterwards");
    // Too much for the engine, but not a mistake.
    assert_eq!(check(&"(".repeat(100_000)), None);
    assert!(check("let b = ;").is_some());
}
