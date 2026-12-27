//! Opening connections, timing each phase.
use crate::{
    ClientCertificate, ClientOptions, HttpVersion, SendError, Timings,
    certificate::read_certificates, proxy::Proxy,
};
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::{CryptoProvider, aws_lc_rs},
        pki_types::{CertificateDer, ServerName, UnixTime},
    },
};

pub(crate) trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// TLS settings, built on first use because reading the system's certificates
/// takes a while. Copies share them, so they must go with the same options.
#[derive(Clone, Default)]
pub(crate) struct Tls {
    configs: Arc<Mutex<HashMap<TlsKey, Arc<ClientConfig>>>>,
}

/// What tells one configuration from another.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TlsKey {
    verify: bool,
    version: u8,
    /// Position of the client certificate.
    certificate: Option<usize>,
}

impl Tls {
    fn connector(
        &self,
        url: &url::Url,
        verify: bool,
        version: HttpVersion,
        options: &ClientOptions,
    ) -> Result<TlsConnector, SendError> {
        let certificates = &options.certificates;
        let key = TlsKey {
            verify,
            version: version as u8,
            certificate: certificates
                .iter()
                .position(|certificate| certificate.applies_to(url)),
        };
        let mut configs = self.configs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(config) = configs.get(&key) {
            return Ok(config.clone().into());
        }
        let certificate = key.certificate.map(|index| &certificates[index]);
        let config = config(verify, version, certificate, options.extra_roots.as_ref())
            .map_err(SendError::Certificate)?;
        let config = Arc::new(config);
        configs.insert(key, config.clone());
        Ok(config.into())
    }
}

fn config(
    verify: bool,
    version: HttpVersion,
    certificate: Option<&ClientCertificate>,
    extra_roots: Option<&PathBuf>,
) -> Result<ClientConfig, String> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("aws-lc supports the default TLS versions");
    let builder = if verify {
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        if let Some(path) = extra_roots {
            for root in read_certificates(path)? {
                roots
                    .add(root)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
            }
        }
        builder.with_root_certificates(roots)
    } else {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny(provider)))
    };
    let mut config = match certificate {
        None => builder.with_no_client_auth(),
        Some(certificate) => {
            let (chain, key) = certificate.load()?;
            builder
                .with_client_auth_cert(chain, key)
                .map_err(|error| format!("{}: {error}", certificate.certificate.display()))?
        }
    };
    config.alpn_protocols = match version {
        HttpVersion::Http1 => Vec::new(),
        HttpVersion::Auto => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        HttpVersion::Http2 => vec![b"h2".to_vec()],
    };
    Ok(config)
}

pub(crate) struct Connection {
    pub(crate) stream: Box<dyn Stream>,
    pub(crate) http2: bool,
    /// Set when a proxy forwards plain requests, which then name the full
    /// address.
    pub(crate) forwarding: Option<Proxy>,
}

pub(crate) async fn open(
    url: &url::Url,
    verify: bool,
    version: HttpVersion,
    options: &ClientOptions,
    tls: &Tls,
    timings: &mut Timings,
) -> Result<Connection, SendError> {
    let host = url.host_str().unwrap_or_default();
    // IPv6 literals are bracketed in URLs but not in addresses.
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(80);
    let secure = url.scheme() == "https";
    let proxy = options.proxy.proxy_for(url)?;

    let mut stream = match &proxy {
        Some(proxy) => connect(&proxy.host, proxy.port, timings).await?,
        None => connect(host, port, timings).await?,
    };
    if !secure {
        return Ok(Connection {
            stream: Box::new(stream),
            // Without TLS there is no way to ask; proxies only forward HTTP/1.
            http2: version == HttpVersion::Http2 && proxy.is_none(),
            forwarding: proxy,
        });
    }
    let started = Instant::now();
    if let Some(proxy) = &proxy {
        let target = format!("{}:{port}", url.host_str().unwrap_or_default());
        tunnel(&mut stream, &target, proxy).await?;
        timings.connect += started.elapsed();
    }
    let started = Instant::now();
    let tls_error = |source| SendError::Tls {
        host: host.into(),
        source,
    };
    let name = ServerName::try_from(host.to_owned())
        .map_err(|error| tls_error(io::Error::new(io::ErrorKind::InvalidInput, error)))?;
    let stream = tls
        .connector(url, verify, version, options)?
        .connect(name, stream)
        .await
        .map_err(tls_error)?;
    timings.tls = started.elapsed();
    let http2 = stream.get_ref().1.alpn_protocol() == Some(b"h2");
    if version == HttpVersion::Http2 && !http2 {
        return Err(SendError::NoHttp2(host.into()));
    }
    Ok(Connection {
        stream: Box::new(stream),
        http2,
        forwarding: None,
    })
}

async fn connect(host: &str, port: u16, timings: &mut Timings) -> Result<TcpStream, SendError> {
    let started = Instant::now();
    let addresses: Vec<_> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|source| SendError::Dns {
            host: host.into(),
            source,
        })?
        .collect();
    timings.dns = started.elapsed();

    let started = Instant::now();
    let mut last_error = io::Error::new(io::ErrorKind::NotFound, "the host has no address");
    for address in addresses {
        match TcpStream::connect(address).await {
            Ok(stream) => {
                stream.set_nodelay(true).ok();
                timings.connect = started.elapsed();
                return Ok(stream);
            }
            Err(error) => last_error = error,
        }
    }
    Err(SendError::Connect {
        address: format!("{host}:{port}"),
        source: last_error,
    })
}

/// Have the proxy connect through to the target.
async fn tunnel(stream: &mut TcpStream, target: &str, proxy: &Proxy) -> Result<(), SendError> {
    let failed = |reason: String| SendError::Proxy {
        address: format!("{}:{}", proxy.host, proxy.port),
        reason,
    };
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(authorization) = &proxy.authorization {
        request.push_str(&format!("Proxy-Authorization: {authorization}\r\n"));
    }
    request.push_str("\r\n");
    let io_failed = |error: io::Error| failed(error.to_string());
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(io_failed)?;
    // Byte by byte, because what follows the answer is not ours to read.
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        if answer.len() > 16 << 10 {
            return Err(failed("the answer is too long".into()));
        }
        let byte = stream.read_u8().await.map_err(io_failed)?;
        answer.push(byte);
    }
    let answer = String::from_utf8_lossy(&answer);
    let status = answer.lines().next().unwrap_or_default();
    let status = status.split_once(' ').map_or(status, |(_, rest)| rest);
    if status.starts_with('2') {
        Ok(())
    } else {
        Err(failed(status.into()))
    }
}

/// Used only when the user turned certificate verification off.
#[derive(Debug)]
struct AcceptAny(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
