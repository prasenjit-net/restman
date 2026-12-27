use crate::{
    Behavior, ClientCertificate, CookieJar, HttpVersion, PreparedRequest, ProxySettings,
    connect::{Connection, Tls, open},
    decode::decode,
    proxy::Proxy,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    HeaderMap, Method, Request,
    body::Incoming,
    client::conn::{http1, http2},
    ext::ReasonPhrase,
    header::{HeaderName, HeaderValue},
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use percent_encoding::percent_decode_str;
use std::{
    collections::HashMap,
    error::Error,
    io,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::runtime::Handle;

const DEFAULT_MAX_REDIRECTS: usize = 10;

/// Unused connections are given up after this, because many servers close them
/// after 5 seconds.
const IDLE_LIMIT: Duration = Duration::from_secs(4);

/// Defaults for requests whose collection does not say otherwise.
#[derive(Clone, Debug)]
pub struct ClientOptions {
    pub follow_redirects: bool,
    pub verify_certificates: bool,
    /// Limit for a whole request, redirects and download included.
    pub timeout: Option<Duration>,
    pub http_version: HttpVersion,
    pub proxy: ProxySettings,
    /// The first one meant for a host is shown to it.
    pub certificates: Vec<ClientCertificate>,
    /// PEM file with certificate authorities to trust besides the system's.
    pub extra_roots: Option<PathBuf>,
    /// Send further requests to a host over the same connection.
    pub reuse_connections: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            follow_redirects: true,
            verify_certificates: true,
            timeout: None,
            http_version: HttpVersion::default(),
            proxy: ProxySettings::default(),
            certificates: Vec::new(),
            extra_roots: None,
            reuse_connections: true,
        }
    }
}

/// Where the time of a request went. Phases describe the final hop; `http` and
/// `total` cover every redirect.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    /// The connection was open already, so the first three phases are zero.
    pub reused: bool,
    pub dns: Duration,
    pub connect: Duration,
    pub tls: Duration,
    pub first_byte: Duration,
    pub download: Duration,
    /// Sending, waiting and receiving, without opening connections.
    pub http: Duration,
    pub total: Duration,
}

#[derive(Clone, Debug)]
pub struct Redirect {
    pub status: u16,
    pub from: url::Url,
}

#[derive(Clone, Debug)]
pub struct Response {
    /// Address that answered, after redirects.
    pub url: url::Url,
    /// Such as `HTTP/1.1`.
    pub version: &'static str,
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    /// Decompressed content.
    pub body: Vec<u8>,
    /// Size of the body as transferred.
    pub transferred: usize,
    pub redirects: Vec<Redirect>,
    pub timings: Timings,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("cannot find host {host}: {source}")]
    Dns { host: String, source: io::Error },
    #[error("cannot connect to {address}: {source}")]
    Connect { address: String, source: io::Error },
    #[error("secure connection to {host} failed: {source}")]
    Tls { host: String, source: io::Error },
    #[error("the proxy {address} refused: {reason}")]
    Proxy { address: String, reason: String },
    #[error("cannot use the certificate {0}")]
    Certificate(String),
    #[error("{0} does not offer HTTP/2")]
    NoHttp2(String),
    #[error("timed out after {} ms", .0.as_millis())]
    Timeout(Duration),
    #[error("stopped after {0} redirects")]
    TooManyRedirects(usize),
    #[error("invalid {what}: {value:?}")]
    Invalid { what: &'static str, value: String },
    #[error("HTTP exchange failed: {0}")]
    Http(#[from] hyper::Error),
    #[error("cannot decompress the response: {0}")]
    Decode(io::Error),
}

/// Sends requests, one at a time, and keeps their cookies and connections.
#[derive(Default)]
pub struct Client {
    options: ClientOptions,
    pub(crate) cookies: CookieJar,
    tls: Tls,
    idle: HashMap<Destination, Idle>,
    /// Where to do the work, if not where `send` is called.
    network: Option<Handle>,
    /// How long answers have waited to be picked up from there.
    pub(crate) delayed: Duration,
}

/// What a connection must have in common with a request to carry it. Proxy and
/// client certificate follow from the address.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Destination {
    secure: bool,
    host: String,
    port: Option<u16>,
    verify: bool,
    version: HttpVersion,
}

struct Idle {
    link: Link,
    since: Instant,
}

/// An open connection, ready for one request after another.
struct Link {
    sender: Sender,
    /// Set when a proxy forwards plain requests.
    forwarding: Option<Proxy>,
    /// Moves the data.
    _driver: AbortOnDrop,
}

enum Sender {
    Http1(http1::SendRequest<Full<Bytes>>),
    Http2(http2::SendRequest<Full<Bytes>>),
}

impl Client {
    pub fn new(options: ClientOptions) -> Self {
        Self {
            options,
            ..Self::default()
        }
    }

    /// A client that shares its cookies with everyone holding the jar.
    pub fn with_cookies(options: ClientOptions, cookies: CookieJar) -> Self {
        Self {
            cookies,
            ..Self::new(options)
        }
    }

    /// Send and time requests on another runtime, where nothing gets in the way.
    pub(crate) fn on(self, network: Handle) -> Self {
        Self {
            network: Some(network),
            ..self
        }
    }

    /// Another client with the same options, but with connections and cookies
    /// of its own.
    pub(crate) fn separate(&self) -> Self {
        Self {
            options: self.options.clone(),
            cookies: self.cookies.separate(),
            tls: self.tls.clone(),
            network: self.network.clone(),
            ..Self::default()
        }
    }

    pub async fn send(
        &mut self,
        request: &PreparedRequest,
        behavior: &Behavior,
    ) -> Result<Response, SendError> {
        let Some(network) = self.network.clone() else {
            return self.send_here(request, behavior).await;
        };
        let (request, behavior) = (request.clone(), behavior.clone());
        // Lost if the caller gives up, which ends its connections, too.
        let mut client = std::mem::take(self);
        let task = network.spawn(async move {
            let outcome = client.send_here(&request, &behavior).await;
            (client, outcome, Instant::now())
        });
        let _stop = AbortOnDrop(task.abort_handle());
        let (client, outcome, ready) = match task.await {
            Ok(done) => done,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        };
        *self = client;
        self.delayed += ready.elapsed();
        outcome
    }

    async fn send_here(
        &mut self,
        request: &PreparedRequest,
        behavior: &Behavior,
    ) -> Result<Response, SendError> {
        match self.options.timeout {
            None => self.follow(request.clone(), behavior).await,
            Some(limit) => tokio::time::timeout(limit, self.follow(request.clone(), behavior))
                .await
                .unwrap_or(Err(SendError::Timeout(limit))),
        }
    }

    async fn follow(
        &mut self,
        mut request: PreparedRequest,
        behavior: &Behavior,
    ) -> Result<Response, SendError> {
        let started = Instant::now();
        let follow = behavior
            .follow_redirects
            .unwrap_or(self.options.follow_redirects);
        let limit = behavior.max_redirects.unwrap_or(DEFAULT_MAX_REDIRECTS);
        let mut redirects = Vec::new();
        let mut http = Duration::ZERO;
        loop {
            let mut response = self.exchange(&request, behavior).await?;
            http += response.timings.first_byte + response.timings.download;
            let target = response
                .header("location")
                .filter(|_| follow && (300..400).contains(&response.status))
                .and_then(|location| request.url.join(location).ok())
                .filter(|url| matches!(url.scheme(), "http" | "https"));
            let Some(target) = target else {
                response.redirects = redirects;
                response.timings.http = http;
                response.timings.total = started.elapsed();
                return Ok(response);
            };
            if redirects.len() >= limit {
                return Err(SendError::TooManyRedirects(limit));
            }
            redirects.push(Redirect {
                status: response.status,
                from: request.url.clone(),
            });
            redirect(&mut request, target, response.status, behavior);
        }
    }

    async fn exchange(
        &mut self,
        request: &PreparedRequest,
        behavior: &Behavior,
    ) -> Result<Response, SendError> {
        let verify = behavior
            .strict_ssl
            .unwrap_or(self.options.verify_certificates);
        let outgoing = self.outgoing(request, behavior)?;
        let version = behavior.http_version.unwrap_or(self.options.http_version);
        let destination = Destination {
            secure: request.url.scheme() == "https",
            host: request.url.host_str().unwrap_or_default().into(),
            port: request.url.port_or_known_default(),
            verify,
            version,
        };
        let mut timings = Timings::default();
        let mut started = Instant::now();
        let mut answer = None;
        if let Some(mut link) = self.idle(&destination).await {
            timings.reused = true;
            started = Instant::now();
            match link.send(outgoing.clone(), &request.url).await {
                Ok(response) => answer = Some((link, response)),
                Err(unanswered) if unanswered.can_repeat => {}
                Err(unanswered) => return Err(unanswered.error),
            }
        }
        let (link, response) = match answer {
            Some(answer) => answer,
            None => {
                timings = Timings::default();
                let connection = open(
                    &request.url,
                    verify,
                    version,
                    &self.options,
                    &self.tls,
                    &mut timings,
                )
                .await?;
                started = Instant::now();
                let mut link = Link::new(connection).await?;
                let response = link.send(outgoing, &request.url).await;
                (link, response.map_err(|unanswered| unanswered.error)?)
            }
        };
        let version = match link.sender {
            Sender::Http1(_) => "HTTP/1.1",
            Sender::Http2(_) => "HTTP/2",
        };
        timings.first_byte = started.elapsed();

        let (parts, body) = response.into_parts();
        let started = Instant::now();
        let body = body.collect().await?.to_bytes().to_vec();
        timings.download = started.elapsed();
        // Only now, as what is left of a body would precede the next answer.
        if self.options.reuse_connections {
            let since = Instant::now();
            self.idle.insert(destination, Idle { link, since });
        }

        if !behavior.disable_cookies {
            let mut store = self.cookies.lock();
            for cookie in parts.headers.get_all("set-cookie") {
                // Unparsable or foreign-domain cookies are ignored, as in browsers.
                let _ = store.parse(&text(cookie), &request.url);
            }
        }
        let headers: Vec<_> = parts
            .headers
            .iter()
            .map(|(name, value)| (name.to_string(), text(value)))
            .collect();
        let encodings: Vec<_> = parts
            .headers
            .get_all("content-encoding")
            .iter()
            .map(text)
            .collect();
        let reason = parts
            .extensions
            .get::<ReasonPhrase>()
            .map(|reason| String::from_utf8_lossy(reason.as_bytes()).into_owned())
            .or_else(|| parts.status.canonical_reason().map(str::to_owned))
            .unwrap_or_default();
        Ok(Response {
            url: request.url.clone(),
            version,
            status: parts.status.as_u16(),
            reason,
            headers,
            transferred: body.len(),
            body: decode(&encodings.join(","), body).map_err(SendError::Decode)?,
            redirects: Vec::new(),
            timings,
        })
    }

    /// Take a connection left by an earlier request.
    async fn idle(&mut self, destination: &Destination) -> Option<Link> {
        self.idle
            .retain(|_, idle| idle.since.elapsed() < IDLE_LIMIT);
        let mut link = self.idle.remove(destination)?.link;
        // Fails if either side wanted to close it.
        let ready = match &mut link.sender {
            Sender::Http1(sender) => sender.ready().await,
            Sender::Http2(sender) => sender.ready().await,
        };
        ready.is_ok().then_some(link)
    }

    fn outgoing(
        &self,
        request: &PreparedRequest,
        behavior: &Behavior,
    ) -> Result<Request<Full<Bytes>>, SendError> {
        let invalid = |what, value: &str| SendError::Invalid {
            what,
            value: value.into(),
        };
        let url = &request.url;
        let mut headers = HeaderMap::new();
        for (name, value) in &request.headers {
            let key = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| invalid("header name", name))?;
            // The length always follows from the body; a stale one would
            // corrupt the exchange.
            if key == "content-length" {
                continue;
            }
            let value = HeaderValue::from_bytes(value.as_bytes())
                .map_err(|_| invalid("header value", value))?;
            headers.append(key, value);
        }
        if !headers.contains_key("host") {
            let host = &url[url::Position::BeforeHost..url::Position::AfterPort];
            headers.insert(
                "host",
                HeaderValue::from_str(host).map_err(|_| invalid("host", host))?,
            );
        }
        if !headers.contains_key("authorization")
            && (!url.username().is_empty() || url.password().is_some())
        {
            let mut pair = percent_decode_str(url.username()).collect::<Vec<u8>>();
            pair.push(b':');
            pair.extend(percent_decode_str(url.password().unwrap_or_default()));
            let value = format!("Basic {}", BASE64_STANDARD.encode(pair));
            headers.insert("authorization", value.parse().expect("base64 is ASCII"));
        }
        if !behavior.disable_cookies {
            let mut cookies: Vec<_> = headers.get_all("cookie").iter().map(text).collect();
            cookies.extend(
                self.cookies
                    .lock()
                    .get_request_values(url)
                    .map(|(name, value)| format!("{name}={value}")),
            );
            if !cookies.is_empty() {
                let joined = cookies.join("; ");
                let value = HeaderValue::from_bytes(joined.as_bytes())
                    .map_err(|_| invalid("cookie", &joined))?;
                headers.insert("cookie", value);
            }
        }
        let method = Method::from_bytes(request.method.as_bytes())
            .map_err(|_| invalid("method", &request.method))?;
        // Some servers insist on a length where a body would be usual.
        let body = request.body.clone().unwrap_or_default();
        let bodiless = ["GET", "HEAD", "DELETE", "OPTIONS", "TRACE"];
        if body.is_empty() && !bodiless.contains(&method.as_str()) {
            headers.insert("content-length", HeaderValue::from_static("0"));
        }
        let target = &url[url::Position::BeforePath..url::Position::AfterQuery];
        let mut outgoing = Request::new(Full::new(Bytes::from(body)));
        *outgoing.method_mut() = method;
        *outgoing.uri_mut() = target.parse().map_err(|_| invalid("URL", target))?;
        *outgoing.headers_mut() = headers;
        Ok(outgoing)
    }
}

impl Link {
    async fn new(connection: Connection) -> Result<Self, SendError> {
        let stream = TokioIo::new(connection.stream);
        let (sender, driver) = if connection.http2 {
            let (sender, driver) = http2::handshake(TokioExecutor::new(), stream).await?;
            (Sender::Http2(sender), tokio::spawn(driver).abort_handle())
        } else {
            let (sender, driver) = http1::Builder::new()
                .title_case_headers(true)
                .handshake(stream)
                .await?;
            (Sender::Http1(sender), tokio::spawn(driver).abort_handle())
        };
        Ok(Self {
            sender,
            forwarding: connection.forwarding,
            _driver: AbortOnDrop(driver),
        })
    }

    async fn send(
        &mut self,
        mut outgoing: Request<Full<Bytes>>,
        url: &url::Url,
    ) -> Result<hyper::Response<Incoming>, Unanswered> {
        let method = outgoing.method().clone();
        let invalid = |error| Unanswered {
            error,
            can_repeat: false,
        };
        let outcome = match &mut self.sender {
            Sender::Http1(sender) => {
                if let Some(proxy) = &self.forwarding {
                    for_proxy(&mut outgoing, url, proxy).map_err(invalid)?;
                }
                sender.try_send_request(outgoing).await
            }
            Sender::Http2(sender) => {
                for_http2(&mut outgoing, url).map_err(invalid)?;
                sender.try_send_request(outgoing).await
            }
        };
        outcome.map_err(|error| Unanswered {
            can_repeat: error.message().is_some()
                || method.is_idempotent() && is_disconnect(error.error()),
            error: error.into_error().into(),
        })
    }
}

/// A request without an answer.
struct Unanswered {
    error: SendError,
    /// Servers may close a connection just as the next request goes out. That
    /// one is sent again, unless it may have had an effect already.
    can_repeat: bool,
}

fn is_disconnect(error: &hyper::Error) -> bool {
    error.is_canceled()
        || error.is_closed()
        || error.is_incomplete_message()
        || error.source().is_some_and(<dyn Error>::is::<io::Error>)
}

/// HTTP/2 names the host in the address and has no per-connection headers.
fn for_http2(outgoing: &mut Request<Full<Bytes>>, url: &url::Url) -> Result<(), SendError> {
    let headers = outgoing.headers_mut();
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
    let host = headers.remove("host").map(|host| text(&host));
    let target = format!(
        "{}://{}{}",
        url.scheme(),
        host.unwrap_or_default(),
        &url[url::Position::BeforePath..url::Position::AfterQuery]
    );
    set_target(outgoing, &target)
}

/// A forwarding proxy wants the whole address.
fn for_proxy(
    outgoing: &mut Request<Full<Bytes>>,
    url: &url::Url,
    proxy: &Proxy,
) -> Result<(), SendError> {
    let target = format!(
        "{}://{}",
        url.scheme(),
        &url[url::Position::BeforeHost..url::Position::AfterQuery]
    );
    if let Some(authorization) = &proxy.authorization {
        let value = authorization.parse().expect("base64 is ASCII");
        outgoing.headers_mut().insert("proxy-authorization", value);
    }
    set_target(outgoing, &target)
}

fn set_target(outgoing: &mut Request<Full<Bytes>>, target: &str) -> Result<(), SendError> {
    *outgoing.uri_mut() = target.parse().map_err(|_| SendError::Invalid {
        what: "URL",
        value: target.into(),
    })?;
    Ok(())
}

/// Point the request at its next hop, following postman-request's rules.
fn redirect(request: &mut PreparedRequest, target: url::Url, status: u16, behavior: &Behavior) {
    if request.url.origin() != target.origin() {
        request.remove_header("host");
        request.remove_header("cookie");
        if !behavior.keep_authorization {
            request.remove_header("authorization");
        }
    }
    if !behavior.follow_original_method && !matches!(status, 307 | 308) {
        if request.method != "HEAD" {
            request.method = "GET".into();
        }
        request.body = None;
        request.remove_header("content-type");
    }
    if !behavior.remove_referer && request.header("referer").is_none() {
        let mut from = request.url.clone();
        from.set_fragment(None);
        // Never pass on credentials written into the URL.
        let _ = from.set_username("");
        let _ = from.set_password(None);
        request.headers.push(("Referer".into(), from.into()));
    }
    request.url = target;
}

fn text(value: &HeaderValue) -> String {
    String::from_utf8_lossy(value.as_bytes()).into_owned()
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
