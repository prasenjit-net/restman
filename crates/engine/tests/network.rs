//! Proxies, client certificates and HTTP/2.
use http_body_util::{BodyExt, Full};
use hyper::{Request, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioExecutor, TokioIo};
use restman_engine::*;
use restman_test_server::{Reply, Server};
use std::{convert::Infallible, fs, path::Path, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{TlsAcceptor, rustls, rustls::pki_types::PrivatePkcs8KeyDer};

fn get(url: &str) -> PreparedRequest {
    PreparedRequest {
        method: "POST".into(),
        url: url.parse().unwrap(),
        headers: vec![("Connection".into(), "keep-alive".into())],
        body: Some(b"ping".to_vec()),
        unresolved: Vec::new(),
    }
}

async fn send(options: &ClientOptions, url: &str) -> Result<Response, SendError> {
    let mut client = Client::new(options.clone());
    client.send(&get(url), &Behavior::default()).await
}

/// Send twice with one client; the answer to the second.
async fn send_again(options: &ClientOptions, url: &str) -> Response {
    let mut client = Client::new(options.clone());
    let first = client.send(&get(url), &Behavior::default()).await.unwrap();
    assert!(!first.timings.reused);
    let second = client.send(&get(url), &Behavior::default()).await.unwrap();
    assert!(second.timings.reused);
    second
}

struct Authority {
    certificate: rcgen::Certificate,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}

impl Authority {
    fn new() -> Self {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let certificate = params.self_signed(&key).unwrap();
        Self {
            certificate,
            issuer: rcgen::Issuer::new(params, key),
        }
    }

    fn issue(&self, name: &str) -> (rcgen::Certificate, rcgen::KeyPair) {
        let key = rcgen::KeyPair::generate().unwrap();
        let params = rcgen::CertificateParams::new([name.to_owned()]).unwrap();
        (params.signed_by(&key, &self.issuer).unwrap(), key)
    }
}

/// Echoes version, host and body over TLS; asks for a client certificate.
async fn secure_server(authority: &Authority, protocols: &[&str]) -> u16 {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(authority.certificate.der().clone()).unwrap();
    let verifier =
        rustls::server::WebPkiClientVerifier::builder_with_provider(roots.into(), provider.clone())
            .build()
            .unwrap();
    let (certificate, key) = authority.issue("localhost");
    let key = PrivatePkcs8KeyDer::from(key.serialize_der());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![certificate.der().clone()], key.into())
        .unwrap();
    config.alpn_protocols = protocols
        .iter()
        .map(|name| name.as_bytes().to_vec())
        .collect();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    serve(stream).await;
                }
            });
        }
    });
    port
}

async fn serve(stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + 'static) {
    let answer = service_fn(|request: Request<Incoming>| async move {
        let host = request.headers().get("host");
        let host = host.map(|host| host.to_str().unwrap().to_owned());
        let host = host.or_else(|| request.uri().authority().map(ToString::to_string));
        let text = format!("{:?} {}", request.version(), host.unwrap_or_default());
        let body = request.into_body().collect().await.unwrap().to_bytes();
        let text = format!("{text} {}", String::from_utf8_lossy(&body));
        Ok::<_, Infallible>(hyper::Response::new(Full::new(bytes::Bytes::from(text))))
    });
    let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
        .serve_connection(TokioIo::new(stream), answer)
        .await;
}

fn text(response: &Response) -> String {
    String::from_utf8(response.body.clone()).unwrap()
}

fn encrypted(key: &rcgen::KeyPair, passphrase: &str) -> String {
    use pkcs8::{LineEnding, PrivateKeyInfo, pkcs5::pbes2::Parameters};
    let der = key.serialize_der();
    let info = PrivateKeyInfo::try_from(der.as_slice()).unwrap();
    let parameters = Parameters::pbkdf2_sha256_aes256cbc(2048, b"saltsalt", &[7; 16]).unwrap();
    let document = info.encrypt_with_params(parameters, passphrase).unwrap();
    let pem = document.to_pem("ENCRYPTED PRIVATE KEY", LineEnding::LF);
    pem.unwrap().to_string()
}

fn write(directory: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).unwrap();
    path
}

#[tokio::test]
async fn client_certificates_and_http2_work_together() {
    let authority = Authority::new();
    let port = secure_server(&authority, &["h2", "http/1.1"]).await;
    let old_port = secure_server(&authority, &["http/1.1"]).await;
    let url = format!("https://localhost:{port}/x");
    let old_url = format!("https://localhost:{old_port}/x");
    let directory = tempfile::tempdir().unwrap();
    let (certificate, key) = authority.issue("client");
    let certificate = ClientCertificate {
        matches: vec![format!("localhost:{port}"), format!("localhost:{old_port}")],
        certificate: write(directory.path(), "client.pem", &certificate.pem()),
        key: Some(write(directory.path(), "key.pem", &encrypted(&key, "pass"))),
        passphrase: "pass".into(),
    };
    let roots = write(directory.path(), "ca.pem", &authority.certificate.pem());
    let mut options = ClientOptions {
        extra_roots: Some(roots),
        ..ClientOptions::default()
    };
    assert!(send(&options, &url).await.is_err(), "no certificate shown");

    options.certificates = vec![certificate.clone()];
    let response = send(&options, &url).await.unwrap();
    assert_eq!(text(&response), format!("HTTP/1.1 localhost:{port} ping"));
    assert_eq!(response.version, "HTTP/1.1");

    options.http_version = HttpVersion::Auto;
    let response = send(&options, &url).await.unwrap();
    assert_eq!(text(&response), format!("HTTP/2.0 localhost:{port} ping"));
    assert_eq!(response.version, "HTTP/2");
    let response = send(&options, &old_url).await.unwrap();
    assert_eq!(response.version, "HTTP/1.1");

    for (url, version) in [(&url, "HTTP/2"), (&old_url, "HTTP/1.1")] {
        assert_eq!(send_again(&options, url).await.version, version);
    }

    options.http_version = HttpVersion::Http2;
    assert!(send(&options, &url).await.is_ok());
    assert!(send(&options, &old_url).await.is_err());

    for (passphrase, expected) in [("", "needs a passphrase"), ("no", "may be wrong")] {
        options.certificates[0].passphrase = passphrase.into();
        let error = send(&options, &url).await.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}

#[tokio::test]
async fn http2_works_without_tls_when_asked_for() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream));
        }
    });
    let options = ClientOptions {
        http_version: HttpVersion::Http2,
        ..ClientOptions::default()
    };
    let response = send_again(&options, &format!("http://127.0.0.1:{port}/")).await;
    assert_eq!(text(&response), format!("HTTP/2.0 127.0.0.1:{port} ping"));
}

#[tokio::test]
async fn an_unverified_connection_does_not_serve_verified_requests() {
    let authority = Authority::new();
    let port = secure_server(&authority, &["http/1.1"]).await;
    let directory = tempfile::tempdir().unwrap();
    let (certificate, key) = authority.issue("client");
    let both = certificate.pem() + &key.serialize_pem();
    let mut client = Client::new(ClientOptions {
        certificates: vec![ClientCertificate {
            matches: vec!["*".into()],
            certificate: write(directory.path(), "both.pem", &both),
            ..ClientCertificate::default()
        }],
        ..ClientOptions::default()
    });
    let request = get(&format!("https://localhost:{port}/"));
    let lenient = Behavior {
        strict_ssl: Some(false),
        ..Behavior::default()
    };
    client.send(&request, &lenient).await.unwrap();
    let strict = client.send(&request, &Behavior::default()).await;
    assert!(matches!(strict, Err(SendError::Tls { .. })));
}

/// Tunnels for those with the right password.
async fn tunnel_proxy() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    stream.read_line(&mut head).await.unwrap();
                }
                if !head.contains("Proxy-Authorization: Basic YTpi\r\n") {
                    let refusal = b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n";
                    stream.write_all(refusal).await.unwrap();
                    return;
                }
                let target = head.split(' ').nth(1).unwrap();
                let mut target = TcpStream::connect(target).await.unwrap();
                stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut target).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn requests_go_through_a_proxy_unless_bypassed() {
    // Plain requests are handed over with their full address.
    let proxy = Server::start(|_| Reply::new("200 OK", "from proxy"));
    let address = proxy.url().replace("http://", "http://a:b@");
    let mut options = ClientOptions {
        proxy: ProxySettings::single(&address, ""),
        ..ClientOptions::default()
    };
    let response = send(&options, "http://unknown.invalid/x?y").await.unwrap();
    assert_eq!(text(&response), "from proxy");
    let received = &proxy.received()[0];
    assert_eq!(received.target, "http://unknown.invalid/x?y");
    assert_eq!(received.header("host"), Some("unknown.invalid"));
    assert_eq!(received.header("proxy-authorization"), Some("Basic YTpi"));
    // Each host has a connection of its own, and it stays the proxy's.
    let response = send_again(&options, "http://other.invalid/z").await;
    assert_eq!(text(&response), "from proxy");
    assert_eq!(proxy.received()[2].target, "http://other.invalid/z");
    let direct = Server::accepting();
    options.proxy.bypass = "127.0.0.1".into();
    send(&options, &direct.url()).await.unwrap();
    assert_eq!(direct.received()[0].target, "/");

    // Secure ones go through a tunnel.
    let authority = Authority::new();
    let port = secure_server(&authority, &["h2"]).await;
    let url = format!("https://localhost:{port}/");
    let tunnel = tunnel_proxy().await;
    let directory = tempfile::tempdir().unwrap();
    let (certificate, key) = authority.issue("client");
    let both = certificate.pem() + &key.serialize_pem();
    options = ClientOptions {
        verify_certificates: false,
        http_version: HttpVersion::Auto,
        proxy: ProxySettings::single(&format!("a:b@127.0.0.1:{tunnel}"), ""),
        certificates: vec![ClientCertificate {
            matches: vec!["*".into()],
            certificate: write(directory.path(), "both.pem", &both),
            ..ClientCertificate::default()
        }],
        ..ClientOptions::default()
    };
    let response = send(&options, &url).await.unwrap();
    assert_eq!(text(&response), format!("HTTP/2.0 localhost:{port} ping"));
    send_again(&options, &url).await;

    options.proxy = ProxySettings::single(&format!("127.0.0.1:{tunnel}"), "");
    let error = send(&options, &url).await.unwrap_err().to_string();
    assert!(
        error.contains("407 Proxy Authentication Required"),
        "{error}"
    );
}
