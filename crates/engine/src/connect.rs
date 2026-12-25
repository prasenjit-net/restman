//! Opening connections, timing each phase.
use crate::{SendError, Timings};
use std::{io, sync::Arc, time::Instant};
use tokio::{
    io::{AsyncRead, AsyncWrite},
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
/// takes a while.
#[derive(Default)]
pub(crate) struct Tls {
    strict: Option<Arc<ClientConfig>>,
    insecure: Option<Arc<ClientConfig>>,
}

impl Tls {
    fn connector(&mut self, verify: bool) -> TlsConnector {
        let slot = if verify {
            &mut self.strict
        } else {
            &mut self.insecure
        };
        slot.get_or_insert_with(|| Arc::new(config(verify)))
            .clone()
            .into()
    }
}

fn config(verify: bool) -> ClientConfig {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("aws-lc supports the default TLS versions");
    if verify {
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        builder.with_root_certificates(roots).with_no_client_auth()
    } else {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny(provider)))
            .with_no_client_auth()
    }
}

pub(crate) async fn open(
    url: &url::Url,
    verify: bool,
    tls: &mut Tls,
    timings: &mut Timings,
) -> Result<Box<dyn Stream>, SendError> {
    let host = url.host_str().unwrap_or_default();
    // IPv6 literals are bracketed in URLs but not in addresses.
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(80);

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
    let mut connected = None;
    for address in addresses {
        match TcpStream::connect(address).await {
            Ok(stream) => {
                connected = Some(stream);
                break;
            }
            Err(error) => last_error = error,
        }
    }
    let stream = connected.ok_or_else(|| SendError::Connect {
        address: format!("{host}:{port}"),
        source: last_error,
    })?;
    stream.set_nodelay(true).ok();
    timings.connect = started.elapsed();

    if url.scheme() != "https" {
        return Ok(Box::new(stream));
    }
    let started = Instant::now();
    let tls_error = |source| SendError::Tls {
        host: host.into(),
        source,
    };
    let name = ServerName::try_from(host.to_owned())
        .map_err(|error| tls_error(io::Error::new(io::ErrorKind::InvalidInput, error)))?;
    let stream = tls
        .connector(verify)
        .connect(name, stream)
        .await
        .map_err(tls_error)?;
    timings.tls = started.elapsed();
    Ok(Box::new(stream))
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
