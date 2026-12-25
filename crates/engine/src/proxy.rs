//! Choosing a proxy for an address.
use crate::SendError;
use base64::{Engine, prelude::BASE64_STANDARD};
use percent_encoding::percent_decode_str;
use std::env;

/// Proxies by the kind of address they serve; empty for none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxySettings {
    pub http: String,
    pub https: String,
    /// Hosts to reach directly, separated by commas; `*` for all.
    pub bypass: String,
}

impl ProxySettings {
    /// What `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` say.
    pub fn from_env() -> Self {
        let first = |names: &[&str]| {
            names
                .iter()
                .filter_map(|name| env::var(name).ok())
                .find(|value| !value.trim().is_empty())
                .unwrap_or_default()
        };
        Self {
            http: first(&["HTTP_PROXY", "http_proxy"]),
            https: first(&["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]),
            bypass: first(&["NO_PROXY", "no_proxy"]),
        }
    }

    /// The same proxy for every address.
    pub fn single(address: &str, bypass: &str) -> Self {
        Self {
            http: address.into(),
            https: address.into(),
            bypass: bypass.into(),
        }
    }

    pub(crate) fn proxy_for(&self, url: &url::Url) -> Result<Option<Proxy>, SendError> {
        let address = match url.scheme() {
            "https" => self.https.trim(),
            _ => self.http.trim(),
        };
        if address.is_empty() || self.bypasses(url) {
            return Ok(None);
        }
        Proxy::parse(address).map(Some)
    }

    fn bypasses(&self, url: &url::Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        let host = host.trim_matches(['[', ']', '.']);
        let host = format!(".{}", host.to_ascii_lowercase());
        let port = url.port_or_known_default().map(|port| port.to_string());
        self.bypass
            .split([',', ' '])
            .map(|entry| entry.trim().to_ascii_lowercase())
            .filter(|entry| !entry.is_empty())
            .any(|entry| {
                let (name, wanted) = match entry.rsplit_once(':') {
                    // More colons make it an IPv6 address.
                    Some((name, digits))
                        if !name.contains(':') && digits.parse::<u16>().is_ok() =>
                    {
                        (name, Some(digits))
                    }
                    _ => (entry.as_str(), None),
                };
                let name = name.trim_start_matches('*').trim_start_matches('.');
                (name.is_empty() || host.ends_with(&format!(".{name}")))
                    && wanted.is_none_or(|wanted| port.as_deref() == Some(wanted))
            })
    }
}

pub(crate) struct Proxy {
    pub(crate) host: String,
    pub(crate) port: u16,
    /// Value for `Proxy-Authorization`.
    pub(crate) authorization: Option<String>,
}

impl Proxy {
    fn parse(address: &str) -> Result<Self, SendError> {
        let invalid = || SendError::Invalid {
            what: "proxy address; expected http://host:port",
            // Never repeat a password.
            value: address.rsplit('@').next().unwrap_or(address).into(),
        };
        let absolute = if address.contains("://") {
            address.to_owned()
        } else {
            format!("http://{address}")
        };
        let url = url::Url::parse(&absolute).map_err(|_| invalid())?;
        let host = url.host_str().filter(|_| url.scheme() == "http");
        let decoded = |text: &str| percent_decode_str(text).collect::<Vec<u8>>();
        let authorization = (!url.username().is_empty()).then(|| {
            let mut pair = decoded(url.username());
            pair.push(b':');
            pair.extend(decoded(url.password().unwrap_or_default()));
            format!("Basic {}", BASE64_STANDARD.encode(pair))
        });
        Ok(Self {
            host: host.ok_or_else(invalid)?.trim_matches(['[', ']']).into(),
            port: url.port().unwrap_or(80),
            authorization,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_can_be_reached_directly() {
        let settings = ProxySettings::single("proxy.test:3128", "internal.test, .corp:8443,::1");
        let direct = |url: &str| settings.proxy_for(&url.parse().unwrap()).unwrap().is_none();
        assert!(direct("http://internal.test/") && direct("https://a.internal.test/x"));
        assert!(!direct("http://notinternal.test/"));
        assert!(direct("https://x.corp:8443/") && !direct("https://x.corp/"));
        assert!(direct("http://[::1]:9/"));
        let all = ProxySettings::single("proxy.test:3128", "*");
        assert!(
            all.proxy_for(&"http://a.test".parse().unwrap())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn addresses_may_hold_credentials_but_errors_do_not() {
        let proxy = Proxy::parse("http://ada:s%40t@proxy.test:8080").unwrap();
        assert_eq!((proxy.host.as_str(), proxy.port), ("proxy.test", 8080));
        assert_eq!(proxy.authorization.as_deref(), Some("Basic YWRhOnNAdA=="));
        let error = Proxy::parse("socks5://ada:secret@proxy.test")
            .err()
            .unwrap();
        assert!(!error.to_string().contains("secret"));
    }
}
