use super::*;
use restman_sandbox::{Assertion, Host, HostReply, Sandbox, Script};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const BODY: &str = r#"{"user": {"name": "Ada", "age": 36, "first-name": "A"},
    "items": [{"id": 1}, {"id": 2, "sku": "x"}], "tags": ["a"], "": 0}"#;

/// What is around the scripts of these tests.
struct World {
    after: bool,
    variables: Variables,
    requests: Vec<String>,
    body: BodyText,
    headers: Vec<(String, String)>,
}

impl World {
    fn new(after: bool) -> Self {
        let mut variables = Variables::default();
        let scope = |values: &[(&str, &str)]| -> Scope {
            let values = values.iter();
            values
                .map(|(name, value)| ((*name).into(), json!(value)))
                .collect()
        };
        variables.environment = scope(&[("token", "abc"), ("host", "api.test")]);
        variables.collection = scope(&[("host", "other"), ("version", "2")]);
        variables.globals = scope(&[("trace", "on")]);
        variables.secret.insert("token".into());
        Self {
            after,
            variables,
            requests: vec!["Log in".into(), "Say \"hi\"".into()],
            body: BodyText::new(None, BODY.as_bytes()),
            headers: vec![("Content-Type".into(), "application/json".into())],
        }
    }

    fn around(&self) -> Surroundings<'_> {
        Surroundings {
            after: self.after,
            variables: &self.variables,
            requests: &self.requests,
            body: Some(&self.body),
            headers: &self.headers,
        }
    }
}

/// What is offered at `|`.
fn offered(marked: &str) -> Vec<Choice> {
    let cursor = marked.rfind('|').expect(marked);
    let text = [&marked[..cursor], &marked[cursor + 1..]].concat();
    let choices = choices(&text, cursor, &World::new(true).around());
    choices.map_or(Vec::new(), |(_, choices)| choices)
}

fn names(marked: &str) -> Vec<String> {
    offered(marked)
        .into_iter()
        .map(|choice| choice.name)
        .collect()
}

/// The text after choosing something, with `|` for the cursor or around what is
/// selected.
fn chosen(marked: &str, name: &str) -> String {
    let text = marked.replacen('|', "", 1);
    let offered = offered(marked);
    let choice = offered.iter().find(|choice| choice.name == name);
    let edit = &choice
        .unwrap_or_else(|| panic!("{name} in {offered:?}"))
        .edit;
    let mut text = edit.apply(&text);
    if !edit.selection.is_empty() {
        text.insert(edit.selection.end, '|');
    }
    text.insert(edit.selection.start, '|');
    text
}

#[test]
fn members_are_offered_after_a_dot() {
    assert_eq!(names("pm.|")[..2], ["response", "test"]);
    assert_eq!(names("pm.coll|"), ["collectionVariables"]);
    assert_eq!(
        names("pm\n  .info\n  .iter|"),
        ["iteration", "iterationCount"]
    );
    assert_eq!(names("pm.response.to.be.rate|"), ["rateLimited"]);
    assert_eq!(names("pm.expect(f(a, [1])).to.not.be.unde|"), ["undefined"]);
    assert_eq!(names("pm.expect(1).to.be.a('x').and.|")[0], "be");
    assert_eq!(names("pm?.response?.headers.g|"), ["get"]);
    assert_eq!(names("pm['response'].js|"), ["json"]);
    assert_eq!(names("(pm.response).js|"), ["json"]);
    assert_eq!(names("pm.test.sk|"), ["skip"]);
    assert_eq!(names("new Date().toI|"), ["toISOString"]);
    assert_eq!(names("Date.no|"), ["now"]);
    assert_eq!(names("'a'.toUp|"), ["toUpperCase"]);
    assert_eq!(names("`a ${pm.info.requestN|} b`"), ["requestName"]);
    assert_eq!(names("`a ${pm.info.requestN|"), ["requestName"]);
    assert_eq!(
        names("require('crypto-js').SHA25|"),
        ["SHA256", "HmacSHA256"]
    );
    assert_eq!(names("x = /[\"']/; pm.resp|"), ["response"]);
    for none in [
        "|",
        "pm|",
        "pm.info|",
        "pm.missing.|",
        "foo.|",
        "// pm.|",
        "/* pm.|",
        "/pm.|",
        "'pm.|'",
        "`pm.|",
        "`${1} pm.|",
        "1.|",
        "}.|",
        ").|",
        ".|",
        "?.|",
        "pm.response().|",
    ] {
        assert_eq!(names(none), [""; 0], "{none}");
    }
}

#[test]
fn some_things_only_exist_in_one_kind_of_script() {
    let offered = |text: &str, after: bool| -> usize {
        let choices = choices(text, text.len(), &World::new(after).around());
        choices.map_or(0, |(_, choices)| choices.len())
    };
    assert_eq!(
        [true, false].map(|after| offered("pm.respo", after)),
        [1, 0]
    );
    assert_eq!(
        [true, false].map(|after| offered("pm.response.", after) > 0),
        [true, false]
    );
    assert_eq!(
        [true, false].map(|after| offered("pm.execution.skip", after)),
        [0, 1]
    );
}

#[test]
fn choosing_a_function_calls_it() {
    assert_eq!(chosen("pm.response.js|", "json"), "pm.response.json()|");
    assert_eq!(
        chosen("pm.response.js|on.x", "json"),
        "pm.response.json()|.x"
    );
    assert_eq!(chosen("pm.ex|", "expect"), "pm.expect(|)");
    assert_eq!(chosen("pm.ex|(1)", "expect"), "pm.expect|(1)");
    assert_eq!(
        chosen("pm.environment.g|", "get"),
        "pm.environment.get(\"|\")"
    );
    assert_eq!(chosen("req|", "require"), "require(\"|\")");
    assert_eq!(
        chosen("if (a) {\n    pm.te|", "test"),
        "if (a) {\n    pm.test(\"|\", () => {\n        \n    })"
    );
    assert_eq!(
        chosen("pm.expect(1).to.be.a|", "a"),
        "pm.expect(1).to.be.a(\"|\")"
    );
    assert_eq!(names("pm.expect(1).to.be.a|('x')"), [""; 0], "complete");
}

#[test]
fn fields_come_from_the_last_response() {
    let all = names("pm.response.json().|");
    assert_eq!(all, ["user", "items", "tags", ""]);
    let choice = &offered("pm.response.json().user.na|")[0];
    assert_eq!(
        (choice.name.as_str(), choice.value.as_deref()),
        ("name", Some("\"Ada\""))
    );
    assert_eq!(names("JSON.parse(responseBody).us|"), ["user"]);
    assert_eq!(names("JSON.parse(pm.response.text()).us|"), ["user"]);
    assert_eq!(names("pm.response.json().items[0].|"), ["id", "sku"]);
    assert_eq!(names("pm.response.json().items[i].s|"), ["sku"]);
    assert_eq!(names("pm.response.json()['user'].ag|"), ["age"]);
    assert_eq!(names("pm.response.json()['us|']"), ["user"]);
    assert_eq!(names("pm.response.json().items.find(x).s|"), ["sku"]);
    assert_eq!(names("pm.response.json().items.filter(x)[0].s|"), ["sku"]);
    assert_eq!(names("pm.response.json().items.le|"), ["length"]);
    assert_eq!(
        names("pm.response.json().user.name.trim().startsW|"),
        ["startsWith"]
    );
    assert_eq!(names("pm.response.json().user.age.toF|"), ["toFixed"]);
    let odd = "pm.response.json().user.fir|";
    assert_eq!(
        chosen(odd, "first-name"),
        "pm.response.json().user[\"first-name\"]|"
    );
    let odd = "pm.response.json().user?.fir|";
    assert_eq!(
        chosen(odd, "first-name"),
        "pm.response.json().user?.[\"first-name\"]|"
    );
    assert_eq!(
        chosen("pm.response.json()['us|er']", "user"),
        "pm.response.json()['user'|]"
    );
    assert_eq!(
        names("pm.sendRequest('u', (e, r) => { r.json().|"),
        [""; 0],
        "another response"
    );
    let mut world = World::new(true);
    world.body = BodyText::new(None, b"plain");
    assert_eq!(
        choices("pm.response.json().", 19, &world.around()),
        Some((19, vec![]))
    );
}

#[test]
fn names_are_followed_to_their_values() {
    // Each offers `sku` or nothing.
    for (known, script) in [
        (
            true,
            "const r = pm.response; const b = r.json(); b.items[0].|",
        ),
        (true, "var b = pm.response.json()\nvar i = b.items\ni[0].|"),
        (true, "let b; b = pm.response.json(); b.items[0].|"),
        (true, "const b = pm.response.json() || {}; b.items[0].|"),
        (true, "const { items } = pm.response.json(); items[0].|"),
        (
            true,
            "const { user, items: list } = pm.response.json(); list[0].|",
        ),
        (
            true,
            "const b = pm.response.json(); b.items.forEach(i => { i.|",
        ),
        (
            true,
            "const b = pm.response.json(); b.items.forEach(i => { i.| }); after();",
        ),
        (
            true,
            "pm.expect(pm.response.json().items.every((i) => i.|)).to.be.true",
        ),
        (
            true,
            "pm.response.json().items.filter(function (i, n) { return i.|",
        ),
        (
            true,
            "pm.response.json().items.reduce((sum, i) => sum + i.|",
        ),
        (
            true,
            "pm.response.json().items.map(({ id }) => id); for (const i of pm.response.json().items) { i.|",
        ),
        (
            true,
            "pm.test('a', () => { const b = pm.response.json(); f(b.items[0].|",
        ),
        (true, "let i = 1; i = pm.response.json().items[0]; i.|"),
        (
            false,
            "pm.test('a', () => { const i = pm.response.json().items[0]; }); i.|",
        ),
        (false, "pm.response.json().items.map(i => i); i.|"),
        (
            false,
            "for (const i of pm.response.json().items) { f(); } i.|",
        ),
        (
            false,
            "const i = pm.response.json().items[0]; { const i = 1; i.|",
        ),
        (false, "const i = pm.response.json().items[0]; f((i) => i.|"),
        (false, "const i = pm.response.json().items[0] + 1; i.|"),
        (false, "const i = i.items; i.|"),
        (false, "f({ i: pm.response.json().items[0] }); i.|"),
    ] {
        let found = names(script).iter().any(|name| name == "sku");
        assert_eq!(found, known, "{script}: {:?}", names(script));
    }
    for answer in [
        "pm.sendRequest('u', (error, r) => { r.cod|",
        "pm.sendRequest('u', function (error, r) { r.cod|",
        "const r = await pm.sendRequest('u'); r.cod|",
        "(await pm.sendRequest('u')).cod|",
        "pm.sendRequest('u').then(r => r.cod|",
        "pm.sendRequest('u').then(async (r) => { r.cod|",
    ] {
        assert_eq!(names(answer), ["code"], "{answer}");
    }
    assert_eq!(names("pm.sendRequest('u').cod|"), [""; 0], "not awaited");
}

#[test]
fn names_that_were_given_are_offered() {
    let script = "const total = 1; let { userId } = f(); function toText(toEntry) { to|";
    assert_eq!(names(script), ["toEntry", "toText", "total"]);
    assert_eq!(names("try { } catch (error) { er|"), ["error"]);
    assert_eq!(names("const total = 1; { const tone = 2; } to|"), ["total"]);
    assert_eq!(names("con|")[0], "console");
    assert_eq!(names("encodeU|"), ["encodeURIComponent"]);
    for none in [
        "c|",
        "const con|",
        "function con|",
        "12co|",
        "console|",
        "unknown|",
    ] {
        assert_eq!(names(none), [""; 0], "{none}");
    }
}

#[test]
fn strings_are_completed_by_what_they_name() {
    assert_eq!(names("pm.environment.get('|')"), ["host", "token"]);
    assert_eq!(names("pm.collectionVariables.get(\"|"), ["host", "version"]);
    assert_eq!(names("pm.globals.has(`|`)"), ["trace"]);
    let all = offered("pm.variables.get('|')");
    let all: Vec<_> = all
        .iter()
        .map(|choice| (choice.name.as_str(), choice.kind, choice.value.as_deref()))
        .collect();
    let expected = [
        ("host", "environment", Some("api.test")),
        ("token", "environment", None),
        ("trace", "globals", Some("on")),
        ("version", "collection", Some("2")),
    ];
    assert_eq!(all, expected);
    assert_eq!(
        names("const env = pm.environment; env.set('to|', 1)"),
        ["token"]
    );
    assert_eq!(names("require('mom|')"), ["moment"]);
    assert_eq!(names("pm.response.headers.get('|')"), ["Content-Type"]);
    assert_eq!(
        names("pm.response.to.have.header('cont|')"),
        ["Content-Type"]
    );
    assert_eq!(names("pm.expect(1).to.be.an('arr|')"), ["array"]);
    assert_eq!(
        chosen("pm.environment.get('ho|')", "host"),
        "pm.environment.get('host'|)"
    );
    assert_eq!(
        chosen("pm.environment.get('ho|st')", "host"),
        "pm.environment.get('host'|)"
    );
    assert_eq!(
        chosen("pm.environment.get('ho|", "host"),
        "pm.environment.get('host'|"
    );
    assert_eq!(
        chosen("pm.execution.setNextRequest(\"s|\")", "Say \"hi\""),
        "pm.execution.setNextRequest(\"Say \\\"hi\\\"\"|)"
    );
    for none in [
        "pm.environment.get('host|')",
        "pm.environment.set('a', '|')",
        "pm.environment.get(f + '|')",
        "f('|')",
        "'|'",
        "pm.request.headers.get('|')",
    ] {
        assert_eq!(names(none), [""; 0], "{none}");
    }
    let world = World::new(true);
    let filled = |text: &str| has_references(text, text.len(), &world.around());
    assert!(filled("pm.variables.replaceIn('{{ho"));
    assert!(!filled("pm.sendRequest('{{ho"));
    assert!(!filled("pm.variables.replaceIn({{ho"));
}

#[test]
fn snippets_start_a_statement() {
    let tests = names("sta|");
    assert_eq!(tests, ["test status"]);
    assert!(names("a();\n  tes|").contains(&"test header".into()));
    assert_eq!(names("f(tes|"), [""; 0]);
    assert_eq!(names("skip|"), [""; 0], "only before the request");
    assert_eq!(
        chosen("{\n  sta|", "test status"),
        "{\n  pm.test(\"Status is 200\", () => {\n    pm.response.to.have.status(|200|);\n  });"
    );
}

#[test]
fn calls_are_explained() {
    let world = World::new(true);
    let hint = |marked: &str| {
        let cursor = marked.find('|').unwrap();
        let hint = hint(&marked.replacen('|', "", 1), cursor, &world.around())?;
        Some((hint.name, hint.takes[hint.current], hint.start))
    };
    assert_eq!(hint("pm.environment.set(|)"), Some(("set", "name", 19)));
    assert_eq!(
        hint("pm.environment.set('a, b', f(1, 2), |"),
        None,
        "too many"
    );
    assert_eq!(
        hint("pm.environment.set('a, b', |"),
        Some(("set", "value", 19))
    );
    assert_eq!(hint("console.log(1, 2, 3|"), Some(("log", "...values", 12)));
    assert_eq!(hint("pm.test('a', () => { |"), None);
    assert_eq!(hint("pm.test('a', () => { f(|"), None);
    assert_eq!(hint("pm.response.json(|"), None, "takes nothing");
    assert_eq!(hint("if (|"), None);
    assert_eq!(hint("(|"), None);

    let explained = |marked: &str| {
        let at = marked.find('|').unwrap();
        explain(&marked.replacen('|', "", 1), at, &world.around()).map(|found| found.title)
    };
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(explained("pm.environment.g|et('a')"), text("get(name)"));
    assert_eq!(explained("p|m.environment"), text("pm"));
    assert_eq!(explained("pm.response.json().user.na|me"), text("name"));
    assert_eq!(explained("pm.info| "), text("info"));
    for none in ["let pm; p|m", "'p|m'", "// p|m", "pm.no|pe", "pm |", "|"] {
        assert_eq!(explained(none), None, "{none}");
    }
}

#[test]
fn syntax_errors_are_explained() {
    for (script, place, message) in [
        ("let a = 1;\nlet b = ;", ";", "Unexpected ';'"),
        (
            "pm.test('a', () => {\n  f();\n",
            "{",
            "This { is not closed",
        ),
        ("f(1", "(", "This ( is not closed"),
        ("f('abc);\ng();", "'abc);", "This text has no closing quote"),
        ("f(); /* abc\n", "/* abc", "This comment is not closed"),
        ("pm.\n", "", "Expected a name after the dot"),
        ("let one two", "two", "Expected"),
        (
            "f({{ base }} + '/a');",
            "{{ base }}",
            "Scripts get variables with pm.variables.get(\"base\")",
        ),
    ] {
        let problem = problem(script).expect(script);
        assert!(
            problem.message.starts_with(message),
            "{script}: {problem:?}"
        );
        assert_eq!(
            &script[problem.range.clone()],
            place,
            "{script}: {problem:?}"
        );
    }
    assert_eq!(problem("const a = await pm.sendRequest('{{x}}');"), None);
    assert_eq!(problem("if (a) {{ b(); }}"), None);
}

/// Nothing may fail, whatever is there.
#[test]
fn every_position_is_safe() {
    let world = World::new(true);
    let script = "const { a, b: [c] } = pm.response.json(); // é\n\
        a?.forEach(({ x }, i) => { `é${pm.info[`${i}`]}` + /[/é]/g.test(x) });\n\
        for (const y of b) y.z(1)[0]('é').f; new Date; new Date().x; await await pm;\n\
        ))]}} . . ?. ( [ { => = , : function ( const let x = x = x; x. \"open";
    for (at, _) in script.char_indices().chain([(script.len(), ' ')]) {
        for text in [script, &script[at..], &script[..at]] {
            let at = if text.len() == script.len() {
                at
            } else {
                text.len()
            };
            choices(text, at, &world.around());
            hint(text, at, &world.around());
            explain(text, at, &world.around());
            problem(text);
        }
    }
    let brackets = ["(".repeat(20_000), "pm".into(), ")".repeat(20_000)].concat();
    for deep in [brackets + ".", "await ".repeat(20_000) + "(pm)."] {
        choices(&deep, deep.len(), &world.around());
    }
    let deep = "a = a.b;".repeat(3000) + "a.";
    assert_eq!(choices(&deep, deep.len(), &world.around()).unwrap().1, []);
}

/// What there is an example of in the sandbox, for every kind.
const EXAMPLES: &[(Kind, &str)] = &[
    (Kind::Pm, "pm"),
    (Kind::Info, "pm.info"),
    (Kind::Environment, "pm.environment"),
    (Kind::Globals, "pm.globals"),
    (Kind::Collection, "pm.collectionVariables"),
    (Kind::Variables, "pm.variables"),
    (Kind::Row, "pm.iterationData"),
    (Kind::Request, "pm.request"),
    (Kind::Url, "pm.request.url"),
    (Kind::Query, "pm.request.url.query"),
    (Kind::RequestBody, "pm.request.body"),
    (Kind::RequestHeaders, "pm.request.headers"),
    (Kind::Response, "pm.response"),
    (Kind::Answer, "(await pm.sendRequest('http://h.test'))"),
    (Kind::ResponseHeaders, "pm.response.headers"),
    (
        Kind::AnswerHeaders,
        "(await pm.sendRequest('http://h.test')).headers",
    ),
    (Kind::Cookies, "pm.cookies"),
    (Kind::Jar, "pm.cookies.jar()"),
    (Kind::Execution, "pm.execution"),
    (Kind::Location, "pm.execution.location"),
    (Kind::Test, "pm.test"),
    (Kind::ResponseIs, "pm.response.to.be"),
    (Kind::ResponseHas, "pm.response.to.have"),
    (Kind::ResponseWhich, "pm.response.to"),
    (Kind::ResponseAnd, "pm.response.to.have.status(200)"),
    (Kind::Expected, "pm.expect(1)"),
    (Kind::Assertion, "pm.expect(1).to"),
    (Kind::Console, "console"),
    (Kind::Json, "JSON"),
    (Kind::Object, "Object"),
    (Kind::Math, "Math"),
    (Kind::DateClass, "Date"),
    (Kind::Date, "new Date()"),
    (Kind::Crypto, "require('crypto-js')"),
    (Kind::Encodings, "require('crypto-js').enc"),
    (Kind::Encoding, "require('crypto-js').enc.Hex"),
    (Kind::Digest, "require('crypto-js').MD5('a')"),
    (Kind::Promise, "Promise.resolve()"),
    (Kind::Text, "''"),
    (Kind::BodyText, "pm.response.text()"),
    (Kind::Number, "1"),
    (Kind::List, "[]"),
];

#[derive(Default)]
struct Printed {
    text: Vec<String>,
    warnings: Vec<String>,
}

impl Host for Printed {
    fn console(&mut self, level: &str, text: &str) {
        let kept = match level {
            "warn" => &mut self.warnings,
            _ => &mut self.text,
        };
        kept.push(text.to_owned());
    }

    fn assertion(&mut self, _: Assertion) {}

    async fn send(&mut self, _: Value) -> Result<HostReply, String> {
        Ok(HostReply {
            response: json!({"code": 200, "status": "OK", "responseTime": 1}),
            cookies: json!([]),
        })
    }

    fn cookies(&mut self, _: &str, _: &[Value]) -> Result<Value, String> {
        Ok(json!([]))
    }
}

/// What a script in the real sandbox prints.
async fn printed(after: bool, source: String) -> Printed {
    let request = json!({"url": "http://h.test:80/a?b=c", "method": "POST",
        "header": [{"key": "A", "value": "b"}], "body": {"mode": "raw", "raw": "x"}});
    let response = json!({"code": 200, "status": "OK", "responseTime": 1, "responseSize": 2,
        "header": [], "stream": {"type": "Base64", "data": "e30="}});
    let mut context = json!({"request": request, "environment": {"name": "Dev", "values": []}});
    if after {
        context["response"] = response;
    }
    let script = Script {
        listen: if after { "test" } else { "prerequest" }.into(),
        source,
        context,
        cursor: json!({"iteration": 0, "cycles": 1}),
        item_id: "id".into(),
        item_name: "Item".into(),
        item_path: vec!["Item".into()],
        owner: "Item".into(),
        timeout: Some(std::time::Duration::from_secs(20)),
    };
    let mut host = Printed::default();
    let outcome = Sandbox::new()
        .unwrap()
        .execute(&script, &mut host)
        .await
        .unwrap();
    assert_eq!(outcome.failures, []);
    host
}

#[tokio::test]
async fn the_catalogue_is_what_the_sandbox_has() {
    let mut source = String::new();
    let mut check = |value: &str, name: &str, function: bool, chai: bool| {
        // Asking for an assertion makes it, and it might fail.
        let kind = match (chai, function) {
            (true, _) => String::new(),
            (_, true) => format!(" && typeof it['{name}'] === 'function'"),
            (_, false) => format!(" && typeof it['{name}'] !== 'function'"),
        };
        source += &format!(
            "{{ const it = Object({value}); if (!('{name}' in it{kind})) console.log(`{value}: {name}`); }}\n"
        );
    };
    for (kind, value) in EXAMPLES {
        let chai = matches!(
            kind,
            Kind::ResponseIs
                | Kind::ResponseHas
                | Kind::ResponseWhich
                | Kind::ResponseAnd
                | Kind::Expected
                | Kind::Assertion
        );
        for member in api::members(*kind) {
            // Lodash and the like can be called, and have members as well.
            check(value, member.name, member.takes.is_some(), chai);
        }
    }
    for member in api::GLOBALS {
        let kind = match (member.takes.is_some(), member.name) {
            (_, "_" | "Date" | "Object") | (true, _) => "=== 'function'",
            _ => "!== 'function'",
        };
        let name = member.name;
        source += &format!(
            "{name}.some; if (typeof {name} === 'undefined' || !(typeof {name} {kind})) console.log('{name}');\n"
        );
    }
    for (name, _) in api::MODULES {
        source += &format!("if (!require('{name}')) console.log('require {name}');\n");
    }
    let out = printed(true, source).await;
    assert_eq!(out.text, [""; 0], "missing or of another kind");
    // Nothing is offered that the sandbox warns about.
    let old = api::GLOBALS.iter().filter(|member| member.old);
    let old: Vec<_> = old.map(|member| format!("\"{}\"", member.name)).collect();
    for warning in &out.warnings {
        assert!(old.iter().any(|name| warning.contains(name)), "{warning}");
    }
    assert_eq!(out.warnings.len(), 3);
    let source = "console.log(typeof pm.response, typeof pm.execution.skipRequest)";
    assert_eq!(
        printed(false, source.into()).await.text,
        ["undefined function"]
    );
}

/// Every kind has an example, or is not checked for a reason.
#[test]
fn all_kinds_are_checked() {
    let mut kinds: BTreeSet<String> = BTreeSet::new();
    let tables = EXAMPLES.iter().flat_map(|(kind, _)| api::members(*kind));
    for member in tables.chain(api::GLOBALS) {
        if let api::Gives::A(kind) | api::Gives::Promised(kind) = member.gives {
            kinds.insert(format!("{kind:?}"));
        }
        kinds.extend(member.has.map(|kind| format!("{kind:?}")));
    }
    for (kind, _) in EXAMPLES {
        kinds.remove(&format!("{kind:?}"));
    }
    assert_eq!(kinds, BTreeSet::from(["Any".into()]));
}

/// A new version of the sandbox may have more to offer.
#[tokio::test]
async fn nothing_in_pm_is_forgotten() {
    let source = "const own = Object.getOwnPropertyNames;
        for (const at of [pm, Object.getPrototypeOf(pm)]) own(at).forEach(name => console.log(name));";
    let known: BTreeSet<_> = api::members(Kind::Pm)
        .map(|member| member.name.to_owned())
        .collect();
    let mut found: BTreeSet<_> = printed(true, source.into())
        .await
        .text
        .into_iter()
        .collect();
    found.remove("constructor");
    // Restman does not show what it draws.
    found.remove("visualizer");
    assert_eq!(found, known);
}
