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
