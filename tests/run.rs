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
        "3 requests, 1 failed",
    ] {
        assert!(text.contains(expected), "{expected} missing from:\n{text}");
    }
    assert!(!text.contains('\x1b'), "no colors when piped");
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("not run yet")
    );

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
    ] {
        let output = restman(path, args);
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{error}");
        assert!(error.contains(message), "{error}");
    }
}
