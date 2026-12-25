//! The engine against local servers.
use restman_collection::Collection;
use restman_engine::*;
use restman_test_server::{Received, Reply, Server};
use serde_json::{Value, json};
use std::{io::Write, path::Path, sync::Arc, time::Duration};

fn collection(items: Value) -> Collection {
    serde_json::from_value(json!({"info": {"name": "c", "schema": "s"}, "item": items})).unwrap()
}

/// Send one collection item and return the outcome.
async fn send_with(client: &mut Client, item: Value) -> Result<Response, SendError> {
    let collection = collection(json!([item]));
    let step = &plan(&collection, &[]).unwrap()[0];
    let request = prepare(step, &Variables::default(), Path::new(".")).unwrap();
    client.send(&request, &step.behavior).await
}

async fn send(item: Value) -> Result<Response, SendError> {
    send_with(&mut Client::default(), item).await
}

fn echo_server() -> Server {
    Server::accepting()
}

async fn sent_body(server: &Server, body: Value) -> Received {
    let url = server.url();
    send(json!({"name": "r", "request": {"method": "POST", "url": url, "body": body}}))
        .await
        .unwrap();
    server.received().pop().unwrap()
}

#[tokio::test]
async fn a_request_arrives_as_written() {
    let server = Server::start(|_| Reply::new("201 Made Up", "done").header("X-Reply", "yes"));
    let response = send(json!({"name": "r", "request": {
        "method": "PATCH", "url": format!("{}/a/b?x=1&flag#frag", server.url()),
        "header": [{"key": "x-one", "value": "1"}, {"key": "x-one", "value": "2"},
                   {"key": "x-off", "value": "3", "disabled": true}]
    }}))
    .await
    .unwrap();
    assert_eq!(
        (response.status, response.reason.as_str()),
        (201, "Made Up")
    );
    assert_eq!(response.header("x-reply"), Some("yes"));
    assert_eq!(response.body, b"done");
    assert!(response.timings.total >= response.timings.first_byte);

    let received = &server.received()[0];
    assert_eq!(
        (received.method.as_str(), received.target.as_str()),
        ("PATCH", "/a/b?x=1&flag")
    );
    assert_eq!(
        received
            .headers
            .iter()
            .filter(|(name, _)| name == "X-One")
            .count(),
        2
    );
    assert!(received.header("x-off").is_none());
    assert_eq!(
        received.header("host"),
        Some(format!("127.0.0.1:{}", server.port()).as_str())
    );
    assert_eq!(received.header("accept"), Some("*/*"));
}

#[tokio::test]
async fn every_body_type_is_encoded() {
    let server = echo_server();
    let form = sent_body(
        &server,
        json!({"mode": "urlencoded", "urlencoded": [
        {"key": "a b", "value": "1&2"}, {"key": "a b", "value": "é"},
        {"key": "off", "value": "x", "disabled": true}]}),
    )
    .await;
    assert_eq!(form.text(), "a%20b=1%262&a%20b=%C3%A9");
    assert_eq!(
        form.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );

    let graphql = sent_body(
        &server,
        json!({"mode": "graphql", "graphql": {
        "query": "query Q { a }", "operationName": "Q", "variables": "{\"n\": 1.0}"}}),
    )
    .await;
    assert_eq!(
        graphql.text(),
        r#"{"query":"query Q { a }","operationName":"Q","variables":{"n": 1.0}}"#
    );

    let mut file = tempfile::Builder::new().suffix(".json").tempfile().unwrap();
    file.write_all(b"\x00\xffraw").unwrap();
    let path = file.path().to_str().unwrap();
    let binary = sent_body(&server, json!({"mode": "file", "file": {"src": path}})).await;
    assert_eq!(binary.body, b"\x00\xffraw");
    assert_eq!(binary.header("content-type"), Some("application/json"));

    let empty = sent_body(&server, json!({})).await;
    assert_eq!(empty.header("content-length"), Some("0"));

    let multipart = sent_body(
        &server,
        json!({"mode": "formdata", "formdata": [
        {"key": "note", "value": "hi", "type": "text"},
        {"key": "up", "type": "file", "src": [path]}]}),
    )
    .await;
    let kind = multipart.header("content-type").unwrap();
    let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
    let name = file.path().file_name().unwrap().to_str().unwrap();
    let mut expected = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nhi\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"up\"; filename=\"{name}\"\r\n\
         Content-Type: application/json\r\n\r\n"
    )
    .into_bytes();
    expected.extend(b"\x00\xffraw");
    expected.extend(format!("\r\n--{boundary}--\r\n").bytes());
    assert_eq!(multipart.body, expected);
}

#[tokio::test]
async fn compressed_responses_are_decoded() {
    let server = Server::start(|request| {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        encoder.write_all(b"plain text").unwrap();
        let body = if request.target == "/broken" {
            b"not gzip".to_vec()
        } else {
            encoder.finish().unwrap()
        };
        Reply::new("200 OK", body).header("Content-Encoding", "gzip")
    });
    let response = send(json!({"name": "r", "request": server.url()}))
        .await
        .unwrap();
    assert_eq!(response.body, b"plain text");
    assert_ne!(response.transferred, response.body.len());
    let broken = send(json!({"name": "r", "request": format!("{}/broken", server.url())})).await;
    assert!(matches!(broken, Err(SendError::Decode(_))));
    let head = json!({"name": "r", "request": {"method": "HEAD", "url": server.url()}});
    assert!(send(head).await.unwrap().body.is_empty());
}

#[tokio::test]
async fn redirects_drop_the_body_and_foreign_credentials() {
    let other = echo_server();
    let away = other.url();
    let server = Server::start(move |request| match request.target.as_str() {
        "/away" => Reply::new("302 Found", "").header("Location", format!("{away}/landed")),
        "/keep" => Reply::new("307 Temporary Redirect", "").header("Location", "/landed"),
        "/loop" => Reply::new("302 Found", "").header("Location", "/loop"),
        _ => Reply::new("200 OK", "end"),
    });
    let request = |path: &str, behavior: Value| {
        json!({"name": "r", "protocolProfileBehavior": behavior, "request": {
            "method": "POST", "url": format!("{}{path}", server.url()),
            "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "t"}]},
            "body": {"mode": "raw", "raw": "payload"}}})
    };

    let response = send(request("/away", json!({}))).await.unwrap();
    assert_eq!(
        (response.redirects.len(), response.redirects[0].status),
        (1, 302)
    );
    let landed = &other.received()[0];
    assert_eq!(
        (landed.method.as_str(), landed.target.as_str()),
        ("GET", "/landed")
    );
    assert!(landed.body.is_empty() && landed.header("content-type").is_none());
    assert!(landed.header("authorization").is_none());

    send(request("/keep", json!({}))).await.unwrap();
    let kept = server.received().pop().unwrap();
    assert_eq!(
        (kept.method.as_str(), kept.text().as_str()),
        ("POST", "payload")
    );
    assert_eq!(kept.header("authorization"), Some("Bearer t"));

    let looped = send(request("/loop", json!({"maxRedirects": 2}))).await;
    assert!(matches!(looped, Err(SendError::TooManyRedirects(2))));
    let stopped = send(request("/loop", json!({"followRedirects": false})))
        .await
        .unwrap();
    assert_eq!(stopped.status, 302);
}

#[tokio::test]
async fn cookies_are_kept_between_requests_unless_disabled() {
    let server = Server::start(|_| Reply::new("200 OK", "").header("Set-Cookie", "sid=1; Path=/"));
    let mut client = Client::default();
    let request = json!({"url": server.url(), "header": [{"key": "Cookie", "value": "own=2"}]});
    let plain = json!({"name": "r", "request": request});
    let disabled = json!({"name": "r", "request": request,
        "protocolProfileBehavior": {"disableCookies": true}});
    for item in [plain.clone(), plain, disabled] {
        send_with(&mut client, item).await.unwrap();
    }
    let sent: Vec<_> = server
        .received()
        .iter()
        .map(|request| request.header("cookie").unwrap().to_owned())
        .collect();
    assert_eq!(sent, ["own=2", "own=2; sid=1", "own=2"]);
}

#[tokio::test]
async fn slow_and_unreachable_servers_fail_clearly() {
    let server = Server::start(|_| {
        std::thread::sleep(Duration::from_secs(2));
        Reply::new("200 OK", "")
    });
    let timeout = Some(Duration::from_millis(50));
    let mut client = Client::new(ClientOptions {
        timeout,
        ..Default::default()
    });
    let slow = send_with(&mut client, json!({"name": "r", "request": server.url()})).await;
    assert!(matches!(slow, Err(SendError::Timeout(_))));

    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let refused = send(json!({"name": "r", "request": format!("http://{address}")})).await;
    assert!(matches!(refused, Err(SendError::Connect { .. })));
}

#[tokio::test]
async fn untrusted_certificates_are_refused_unless_allowed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::{TlsAcceptor, rustls};
    let signed = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(signed.signing_key.serialize_der());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![signed.cert.der().clone()], key.into())
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let acceptor = TlsAcceptor::from(Arc::new(config));
        while let Ok((stream, _)) = listener.accept().await {
            if let Ok(mut stream) = acceptor.accept(stream).await {
                let _ = stream.read(&mut [0; 4096]).await;
                let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nsecret";
                let _ = stream.write_all(reply).await;
                let _ = stream.shutdown().await;
            }
        }
    });
    let request = |behavior: Value| {
        json!({"name": "r", "protocolProfileBehavior": behavior,
               "request": format!("https://localhost:{port}/")})
    };
    let refused = send(request(json!({}))).await;
    assert!(matches!(refused, Err(SendError::Tls { .. })), "{refused:?}");
    let allowed = send(request(json!({"strictSSL": false}))).await.unwrap();
    assert_eq!(allowed.body, b"secret");
    assert!(!allowed.timings.tls.is_zero());
}

#[tokio::test]
async fn a_run_reports_every_request_and_stops_on_bail() {
    let server = echo_server();
    let collection = collection(json!([
        {"name": "ok", "request": format!("{}/{{{{who}}}}", server.url())},
        {"name": "bad", "request": "{{undefined}}/x"},
        {"name": "last", "request": server.url()}
    ]));
    let mut variables = Variables::default();
    variables.environment.insert("who".into(), json!("me"));
    let mut options = RunOptions {
        iterations: 2,
        ..Default::default()
    };
    let mut log = Vec::new();
    let summary = run(&collection, &mut variables, &options, |event| match event {
        Event::IterationStarted { number, .. } => log.push(format!("#{number}")),
        Event::Received { response } => log.push(response.url.path().to_owned()),
        Event::Failed { failure } => log.push(failure.to_string()),
        Event::RequestStarted { .. } | Event::Sending { .. } => {}
    })
    .await
    .unwrap();
    let error = "variable {{undefined}} in the host is not defined";
    assert_eq!(log, ["#1", "/me", error, "/", "#2", "/me", error, "/"]);
    assert_eq!((summary.requests, summary.failed), (6, 2));

    options.bail = true;
    let summary = run(&collection, &mut variables, &options, |_| {})
        .await
        .unwrap();
    assert_eq!((summary.requests, summary.failed), (2, 1));
}
