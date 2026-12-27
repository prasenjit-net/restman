//! Getting OAuth 2.0 access tokens. Newman only uses tokens it is given; here
//! they are requested when missing, and renewed when they expire.
use crate::{
    Behavior, Client, ClientOptions, PreparedRequest, SendError, Variables, digest::hex,
    prepare::parse_url,
};
use aws_lc_rs::{digest, rand};
use base64::{
    Engine,
    prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD},
};
use restman_collection::{Auth, display_value};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinSet,
};

/// How long the user has to sign in.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(300);
/// Renew a token this long before it expires.
const MARGIN: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("the {0} is missing")]
    Missing(&'static str),
    #[error("invalid {what}: {value}")]
    Address { what: &'static str, value: String },
    #[error("the \"{0}\" grant type is not supported")]
    Grant(String),
    #[error("cannot get an access token: {0}")]
    Send(#[from] SendError),
    #[error("cannot get an access token: {0}")]
    Refused(String),
    #[error(
        "the callback URL must be an address on this computer, such as \
         http://127.0.0.1:8765/callback, and be registered with the provider; got {0}"
    )]
    Callback(String),
    #[error("cannot listen on {address}: {source}")]
    Listen { address: String, source: io::Error },
    #[error("nobody signed in within {} minutes", SIGN_IN_LIMIT.as_secs() / 60)]
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub access: String,
    pub refresh: Option<String>,
    pub expires: Option<Instant>,
}

impl Token {
    pub fn is_expired(&self) -> bool {
        self.expires
            .is_some_and(|expires| expires < Instant::now() + MARGIN)
    }
}

/// Tokens received so far, shared by everyone holding a clone.
#[derive(Clone, Debug, Default)]
pub struct Tokens {
    received: Arc<Mutex<HashMap<String, Token>>>,
    /// Held while getting a token, so that users who need the same one wait for
    /// it instead of all asking.
    pending: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl Tokens {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Token>> {
        self.received.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn turn(&self, key: String) -> Arc<tokio::sync::Mutex<()>> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.entry(key).or_default().clone()
    }

    /// The token received for these settings.
    pub fn get(&self, auth: &Auth, variables: &Variables) -> Option<Token> {
        self.lock()
            .get(&Settings::new(auth, variables).key())
            .cloned()
    }

    pub fn forget(&self, auth: &Auth, variables: &Variables) {
        self.lock().remove(&Settings::new(auth, variables).key());
    }

    /// The settings with the received token filled in, unless it has expired.
    pub fn fill(&self, auth: &Auth, variables: &Variables) -> Option<Auth> {
        if auth.kind != "oauth2" {
            return None;
        }
        let token = self.get(auth, variables)?;
        (!token.is_expired()).then(|| with_token(auth, token.access))
    }
}

/// A token on its way to another process, where an [`Instant`] means nothing.
#[derive(Serialize, Deserialize)]
struct Sent {
    key: String,
    access: String,
    refresh: Option<String>,
    /// From now on.
    expires: Option<Duration>,
}

impl Serialize for Tokens {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let now = Instant::now();
        serializer.collect_seq(self.lock().iter().map(|(key, token)| Sent {
            key: key.clone(),
            access: token.access.clone(),
            refresh: token.refresh.clone(),
            expires: token.expires.map(|at| at.saturating_duration_since(now)),
        }))
    }
}

impl<'de> Deserialize<'de> for Tokens {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let now = Instant::now();
        let sent = Vec::<Sent>::deserialize(deserializer)?;
        let received = sent.into_iter().map(|token| {
            let expires = token.expires.and_then(|left| now.checked_add(left));
            let Sent {
                key,
                access,
                refresh,
                ..
            } = token;
            let token = Token {
                access,
                refresh,
                expires,
            };
            (key, token)
        });
        Ok(Self {
            received: Arc::new(Mutex::new(received.collect())),
            ..Self::default()
        })
    }
}

fn with_token(auth: &Auth, token: String) -> Auth {
    let mut auth = auth.clone();
    auth.set_param("accessToken", token);
    auth
}

/// The settings to sign a request with: a token is renewed or requested if
/// that takes no user. None if `auth` can be used as it is.
pub(crate) async fn ensure_token(
    auth: Option<&Auth>,
    variables: &Variables,
    client: &mut Client,
    tokens: &Tokens,
) -> Result<Option<Auth>, TokenError> {
    let Some(auth) = auth.filter(|auth| auth.kind == "oauth2") else {
        return Ok(None);
    };
    if let Some(auth) = tokens.fill(auth, variables) {
        return Ok(Some(auth));
    }
    let settings = Settings::new(auth, variables);
    let turn = tokens.turn(settings.key());
    let _turn = turn.lock().await;
    if let Some(auth) = tokens.fill(auth, variables) {
        return Ok(Some(auth));
    }
    let expired = tokens.get(auth, variables);
    let has_token = !settings.param("accessToken").is_empty();
    let unattended = matches!(
        settings.grant(),
        "client_credentials" | "password_credentials"
    );
    let refresh = expired.as_ref().and_then(|token| token.refresh.clone());
    let token = if let Some(refresh) = refresh {
        match settings.refresh(client, refresh).await {
            Err(_) if unattended => settings.fetch(client).await?,
            other => other?,
        }
    } else if unattended
        && (expired.is_some() || !has_token)
        && !settings.param("accessTokenUrl").is_empty()
    {
        settings.fetch(client).await?
    } else {
        return Ok(None);
    };
    tokens.lock().insert(settings.key(), token.clone());
    Ok(Some(with_token(auth, token.access)))
}

/// Get a new token, whatever is there already. `browse` is given the address
/// where the user signs in, for grant types that need it.
pub async fn request_token(
    auth: &Auth,
    variables: &Variables,
    options: &ClientOptions,
    tokens: &Tokens,
    browse: impl FnOnce(String),
) -> Result<Token, TokenError> {
    let settings = Settings::new(auth, variables);
    let mut client = Client::new(options.clone());
    let token = match settings.grant() {
        "client_credentials" | "password_credentials" => settings.fetch(&mut client).await?,
        "authorization_code" => settings.sign_in(&mut client, false, browse).await?,
        "authorization_code_with_pkce" => settings.sign_in(&mut client, true, browse).await?,
        other => return Err(TokenError::Grant(other.into())),
    };
    tokens.lock().insert(settings.key(), token.clone());
    Ok(token)
}

/// An auth's parameters with variables resolved.
struct Settings(Map<String, Value>);

impl Settings {
    fn new(auth: &Auth, variables: &Variables) -> Self {
        let mut params = Map::new();
        let mut add = |name: &str, value: &Value| {
            let mut value = value.clone();
            resolve(&mut value, variables);
            params.insert(name.into(), value);
        };
        match auth.schemes.get("oauth2") {
            Some(Value::Array(list)) => {
                for param in list {
                    if let (Some(name), Some(value)) = (param["key"].as_str(), param.get("value")) {
                        add(name, value);
                    }
                }
            }
            Some(Value::Object(fields)) => {
                fields.iter().for_each(|(name, value)| add(name, value));
            }
            _ => {}
        }
        Self(params)
    }

    fn param(&self, name: &str) -> String {
        self.0.get(name).map(display_value).unwrap_or_default()
    }

    fn grant(&self) -> &str {
        match self.0.get("grant_type").and_then(Value::as_str) {
            Some(grant) if !grant.is_empty() => grant,
            _ => "authorization_code",
        }
    }

    fn required(&self, name: &str, what: &'static str) -> Result<String, TokenError> {
        Some(self.param(name))
            .filter(|value| !value.is_empty())
            .ok_or(TokenError::Missing(what))
    }

    fn address(&self, name: &str, what: &'static str) -> Result<url::Url, TokenError> {
        let value = self.required(name, what)?;
        parse_url(value.trim()).map_err(|_| TokenError::Address { what, value })
    }

    /// Tells apart what the tokens are good for.
    fn key(&self) -> String {
        let names = [
            "authUrl",
            "accessTokenUrl",
            "clientId",
            "scope",
            "username",
            "tokenRequestParams",
        ];
        let mut key: Vec<_> = names.map(|name| self.param(name)).into();
        key.push(self.grant().into());
        json!(key).to_string()
    }

    /// Extra parameters for one of the requests: name, value and place.
    fn extra(&self, list: &str) -> Vec<(String, String, String)> {
        let text =
            |param: &Value, name: &str| param.get(name).map(display_value).unwrap_or_default();
        let params = self.0.get(list).and_then(Value::as_array);
        params
            .into_iter()
            .flatten()
            .filter(|param| param["enabled"] != json!(false))
            .map(|param| {
                (
                    text(param, "key"),
                    text(param, "value"),
                    text(param, "send_as"),
                )
            })
            .filter(|(name, _, _)| !name.is_empty())
            .collect()
    }

    /// Get a token without the user.
    async fn fetch(&self, client: &mut Client) -> Result<Token, TokenError> {
        let mut form = Vec::new();
        if self.grant() == "password_credentials" {
            form.push(("grant_type", "password".into()));
            form.push(("username", self.param("username")));
            form.push(("password", self.param("password")));
        } else {
            form.push(("grant_type", "client_credentials".into()));
        }
        form.push(("scope", self.param("scope")));
        self.ask(client, form, "tokenRequestParams").await
    }

    async fn refresh(&self, client: &mut Client, refresh: String) -> Result<Token, TokenError> {
        let form = vec![
            ("grant_type", "refresh_token".into()),
            ("refresh_token", refresh.clone()),
        ];
        let mut token = self.ask(client, form, "refreshRequestParams").await?;
        // The old one stays valid unless there is a new one.
        token.refresh.get_or_insert(refresh);
        Ok(token)
    }

    /// Send a request to the token endpoint.
    async fn ask(
        &self,
        client: &mut Client,
        mut form: Vec<(&str, String)>,
        extra: &str,
    ) -> Result<Token, TokenError> {
        form.retain(|(_, value)| !value.is_empty());
        let refresh_url = "refreshTokenUrl";
        let mut url = if extra == "refreshRequestParams" && !self.param(refresh_url).is_empty() {
            self.address(refresh_url, "refresh token URL")?
        } else {
            self.address("accessTokenUrl", "access token URL")?
        };
        let mut headers = vec![
            ("Accept".to_owned(), "application/json".to_owned()),
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
        ];
        let (id, secret) = (self.param("clientId"), self.param("clientSecret"));
        if self.param("client_authentication") == "body" || secret.is_empty() {
            for (name, value) in [("client_id", id), ("client_secret", secret)] {
                if !value.is_empty() {
                    form.push((name, value));
                }
            }
        } else {
            let pair = BASE64_STANDARD.encode(format!("{id}:{secret}"));
            headers.push(("Authorization".into(), format!("Basic {pair}")));
        }
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        body.extend_pairs(&form);
        for (name, value, place) in self.extra(extra) {
            match place.as_str() {
                "request_header" => headers.push((name, value)),
                "request_url" => {
                    url.query_pairs_mut().append_pair(&name, &value);
                }
                _ => {
                    body.append_pair(&name, &value);
                }
            }
        }
        let request = PreparedRequest {
            method: "POST".into(),
            url,
            headers,
            body: Some(body.finish().into_bytes()),
            unresolved: Vec::new(),
        };
        let behavior = Behavior {
            disable_cookies: true,
            ..Behavior::default()
        };
        let response = client.send(&request, &behavior).await?;
        token_from(response.status, &response.body)
    }

    /// Have the user sign in with a browser, then trade the code for a token.
    async fn sign_in(
        &self,
        client: &mut Client,
        pkce: bool,
        browse: impl FnOnce(String),
    ) -> Result<Token, TokenError> {
        let mut address = self.address("authUrl", "authorization URL")?;
        self.address("accessTokenUrl", "access token URL")?;
        let client_id = self.required("clientId", "client ID")?;
        let (listener, callback) = listen(&self.param("redirect_uri")).await?;
        let state = Some(self.param("state"))
            .filter(|state| !state.is_empty())
            .unwrap_or_else(random);
        let verifier = Some(self.param("code_verifier"))
            .filter(|verifier| !verifier.is_empty())
            .unwrap_or_else(random);
        {
            let mut query = address.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", &client_id)
                .append_pair("redirect_uri", callback.as_str())
                .append_pair("state", &state);
            let scope = self.param("scope");
            if !scope.is_empty() {
                query.append_pair("scope", &scope);
            }
            if pkce {
                let (challenge, method) = if self.param("challengeAlgorithm") == "plain" {
                    (verifier.clone(), "plain")
                } else {
                    let hash = digest::digest(&digest::SHA256, verifier.as_bytes());
                    (BASE64_URL_SAFE_NO_PAD.encode(hash), "S256")
                };
                query
                    .append_pair("code_challenge", &challenge)
                    .append_pair("code_challenge_method", method);
            }
            for (name, value, _) in self.extra("authRequestParams") {
                query.append_pair(&name, &value);
            }
        }
        browse(address.into());
        let code = tokio::time::timeout(SIGN_IN_LIMIT, wait(listener, &callback, &state))
            .await
            .map_err(|_| TokenError::TimedOut)??;
        let mut form = vec![
            ("grant_type", "authorization_code".into()),
            ("code", code),
            ("redirect_uri", callback.into()),
        ];
        if pkce {
            form.push(("code_verifier", verifier));
        }
        self.ask(client, form, "tokenRequestParams").await
    }
}

fn resolve(value: &mut Value, variables: &Variables) {
    match value {
        Value::String(text) => *text = variables.resolve(text),
        Value::Array(items) => items.iter_mut().for_each(|item| resolve(item, variables)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|item| resolve(item, variables)),
        _ => {}
    }
}

fn random() -> String {
    let mut bytes = [0; 32];
    rand::fill(&mut bytes).expect("the system provides random numbers");
    hex(&bytes)
}

/// Read a token endpoint's answer, as JSON or (some providers) as a form.
fn token_from(status: u16, body: &[u8]) -> Result<Token, TokenError> {
    let fields: Map<String, Value> = serde_json::from_slice(body).unwrap_or_else(|_| {
        url::form_urlencoded::parse(body)
            .map(|(name, value)| (name.into_owned(), value.into_owned().into()))
            .collect()
    });
    let text = |name: &str| {
        let value = fields.get(name).filter(|value| !value.is_null());
        value.map(display_value).filter(|value| !value.is_empty())
    };
    let Some(access) = text("access_token").filter(|_| status < 400) else {
        let reason = [text("error"), text("error_description")];
        let reason: Vec<_> = reason.into_iter().flatten().collect();
        return Err(TokenError::Refused(if reason.is_empty() {
            format!("the server answered {status} without one")
        } else {
            reason.join(": ")
        }));
    };
    let lifetime = text("expires_in").and_then(|seconds| seconds.parse::<f64>().ok());
    let lifetime = lifetime.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
    Ok(Token {
        access,
        refresh: text("refresh_token"),
        expires: lifetime.and_then(|lifetime| Instant::now().checked_add(lifetime)),
    })
}

/// Listen where the provider will send the user back to.
async fn listen(callback: &str) -> Result<(TcpListener, url::Url), TokenError> {
    let refused = || TokenError::Callback(callback.into());
    let mut url = match callback.trim() {
        "" => url::Url::parse("http://127.0.0.1:0/callback").expect("a valid address"),
        text => url::Url::parse(text).map_err(|_| refused())?,
    };
    let host = match url.host_str() {
        Some("127.0.0.1" | "localhost") => "127.0.0.1",
        Some("[::1]") => "::1",
        _ => return Err(refused()),
    };
    if url.scheme() != "http" {
        return Err(refused());
    }
    let port = url.port().unwrap_or(80);
    let listener = TcpListener::bind((host, port))
        .await
        .map_err(|source| TokenError::Listen {
            address: format!("{host}:{port}"),
            source,
        })?;
    if port == 0
        && let Ok(address) = listener.local_addr()
    {
        let _ = url.set_port(Some(address.port()));
    }
    Ok((listener, url))
}

/// Wait for the browser to come back with a code.
async fn wait(
    listener: TcpListener,
    callback: &url::Url,
    state: &str,
) -> Result<String, TokenError> {
    let (sender, mut receiver) = mpsc::channel(1);
    // Browsers open connections they may never use, so none may block others.
    let mut visits = JoinSet::new();
    loop {
        tokio::select! {
            Ok((stream, _)) = listener.accept() => {
                let (callback, state) = (callback.clone(), state.to_owned());
                let sender = sender.clone();
                visits.spawn(async move {
                    if let Some(outcome) = visit(stream, &callback, &state).await {
                        let _ = sender.send(outcome).await;
                    }
                });
            }
            Some(outcome) = receiver.recv() => return outcome,
        }
    }
}

/// Answer one connection. None if it was not the awaited one.
async fn visit(
    stream: TcpStream,
    callback: &url::Url,
    state: &str,
) -> Option<Result<String, TokenError>> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.ok()?;
    let target = line.split(' ').nth(1)?.to_owned();
    // Closing with unread input would drop the answer.
    loop {
        let mut header = String::new();
        let read = stream.read_line(&mut header).await.ok()?;
        if read == 0 || header.trim().is_empty() {
            break;
        }
    }
    let url = callback.join(&target).ok()?;
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let outcome = if url.path() != callback.path() || param("state").as_deref() != Some(state) {
        None
    } else if let Some(code) = param("code") {
        Some(Ok(code))
    } else {
        param("error").map(|error| {
            let details = param("error_description").map(|text| format!(": {text}"));
            Err(TokenError::Refused(error + &details.unwrap_or_default()))
        })
    };
    let (status, text) = match &outcome {
        Some(Ok(_)) => ("200 OK", "You are signed in. You can close this page."),
        Some(Err(_)) => ("200 OK", "Signing in failed. Restman shows the details."),
        None => ("404 Not Found", "Nothing here."),
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = stream.get_mut().write_all(answer.as_bytes()).await;
    let _ = stream.get_mut().shutdown().await;
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_reach_another_process() {
        let tokens = Tokens::default();
        let expires = Some(Instant::now() + Duration::from_secs(3600));
        for (key, expires) in [("a", expires), ("b", None)] {
            let token = Token {
                access: format!("token {key}"),
                refresh: expires.map(|_| "again".into()),
                expires,
            };
            tokens.lock().insert(key.into(), token);
        }
        let text = serde_json::to_string(&tokens).unwrap();
        let received: Tokens = serde_json::from_str(&text).unwrap();
        let received = received.lock();
        let (a, b) = (&received["a"], &received["b"]);
        assert_eq!(
            (a.access.as_str(), b.access.as_str()),
            ("token a", "token b")
        );
        assert_eq!((a.refresh.as_deref(), b.expires), (Some("again"), None));
        let left = a.expires.unwrap() - Instant::now();
        assert!((3590..=3600).contains(&left.as_secs()), "{left:?}");
    }
}
