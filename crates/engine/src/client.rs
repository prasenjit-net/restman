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
    ext::ReasonPhrase,
    header::{HeaderName, HeaderValue},
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use percent_encoding::percent_decode_str;
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

const DEFAULT_MAX_REDIRECTS: usize = 10;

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
        }
    }
}

/// Where the time of a request went. Phases describe the final hop; `total`
/// covers every redirect.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    pub dns: Duration,
    pub connect: Duration,
    pub tls: Duration,
    pub first_byte: Duration,
    pub download: Duration,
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

/// Sends requests and keeps their cookies. Each request uses a connection of
/// its own.
#[derive(Default)]
pub struct Client {
    options: ClientOptions,
    pub(crate) cookies: CookieJar,
    tls: Tls,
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

    pub async fn send(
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
        loop {
            let mut response = self.exchange(&request, behavior).await?;
            let target = response
                .header("location")
                .filter(|_| follow && (300..400).contains(&response.status))
                .and_then(|location| request.url.join(location).ok())
                .filter(|url| matches!(url.scheme(), "http" | "https"));
            let Some(target) = target else {
                response.redirects = redirects;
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
        let mut outgoing = self.outgoing(request, behavior)?;
        let version = behavior.http_version.unwrap_or(self.options.http_version);
        let mut timings = Timings::default();
        let Connection {
            stream,
            http2,
            forwarding,
        } = open(
            &request.url,
            verify,
            version,
            &self.options,
            &mut self.tls,
            &mut timings,
        )
        .await?;
        if http2 {
            for_http2(&mut outgoing, &request.url)?;
        } else if let Some(proxy) = forwarding {
            for_proxy(&mut outgoing, &request.url, &proxy)?;
        }

        let started = Instant::now();
        let stream = TokioIo::new(stream);
        // The driver moves the data; it is stopped once the exchange is dropped.
        let (response, _stop) = if http2 {
            let (mut sender, connection) =
                hyper::client::conn::http2::handshake(TokioExecutor::new(), stream).await?;
            let stop = AbortOnDrop(tokio::spawn(connection).abort_handle());
            (sender.send_request(outgoing).await?, stop)
        } else {
            let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
                .title_case_headers(true)
                .handshake(stream)
                .await?;
            let stop = AbortOnDrop(tokio::spawn(connection).abort_handle());
            (sender.send_request(outgoing).await?, stop)
        };
        let version = if http2 { "HTTP/2" } else { "HTTP/1.1" };
        timings.first_byte = started.elapsed();

        let (parts, body) = response.into_parts();
        let started = Instant::now();
        let body = body.collect().await?.to_bytes().to_vec();
        timings.download = started.elapsed();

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
