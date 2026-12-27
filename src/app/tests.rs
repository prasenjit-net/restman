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

/// The id of the first collection a new app opens.
const FIRST: u64 = GLOBALS + 2;

/// An item of the first collection.
fn at(path: &[usize]) -> Place {
    Place::new(FIRST, path.to_vec())
}

fn window(app: RestmanApp) -> Harness<'static, RestmanApp> {
    sized_window(app, [1280.0, 760.0])
}

fn sized_window(app: RestmanApp, size: [f32; 2]) -> Harness<'static, RestmanApp> {
    let sharp = std::env::var_os("RESTMAN_SCREENSHOTS").is_some();
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(if sharp { 2.0 } else { 1.0 })
        .with_context_setup(|ctx| {
            crate::platform::configure_fonts(ctx);
            crate::ui::theme::configure_ui(ctx);
        })
        .build_ui_state(|ui, app: &mut RestmanApp| app.show(ui), app);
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

/// The request as code, in the pane on the right.
fn code(harness: &Harness<'_, RestmanApp>) -> String {
    let preview = harness.state().preview.as_ref();
    preview.unwrap().code.clone().unwrap()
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
    let requests: Vec<_> = harness.state().collections[0]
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
    let document = &app.collections[0].file.document;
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
    assert_eq!(app.collections[0].content().name(), "Shop API");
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

    assert!(harness.state().collections[0].file.dirty);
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

    click(&mut harness, "Environments");
    click(&mut harness, "Edit Dev");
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
        .apply(Command::Rename(at(&[0]), "B".into()), &ctx);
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
    assert_eq!(harness.state().collections[1].file.path, None);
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
        let subject = Subject::Item(at(&path));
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
            collection: FIRST,
            from: vec![2],
            to: vec![0],
        },
        &ctx,
    );
    assert_eq!(
        subjects(app),
        [Subject::Item(at(&[2, 0])), Subject::Item(at(&[0]))]
    );
    app.apply(Command::Duplicate(at(&[2])), &ctx);
    let names: Vec<_> = app.collections[0]
        .content()
        .item
        .iter()
        .map(|item| item.name().to_owned())
        .collect();
    assert_eq!(names, ["C", "A", "F", "F copy"]);
    let copied = app.collections[0].content().requests()[3];
    assert_eq!((copied.name.as_deref(), &copied.id), (Some("B"), &None));
    app.apply(Command::Delete(at(&[2])), &ctx);
    assert_eq!(
        subjects(app),
        [Subject::Item(at(&[0])), Subject::Item(at(&[2]))]
    );
    harness.run_steps(3);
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
            let subject = Subject::Item(at(&path));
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
    let document = &app.collections[0].file.document;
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
        let collection = &harness.state().collections[0];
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
    assert_eq!(app.tabs[app.active].subject, Subject::Item(at(&[0, 1])));
    assert!(app.error.as_ref().unwrap().contains("--proxy"));
    let top = harness.get_by_label("Send").rect().top();
    assert!(top < 200.0, "the message pushes the request away: {top}");

    screenshot(&mut harness, "code");
    let text = code(&harness);
    assert!(text.contains("--data-raw '{\"a\":1}'"), "{text}");
    click(&mut harness, "Python");
    assert!(code(&harness).starts_with("import requests"));
    click(&mut harness, "Copy code");
    harness.get_by_label("Python copied");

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
    assert_eq!(harness.state().collections[0].file.path, Some(path.clone()));
    harness
        .get_by_role_and_label(egui::accesskit::Role::Tab, "History")
        .click();
    harness.run_steps(3);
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
    assert_eq!(app.tabs[0].subject, Subject::Item(at(&[1])));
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
    assert!(harness.state().collections.is_empty());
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
    app.apply(Command::SetUpRun(at(&[1])), &ctx);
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
    assert_eq!(app.collections[0].session["last"], Some(json!(3)));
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
    app.apply(Command::SetUpRun(at(&[])), &ctx);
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
    let text = code(&harness);
    assert!(text.contains("Bearer t0k"), "{text}");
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
    for label in ["This one", "Add client certificate"] {
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        click(&mut harness, label);
    }
    harness.run();
    let role = egui::accesskit::Role::TextInput;
    let address = harness.get_by_role_and_label(role, "Address");
    address.scroll_to_me();
    harness.run();
    harness.get_by_role_and_label(role, "Address").click();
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

/// A list of objects, in a collection with some folders and an environment.
fn showcase(directory: &Path, size: [f32; 2]) -> Harness<'static, RestmanApp> {
    let body = json!({
        "data": [
            {"id": "shp_7Kd2", "status": "in_transit", "destination": "Rotterdam, NL", "weight": 412.5},
            {"id": "shp_7Kd9", "status": "in_transit", "destination": "Oakland, US", "weight": 1280},
            {"id": "shp_7Kf1", "status": "customs_hold", "destination": "Gdańsk, PL", "eta": null}
        ],
        "page": {"limit": 4, "total": 1386, "next": "shp_7Kg4"}
    });
    let body = body.to_string();
    let server = Server::start(move |_| {
        std::thread::sleep(Duration::from_millis(30));
        Reply::new("200 OK", body.as_str()).header("Content-Type", "application/json")
    });
    let request = |method: &str, name: &str| json!({"name": name, "request": {"method": method, "url": "{{base}}/v2/shipments"}});
    let tests = "pm.test('Status code is 200', () => pm.response.to.have.status(200));\n\
                 pm.test('Has data', () => pm.expect(pm.response.json().data).to.be.an('array'));";
    let items = json!([
        {"name": "Shipments", "item": [
            {"name": "List shipments", "event": [script("test", tests)], "request": {
                "method": "GET",
                "header": [{"key": "Accept", "value": "application/json"}],
                "url": {
                    "raw": "{{base}}/v2/shipments?status=in_transit&limit=4",
                    "host": ["{{base}}"], "path": ["v2", "shipments"],
                    "query": [
                        {"key": "status", "value": "in_transit", "description": "Filter by state"},
                        {"key": "limit", "value": "4", "description": "Page size, 100 at most"},
                        {"key": "carrier", "value": "norrland", "disabled": true,
                         "description": "Only this carrier"}
                    ]
                }}},
            request("GET", "Get shipment"),
            {"name": "Create shipment", "request": {
                "method": "POST", "url": "{{base}}/v2/shipments",
                "body": {"mode": "raw", "options": {"raw": {"language": "json"}},
                    "raw": "{\n  \"carrier\": \"Tidewater Rail\",\n  \"weight\": 240,\n  \"fragile\": false\n}"}}},
            request("PATCH", "Update destination"),
            request("DELETE", "Cancel shipment")
        ]},
        {"name": "Carriers", "item": [request("GET", "List carriers"), request("PUT", "Replace")]}
    ]);
    let path = directory.join("shipping.json");
    let collection = json!({
        "info": {"name": "Shipping API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item": items
    });
    fs::write(&path, collection.to_string()).unwrap();
    let environment = directory.join("staging.json");
    let values = json!([
        {"key": "base", "value": server.url(), "enabled": true},
        {"key": "requestId", "value": "stg-8812", "enabled": true}
    ]);
    let content = json!({"name": "Staging", "values": values});
    fs::write(&environment, content.to_string()).unwrap();
    let mut app = RestmanApp::default();
    app.open(path);
    app.open_environment(environment);
    let mut harness = sized_window(app, size);
    let ctx = harness.ctx.clone();
    let folder = Command::ToggleFolder(at(&[0]));
    harness.state_mut().apply(folder, &ctx);
    for path in [vec![0, 2], vec![0, 0]] {
        let subject = Subject::Item(at(&path));
        let command = Command::Show {
            subject,
            preview: false,
        };
        harness.state_mut().apply(command, &ctx);
    }
    harness.run_steps(2);
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    harness
}

fn wait(harness: &mut Harness<'_, RestmanApp>) {
    harness.run_steps(6);
}

#[test]
fn a_reply_can_be_folded_and_tabulated() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [1440.0, 900.0]);
    screenshot(&mut harness, "showcase");
    assert_eq!(
        harness
            .state()
            .preview
            .as_ref()
            .unwrap()
            .code
            .as_ref()
            .unwrap()
            .lines()
            .count(),
        2
    );
    click(&mut harness, "Collapse $.data[0]");
    harness.get_by_label("Expand $.data[0]");
    assert_eq!(harness.state().tabs[1].reply_view.folded.len(), 1);
    screenshot(&mut harness, "folded");
    click(&mut harness, "Table");
    harness.get_by_label("\"Gdańsk, PL\"");
    screenshot(&mut harness, "table");
    command(&mut harness, Key::Backslash);
    click(&mut harness, "Pretty");
    wait(&mut harness);
    screenshot(&mut harness, "across");
    assert!(harness.state().layout.across);
    // Another reply starts unfolded.
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    assert!(harness.state().tabs[1].reply_view.folded.is_empty());
}

#[test]
fn panes_and_theme_can_be_switched() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [1440.0, 900.0]);
    click(&mut harness, "Switch theme");
    assert_eq!(
        harness.state().settings.appearance.theme,
        ThemeChoice::Light
    );
    click(&mut harness, "Environments");
    click(&mut harness, "Values of Staging");
    command(&mut harness, Key::J);
    wait(&mut harness);
    screenshot(&mut harness, "light");
    harness.get_by_label("Value of requestId");
    command(&mut harness, Key::I);
    command(&mut harness, Key::B);
    assert!(harness.query_by_label("Values of Staging").is_none());
    assert!(harness.query_by_label("Copy code").is_none());
    wait(&mut harness);
    screenshot(&mut harness, "bare");
    command(&mut harness, Key::Comma);
    wait(&mut harness);
    screenshot(&mut harness, "appearance");
    click(&mut harness, "Dark");
    assert_eq!(harness.state().settings.appearance.theme, ThemeChoice::Dark);
    assert!(harness.state().dialog.is_some(), "applies at once");
}

#[test]
fn a_small_window_shows_one_side_pane() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [760.0, 500.0]);
    wait(&mut harness);
    screenshot(&mut harness, "small");
    assert!(harness.query_by_label("Filter requests").is_none());
    command(&mut harness, Key::B);
    harness.get_by_label("Filter requests");
    assert!(!harness.state().layout.code);
    screenshot(&mut harness, "small-sidebar");
}

#[test]
fn the_palette_finds_requests_and_commands() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [1440.0, 900.0]);
    command(&mut harness, Key::K);
    harness.event(egui::Event::Text("ship".into()));
    harness.run_steps(3);
    screenshot(&mut harness, "palette");
    harness.key_press(Key::ArrowDown);
    harness.run_steps(2);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    let app = harness.state();
    assert!(app.finder.is_none());
    assert_eq!(app.tabs[app.active].subject, Subject::Item(at(&[0, 1])));

    command(&mut harness, Key::K);
    harness.event(egui::Event::Text("> togco".into()));
    harness.run_steps(3);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert!(harness.state().layout.console);
    command(&mut harness, Key::K);
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(harness.state().finder.is_none());
}

#[test]
fn the_tree_can_be_searched_and_folded() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [1280.0, 760.0]);
    assert!(harness.query_by_label("List carriers").is_none());
    harness.get_by_label("Filter requests").click();
    harness.run_steps(2);
    harness.event(egui::Event::Text("carr".into()));
    harness.run_steps(3);
    harness.get_by_label("List carriers");
    assert!(harness.query_by_label("Get shipment").is_none());
    click(&mut harness, "Clear the filter");
    harness.get_by_label("Get shipment");
    click(&mut harness, "Fold or unfold Shipping API");
    assert!(harness.query_by_label("Get shipment").is_none());
}

#[test]
fn tabs_can_be_put_in_another_order() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [1280.0, 760.0]);
    let from = harness.get_by_label("List shipments tab").rect().center();
    let to = harness.get_by_label("Create shipment tab").rect().center();
    harness.drag_at(from);
    harness.run_steps(2);
    harness.hover_at(from - egui::vec2(12.0, 0.0));
    harness.run_steps(2);
    harness.hover_at(to);
    harness.run_steps(2);
    harness.drop_at(to);
    harness.run_steps(3);
    let app = harness.state();
    assert_eq!(app.tabs[0].subject, Subject::Item(at(&[0, 0])));
    assert_eq!(app.active, 0);
}

#[test]
fn typing_braces_suggests_variables() {
    let directory = tempfile::tempdir().unwrap();
    let items = json!([{"name": "A", "request": "http://h/a"}]);
    let path = project(directory.path(), "http://h", items);
    let environment = directory.path().join("dev.json");
    let values = r#"{"name": "Dev", "values": [
        {"key": "key", "value": "hunter2", "type": "secret", "enabled": true}]}"#;
    fs::write(&environment, values).unwrap();
    let mut harness = opened(&path);
    harness.state_mut().open_environment(environment);
    harness.run_steps(3);
    click(&mut harness, "A");
    focus_url(&mut harness);
    harness.key_press(Key::End);
    harness.event(egui::Event::Text("?x={{".into()));
    harness.run_steps(3);
    harness.get_by_label("base");
    harness.get_by_label("key");
    assert!(harness.query_by_label_contains("hunter2").is_none());
    harness.event(egui::Event::Text("ba".into()));
    harness.run_steps(3);
    assert!(harness.query_by_label("key").is_none());
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    assert_eq!(item.request.url(), "http://h/a?x={{base}}");
}

/// A request with several variables in reach, and the cursor in its address.
fn suggesting(directory: &Path, url: &str) -> Harness<'static, RestmanApp> {
    let path = directory.join("api.json");
    let collection = json!({
        "info": {"name": "API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "item": [{"name": "A", "request": {"method": "POST", "url": url,
            "body": {"mode": "raw", "raw": "", "options": {"raw": {"language": "json"}}}}}],
        "variable": [
            {"key": "base", "value": "http://h"},
            {"key": "basic", "value": "b"},
            {"key": "password", "value": "hunter2", "type": "secret"}
        ]
    });
    fs::write(&path, collection.to_string()).unwrap();
    let mut harness = opened(&path);
    click(&mut harness, "A");
    focus_url(&mut harness);
    harness.key_press(Key::End);
    harness.run_steps(2);
    harness
}

fn type_text(harness: &mut Harness<'_, RestmanApp>, text: &str) {
    harness.event(egui::Event::Text(text.into()));
    harness.run_steps(3);
}

fn press(harness: &mut Harness<'_, RestmanApp>, key: Key) {
    harness.key_press(key);
    harness.run_steps(3);
}

fn address(harness: &Harness<'_, RestmanApp>) -> String {
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    item.request.url().to_string()
}

#[test]
fn typing_goes_on_after_choosing_a_variable() {
    let directory = tempfile::tempdir().unwrap();
    for key in [Key::Enter, Key::Tab] {
        let mut harness = suggesting(directory.path(), "http://h/a");
        type_text(&mut harness, "?x={{ba");
        press(&mut harness, key);
        type_text(&mut harness, "&y");
        assert_eq!(address(&harness), "http://h/a?x={{base}}&y", "{key:?}");
    }

    let mut harness = suggesting(directory.path(), "http://h/a");
    type_text(&mut harness, "?x={{");
    let at = harness.get_by_label("basic").rect().center();
    harness.hover_at(at);
    harness.run_steps(2);
    harness.drag_at(at);
    harness.run_steps(2);
    harness.drop_at(at);
    harness.run_steps(3);
    type_text(&mut harness, "&y");
    assert_eq!(address(&harness), "http://h/a?x={{basic}}&y");
}

#[test]
fn escape_only_closes_the_suggestions() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = suggesting(directory.path(), "http://h/a");
    type_text(&mut harness, "?x={{b");
    harness.get_by_label("basic");
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_label("basic").is_none());
    type_text(&mut harness, "a");
    assert!(harness.query_by_label("basic").is_none(), "stays closed");
    assert_eq!(address(&harness), "http://h/a?x={{ba");
    // The next reference is a new chance, and a second Escape leaves the field.
    type_text(&mut harness, "}}{{ba");
    harness.get_by_label("basic");
    press(&mut harness, Key::Escape);
    press(&mut harness, Key::Escape);
    type_text(&mut harness, "z");
    assert_eq!(address(&harness), "http://h/a?x={{ba}}{{ba");
}

#[test]
fn a_reference_is_replaced_as_a_whole() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = suggesting(directory.path(), "{{base}}/a");
    harness.key_press(Key::Home);
    for _ in 0..4 {
        harness.key_press(Key::ArrowRight);
    }
    harness.run_steps(3);
    let listed = harness.query_by_label("basic").is_some();
    assert!(!listed, "moving the cursor opens nothing");
    type_text(&mut harness, "s");
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::Enter);
    assert_eq!(address(&harness), "{{basic}}/a");
}

#[test]
fn suggestions_hide_secrets_and_start_at_the_first() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = suggesting(directory.path(), "http://h/a");
    type_text(&mut harness, "?x={{");
    harness.get_by_label("password");
    assert!(harness.query_by_label_contains("hunter2").is_none());
    press(&mut harness, Key::ArrowDown);
    type_text(&mut harness, "bas");
    press(&mut harness, Key::Enter);
    assert_eq!(address(&harness), "http://h/a?x={{base}}");
    type_text(&mut harness, "&y={{$random");
    harness.get_by_label_contains("more; type to narrow");
    screenshot(&mut harness, "suggestions");
}

#[test]
fn suggestions_open_at_the_cursor_of_a_body() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = suggesting(directory.path(), "http://h/a");
    click(&mut harness, "Body");
    let role = egui::accesskit::Role::MultilineTextInput;
    let editor = harness.get_by_role_and_label(role, "Code");
    let top = editor.rect().top();
    editor.click();
    harness.run_steps(3);
    type_text(&mut harness, "{\n  \"a\": \"{{ba");
    let list = harness.get_by_label("basic").rect();
    assert!(list.top() - top < 100.0, "{list:?} is far from {top}");
    screenshot(&mut harness, "suggestions-body");
    press(&mut harness, Key::Tab);
    type_text(&mut harness, "\"");
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    let request = serde_json::to_value(&item.request).unwrap();
    assert_eq!(request["body"]["raw"], json!("{\n  \"a\": \"{{base}}\""));
}

/// A request with a raw body, and the cursor at the end of it.
fn editing(directory: &Path, language: &str, body: &str) -> Harness<'static, RestmanApp> {
    let request = json!({"method": "POST", "url": "http://h/a", "body": {
        "mode": "raw", "raw": body, "options": {"raw": {"language": language}}}});
    let path = project(
        directory,
        "http://h",
        json!([{"name": "A", "request": request}]),
    );
    let mut harness = opened(&path);
    click(&mut harness, "A");
    harness.get_by_role_and_label(EDITOR, "Code").click();
    harness.run_steps(3);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::ArrowRight);
    harness.run_steps(2);
    harness
}

const EDITOR: egui::accesskit::Role = egui::accesskit::Role::MultilineTextInput;

fn type_letters(harness: &mut Harness<'_, RestmanApp>, text: &str) {
    for letter in text.chars() {
        harness.event(egui::Event::Text(letter.into()));
        harness.run_steps(1);
    }
    harness.run_steps(2);
}

fn raw_body(harness: &Harness<'_, RestmanApp>) -> String {
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    let request = serde_json::to_value(&item.request).unwrap();
    request["body"]["raw"].as_str().unwrap_or_default().into()
}

#[test]
fn json_bodies_are_typed_with_help() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = editing(directory.path(), "json", "");
    type_letters(&mut harness, "{");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "\"items\": [{\"name\": {{ba");
    harness.get_by_label("base");
    press(&mut harness, Key::Enter);
    assert_eq!(
        raw_body(&harness),
        "{\n  \"items\": [{\"name\": {{base}}}]\n}"
    );
    // Out of the object, and on to another one.
    type_letters(&mut harness, "}, {\"n");
    harness.get_by_label("name");
    screenshot(&mut harness, "editor-json");
    press(&mut harness, Key::Tab);
    type_letters(&mut harness, "t");
    press(&mut harness, Key::Enter);
    let done = "{\n  \"items\": [{\"name\": {{base}}}, {\"name\": true}]\n}";
    assert_eq!(raw_body(&harness), done);
    assert!(harness.query_by_label_contains("Line ").is_none());
    click(&mut harness, "Format");
    let formatted = raw_body(&harness);
    assert!(formatted.contains("    {\n      \"name\": {{base}}\n    },"));
    harness.get_by_role_and_label(EDITOR, "Code").focus();
    harness.run_steps(2);
    command(&mut harness, Key::Z);
    assert_eq!(raw_body(&harness), done, "one undo takes formatting back");
}

#[test]
fn each_smart_edit_is_undone_at_once() {
    let directory = tempfile::tempdir().unwrap();
    let start = "{\n  \"a\": 1\n}";
    for (key, modifiers, changed) in [
        (Key::Tab, Modifiers::NONE, "  {\n    \"a\": 1\n  }"),
        (Key::Tab, Modifiers::SHIFT, "{\n\"a\": 1\n}"),
    ] {
        let mut harness = editing(directory.path(), "json", start);
        command(&mut harness, Key::A);
        harness.key_press_modifiers(modifiers, key);
        harness.run_steps(3);
        assert_eq!(raw_body(&harness), changed);
        command(&mut harness, Key::Z);
        assert_eq!(raw_body(&harness), start);
    }
    let mut harness = editing(directory.path(), "json", "[1, ");
    type_letters(&mut harness, "[");
    assert_eq!(raw_body(&harness), "[1, []");
    press(&mut harness, Key::Backspace);
    assert_eq!(raw_body(&harness), "[1, ");
    command(&mut harness, Key::Z);
    assert_eq!(raw_body(&harness), "[1, []");
    command(&mut harness, Key::Z);
    assert_eq!(raw_body(&harness), "[1, ");
}

#[test]
fn xml_bodies_are_typed_with_help() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = editing(directory.path(), "xml", "");
    type_letters(&mut harness, "<order id=\"1\">");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "<item sku=\"x\"/><it");
    harness.get_by_label("item");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, " sk");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "y\">{{base}} & z</item>");
    let body = "<order id=\"1\">\n  <item sku=\"x\"/><item sku=\"y\">{{base}} & z</item>\n</order>";
    assert_eq!(raw_body(&harness), body);
    harness.get_by_label_contains("Line 2: An & is written as &amp;");
    screenshot(&mut harness, "editor-xml");
    for _ in 0.." z</item>".len() {
        harness.key_press(Key::ArrowLeft);
    }
    type_letters(&mut harness, "amp;");
    assert!(harness.query_by_label_contains("Line ").is_none());
    click(&mut harness, "Format");
    let body = "<order id=\"1\">\n  <item sku=\"x\"/>\n  <item sku=\"y\">{{base}} &amp; z</item>\n</order>";
    assert_eq!(raw_body(&harness), body);
}

#[test]
fn plain_bodies_are_left_alone() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = editing(directory.path(), "text", "  a");
    type_letters(&mut harness, "{\"<b>");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "(");
    assert_eq!(raw_body(&harness), "  a{\"<b>\n(");
}

#[test]
fn new_lines_stay_in_view() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = editing(
        directory.path(),
        "json",
        &format!("[{}1", "1,\n".repeat(200)),
    );
    let before = harness
        .get_by_role_and_label(EDITOR, "Code")
        .rect()
        .bottom();
    for _ in 0..12 {
        press(&mut harness, Key::Enter);
    }
    harness.run();
    let after = harness
        .get_by_role_and_label(EDITOR, "Code")
        .rect()
        .bottom();
    assert!((after - before).abs() < 30.0, "{before} {after}");
}

#[test]
fn graphql_is_typed_with_help() {
    let directory = tempfile::tempdir().unwrap();
    let request = json!({"method": "POST", "url": "http://h/a",
        "body": {"mode": "graphql", "graphql": {"query": "", "variables": ""}}});
    let path = project(
        directory.path(),
        "http://h",
        json!([{"name": "A", "request": request}]),
    );
    let mut harness = opened(&path);
    click(&mut harness, "A");
    let editor = |harness: &mut Harness<'_, RestmanApp>, index: usize| {
        let editors = harness.get_all_by_role_and_label(EDITOR, "Code");
        editors.collect::<Vec<_>>()[index].click();
        harness.run_steps(3);
    };
    editor(&mut harness, 0);
    type_letters(&mut harness, "query {");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "a(b: \"c\")");
    editor(&mut harness, 1);
    type_letters(&mut harness, "{\"b\" 1");
    let message = "Line 1: Expected a colon after the property name";
    let message = harness.get_by_label(message).rect();
    let editors = harness.get_all_by_role_and_label(EDITOR, "Code");
    let editor = editors.last().unwrap().rect();
    assert!(
        message.top() >= editor.bottom() - 1.0,
        "{message:?} {editor:?}"
    );
    assert!((message.left() - editor.left()).abs() < 1.0);
    screenshot(&mut harness, "editor-graphql");
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    let request = serde_json::to_value(&item.request).unwrap();
    let graphql = &request["body"]["graphql"];
    assert_eq!(graphql["query"], json!("query {\n  a(b: \"c\")\n}"));
    assert_eq!(graphql["variables"], json!("{\"b\" 1}"));
}

/// Two collections that use the same names for different things.
fn two(directory: &Path, base: &str) -> [PathBuf; 2] {
    ["Orders", "Users"].map(|name| {
        let script = script("test", "pm.collectionVariables.set('last', pm.info.requestName);");
        let auth = json!({"type": "bearer", "bearer": [{"key": "token", "value": name}]});
        let collection = json!({
            "info": {"name": name, "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "auth": auth,
            "item": [
                {"name": format!("List {name}"), "request": "{{base}}/{{who}}", "event": [script]},
                {"name": format!("{name} folder"), "item": [
                    {"name": format!("Get {name}"), "request": "{{base}}/{{who}}/1"}]}
            ],
            "variable": [{"key": "base", "value": base}, {"key": "who", "value": name.to_lowercase()}]
        });
        let path = directory.join(format!("{name}.json"));
        fs::write(&path, format!("{collection:#}")).unwrap();
        path
    })
}

fn both(paths: &[PathBuf]) -> Harness<'static, RestmanApp> {
    let mut app = RestmanApp::default();
    app.open_all(paths.to_vec());
    assert_eq!(app.error, None);
    window(app)
}

fn names(app: &RestmanApp) -> Vec<&str> {
    let open = app.collections.iter();
    open.map(|open| open.content().name()).collect()
}

/// Choose from the menu of a row in the tree.
fn choose(harness: &mut Harness<'_, RestmanApp>, row: &str, action: &str) {
    harness.get_by_label(row).hover();
    harness.run_steps(2);
    click(harness, &format!("More actions for {row}"));
    if action == "Close" {
        screenshot(harness, "collection-menu");
    }
    click(harness, action);
}

#[test]
fn requests_use_their_own_collection() {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let mut harness = both(&two(directory.path(), &server.url()));
    assert_eq!(names(harness.state()), ["Orders", "Users"]);
    for name in ["List Orders", "List Users"] {
        choose(&mut harness, name, "Open");
        command(&mut harness, Key::Enter);
        wait_for_reply(&mut harness);
    }
    screenshot(&mut harness, "collections");
    let received = server.received();
    assert_eq!(received[0].target, "/orders");
    assert_eq!(received[0].header("authorization"), Some("Bearer Orders"));
    assert_eq!(received[1].target, "/users");
    assert_eq!(received[1].header("authorization"), Some("Bearer Users"));
    let session = |index: usize| harness.state().collections[index].session["last"].clone();
    assert_eq!(session(0), Some(json!("List Orders")));
    assert_eq!(session(1), Some(json!("List Users")));

    // Going to a tab goes to its collection.
    harness.get_by_label("Users: 2 requests");
    click(&mut harness, "List Orders tab");
    harness.get_by_label("Orders: 2 requests");
    let host = harness.state().variables().collection["who"].clone();
    assert_eq!(host, json!("orders"));
    command(&mut harness, Key::N);
    let app = harness.state();
    assert_eq!(app.collections[0].content().item.len(), 3);
    assert_eq!(app.collections[1].content().item.len(), 2);
}

#[test]
fn a_reply_goes_to_the_collection_it_was_sent_from() {
    let server = Server::start(|_| {
        std::thread::sleep(Duration::from_millis(200));
        Reply::new("200 OK", "")
    });
    let directory = tempfile::tempdir().unwrap();
    let mut harness = both(&two(directory.path(), &server.url()));
    choose(&mut harness, "List Orders", "Open");
    command(&mut harness, Key::Enter);
    click(&mut harness, "List Users");
    wait_for_reply(&mut harness);
    let app = harness.state();
    let last = app.collections[0].session["last"].clone();
    assert_eq!(last, Some(json!("List Orders")));
    assert!(app.collections[1].session.is_empty());
}

#[test]
fn collections_are_saved_and_closed_on_their_own() {
    let directory = tempfile::tempdir().unwrap();
    let paths = two(directory.path(), "http://h");
    let before = fs::read_to_string(&paths[1]).unwrap();
    let mut harness = both(&paths);
    let ctx = harness.ctx.clone();
    click(&mut harness, "List Orders");
    choose(&mut harness, "List Users", "Open");
    let ids: Vec<_> = harness
        .state()
        .collections
        .iter()
        .map(|open| open.id)
        .collect();
    for (id, name) in ids.iter().zip(["New orders", "New users"]) {
        let rename = Command::Rename(Place::new(*id, vec![0]), name.into());
        harness.state_mut().apply(rename, &ctx);
    }
    harness.run();

    // The active tab belongs to the other one.
    choose(&mut harness, "Orders", "Save");
    assert_eq!(read(&paths[0])["item"][0]["name"], json!("New orders"));
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), before);
    let dirty = harness.state().dirty_files();
    assert_eq!(dirty, [(FileId::Collection(ids[1]), "Users".into())]);

    choose(&mut harness, "Orders", "Close");
    assert!(harness.state().dialog.is_none(), "nothing would be lost");
    assert_eq!(names(harness.state()), ["Users"]);
    let app = harness.state();
    assert!(
        app.tabs
            .iter()
            .all(|tab| { tab.subject == Subject::Item(Place::new(ids[1], vec![0])) })
    );
    assert_eq!(app.tabs.len(), 1);

    choose(&mut harness, "Users", "Close");
    harness.get_by_label("Save your changes?");
    click(&mut harness, "Cancel");
    assert_eq!(names(harness.state()), ["Users"]);
    choose(&mut harness, "Users", "Close");
    click(&mut harness, "Don’t save");
    let app = harness.state();
    assert!(app.collections.is_empty() && app.tabs.is_empty());
    assert_eq!(fs::read_to_string(&paths[1]).unwrap(), before);
    harness.get_by_label("New collection");
}

#[test]
fn quitting_asks_about_every_collection() {
    let directory = tempfile::tempdir().unwrap();
    let paths = two(directory.path(), "http://h");
    let mut harness = both(&paths);
    let ctx = harness.ctx.clone();
    let ids: Vec<_> = harness
        .state()
        .collections
        .iter()
        .map(|open| open.id)
        .collect();
    for id in ids {
        let rename = Command::Rename(Place::root(id), format!("Renamed {id}"));
        harness.state_mut().apply(rename, &ctx);
    }
    harness.state_mut().apply(Command::Quit, &ctx);
    let app = harness.state_mut();
    assert_eq!(app.at_risk(&Next::Quit).len(), 2);
    app.apply(Command::SaveAll(Next::Quit), &ctx);
    assert!(app.quitting);
    for path in &paths {
        let name = read(path)["info"]["name"].clone();
        assert!(name.as_str().unwrap().starts_with("Renamed"));
    }
}

#[test]
fn all_collections_are_reopened() {
    let directory = tempfile::tempdir().unwrap();
    let paths = two(directory.path(), "http://h");
    let data = directory.path().join("data");
    let start =
        |path: Option<&PathBuf>| RestmanApp::restored(Storage::new(data.clone()), path.cloned());
    // What the previous version left behind.
    fs::create_dir(&data).unwrap();
    let old = json!({"collection": paths[1], "environments": []});
    fs::write(data.join("workspace.json"), old.to_string()).unwrap();
    let mut app = start(None);
    assert_eq!(names(&app), ["Users"]);

    // Opening a file twice does not list it twice.
    app = start(Some(&paths[1]));
    assert_eq!(names(&app), ["Users"]);
    app = start(Some(&paths[0]));
    assert_eq!(names(&app), ["Users", "Orders"]);
    assert_eq!(app.current().unwrap().content().name(), "Orders");

    // The one last used is still in use.
    let users = Place::new(app.collections[0].id, vec![0]);
    let show = Command::Show {
        subject: Subject::Item(users),
        preview: false,
    };
    app.apply(show, &egui::Context::default());
    app = start(None);
    assert_eq!(names(&app), ["Users", "Orders"]);
    assert_eq!(app.current().unwrap().content().name(), "Users");

    // One that is gone does not keep the other from opening.
    fs::remove_file(&paths[1]).unwrap();
    app = start(None);
    assert_eq!(names(&app), ["Orders"]);
    let error = app.error.clone().unwrap();
    assert_eq!(error.matches("Users.json").count(), 1, "{error}");
    let close = Command::CloseCollection(app.collections[0].id);
    app.apply(close, &egui::Context::default());
    assert!(start(None).collections.is_empty());
}

#[test]
fn opening_an_open_file_reads_it_again_unless_edited() {
    let directory = tempfile::tempdir().unwrap();
    let paths = two(directory.path(), "http://h");
    let mut app = RestmanApp::default();
    app.open_all(paths.to_vec());
    let id = app.collections[0].id;
    let theirs = fs::read_to_string(&paths[0]).unwrap();
    fs::write(&paths[0], theirs.replace("\"Orders\"", "\"Theirs\"")).unwrap();
    // The same file by another path.
    let other = directory.path().join(".").join("Orders.json");
    app.open_all(vec![other]);
    assert_eq!(names(&app), ["Theirs", "Users"]);
    assert_eq!(app.collections[0].id, id);
    assert_eq!(app.current().unwrap().id, id);

    let ctx = egui::Context::default();
    app.apply(Command::Rename(Place::root(id), "Mine".into()), &ctx);
    fs::write(&paths[0], theirs).unwrap();
    app.open_all(vec![paths[0].clone(), "missing.json".into()]);
    assert_eq!(names(&app), ["Mine", "Users"], "edits are kept");
    assert!(app.error.unwrap().contains("missing.json"));
}

#[test]
fn drafts_stay_with_their_collection() {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let mut harness = both(&two(directory.path(), &server.url()));
    let ctx = harness.ctx.clone();
    click(&mut harness, "List Orders");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    click(&mut harness, "List Users");

    // Sent again from the history, a request uses the variables it had.
    let again = Command::OpenHistory {
        index: 0,
        preview: false,
    };
    harness.state_mut().apply(again, &ctx);
    harness.run();
    screenshot(&mut harness, "collections-draft");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    assert_eq!(server.received()[1].target, "/orders");
    command(&mut harness, Key::S);
    let app = harness.state();
    assert_eq!(app.collections[0].content().item.len(), 3);
    assert_eq!(app.collections[1].content().item.len(), 2);

    // A draft outlives its collection.
    let again = Command::OpenHistory {
        index: 0,
        preview: false,
    };
    let app = harness.state_mut();
    app.apply(again, &ctx);
    let orders = app.collections[0].id;
    app.apply(Command::Discard(Next::CloseCollection(orders)), &ctx);
    assert_eq!(app.drafts.len(), 1);
    assert_eq!(app.drafts[0].collection, Some(app.collections[0].id));
    assert_eq!(names(app), ["Users"]);
    harness.run_steps(3);
}

#[test]
fn a_run_belongs_to_one_collection() {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let mut harness = both(&two(directory.path(), &server.url()));
    choose(&mut harness, "Orders", "Run…");
    click(&mut harness, "Run 2 requests");
    // Looking at something else does not redirect it.
    click(&mut harness, "List Users");
    run_finished(&mut harness);
    let mut targets: Vec<_> = server
        .received()
        .into_iter()
        .map(|sent| sent.target)
        .collect();
    targets.sort();
    assert_eq!(targets, ["/orders", "/orders/1"]);
    let app = harness.state();
    assert!(app.collections[0].session.contains_key("last"));
    assert!(app.collections[1].session.is_empty());

    choose(&mut harness, "Users", "Close");
    assert!(harness.state().runner.results().is_some());
    choose(&mut harness, "Orders", "Close");
    let app = harness.state();
    assert!(app.runner.results().is_none() && app.tabs.is_empty());
}

#[test]
fn items_do_not_move_to_another_collection() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = both(&two(directory.path(), "http://h"));
    let before: Vec<_> = harness
        .state()
        .collections
        .iter()
        .map(|open| open.content().clone())
        .collect();
    let from = harness.get_by_label("List Orders").rect().center();
    let to = harness.get_by_label("List Users").rect().center();
    harness.drag_at(from);
    harness.run_steps(2);
    harness.hover_at(from + egui::vec2(0.0, 12.0));
    harness.run_steps(2);
    harness.hover_at(to);
    harness.run_steps(2);
    harness.drop_at(to);
    harness.run_steps(3);
    let app = harness.state();
    assert!(app.dirty_files().is_empty());
    assert!(
        app.collections
            .iter()
            .zip(&before)
            .all(|(open, before)| open.content() == before)
    );
}

#[test]
fn every_collection_is_searched_and_an_opened_one_is_in_view() {
    let directory = tempfile::tempdir().unwrap();
    let paths = two(directory.path(), "http://h");
    let items: Vec<_> = (0..80)
        .map(|n| json!({"name": format!("R{n}"), "request": "u"}))
        .collect();
    let long = project(directory.path(), "http://h", Value::Array(items));
    let mut harness = both(&[long]);
    assert!(harness.query_by_label("R0").is_some());
    harness.state_mut().filter = "R1".into();
    harness.state_mut().open_all(paths.to_vec());
    harness.run_steps(15);
    harness.get_by_label("Users");
    harness.get_by_label("List Users");
    assert!(harness.query_by_label("R0").is_none());

    harness.state_mut().filter = "/1".into();
    harness.run_steps(15);
    screenshot(&mut harness, "collections-filter");
    harness.get_by_label("Get Orders");
    harness.get_by_label("Get Users");
    assert!(harness.query_by_label("API").is_none());
    harness.state_mut().filter.clear();

    command(&mut harness, Key::K);
    harness.event(egui::Event::Text("getorders".into()));
    harness.run_steps(3);
    screenshot(&mut harness, "collections-palette");
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    let app = harness.state();
    let orders = app.collections[1].id;
    let subject = &app.tab().unwrap().subject;
    assert_eq!(*subject, Subject::Item(Place::new(orders, vec![1, 0])));
}

#[test]
fn deleting_can_be_undone() {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let items = json!([
        {"name": "A", "request": "{{base}}/a"},
        {"name": "F", "description": "kept", "item": [
            {"name": "B", "request": "{{base}}/b", "response": [{"name": "Example", "x": 1}]},
            {"name": "G", "item": [{"name": "C", "request": "{{base}}/c"}]}]},
        {"name": "D", "request": "{{base}}/d"}
    ]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    let content = |harness: &Harness<'_, RestmanApp>| {
        harness.state().collections[0]
            .file
            .document
            .to_json()
            .unwrap()
    };
    let before = content(&harness);
    click(&mut harness, "F");
    click(&mut harness, "G");
    choose(&mut harness, "D", "Open");
    choose(&mut harness, "B", "Open");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    let app = harness.state_mut();
    app.runner.scope = at(&[]);
    app.runner.skipped.insert(vec![1, 1, 0]);

    choose(&mut harness, "F", "Delete…");
    click(&mut harness, "Delete");
    assert!(harness.query_by_label("B").is_none());
    assert_eq!(harness.state().tabs.len(), 1);
    harness.run_steps(15);
    screenshot(&mut harness, "undo");
    harness.get_by_label("Deleted \u{201c}F\u{201d}");
    click(&mut harness, "Undo");
    assert_eq!(content(&harness), before);
    harness.get_by_label("C");
    let app = harness.state();
    assert_eq!(app.tabs.len(), 2);
    let tab = app.tab().unwrap();
    assert_eq!(tab.subject, Subject::Item(at(&[1, 0])));
    assert!(tab.reply.is_some(), "the response is still there");
    assert!(app.runner.skipped.contains(&vec![1, 1, 0]));
    assert!(app.deleted.is_empty());
    assert!(harness.query_by_label("Undo").is_none());

    // The offer ends with its message, or with the collection.
    harness.hover_at(egui::pos2(600.0, 20.0));
    let ctx = harness.ctx.clone();
    harness.state_mut().apply(Command::Delete(at(&[0])), &ctx);
    harness.run_steps(3);
    harness.get_by_label("Undo");
    let toast = harness.state_mut().toasts.last_mut().unwrap();
    toast.shown -= Duration::from_secs(9);
    harness.run_steps(3);
    assert!(harness.query_by_label("Undo").is_none());
    assert!(harness.state().deleted.is_empty());
    harness.state_mut().apply(Command::Delete(at(&[0])), &ctx);
    let close = Command::Discard(Next::CloseCollection(FIRST));
    harness.state_mut().apply(close, &ctx);
    harness.run_steps(3);
    assert!(harness.query_by_label("Undo").is_none());
}

#[test]
fn deletions_are_undone_in_any_order() {
    let ctx = egui::Context::default();
    let mut seed = 1_u64;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % below
    };
    fn paths(items: &[Item], parent: &[usize], out: &mut Vec<ItemPath>) {
        for (index, item) in items.iter().enumerate() {
            let path = [parent, &[index]].concat();
            if let Item::Folder(folder) = item {
                paths(&folder.item, &path, out);
            }
            out.push(path);
        }
    }
    let items = json!([
        {"name": "A", "request": "a"}, {"name": "B", "request": "b"},
        {"name": "F", "item": [
            {"name": "C", "request": "c"}, {"name": "D", "request": "d"},
            {"name": "G", "item": [{"name": "E", "request": "e"}, {"name": "H", "request": "h"}]}]},
        {"name": "I", "request": "i"}, {"name": "J", "request": "j"}
    ]);
    let items: Vec<Item> = serde_json::from_value(items).unwrap();
    for _ in 0..2000 {
        let mut app = RestmanApp::default();
        let mut collection = Collection::new("Test");
        collection.item = items.clone();
        let id = app.add_collection(OpenFile::new(collection));
        for _ in 0..1 + random(5) {
            let mut all = Vec::new();
            paths(&app.collections[0].content().item, &[], &mut all);
            if !all.is_empty() {
                let path = all.swap_remove(random(all.len()));
                app.apply(Command::Delete(Place::new(id, path)), &ctx);
            }
            if !app.deleted.is_empty() && random(4) == 0 {
                let undo = app.deleted[random(app.deleted.len())].id;
                app.apply(Command::UndoDelete(undo), &ctx);
            }
        }
        while !app.deleted.is_empty() {
            let undo = app.deleted[random(app.deleted.len())].id;
            app.apply(Command::UndoDelete(undo), &ctx);
        }
        assert_eq!(app.error, None);
        assert_eq!(app.collections[0].content().item, items);
    }
}

#[test]
fn undoing_follows_what_changed_meanwhile() {
    let directory = tempfile::tempdir().unwrap();
    let request = |name: &str| json!({"name": name, "request": "u"});
    let items = json!([request("A"), request("B"), request("C"), {"name": "F", "item": []}]);
    let path = project(directory.path(), "http://h", items);
    let mut app = RestmanApp::default();
    app.open(path);
    let ctx = egui::Context::default();
    app.apply(Command::Delete(at(&[1])), &ctx);
    // C, now where B was, goes into the folder, and a copy of A goes first.
    let (from, to) = (vec![1], vec![2, 0]);
    app.apply(
        Command::Move {
            collection: FIRST,
            from,
            to,
        },
        &ctx,
    );
    app.apply(Command::Duplicate(at(&[0])), &ctx);
    let undo = app.deleted[0].id;
    app.apply(Command::UndoDelete(undo), &ctx);
    let content = app.collections[0].content();
    let names: Vec<_> = content.item.iter().map(Item::name).collect();
    assert_eq!(names, ["A", "A copy", "B", "F"]);
}

/// Type into the search field, which Cmd+F opens.
fn search(harness: &mut Harness<'_, RestmanApp>, text: &str) {
    command(harness, Key::F);
    type_text(harness, text);
    harness.run_steps(4);
}

#[test]
fn a_reply_can_be_searched() {
    let directory = tempfile::tempdir().unwrap();
    let mut harness = showcase(directory.path(), [1440.0, 900.0]);
    let tab = &mut harness.state_mut().tabs[1];
    let body = &tab.reply.as_ref().unwrap().body;
    for path in ["$.data", "$.data[2]"] {
        let line = (0..body.nodes.len()).find(|line| body.path(*line) == path);
        tab.reply_view.folded.insert(line.unwrap());
    }
    search(&mut harness, "SHP_7k");
    harness.get_by_label("1 of 4");
    screenshot(&mut harness, "search");
    // The first is in the list, but not in the object folded within it.
    harness.get_by_label("Collapse $.data");
    let folded =
        |harness: &Harness<'_, RestmanApp>| harness.state().tabs[1].reply_view.folded.len();
    assert_eq!(folded(&harness), 1);
    press(&mut harness, Key::Enter);
    press(&mut harness, Key::Enter);
    harness.get_by_label("3 of 4");
    harness.get_by_label("Collapse $.data[2]");
    assert_eq!(folded(&harness), 0);
    press(&mut harness, Key::Enter);
    press(&mut harness, Key::Enter);
    harness.get_by_label("1 of 4");
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    harness.run_steps(3);
    harness.get_by_label("4 of 4");
    click(&mut harness, "Previous match");
    click(&mut harness, "Next match");
    click(&mut harness, "Next match");
    harness.get_by_label("1 of 4");

    // Opened again, what is typed replaces the text.
    search(&mut harness, "gdańsk");
    harness.get_by_label("1 of 1");
    click(&mut harness, "Raw");
    harness.get_by_label("1 of 1");
    // Another reply is searched for the same.
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    harness.get_by_label("1 of 1");
    search(&mut harness, "nowhere");
    harness.get_by_label("No matches");
    press(&mut harness, Key::Enter);
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_label("No matches").is_none());
    assert!(harness.state().tabs[1].reply_view.search.is_none());

    // From another section or the table, it goes to the text.
    click_in_reply(&mut harness, "Headers");
    search(&mut harness, "total");
    harness.get_by_label("1 of 1");
    click(&mut harness, "Table");
    assert!(harness.state().tabs[1].reply_view.search.is_none());
    search(&mut harness, "total");
    harness.get_by_label("1 of 1");
}

#[test]
fn matches_are_scrolled_to() {
    // Hits far down, and far to the right in a line that is broken up.
    let list: Vec<_> = (0..3000).map(|n| format!("item {n}")).collect();
    let wide = format!("{}needle{}", "x".repeat(1500), "y".repeat(9000));
    let body = json!({"list": list, "wide": wide, "last": "needle"}).to_string();
    let server = Server::start(move |_| {
        Reply::new("200 OK", body.as_str()).header("Content-Type", "application/json")
    });
    let directory = tempfile::tempdir().unwrap();
    let items = json!([{"name": "A", "request": "{{base}}/"}]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    choose(&mut harness, "A", "Open");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);

    let shown = |harness: &Harness<'_, RestmanApp>, text: &str| {
        use egui_kittest::kittest::NodeT;
        let label = harness.get_by_label_contains(text);
        let node = label.accesskit_node();
        let line = node.label().or_else(|| node.value()).unwrap();
        let at = line.find(text).unwrap() as f32;
        let rect = label.rect();
        let letter = rect.width() / line.chars().count() as f32;
        egui::pos2(rect.left() + letter * at, rect.center().y)
    };
    let pane = |harness: &Harness<'_, RestmanApp>| {
        let top =
            harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Find in response");
        let left = top.rect().left();
        let right = harness.get_by_label("Close the search").rect().right();
        Rect::from_min_max(
            egui::pos2(left, top.rect().bottom()),
            egui::pos2(right, 730.0),
        )
    };
    use egui::Rect;
    search(&mut harness, "item 2500");
    screenshot(&mut harness, "search-far");
    let (at, view) = (shown(&harness, "item 2500"), pane(&harness));
    assert!(view.contains(at), "{at:?} {view:?}");

    search(&mut harness, "needle");
    harness.get_by_label("1 of 2");
    screenshot(&mut harness, "search-wide");
    let (at, view) = (shown(&harness, "xneedle"), pane(&harness));
    assert!(view.contains(at), "{at:?} {view:?}");
    press(&mut harness, Key::Enter);
    harness.run_steps(3);
    let (at, view) = (shown(&harness, "needle\""), pane(&harness));
    assert!(view.contains(at), "{at:?} {view:?}");

    // In the raw text, it is all one line.
    click(&mut harness, "Raw");
    harness.run_steps(3);
    harness.get_by_label("2 of 2");
    let (at, view) = (shown(&harness, "needle\""), pane(&harness));
    assert!(view.contains(at), "{at:?} {view:?}");

    command(&mut harness, Key::N);
    command(&mut harness, Key::F);
    harness.get_by_label("There is no response to search");
}

#[test]
fn results_of_a_run_can_be_searched() {
    let server = Server::start(|request| Reply::new("200 OK", format!("at {}", request.target)));
    let directory = tempfile::tempdir().unwrap();
    let items =
        json!([{"name": "A", "request": "{{base}}/a"}, {"name": "B", "request": "{{base}}/b/b"}]);
    let path = project(directory.path(), &server.url(), items);
    let mut harness = opened(&path);
    let ctx = harness.ctx.clone();
    harness.state_mut().apply(Command::SetUpRun(at(&[])), &ctx);
    harness.run();
    assert!(!harness.state().can_search());
    click(&mut harness, "Run 2 requests");
    run_finished(&mut harness);
    click_in_reply(&mut harness, "B");
    search(&mut harness, "/B");
    harness.get_by_label("1 of 2");
    click_in_reply(&mut harness, "A");
    harness.get_by_label("No matches");
}

#[test]
fn the_hint_in_an_empty_sidebar_fits_it() {
    let mut harness = window(RestmanApp::default());
    screenshot(&mut harness, "empty");
    let hint = harness
        .get_by_label("Open a Postman collection to see its requests here.")
        .rect();
    let rail = 51.0;
    let end = harness.get_by_label("Add or open").rect().right();
    assert!(hint.left() > rail && hint.right() < end, "{hint:?} {end}");
}

mod loads;
mod scripts;
