//! When connections are used again, and when they must not be.
use restman_engine::*;
use restman_test_server::{Reply, Server};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
};

fn request(method: &str, url: &str) -> PreparedRequest {
    PreparedRequest {
        method: method.into(),
        url: url.parse().unwrap(),
        headers: Vec::new(),
        body: None,
        unresolved: Vec::new(),
    }
}

async fn send(client: &mut Client, method: &str, url: String) -> Result<Response, SendError> {
    let request = request(method, &url);
    client.send(&request, &Behavior::default()).await
}

/// The connection each request came over.
fn connections(server: &Server) -> Vec<usize> {
    let received = server.received();
    received.iter().map(|request| request.connection).collect()
}

#[tokio::test]
async fn requests_to_a_host_share_a_connection() {
    let server = Server::start(|_| Reply::new("200 OK", "hello"));
    let mut client = Client::default();
    let first = send(&mut client, "GET", server.url()).await.unwrap();
    assert!(!first.timings.reused);
    assert!(first.timings.connect > Duration::ZERO);
    for method in ["POST", "HEAD", "DELETE"] {
        let response = send(&mut client, method, server.url()).await.unwrap();
        assert!(response.timings.reused);
        assert_eq!(response.timings.connect, Duration::ZERO);
        assert!(response.timings.http > Duration::ZERO);
    }
    assert_eq!(connections(&server), [1, 1, 1, 1]);

    // Another client has its own, and so does another name for the host.
    send(&mut Client::default(), "GET", server.url())
        .await
        .unwrap();
    let named = format!("http://localhost:{}", server.port());
    send(&mut client, "GET", named).await.unwrap();
    assert_eq!(connections(&server)[4..], [2, 3]);
}

#[tokio::test]
async fn connections_are_not_kept_if_told_so() {
    let server = Server::start(|_| Reply::new("200 OK", ""));
    let mut client = Client::new(ClientOptions {
        reuse_connections: false,
        ..ClientOptions::default()
    });
    for _ in 0..3 {
        send(&mut client, "GET", server.url()).await.unwrap();
    }
    assert_eq!(connections(&server), [1, 2, 3]);
}

#[tokio::test]
async fn announced_and_silent_ends_are_noticed() {
    let server = Server::start(|request| match request.target.as_str() {
        "/close" => Reply::new("200 OK", "").header("Connection", "close"),
        "/hang-up" => Reply::new("200 OK", "").hang_up(),
        _ => Reply::new("200 OK", ""),
    });
    let mut client = Client::default();
    for path in ["/close", "/a", "/hang-up", "/b"] {
        // A POST, because it must not depend on being repeated.
        let url = format!("{}{path}", server.url());
        send(&mut client, "POST", url).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(connections(&server), [1, 2, 2, 3]);

    let mut last = request("GET", &server.url());
    last.headers.push(("Connection".into(), "close".into()));
    client.send(&last, &Behavior::default()).await.unwrap();
    send(&mut client, "GET", server.url()).await.unwrap();
    assert_eq!(connections(&server)[4..], [3, 4]);
}

/// Ends the connection on the second request, as if it had just been closing.
fn closing() -> Server {
    let count = AtomicUsize::new(0);
    Server::start(move |_| match count.fetch_add(1, Ordering::Relaxed) {
        1 => Reply::none(),
        _ => Reply::new("200 OK", ""),
    })
}

#[tokio::test]
async fn only_harmless_requests_are_repeated() {
    let server = closing();
    let mut client = Client::default();
    send(&mut client, "GET", server.url()).await.unwrap();
    let repeated = send(&mut client, "PUT", server.url()).await.unwrap();
    assert!(!repeated.timings.reused);
    assert_eq!(connections(&server), [1, 1, 2]);

    let server = closing();
    send(&mut client, "GET", server.url()).await.unwrap();
    let error = send(&mut client, "POST", server.url()).await.unwrap_err();
    assert!(matches!(error, SendError::Http(_)), "{error}");
    assert_eq!(connections(&server), [1, 1]);
}

#[tokio::test]
async fn a_new_connection_that_fails_is_not_tried_again() {
    let server = Server::start(|_| Reply::none());
    let outcome = send(&mut Client::default(), "GET", server.url()).await;
    assert!(outcome.is_err());
    assert_eq!(server.received().len(), 1);
}

/// Answers with the path, which takes a while for `/slow`.
fn slow_server() -> Server {
    Server::start(|request| {
        if request.target == "/slow" {
            thread::sleep(Duration::from_millis(400));
        }
        Reply::new("200 OK", request.target.clone())
    })
}

#[tokio::test]
async fn an_unfinished_exchange_ends_its_connection() {
    let server = slow_server();
    let mut client = Client::new(ClientOptions {
        timeout: Some(Duration::from_millis(150)),
        ..ClientOptions::default()
    });
    send(&mut client, "GET", server.url()).await.unwrap();
    let slow = format!("{}/slow", server.url());
    let error = send(&mut client, "GET", slow).await.unwrap_err();
    assert!(matches!(error, SendError::Timeout(_)), "{error}");
    // The late answer must not be taken for this one's.
    let next = send(&mut client, "GET", format!("{}/next", server.url()));
    assert_eq!(next.await.unwrap().body, b"/next");
    assert_eq!(connections(&server), [1, 1, 2]);
}

#[tokio::test]
async fn redirects_and_runs_reuse_connections() {
    let server = Server::start(|request| match request.target.as_str() {
        "/from" => Reply::new("302 Found", "moved").header("Location", "/to"),
        _ => Reply::new("200 OK", ""),
    });
    let from = format!("{}/from", server.url());
    let response = send(&mut Client::default(), "GET", from).await.unwrap();
    assert!(response.timings.reused);
    assert!(response.timings.http >= response.timings.first_byte);
    assert!(response.timings.total >= response.timings.http);
    assert_eq!(connections(&server), [1, 1]);

    let collection = serde_json::from_value(serde_json::json!({
        "info": {"name": "Run", "schema": ""},
        "item": [{"name": "One", "request": server.url()}],
    }))
    .unwrap();
    let options = RunOptions {
        iterations: Some(1000),
        ..RunOptions::default()
    };
    let mut variables = Variables::default();
    let summary = run(&collection, &mut variables, &options, |_| {}).await;
    assert_eq!(summary.unwrap().requests_failed, 0);
    let used = connections(&server);
    assert_eq!(used.len(), 1002);
    assert!(used[2..].iter().all(|&connection| connection == 2));
}
