//! Authentication that takes more than one request.
use restman_collection::{Auth, Collection};
use restman_engine::*;
use restman_test_server::{Received, Reply, Server};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn collection(kind: &str, params: Value, request: Value) -> Collection {
    let params: Vec<_> = params
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value}))
        .collect();
    serde_json::from_value(json!({
        "info": {"name": "c", "schema": "s"},
        "auth": {"type": kind, kind: params},
        "item": [{"name": "r", "request": request}]
    }))
    .unwrap()
}

/// Run and return the statuses and failures seen, one per request.
async fn outcomes(collection: &Collection, options: &RunOptions) -> Vec<String> {
    let mut seen = Vec::new();
    let mut variables = Variables::default();
    variables.environment.insert("secret".into(), json!("s3"));
    run(collection, &mut variables, options, |event| match event {
        Event::Received { response } => seen.push(response.status.to_string()),
        Event::Failed { failure } => seen.push(failure.to_string()),
        _ => {}
    })
    .await
    .unwrap();
    seen
}

#[tokio::test]
async fn digest_challenges_are_answered_once() {
    let server = Server::start(|request| match request.header("authorization") {
        Some(value) if value.contains("username=\"ada\"") => Reply::new("200 OK", "in"),
        _ => Reply::new("401 Unauthorized", "").header(
            "WWW-Authenticate",
            r#"Digest realm="r", nonce="n1", qop="auth", opaque="o", algorithm=SHA-256"#,
        ),
    });
    let request = json!({"method": "POST", "url": format!("{}/a?b=c", server.url()),
                         "body": {"mode": "raw", "raw": "x"}});
    let good = json!({"username": "ada", "password": "{{secret}}"});
    let good = collection("digest", good, request.clone());
    let options = RunOptions::default();
    assert_eq!(outcomes(&good, &options).await, ["200"]);
    let received = server.received();
    assert_eq!(received.len(), 2);
    assert!(received[0].header("authorization").is_none());
    let answer = received[1].header("authorization").unwrap();
    for part in [
        r#"uri="/a?b=c""#,
        "algorithm=SHA-256",
        "qop=auth",
        r#"opaque="o""#,
    ] {
        assert!(answer.contains(part), "{answer}");
    }
    assert_eq!(received[1].text(), "x");

    // Wrong credentials are not tried forever.
    let bad = collection("digest", json!({"username": "eve"}), request);
    assert_eq!(outcomes(&bad, &options).await, ["401"]);
    assert_eq!(server.received().len(), 4);
}

/// Hands out tokens `t1`, `t2` and so on; everything else echoes the credentials.
fn provider(lifetime: u64) -> Server {
    let issued = Mutex::new(0);
    Server::start(move |request: &Received| {
        if !request.target.starts_with("/token") {
            return Reply::new("200 OK", "");
        }
        if request.text().contains("scope=bad") {
            return Reply::new(
                "400 Bad Request",
                r#"{"error": "invalid_scope", "error_description": "no such scope"}"#,
            );
        }
        let mut issued = issued.lock().unwrap();
        *issued += 1;
        let token = json!({"access_token": format!("t{issued}"), "expires_in": lifetime,
                           "refresh_token": format!("r{issued}")});
        Reply::new("200 OK", token.to_string())
    })
}

fn authorizations(server: &Server) -> Vec<String> {
    server
        .received()
        .iter()
        .filter(|request| !request.target.starts_with("/token"))
        .map(|request| {
            let value = request.header("authorization");
            value.unwrap_or(&request.target).to_owned()
        })
        .collect()
}

fn token_requests(server: &Server) -> Vec<Received> {
    let mut requests = server.received();
    requests.retain(|request| request.target.starts_with("/token"));
    requests
}

#[tokio::test]
async fn tokens_are_requested_once_and_renewed_when_expired() {
    let twice = RunOptions {
        iterations: Some(2),
        ..RunOptions::default()
    };
    let server = provider(3600);
    let params = |scope: &str| {
        json!({"grant_type": "client_credentials", "accessTokenUrl": format!("{}/token", server.url()),
               "clientId": "id", "clientSecret": "{{secret}}", "scope": scope,
               "tokenRequestParams": [{"key": "audience", "value": "api", "enabled": true},
                                      {"key": "off", "value": "1", "enabled": false}]})
    };
    let good = collection("oauth2", params("read write"), json!(server.url()));
    assert_eq!(outcomes(&good, &twice).await, ["200", "200"]);
    assert_eq!(authorizations(&server), ["Bearer t1", "Bearer t1"]);
    let asked = token_requests(&server);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].header("authorization"), Some("Basic aWQ6czM="));
    assert_eq!(
        asked[0].text(),
        "grant_type=client_credentials&scope=read+write&audience=api"
    );

    let bad = collection("oauth2", params("bad"), json!(server.url()));
    let error = &outcomes(&bad, &RunOptions::default()).await[0];
    assert!(error.contains("invalid_scope: no such scope"), "{error}");

    // These are expired on arrival, so the second request renews.
    let server = provider(1);
    let params = json!({"grant_type": "password_credentials", "username": "ada", "password": "p&q",
        "accessTokenUrl": format!("{}/token", server.url()), "clientId": "id",
        "client_authentication": "body", "clientSecret": "s", "addTokenTo": "queryParams"});
    let short = collection("oauth2", params, json!(server.url()));
    outcomes(&short, &twice).await;
    assert_eq!(
        authorizations(&server),
        ["/?access_token=t1", "/?access_token=t2"]
    );
    let bodies: Vec<_> = token_requests(&server).iter().map(Received::text).collect();
    let credentials = "client_id=id&client_secret=s";
    assert_eq!(
        bodies,
        [
            format!("grant_type=password&username=ada&password=p%26q&{credentials}"),
            format!("grant_type=refresh_token&refresh_token=r1&{credentials}"),
        ]
    );
}

#[tokio::test]
async fn a_given_token_is_used_as_it_is() {
    let server = provider(3600);
    let params = json!({"accessToken": "given", "headerPrefix": "Token",
        "grant_type": "client_credentials", "accessTokenUrl": format!("{}/token", server.url())});
    let given = collection("oauth2", params, json!(server.url()));
    outcomes(&given, &RunOptions::default()).await;
    assert_eq!(authorizations(&server), ["Token given"]);
    assert_eq!(server.received().len(), 1);
}

#[tokio::test]
async fn signing_in_with_a_browser_yields_a_token() {
    let server = provider(3600);
    let mut auth = Auth::new("oauth2");
    for (key, value) in [
        ("grant_type", "authorization_code_with_pkce"),
        ("authUrl", "https://login.test/authorize?tenant=1"),
        ("accessTokenUrl", &format!("{}/token", server.url())),
        ("clientId", "app"),
        ("scope", "all"),
    ] {
        auth.set_param(key, value);
    }
    let (variables, tokens) = (Variables::default(), Tokens::default());
    let opened = Arc::new(Mutex::new(None));
    let browse = |address: String| {
        let url: url::Url = address.parse().unwrap();
        *opened.lock().unwrap() = Some(address);
        let param = |name: &str| {
            let mut pairs = url.query_pairs();
            pairs.find(|(key, _)| key == name).unwrap().1.into_owned()
        };
        let (callback, state) = (param("redirect_uri"), param("state"));
        tokio::spawn(async move {
            // Idle and foreign connections do not get in the way.
            let port = callback.parse::<url::Url>().unwrap().port().unwrap();
            let _idle = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
            let mut client = Client::default();
            for (query, status) in [("state=wrong&code=evil", 404), ("code=c0de&state=", 200)] {
                let state = if status == 200 { &state } else { "" };
                let request = PreparedRequest {
                    method: "GET".into(),
                    url: format!("{callback}?{query}{state}").parse().unwrap(),
                    headers: Vec::new(),
                    body: None,
                    unresolved: Vec::new(),
                };
                let response = client.send(&request, &Behavior::default()).await.unwrap();
                assert_eq!(response.status, status);
            }
        });
    };
    let options = ClientOptions::default();
    let token = request_token(&auth, &variables, &options, &tokens, browse)
        .await
        .unwrap();
    assert_eq!(token.access, "t1");
    assert_eq!(tokens.get(&auth, &variables), Some(token));
    let opened = opened.lock().unwrap().clone().unwrap();
    assert!(opened.starts_with("https://login.test/authorize?tenant=1&response_type=code&"));
    assert!(opened.contains("code_challenge_method=S256"));
    let body = token_requests(&server)[0].text();
    for part in [
        "code=c0de",
        "code_verifier=",
        "client_id=app",
        "redirect_uri=http",
    ] {
        assert!(body.contains(part), "{body}");
    }

    auth.set_param("redirect_uri", "https://oauth.pstmn.io/v1/callback");
    let refused = request_token(&auth, &variables, &options, &tokens, |_| {}).await;
    assert!(matches!(refused, Err(TokenError::Callback(_))));
}
