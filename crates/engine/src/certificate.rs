//! Client certificates: which one to show, and reading them.
use pkcs8::EncryptedPrivateKeyInfo;
use std::{fs, path::PathBuf};
use tokio_rustls::rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, pem::PemObject,
};

/// A certificate shown to the servers it is meant for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientCertificate {
    /// Hosts such as `api.test`, `*.api.test:8443` or `https://api.test/*`;
    /// `*` for every host.
    pub matches: Vec<String>,
    /// PEM file with the certificate and any intermediates.
    pub certificate: PathBuf,
    /// PEM file with the private key; None if it is in the certificate file.
    pub key: Option<PathBuf>,
    pub passphrase: String,
}

impl ClientCertificate {
    pub(crate) fn applies_to(&self, url: &url::Url) -> bool {
        self.matches.iter().any(|pattern| matches(pattern, url))
    }

    #[allow(clippy::type_complexity)]
    pub(crate) fn load(
        &self,
    ) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), String> {
        let chain = read_certificates(&self.certificate)?;
        let path = self.key.as_ref().unwrap_or(&self.certificate);
        let failed = |reason: &str| format!("{}: {reason}", path.display());
        let pem = fs::read(path).map_err(|error| failed(&error.to_string()))?;
        if let Ok(key) = PrivateKeyDer::from_pem_slice(&pem)
            && !String::from_utf8_lossy(&pem).contains("Proc-Type: 4,ENCRYPTED")
        {
            return Ok((chain, key));
        }
        let text = String::from_utf8_lossy(&pem);
        const BEGIN: &str = "-----BEGIN ENCRYPTED PRIVATE KEY-----";
        const END: &str = "-----END ENCRYPTED PRIVATE KEY-----";
        let block = text.find(BEGIN).and_then(|start| {
            let end = text[start..].find(END)? + END.len();
            Some(&text[start..start + end])
        });
        let Some(block) = block else {
            return Err(failed(if text.contains("ENCRYPTED") {
                "this kind of encrypted key is not supported; convert it with \
                 `openssl pkcs8 -topk8 -in KEY -out NEW`"
            } else {
                "there is no private key in PEM format"
            }));
        };
        if self.passphrase.is_empty() {
            return Err(failed("the private key needs a passphrase"));
        }
        let (_, der) =
            pkcs8::SecretDocument::from_pem(block).map_err(|error| failed(&error.to_string()))?;
        let key = EncryptedPrivateKeyInfo::try_from(der.as_bytes())
            .and_then(|key| key.decrypt(&self.passphrase))
            .map_err(|_| failed("cannot decrypt the private key; the passphrase may be wrong"))?;
        Ok((
            chain,
            PrivatePkcs8KeyDer::from(key.as_bytes().to_vec()).into(),
        ))
    }
}

/// Every certificate in a PEM file.
pub(crate) fn read_certificates(path: &PathBuf) -> Result<Vec<CertificateDer<'static>>, String> {
    let failed = |reason: String| format!("{}: {reason}", path.display());
    let pem = fs::read(path).map_err(|error| failed(error.to_string()))?;
    let certificates = CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| failed(error.to_string()))?;
    if certificates.is_empty() {
        return Err(failed("there is no certificate in PEM format".into()));
    }
    Ok(certificates)
}

fn matches(pattern: &str, url: &url::Url) -> bool {
    let pattern = pattern.trim();
    if pattern == "<all_urls>" {
        return true;
    }
    let host = pattern.split_once("://").map_or(pattern, |(_, rest)| rest);
    let host = host.split('/').next().unwrap_or_default();
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if port == "*" || port.parse::<u16>().is_ok() => (host, port),
        _ => (host, "*"),
    };
    let actual = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    let host_fits = match host.strip_prefix("*.") {
        Some(parent) => actual == parent || actual.ends_with(&format!(".{parent}")),
        None => host == "*" || host == actual,
    };
    let port_fits = port == "*" || port.parse().ok() == url.port_or_known_default();
    !host.is_empty() && host_fits && port_fits
}

#[cfg(test)]
mod tests {
    #[test]
    fn patterns_name_hosts_and_ports() {
        let fits = |pattern: &str, url: &str| super::matches(pattern, &url.parse().unwrap());
        assert!(fits("api.test", "https://API.test:9/x"));
        assert!(fits("https://api.test/*", "https://api.test/x"));
        assert!(fits("*.api.test:8443", "https://a.api.test:8443/"));
        assert!(!fits("*.api.test:8443", "https://a.api.test/"));
        assert!(!fits("api.test", "https://xapi.test/"));
        assert!(fits("*", "https://any.test/") && fits("<all_urls>", "https://any.test/"));
        assert!(!fits("", "https://any.test/"));
    }
}
