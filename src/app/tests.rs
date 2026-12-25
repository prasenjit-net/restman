use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use restman_test_server::{Reply, Server};
use serde_json::{Value, json};
use std::{
    fs,
    time::{Duration, Instant},
};

const SHOP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/collection/tests/fixtures/shop.postman_collection.json"
);

fn window(app: RestmanApp) -> Harness<'static, RestmanApp> {
    let mut harness = Harness::builder()
        .with_size([1280.0, 760.0])
        .build_ui_state(|ui, app: &mut RestmanApp| app.show(ui), app);
    crate::platform::configure_fonts(&harness.ctx);
    crate::ui::theme::configure_ui(&harness.ctx);
    harness.run();
    harness
}

/// Save what the window shows into the folder named by `RESTMAN_SCREENSHOTS`.
fn screenshot(harness: &mut Harness<'_, RestmanApp>, name: &str) {
    if let Some(folder) = std::env::var_os("RESTMAN_SCREENSHOTS") {
        let path = Path::new(&folder).join(name).with_extension("png");
        harness.render().unwrap().save(path).unwrap();
    }
}

fn click(harness: &mut Harness<'_, RestmanApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(3);
}

/// Click a heading that the request above the reply has as well.
fn click_in_reply(harness: &mut Harness<'_, RestmanApp>, label: &str) {
    let lowest = harness
        .get_all_by_label(label)
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    lowest.unwrap().click();
    harness.run_steps(3);
}

fn command(harness: &mut Harness<'_, RestmanApp>, key: Key) {
    harness.key_press_modifiers(Modifiers::COMMAND, key);
    harness.run_steps(3);
}

fn wait_for_reply(harness: &mut Harness<'_, RestmanApp>) {
    let started = Instant::now();
    harness.run_steps(2);
    while harness.state().tabs.iter().any(|tab| tab.pending.is_some()) {
        assert!(started.elapsed() < Duration::from_secs(20), "no reply");
        std::thread::sleep(Duration::from_millis(10));
        harness.step();
    }
    harness.run();
}

/// A collection file whose requests go to the given server.
fn project(directory: &Path, base: &str, items: Value) -> PathBuf {
    let path = directory.join("api.json");
    let collection = json!({
        "info": {"name": "API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item": items,
        "variable": [{"key": "base", "value": base}]
    });
    fs::write(&path, format!("{collection:#}")).unwrap();
    path
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn opened(path: &Path) -> Harness<'static, RestmanApp> {
    let mut app = RestmanApp::default();
    app.open(path.into());
    assert_eq!(app.error, None);
    window(app)
}

fn script(listen: &str, source: &str) -> Value {
    json!({"listen": listen, "script": {"exec": [source]}})
}

#[test]
fn browsing_opens_previews_and_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shop.json");
    fs::copy(SHOP, &path).unwrap();
    let mut harness = opened(&path);
    assert!(harness.query_by_label("Create order").is_none());
    click(&mut harness, "Orders");
    click(&mut harness, "Create order");
    assert!(
        harness
            .query_all_by_value("{{base}}/orders/:region?dry=1")
            .next()
            .is_some()
    );
    for section in ["Auth", "Headers", "Body", "Pre-request", "Tests"] {
        harness.get_all_by_label(section).next().unwrap().click();
        harness.run();
    }
    screenshot(&mut harness, "browse");
    let requests: Vec<_> = harness
        .state()
        .collection
        .as_ref()
        .unwrap()
        .content()
        .requests()
        .iter()
        .map(|item| item.name.clone().unwrap())
        .collect();
    assert!(requests.len() > 1);
    let app = harness.state();
    assert_eq!(app.tabs.len(), 1);
    assert!(app.tabs[0].preview);
    assert!(app.dirty_files().is_empty());
    let document = &app.collection.as_ref().unwrap().file.document;
    assert_eq!(
        document.to_json().unwrap(),
        fs::read_to_string(SHOP).unwrap()
    );
}

#[test]
fn a_failed_open_keeps_the_current_collection() {
    let mut app = RestmanApp::default();
    app.open(SHOP.into());
    assert!(app.error.is_none());
    app.open("missing.json".into());
    assert!(app.error.as_ref().unwrap().contains("missing.json"));
    assert_eq!(app.collection.unwrap().content().name(), "Shop API");
}

#[test]
fn a_request_is_created_sent_and_saved() {
    let server = Server::start(|_| {
        Reply::new("201 Created", r#"{"id":7,"tags":["a","b"]}"#)
            .header("Content-Type", "application/json")
            .header("Set-Cookie", "sid=1; Path=/")
    });
    let directory = tempfile::tempdir().unwrap();
    let path = project(directory.path(), &server.url(), json!([]));
    let mut harness = opened(&path);
    command(&mut harness, Key::N);
    let id = harness.state().tabs[0].id;

    // Type into the focused address field, as a user would.
    let field = |name: &str| egui::Id::unique(("request", id)).with(name);
    harness
        .ctx
        .memory_mut(|memory| memory.request_focus(field("url")));
    harness.run_steps(2);
    for part in ["{{ba", "se}}/things/:kind", "?q=a b"] {
        harness.event(egui::Event::Text(part.into()));
        harness.run_steps(2);
    }
    harness.get_by_label("Send").click();
    wait_for_reply(&mut harness);
    screenshot(&mut harness, "reply");
    assert_eq!(server.received()[0].target, "/things/:kind?q=a%20b");
    let reply = harness.state().tabs[0].reply.as_ref().unwrap();
    assert_eq!(reply.response.as_ref().unwrap().status, 201);
    harness.get_by_label("201 Created");
    click(&mut harness, "Cookies");
    harness.get_by_label("sid");

    assert!(harness.state().collection.as_ref().unwrap().file.dirty);
    command(&mut harness, Key::S);
    assert!(harness.state().dirty_files().is_empty());
    let saved = read(&path);
    assert_eq!(
        saved["item"],
        json!([{"name": "New request", "request": {"method": "GET", "url": {
            "raw": "{{base}}/things/:kind?q=a b",
            "host": ["{{base}}"], "path": ["things", ":kind"],
            "query": [{"key": "q", "value": "a b"}],
            "variable": [{"key": "kind", "value": ""}]
        }}}])
    );
}

#[test]
fn script_variables_last_for_the_session_unless_kept() {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let items = json!([
        {"name": "Login", "request": "{{base}}/login", "event": [
            script("test", "pm.environment.set('token', 'abc'); pm.collectionVariables.set('n', 1); \
                pm.globals.set('g', 2); pm.test('ok', () => {}); pm.test('bad', () => pm.expect(1).to.eql(2)); \
                console.log('hello');")]},
        {"name": "Use", "request": "{{base}}/use/{{token}}/{{n}}/{{g}}"}
    ]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    let environment = directory.path().join("dev.json");
    fs::write(&environment, r#"{"name": "Dev", "values": []}"#).unwrap();
    harness.state_mut().open_environment(environment.clone());
    click(&mut harness, "Login");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    harness.get_by_label("1 failure");
    click_in_reply(&mut harness, "Tests");
    harness.run();
    harness.get_by_label("expected 1 to deeply equal 2");
    screenshot(&mut harness, "tests");
    click(&mut harness, "Console");
    harness.get_by_label("hello");

    click(&mut harness, "Use");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    assert_eq!(server.received()[1].target, "/use/abc/1/2");
    assert!(
        harness.state().dirty_files().is_empty(),
        "scripts do not touch files"
    );

    click(&mut harness, "Edit");
    harness.get_by_label("Set by scripts");
    screenshot(&mut harness, "environment");
    click(&mut harness, "Keep");
    assert!(harness.query_by_label("Set by scripts").is_none());
    command(&mut harness, Key::S);
    let values = read(&environment)["values"].clone();
    assert_eq!(
        values,
        json!([{"key": "token", "value": "abc", "enabled": true}])
    );
}

#[test]
fn unsaved_changes_and_foreign_edits_are_asked_about() {
    let directory = tempfile::tempdir().unwrap();
    let path = project(
        directory.path(),
        "http://h",
        json!([{"name": "A", "request": "u"}]),
    );
    let mut harness = opened(&path);
    let ctx = harness.ctx.clone();
    harness
        .state_mut()
        .apply(Command::Rename(vec![0], "B".into()), &ctx);
    harness.state_mut().apply(Command::Quit, &ctx);
    harness.run_steps(3);
    screenshot(&mut harness, "unsaved");
    click(&mut harness, "Cancel");
    assert!(harness.state().dialog.is_none());

    // Somebody else changes the file.
    let theirs = fs::read_to_string(&path)
        .unwrap()
        .replace("\"A\"", "\"Theirs\"");
    fs::write(&path, &theirs).unwrap();
    command(&mut harness, Key::S);
    harness.get_by_label("The file has changed on disk");
    assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
    click(&mut harness, "Save anyway");
    assert_eq!(read(&path)["item"][0]["name"], json!("B"));

    // With nothing left to save, a new collection starts right away.
    harness.state_mut().apply(Command::NewCollection, &ctx);
    harness.run_steps(3);
    assert!(harness.state().dialog.is_none());
    assert_eq!(harness.state().collection.as_ref().unwrap().file.path, None);
}

#[test]
fn tabs_follow_their_requests() {
    let directory = tempfile::tempdir().unwrap();
    let items = json!([
        {"name": "A", "request": "a"},
        {"name": "F", "item": [{"name": "B", "id": "b", "request": "b"}]},
        {"name": "C", "request": "c"}
    ]);
    let path = project(directory.path(), "http://h", items);
    let mut harness = opened(&path);
    let ctx = harness.ctx.clone();
    let app = harness.state_mut();
    for path in [vec![1, 0], vec![2]] {
        let subject = Subject::Item(path);
        app.apply(
            Command::Show {
                subject,
                preview: false,
            },
            &ctx,
        );
    }
    let subjects = |app: &RestmanApp| -> Vec<Subject> {
        app.tabs.iter().map(|tab| tab.subject.clone()).collect()
    };
    app.apply(
        Command::Move {
            from: vec![2],
            to: vec![0],
        },
        &ctx,
    );
    assert_eq!(
        subjects(app),
        [Subject::Item(vec![2, 0]), Subject::Item(vec![0])]
    );
    app.apply(Command::Duplicate(vec![2]), &ctx);
    let names: Vec<_> = app
        .collection
        .as_ref()
        .unwrap()
        .content()
        .item
        .iter()
        .map(|item| item.name().to_owned())
        .collect();
    assert_eq!(names, ["C", "A", "F", "F copy"]);
    let copied = app.collection.as_ref().unwrap().content().requests()[3];
    assert_eq!((copied.name.as_deref(), &copied.id), (Some("B"), &None));
    app.apply(Command::Delete(vec![2]), &ctx);
    assert_eq!(
        subjects(app),
        [Subject::Item(vec![0]), Subject::Item(vec![2])]
    );
    harness.run();
}

#[test]
fn a_cancelled_request_leaves_the_tab_ready() {
    let server = Server::start(|_| {
        std::thread::sleep(Duration::from_millis(400));
        Reply::new("200 OK", "")
    });
    let directory = tempfile::tempdir().unwrap();
    let items = json!([{"name": "Slow", "request": "{{base}}/"}]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    click(&mut harness, "Slow");
    command(&mut harness, Key::Enter);
    click(&mut harness, "Cancel");
    assert!(harness.state().tabs[0].pending.is_none());
    harness.get_by_label("Send");
    assert!(harness.state().tabs[0].reply.is_none());
}

#[test]
fn every_editor_opens_without_touching_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let modes = [
        json!({"mode": "raw"}),
        json!({"mode": "raw", "raw": "{\"a\": 1}", "options": {"raw": {"language": "json"}}}),
        json!({"mode": "urlencoded", "urlencoded": [{"key": "a", "value": "{{gone}}", "disabled": true}]}),
        json!({"mode": "formdata", "formdata": [
            {"key": "text", "value": "v", "type": "text"},
            {"key": "file", "type": "file", "src": "/tmp/a/rather/long/path/to/a/file.png"}]}),
        json!({"mode": "file"}),
        json!({"mode": "graphql"}),
        json!({"mode": "odd"}),
    ];
    let mut items: Vec<_> = modes
        .iter()
        .enumerate()
        .map(|(index, body)| {
            json!({"name": format!("Body {index}"), "request": {"method": "POST", "url": "u", "body": body}})
        })
        .collect();
    for scheme in ["noauth", "basic", "bearer", "apikey", "oauth2"] {
        items.push(json!({"name": scheme, "request": {"auth": {"type": scheme}, "url": "u"}}));
    }
    items.push(
        json!({"name": "Folder", "auth": {"type": "basic"}, "item": [
        {"name": "Inside", "request": "u"}]}),
    );
    let count = items.len();
    let path = project(directory.path(), "http://h", Value::Array(items));
    let mut harness = opened(&path);
    let ctx = harness.ctx.clone();
    let mut paths: Vec<ItemPath> = (0..count).map(|index| vec![index]).collect();
    paths.extend([vec![], vec![count - 1, 0]]);
    for path in paths {
        for section in [
            Section::Params,
            Section::Variables,
            Section::Auth,
            Section::Headers,
            Section::Body,
            Section::PreRequest,
            Section::Tests,
        ] {
            let subject = Subject::Item(path.clone());
            let app = harness.state_mut();
            app.apply(
                Command::Show {
                    subject,
                    preview: true,
                },
                &ctx,
            );
            let active = app.active;
            app.tabs[active].section = section;
            harness.run();
            if path == [3] && section == Section::Body {
                screenshot(&mut harness, "multipart");
            } else if path == [8] && section == Section::Auth {
                screenshot(&mut harness, "auth");
            } else if path.is_empty() && section == Section::Variables {
                screenshot(&mut harness, "collection");
            }
        }
    }
    let app = harness.state();
    assert!(app.dirty_files().is_empty());
    let document = &app.collection.as_ref().unwrap().file.document;
    assert_eq!(
        document.to_json().unwrap(),
        fs::read_to_string(&path).unwrap()
    );
}

#[test]
fn requests_are_reordered_by_dragging() {
    let directory = tempfile::tempdir().unwrap();
    let items = json!([
        {"name": "A", "request": "a"},
        {"name": "F", "item": []},
        {"name": "C", "request": "c"}
    ]);
    let path = project(directory.path(), "http://h", items);
    let mut harness = opened(&path);
    let mut drag = |from: &str, to: &str, height: f32| {
        let from = harness.get_by_label(from).rect().center();
        let row = harness.get_by_label(to).rect();
        let to = egui::pos2(row.center().x, row.top() + row.height() * height);
        harness.drag_at(from);
        harness.run_steps(2);
        harness.hover_at(from + egui::vec2(0.0, 12.0));
        harness.run_steps(2);
        harness.hover_at(to);
        harness.run_steps(2);
        harness.drop_at(to);
        harness.run_steps(2);
        let collection = harness.state().collection.as_ref().unwrap();
        serde_json::to_value(&collection.content().item).unwrap()
    };
    let names = |items: &Value| -> Vec<String> {
        let items = items.as_array().unwrap();
        items
            .iter()
            .map(|item| item["name"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(names(&drag("C", "A", 0.1)), ["C", "A", "F"]);
    let items = drag("A", "F", 0.5);
    assert_eq!(names(&items), ["C", "F"]);
    assert_eq!(names(&items[1]["item"]), ["A"]);
}

fn run_finished(harness: &mut Harness<'_, RestmanApp>) {
    let started = Instant::now();
    while matches!(harness.state().runner.state, State::Running(_)) {
        assert!(started.elapsed() < Duration::from_secs(20), "still running");
        std::thread::sleep(Duration::from_millis(10));
        harness.step();
    }
    harness.run();
}

fn focus_url(harness: &mut Harness<'_, RestmanApp>) {
    let app = harness.state();
    let id = egui::Id::unique(("request", app.tabs[app.active].id)).with("url");
    harness.ctx.memory_mut(|memory| memory.request_focus(id));
    harness.run_steps(2);
}

#[test]
fn curl_commands_are_imported_and_exported() {
    let directory = tempfile::tempdir().unwrap();
    let items = json!([{"name": "F", "item": [{"name": "A", "request": "http://h/a"}]}]);
    let path = project(directory.path(), "http://h", items);
    let mut harness = opened(&path);
    click(&mut harness, "F");
    click(&mut harness, "A");
    let ctx = harness.ctx.clone();
    harness.state_mut().apply(Command::AskImport, &ctx);
    harness.run_steps(3);
    let command = "curl 'http://h/new?x=1' \\\n -H 'X-A: 1' --proxy p --json '{\"a\":1}'";
    harness.event(egui::Event::Paste(command.into()));
    harness.run_steps(3);
    screenshot(&mut harness, "import");
    click(&mut harness, "Import");
    let app = harness.state();
    assert_eq!(app.tabs[app.active].subject, Subject::Item(vec![0, 1]));
    assert!(app.error.as_ref().unwrap().contains("--proxy"));
    let top = harness.get_by_label("Send").rect().top();
    assert!(top < 200.0, "the message pushes the request away: {top}");

    click(&mut harness, "Code");
    screenshot(&mut harness, "code");
    let Some(Dialog::Code { text, .. }) = &harness.state().dialog else {
        panic!("no code shown")
    };
    assert!(text.contains("--data-raw '{\"a\":1}'"), "{text}");
    click(&mut harness, "Python");
    harness.get_by_label("Copy").click();
    harness.run_steps(3);
    assert!(harness.state().dialog.is_none());

    // Pasted into an empty address, a command fills in the whole request.
    command_key_n_then_paste(&mut harness, command);
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    assert_eq!(item.request.method(), "POST");
    assert_eq!(item.request.url(), "http://h/new?x=1");
}

fn command_key_n_then_paste(harness: &mut Harness<'_, RestmanApp>, text: &str) {
    command(harness, Key::N);
    focus_url(harness);
    harness.event(egui::Event::Paste(text.into()));
    harness.run_steps(3);
}

#[test]
fn history_reopens_requests_as_they_were() {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let items = json!([{"name": "F", "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "t"}]},
        "item": [{"name": "A", "request": "{{base}}/a"}]}]);
    let path = project(directory.path(), &server.url(), items);
    let data = directory.path().join("data");
    let restored =
        |path: Option<PathBuf>| window(RestmanApp::restored(Storage::new(data.clone()), path));
    let mut harness = restored(Some(path.clone()));
    click(&mut harness, "F");
    click(&mut harness, "A");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    drop(harness);

    // The next session has the same collection and history.
    let mut harness = restored(None);
    assert_eq!(
        harness.state().collection.as_ref().unwrap().file.path,
        Some(path.clone())
    );
    click(&mut harness, "History");
    screenshot(&mut harness, "history");
    click(&mut harness, "{{base}}/a");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    let received = server.received();
    assert_eq!(received[1].header("authorization"), Some("Bearer t"));
    assert!(harness.state().dirty_files().is_empty());
    assert_eq!(harness.state().history.entries.len(), 2);

    // Once edited, closing it asks; saving puts it into the collection.
    focus_url(&mut harness);
    harness.event(egui::Event::Text("x".into()));
    harness.run_steps(2);
    command(&mut harness, Key::W);
    harness.get_by_label("Save your changes?");
    click(&mut harness, "Cancel");
    command(&mut harness, Key::S);
    let app = harness.state();
    assert_eq!(app.tabs[0].subject, Subject::Item(vec![1]));
    assert!(app.drafts.is_empty());
    assert_eq!(app.dirty_files().len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(data.join("history.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "history may hold credentials");
    }
}

#[test]
fn a_request_needs_no_collection() {
    let server = Server::accepting();
    let mut harness = window(RestmanApp::default());
    command(&mut harness, Key::N);
    focus_url(&mut harness);
    harness.event(egui::Event::Text(format!("{}/quick", server.url())));
    harness.run_steps(2);
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    assert_eq!(server.received()[0].target, "/quick");
    assert!(harness.state().collection.is_none());
}

#[test]
fn folders_run_with_data_and_results_can_be_inspected() {
    let server = Server::start(|request| match request.target.as_str() {
        "/x/2" => Reply::new("500 Internal Server Error", "broken"),
        _ => Reply::new("200 OK", "fine"),
    });
    let directory = tempfile::tempdir().unwrap();
    let test = "pm.test('works', () => pm.response.to.have.status(200)); console.log('row ' + pm.iterationData.get('n')); \
                pm.collectionVariables.set('last', pm.iterationData.get('n'));";
    let items = json!([
        {"name": "Outside", "request": "{{base}}/outside"},
        {"name": "Suite", "item": [
            {"name": "X", "request": "{{base}}/x/{{n}}", "event": [script("test", test)]},
            {"name": "Left out", "request": "{{base}}/left-out"},
            {"name": "Y", "request": "{{base}}/y"}]}
    ]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    let ctx = harness.ctx.clone();
    let data = directory.path().join("rows.csv");
    fs::write(&data, "n\n1\n2\n3\n").unwrap();
    let app = harness.state_mut();
    app.apply(Command::SetUpRun(vec![1]), &ctx);
    app.runner.load_data(data).unwrap();
    harness.run();
    click(&mut harness, "Left out");
    screenshot(&mut harness, "run-setup");
    click(&mut harness, "Run 2 requests");
    run_finished(&mut harness);
    let targets: Vec<_> = server
        .received()
        .iter()
        .map(|request| request.target.clone())
        .collect();
    assert_eq!(targets, ["/x/1", "/y", "/x/2", "/y", "/x/3", "/y"]);
    harness.get_by_label("1 failure");
    click(&mut harness, "Failed");
    click(&mut harness, "Suite / X");
    harness.get_by_label("500 Internal Server Error");
    click(&mut harness, "Console");
    screenshot(&mut harness, "run-results");
    let app = harness.state();
    assert!(app.console.iter().any(|entry| entry.line.text == "row 2"));
    harness.get_by_label("Show or hide the console").click();
    harness.run_steps(3);
    screenshot(&mut harness, "console");
    let app = harness.state();
    assert_eq!(
        app.collection.as_ref().unwrap().session["last"],
        Some(json!(3))
    );
    let finished = app.runner.results().unwrap().finished.as_ref().unwrap();
    assert_eq!(finished.summary.failures(), 1);
    assert!(
        finished
            .report
            .junit(&finished.summary)
            .contains("iteration 3")
    );
}

#[test]
fn a_stopped_run_keeps_its_results() {
    let server = Server::start(|_| {
        std::thread::sleep(Duration::from_millis(30));
        Reply::new("200 OK", "")
    });
    let directory = tempfile::tempdir().unwrap();
    let items = json!([{"name": "A", "request": "{{base}}/"}]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    let ctx = harness.ctx.clone();
    let app = harness.state_mut();
    app.apply(Command::SetUpRun(vec![]), &ctx);
    app.runner.iterations = 1000;
    app.apply(Command::StartRun, &ctx);
    let started = Instant::now();
    while harness.state().runner.results().unwrap().executions.len() < 2 {
        assert!(started.elapsed() < Duration::from_secs(20));
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    click(&mut harness, "Stop");
    harness.get_by_label("The run was stopped.");
    let count = server.received().len();
    std::thread::sleep(Duration::from_millis(150));
    assert!(server.received().len() <= count + 1, "requests went on");
    assert!(harness.state().runner.results().unwrap().finished.is_none());
}

#[test]
fn a_token_is_requested_from_the_auth_editor() {
    let server = Server::start(|request| match request.target.as_str() {
        "/token" if request.text().contains("scope=no") => {
            Reply::new("400 Bad Request", r#"{"error": "invalid_scope"}"#)
        }
        "/token" => Reply::new("200 OK", r#"{"access_token": "t0k", "expires_in": 3600}"#),
        _ => Reply::new("200 OK", ""),
    });
    let directory = tempfile::tempdir().unwrap();
    let params = |scope: &str| {
        json!([{"key": "grant_type", "value": "client_credentials"},
            {"key": "accessTokenUrl", "value": "{{base}}/token"},
            {"key": "clientId", "value": "id"}, {"key": "clientSecret", "value": "s"},
            {"key": "scope", "value": scope}])
    };
    let items = json!([
        {"name": "A", "request": {"url": "{{base}}/a", "auth": {"type": "oauth2", "oauth2": params("yes")}}},
        {"name": "B", "request": {"url": "{{base}}/b", "auth": {"type": "oauth2", "oauth2": params("no")}}}
    ]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    let get_token = |harness: &mut Harness<'_, RestmanApp>, name: &str| {
        click(harness, name);
        click(harness, "Auth");
        harness.get_by_label("Get new token").click();
        harness.run_steps(3);
        let started = Instant::now();
        while harness.state().token_request.is_some() {
            assert!(started.elapsed() < Duration::from_secs(20), "no token");
            std::thread::sleep(Duration::from_millis(10));
            harness.step();
        }
        harness.run();
    };
    get_token(&mut harness, "A");
    screenshot(&mut harness, "oauth2");
    harness.get_by_label_contains("Token received; expires in 59 min");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    let received = server.received();
    assert_eq!(received.len(), 2, "the token is used again");
    assert_eq!(received[1].header("authorization"), Some("Bearer t0k"));
    click(&mut harness, "Code");
    let Some(Dialog::Code { text, .. }) = &harness.state().dialog else {
        panic!("no code shown")
    };
    assert!(text.contains("Bearer t0k"), "{text}");
    click(&mut harness, "Cancel");
    click(&mut harness, "Forget token");
    assert!(harness.query_by_label_contains("Token received").is_none());

    get_token(&mut harness, "B");
    assert!(
        harness
            .state()
            .error
            .as_ref()
            .unwrap()
            .contains("invalid_scope")
    );
    assert!(
        harness.state().dirty_files().is_empty(),
        "tokens stay out of files"
    );
}

#[test]
fn settings_apply_to_requests_and_are_kept() {
    let proxy = Server::start(|_| Reply::new("200 OK", "from proxy"));
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let items = json!([{"name": "A", "request": "http://unknown.invalid/a"}]);
    let path = project(directory.path(), "", items);
    let restored = || {
        window(RestmanApp::restored(
            Storage::new(data.clone()),
            Some(path.clone()),
        ))
    };
    let mut harness = restored();
    let ctx = harness.ctx.clone();
    harness.state_mut().apply(Command::AskSettings, &ctx);
    harness.run_steps(3);
    click(&mut harness, "This one");
    click(&mut harness, "Add client certificate");
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "Address")
        .click();
    harness.run_steps(3);
    harness.event(egui::Event::Text(proxy.url()));
    harness.run_steps(3);
    screenshot(&mut harness, "settings");
    click(&mut harness, "Save");
    drop(harness);

    let mut harness = restored();
    assert_eq!(harness.state().settings.certificates.len(), 1);
    click(&mut harness, "A");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    assert_eq!(proxy.received()[0].target, "http://unknown.invalid/a");
}
