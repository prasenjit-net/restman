//! Help while scripts are written.
use super::*;

/// A request with a script, sent once, and the cursor at the end of the script.
fn scripting(
    directory: &Path,
    server: &Server,
    section: &str,
    source: &str,
) -> Harness<'static, RestmanApp> {
    let listen = if section == "Tests" {
        "test"
    } else {
        "prerequest"
    };
    let items = json!([
        {"name": "Order", "request": "{{base}}/order", "event": [script(listen, source)]},
        {"name": "Log in", "request": "{{base}}/login"}
    ]);
    let path = project(directory, &server.url(), items);
    let mut harness = opened(&path);
    click(&mut harness, "Order");
    command(&mut harness, Key::Enter);
    wait_for_reply(&mut harness);
    let heading = harness.get_all_by_label(section).next().unwrap();
    heading.click();
    harness.run_steps(3);
    harness.get_by_role_and_label(EDITOR, "Code").click();
    harness.run_steps(3);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::ArrowRight);
    harness.run_steps(2);
    harness
}

fn orders() -> Server {
    Server::start(|_| {
        Reply::new(
            "200 OK",
            r#"{"order": {"id": 7, "lines": [{"sku": "A1", "count": 2}]}}"#,
        )
        .header("Content-Type", "application/json")
    })
}

fn source(harness: &Harness<'_, RestmanApp>) -> String {
    let app = harness.state();
    let item = app.request(&app.tabs[app.active].subject).unwrap();
    let listen = match app.tabs[app.active].section {
        Section::Tests => "test",
        _ => "prerequest",
    };
    restman_collection::script_source(&item.event, listen)
}

#[test]
fn a_test_is_written_with_help() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let mut harness = scripting(directory.path(), &server, "Tests", "");
    type_letters(&mut harness, "pm.");
    harness.get_by_label("response");
    harness.get_by_label("The response to the request");
    assert!(
        harness.query_by_label_contains("Line ").is_none(),
        "not yet"
    );
    screenshot(&mut harness, "script-members");
    type_letters(&mut harness, "te");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "Order");
    harness.get_by_label_contains("test(name, check)");
    press(&mut harness, Key::ArrowDown);
    type_letters(&mut harness, "const body = pm.response.js");
    press(&mut harness, Key::Tab);
    type_letters(&mut harness, ".or");
    harness.get_by_label("last response");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, ";");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "pm.exp");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "bo");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, ".lines[0].");
    harness.get_by_label("\"A1\"");
    screenshot(&mut harness, "script-response");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, ").to.eq");
    press(&mut harness, Key::Enter);
    harness.get_by_label_contains("eql(value)");
    screenshot(&mut harness, "script-hint");
    type_letters(&mut harness, "\"A1\")");
    assert!(harness.query_by_label_contains("eql(value)").is_none());
    assert_eq!(
        source(&harness),
        "pm.test(\"Order\", () => {\n  const body = pm.response.json().order;\n  \
         pm.expect(body.lines[0].sku).to.eql(\"A1\")\n})"
    );
    assert!(harness.query_by_label_contains("Line ").is_none());
}

#[test]
fn names_are_listed_right_after_choosing_a_function() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let mut harness = scripting(directory.path(), &server, "Pre-request", "");
    type_letters(&mut harness, "pm.collectionVariables.ge");
    press(&mut harness, Key::Enter);
    harness.get_by_label("base");
    screenshot(&mut harness, "script-variables");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, ");");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "pm.execution.setN");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "log");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, ");");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "pm.variables.replaceIn(\"{{ba");
    press(&mut harness, Key::Enter);
    let expected = "pm.collectionVariables.get(\"base\");\n\
        pm.execution.setNextRequest(\"Log in\");\npm.variables.replaceIn(\"{{base}}\")";
    assert_eq!(source(&harness), expected);
}

#[test]
fn the_whole_list_can_be_reached() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let mut harness = scripting(directory.path(), &server, "Tests", "");
    type_letters(&mut harness, "pm.");
    harness.get_by_label_contains("more; type to narrow");
    assert!(harness.query_by_label("info").is_none(), "further down");
    press(&mut harness, Key::ArrowUp);
    harness.get_by_label("info");
    assert!(
        harness.query_by_label("response").is_none(),
        "scrolled away"
    );
    screenshot(&mut harness, "script-scrolled");
    press(&mut harness, Key::ArrowDown);
    harness.get_by_label("response");
    for _ in 0..10 {
        press(&mut harness, Key::ArrowDown);
    }
    let mut click = |label: &str| {
        let at = harness.get_by_label_contains(label).rect().center();
        harness.hover_at(at);
        harness.run_steps(2);
        harness.drag_at(at);
        harness.run_steps(2);
        harness.drop_at(at);
        harness.run_steps(3);
    };
    // This is no row, so nothing is chosen. The list stays open.
    click("The cookies for the address");
    click("sendRequest");
    // What is seen there counts, not what was there before scrolling.
    type_letters(&mut harness, "x");
    let expected = "pm.sendRequest(\"x\", (error, response) => {\n  \n})";
    assert_eq!(source(&harness), expected);
}

#[test]
fn escape_closes_one_thing_at_a_time() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let mut harness = scripting(directory.path(), &server, "Tests", "");
    type_letters(&mut harness, "pm.environment.set(\"a\", pm.");
    harness.get_by_label("response");
    let hint = "set(name, value)";
    harness.get_by_label_contains(hint);
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_label("response").is_none());
    harness.get_by_label_contains(hint);
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_label_contains(hint).is_none());
    type_letters(&mut harness, "x");
    assert!(
        harness.query_by_label_contains(hint).is_none(),
        "stays closed"
    );
    press(&mut harness, Key::Escape);
    type_letters(&mut harness, "y");
    assert_eq!(
        source(&harness),
        "pm.environment.set(\"a\", pm.x)",
        "left the field"
    );
}

#[test]
fn enter_is_for_the_text_when_nothing_is_left_to_complete() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let mut harness = scripting(directory.path(), &server, "Tests", "");
    type_letters(&mut harness, "const total = pm.response.code");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "total");
    press(&mut harness, Key::Enter);
    type_letters(&mut harness, "x");
    assert_eq!(source(&harness), "const total = pm.response.code\ntotal\nx");
}

#[test]
fn mistakes_in_scripts_are_shown() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let start = "const a = 1;\nconst b = {{a}};";
    let mut harness = scripting(directory.path(), &server, "Tests", start);
    harness.get_by_label_contains("Line 2: ");
    screenshot(&mut harness, "script-problem");
    let mut harness = scripting(directory.path(), &server, "Tests", "const a = 1;\n");
    type_letters(&mut harness, "if (a) {");
    assert!(
        harness.query_by_label_contains("Line ").is_none(),
        "closed by itself"
    );
    press(&mut harness, Key::Backspace);
    type_letters(&mut harness, "(");
    harness.get_by_label_contains("Line 2: ");
}

#[test]
fn words_are_explained_under_the_pointer() {
    let directory = tempfile::tempdir().unwrap();
    let server = orders();
    let text = "pm.response.to.have.status(200);";
    let mut harness = scripting(directory.path(), &server, "Tests", text);
    let editor = harness.get_by_role_and_label(EDITOR, "Code").rect();
    // The gutter, then letters of the same width.
    let at = editor.left_top() + egui::vec2(28.0 + 16.0 + 8.0 * 22.0, 8.0 + 10.0);
    harness.hover_at(at);
    for _ in 0..60 {
        harness.step();
    }
    harness.get_by_label("status(code)");
    screenshot(&mut harness, "script-explained");
    harness.hover_at(at + egui::vec2(300.0, 0.0));
    for _ in 0..60 {
        harness.step();
    }
    assert!(harness.query_by_label("status(code)").is_none());
}
