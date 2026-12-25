//! The `restman run` command as a user sees it.
use restman_test_server::{Reply, Server};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn restman(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_restman"))
        .current_dir(directory)
        .arg("run")
        .args(args)
        .output()
        .unwrap()
}

fn write(directory: &Path, name: &str, content: &Value) {
    fs::write(directory.join(name), content.to_string()).unwrap();
}

#[test]
fn runs_a_collection_with_an_environment() {
    let server = Server::start(|request| match request.target.as_str() {
        "/missing" => Reply::new("404 Not Found", "nothing here"),
        _ => Reply::new("200 OK", "hello"),
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write(
        path,
        "api.json",
        &json!({
            "info": {"name": "Demo", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "variable": [{"key": "who", "value": "collection"}],
            "item": [
                {"name": "Users", "item": [
                    {"name": "Get", "request": {"url": "{{base}}/{{who}}?g={{g}}", "method": "GET"},
                     "event": [{"listen": "test", "script": {"exec": ["pm.test('x', () => {})"]}}]}]},
                {"name": "Missing", "request": "{{base}}/missing"},
                {"name": "Broken", "request": "{{nowhere}}/"}
            ]
        }),
    );
    write(
        path,
        "dev.json",
        &json!({"name": "Dev", "values": [
        {"key": "base", "value": server.url(), "enabled": true},
        {"key": "who", "value": "file", "enabled": true}]}),
    );

    let output = restman(
        path,
        &[
            "api.json",
            "-e",
            "dev.json",
            "--env-var",
            "who=flag",
            "--global-var",
            "g=1",
            "--verbose",
        ],
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(1), "{text}");
    for expected in [
        "Demo",
        "Users",
        "→ Get",
        "/flag?g=1",
        "200 OK",
        "hello",
        "404 Not Found",
        "{{nowhere}}",
        "✓ x",
        "3 requests, 1 failed",
        "1 test, 0 failed",
        "Broken · request failed",
    ] {
        assert!(text.contains(expected), "{expected} missing from:\n{text}");
    }
    assert!(!text.contains('\x1b'), "no colors when piped");
    assert!(output.stderr.is_empty());

    // An error status is still an answer.
    let output = restman(path, &["api.json", "-e", "dev.json", "--folder", "Missing"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(server.received().len(), 3);
}

#[test]
fn problems_before_the_run_exit_with_two() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write(
        path,
        "api.json",
        &json!({
            "info": {"name": "Demo", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "item": []
        }),
    );
    for (args, message) in [
        (&["absent.json"][..], "absent.json"),
        (&["api.json", "--folder", "Nope"], "Nope"),
        (&["api.json", "-e", "api.json"], "not a Postman environment"),
        (&["api.json", "--what"], "--what"),
        (&["api.json", "-d", "absent.csv"], "absent.csv"),
    ] {
        let output = restman(path, args);
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{error}");
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn reports_and_exports_are_written() {
    let server = Server::start(|_| Reply::new("200 OK", ""));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let test = "pm.test('row <' + pm.iterationData.get('n') + '>', () => pm.expect(pm.iterationData.get('n')).to.be.below(2));\n\
                pm.environment.set('last', pm.iterationData.get('n')); pm.environment.unset('gone');";
    write(
        path,
        "api.json",
        &json!({
            "info": {"name": "Demo", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "item": [{"name": "Get", "request": "{{base}}", "event": [
                {"listen": "test", "script": {"exec": test}}]}]
        }),
    );
    write(
        path,
        "dev.json",
        &json!({"id": "keep", "name": "Dev", "values": [
        {"key": "base", "value": server.url(), "enabled": true},
        {"key": "gone", "value": "1", "enabled": true},
        {"key": "off", "value": "1", "enabled": false}]}),
    );
    fs::write(path.join("rows.csv"), "n\n1\n2\n").unwrap();

    let output = restman(
        path,
        &[
            "api.json",
            "-e",
            "dev.json",
            "-d",
            "rows.csv",
            "-r",
            "json,junit",
            "--reporter-json-export",
            "out.json",
            "--export-environment",
            "after.json",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stdout.is_empty(),
        "no terminal report unless asked for"
    );

    let read = |name: &str| fs::read_to_string(path.join(name)).unwrap();
    let report: Value = serde_json::from_str(&read("out.json")).unwrap();
    assert_eq!(
        report["run"]["stats"]["assertions"],
        json!({"total": 2, "failed": 1, "pending": 0})
    );
    assert_eq!(report["run"]["executions"].as_array().unwrap().len(), 2);
    assert_eq!(
        report["run"]["failures"][0]["error"]["test"],
        json!("row <2>")
    );

    let junit = read("restman-report.xml");
    assert!(
        junit.contains(r#"<testcase name="row &lt;1&gt;" classname="Get (iteration 1)""#),
        "{junit}"
    );
    assert!(
        junit.contains(r#"<failure type="AssertionError" message="expected 2 to be below 2"/>"#),
        "{junit}"
    );

    let after: Value = serde_json::from_str(&read("after.json")).unwrap();
    assert_eq!(after["id"], json!("keep"));
    let values: Vec<_> = after["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| (value["key"].as_str().unwrap(), value["value"].clone()))
        .collect();
    assert_eq!(
        values,
        [
            ("base", json!(server.url())),
            ("off", json!("1")),
            ("last", json!(2))
        ]
    );
}
