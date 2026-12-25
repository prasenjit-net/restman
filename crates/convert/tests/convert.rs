use restman_collection::{Collection, Item, RequestItem};
use restman_convert::{CurlError, Imported, Target, import_curl, snippet};
use restman_engine::{Client, Variables, outline, prepare, step_for};
use restman_test_server::{Received, Server};
use serde_json::{Value, json};
use std::{path::Path, process::Command};

fn suite(items: Value) -> Collection {
    serde_json::from_value(json!({"info": {"name": "c", "schema": "s"}, "item": items})).unwrap()
}

fn request(command: &str) -> Value {
    serde_json::to_value(import_curl(command).unwrap().item).unwrap()
}

#[test]
fn commands_become_requests() {
    let item = request(
        "curl -sSL -XPUT 'https://h.io/a?x=1' -H 'Accept: */*' -H \"X-Q: say \\\"hi\\\"\" \\\n  \
         -H 'Drop:' -u ada:s:cret --data-raw $'{\"a\":\"it\\'s \\u00e9 \\ud83d\\ude00\"}' -H 'Content-Type: application/json' -k",
    );
    assert_eq!(item["name"], json!("h.io/a"));
    assert_eq!(item["protocolProfileBehavior"], json!({"strictSSL": false}));
    let request = &item["request"];
    assert_eq!(request["method"], json!("PUT"));
    assert_eq!(request["url"]["raw"], json!("https://h.io/a?x=1"));
    assert_eq!(
        request["header"][1],
        json!({"key": "X-Q", "value": "say \"hi\""})
    );
    assert_eq!(request["header"].as_array().unwrap().len(), 3);
    assert_eq!(request["auth"]["basic"][1]["value"], json!("s:cret"));
    assert_eq!(request["body"]["raw"], json!("{\"a\":\"it's é 😀\"}"));
    assert_eq!(
        request["body"]["options"],
        json!({"raw": {"language": "json"}})
    );
}

#[test]
fn bodies_are_recognized() {
    let body = |command: &str| request(command)["request"]["body"].clone();
    let form = body("curl h -d 'a=1+2&b=%26' -d c=");
    assert_eq!(form["mode"], json!("urlencoded"));
    assert_eq!(
        form["urlencoded"],
        json!([{"key": "a", "value": "1 2"}, {"key": "b", "value": "&"}, {"key": "c", "value": ""}])
    );
    let raw = request("curl h -d 'plain text'");
    assert_eq!(raw["request"]["body"]["raw"], json!("plain text"));
    assert_eq!(raw["request"]["method"], json!("POST"));
    assert_eq!(
        raw["request"]["header"],
        json!([{"key": "Content-Type", "value": "application/x-www-form-urlencoded"}])
    );
    assert_eq!(
        body("curl h --json '{\"a\":\"b=c\"}'")["mode"],
        json!("raw")
    );
    assert_eq!(
        body("curl h --data-binary @a.bin")["file"],
        json!({"src": "a.bin"})
    );
    assert_eq!(
        body("curl h -F 'a=x;type=text/csv' -F f=@/tmp/f.png --form-string 's=@x;y'")["formdata"],
        json!([{"key": "a", "value": "x", "type": "text", "contentType": "text/csv"},
               {"key": "f", "src": "/tmp/f.png", "type": "file"},
               {"key": "s", "value": "@x;y", "type": "text"}])
    );
    let get = request("curl -G 'http://h/s?a=1' --data-urlencode 'q=a b&c' -d z=1");
    assert_eq!(
        get["request"]["url"]["raw"],
        json!("http://h/s?a=1&q=a%20b%26c&z=1")
    );
    assert_eq!(get["request"]["method"], json!("GET"));
}

#[test]
fn odd_input_is_reported() {
    let error = |command: &str| import_curl(command).err().unwrap();
    assert_eq!(error("wget http://h"), CurlError::NotCurl);
    assert_eq!(error(""), CurlError::NotCurl);
    assert_eq!(error("curl 'http://h"), CurlError::OpenQuote);
    assert_eq!(
        error("curl http://h -H"),
        CurlError::MissingValue("-H".into())
    );
    assert_eq!(error("curl -s"), CurlError::NoUrl);
    let Imported { ignored, .. } = import_curl("curl h --proxy p --http3 -o file").unwrap();
    assert_eq!(ignored, ["--proxy", "--http3"]);
    let item = request("curl ^\"http://h/?a=1^&b=2^\" ^\n  -H ^\"X: \\^\"q\\^\"^\"");
    assert_eq!(item["request"]["url"]["raw"], json!("http://h/?a=1&b=2"));
    assert_eq!(item["request"]["header"][0]["value"], json!("\"q\""));
}

/// Requests that need care with quoting, files and headers.
fn awkward(base: &str, directory: &Path) -> Collection {
    // Windows allows no double quotes in file names.
    let name = if cfg!(windows) {
        "it's a file.txt"
    } else {
        "it's a \"file\".txt"
    };
    let file = directory.join(name);
    std::fs::write(&file, "line 1\nline 2\n").unwrap();
    let request = |method: &str, body: Value| {
        json!({"name": "r", "request": {"method": method, "url": format!("{base}/p a/{{{{x}}}}?q='\"é&l=[1]"),
            "header": [{"key": "X-Odd", "value": "it's \"$HOME\" `x` \\n"}], "body": body}})
    };
    suite(json!([
        request("GET", Value::Null),
        request("DELETE", Value::Null),
        request(
            "POST",
            json!({"mode": "raw", "raw": "it's\n\"q\" \\ $x é 😀", "options": {"raw": {"language": "json"}}})
        ),
        request("POST", json!({"mode": "raw", "raw": "@not-a-file"})),
        request(
            "PATCH",
            json!({"mode": "urlencoded", "urlencoded": [{"key": "a b", "value": "ü&="}]})
        ),
        request("PUT", json!({"mode": "file", "file": {"src": file}})),
        request(
            "POST",
            json!({"mode": "formdata", "formdata": [
            {"key": "t", "value": "@it's;type=x \"q\"", "type": "text"},
            {"key": "j", "value": "{\"a\":\"\\\\\"}", "type": "text", "contentType": "application/json"},
            {"key": "f", "src": file, "type": "file", "contentType": "text/plain"}]})
        )
    ]))
}

/// What matters about a request, without what differs between clients.
fn essence(received: &Received) -> (String, String, Vec<Option<String>>, String) {
    let header = |name: &str| received.header(name).map(str::to_owned);
    let mut kind = header("content-type").unwrap_or_default();
    let mut body = received.text();
    if let Some((form, boundary)) = kind.clone().split_once("; boundary=") {
        body = body.replace(boundary.trim_matches('"'), "BOUNDARY");
        kind = form.to_owned();
        // Clients differ in the case and order of part headers, and in how they
        // escape a quote in a file name.
        body = body
            .split("\r\n")
            .filter(|line| !line.is_empty())
            .map(|line| {
                line.replace("; filename=\"blob\"", "")
                    .replace("%22", "\\\"")
                    .trim_start_matches('-')
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut lines: Vec<_> = body.lines().map(str::to_owned).collect();
        lines.sort();
        body = lines.join("\n");
    }
    (
        received.method.clone(),
        // Python escapes brackets, which means the same.
        received.target.replace("%5B", "[").replace("%5D", "]"),
        vec![header("x-odd"), Some(kind)],
        body,
    )
}

/// Run code for every awkward request and compare with what Restman sends.
fn check(target: Target, run: impl Fn(&str) -> Command) {
    let server = Server::accepting();
    let directory = tempfile::tempdir().unwrap();
    let suite = awkward(&server.url(), directory.path());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for item in &suite.item {
        let Item::Request(item) = item else {
            unreachable!()
        };
        let step = step_for(&suite, item).unwrap();
        let variables = Variables::default();
        let prepared = prepare(&step, &variables, Path::new(".")).unwrap();
        runtime
            .block_on(Client::default().send(&prepared, &step.behavior))
            .unwrap();
        let code = snippet(&outline(&step, &variables).unwrap(), target);
        let output = run(&code).output().unwrap();
        assert!(
            output.status.success(),
            "{code}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let received = server.received();
        let [.., ours, theirs] = received.as_slice() else {
            panic!("nothing arrived:\n{code}")
        };
        assert_eq!(essence(ours), essence(theirs), "{code}");
    }
}

#[test]
#[cfg(unix)]
fn generated_curl_commands_send_the_same_request() {
    check(Target::Curl, |code| {
        let mut command = Command::new("sh");
        command.args(["-c", code]);
        command
    });
}

/// Needs Node 20; run with `--ignored`.
#[test]
#[ignore = "needs Node"]
fn generated_javascript_sends_the_same_request() {
    check(Target::JavaScript, |code| {
        let mut command = Command::new("node");
        command.args(["--input-type=module", "-e", code]);
        command
    });
}

/// Needs Python with `requests`; run with `--ignored`.
#[test]
#[ignore = "needs Python with requests"]
fn generated_python_sends_the_same_request() {
    check(Target::Python, |code| {
        let mut command = Command::new(std::env::var("PYTHON").unwrap_or("python3".into()));
        command.args(["-c", code]);
        command
    });
}

/// Exported and imported again, a request still sends the same.
#[test]
fn curl_round_trips() {
    let directory = tempfile::tempdir().unwrap();
    let suite = awkward("http://h", directory.path());
    let variables = Variables::default();
    for item in suite.requests() {
        let before = outline(&step_for(&suite, item).unwrap(), &variables).unwrap();
        let command = snippet(&before, Target::Curl);
        let item: RequestItem = import_curl(&command).unwrap().item;
        let mut again = suite_of(item);
        again.info.name = None;
        let after = outline(&step_for(&again, again.requests()[0]).unwrap(), &variables).unwrap();
        assert_eq!(before, after, "{command}");
    }
}

fn suite_of(item: RequestItem) -> Collection {
    let mut collection = Collection::new("c");
    collection.item.push(Item::Request(Box::new(item)));
    collection
}

#[test]
fn schemes_beyond_basic_survive_both_ways() {
    let digest = request("curl --digest -u ada:s http://h.test/");
    assert_eq!(digest["request"]["auth"]["type"], json!("digest"));
    let aws =
        request("curl --aws-sigv4 aws:amz:eu-west-1:s3 -u key:secret --http2 https://h.test/");
    let auth = &aws["request"]["auth"];
    assert_eq!(auth["type"], json!("awsv4"));
    let value = |index: usize| auth["awsv4"][index]["value"].clone();
    assert_eq!(
        [value(0), value(1), value(2), value(3)],
        ["key", "secret", "eu-west-1", "s3"].map(Value::from)
    );
    let version = &aws["protocolProfileBehavior"]["protocolVersion"];
    assert_eq!(*version, json!("auto"));

    let code = |item: Value, target: Target| {
        let collection = suite(json!([item]));
        let step = step_for(&collection, collection.requests()[0]).unwrap();
        snippet(&outline(&step, &Variables::default()).unwrap(), target)
    };
    assert!(code(digest.clone(), Target::Curl).contains("--digest"));
    assert!(code(digest, Target::Python).contains("HTTPDigestAuth(\"ada\", \"s\")"));
    assert!(code(aws, Target::JavaScript).contains("AWS4-HMAC-SHA256 Credential=key/"));
}
