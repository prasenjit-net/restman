//! Digest authentication (RFC 7616), answering a server's challenge.
use crate::{Client, Failure, PrepareError, PreparedRequest, Response, Step, Variables};
use aws_lc_rs::digest::{SHA256, SHA512_256, digest};
use md5::{Digest as _, Md5};
use restman_collection::{Auth, display_value};
use std::fmt::Write;

/// Send a request, and again with credentials if the server challenges it.
/// `answering` is called before the second time,
/// with the server's challenge.
pub(crate) async fn send(
    client: &mut Client,
    request: &mut PreparedRequest,
    step: &Step<'_>,
    variables: &Variables,
    answering: impl FnOnce(&PreparedRequest, &Response),
) -> Result<Response, Failure> {
    let response = client.send(request, &step.behavior).await?;
    let Some(mut digest) = Digest::new(step.auth, variables) else {
        return Ok(response);
    };
    if !digest.challenged_by(&response) {
        return Ok(response);
    }
    digest.sign(request)?;
    answering(request, &response);
    Ok(client.send(request, &step.behavior).await?)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Digest {
    username: String,
    password: String,
    realm: String,
    nonce: String,
    algorithm: String,
    qop: String,
    opaque: String,
    client_nonce: String,
    count: String,
    answers: bool,
}

impl Digest {
    pub(crate) fn new(auth: Option<&Auth>, variables: &Variables) -> Option<Self> {
        let auth = auth.filter(|auth| auth.kind == "digest")?;
        let param = |name: &str| {
            auth.param(name)
                .map(|value| variables.resolve(&display_value(value)))
                .unwrap_or_default()
        };
        Some(Self {
            username: param("username"),
            password: param("password"),
            realm: param("realm"),
            nonce: param("nonce"),
            algorithm: param("algorithm"),
            qop: param("qop"),
            opaque: param("opaque"),
            client_nonce: param("clientNonce"),
            count: param("nonceCount"),
            answers: param("disableRetryRequest") != "true",
        })
    }

    /// Enough is known to sign without asking the server first.
    pub(crate) fn is_complete(&self) -> bool {
        !self.username.is_empty() && !self.realm.is_empty() && !self.nonce.is_empty()
    }

    /// Take over the server's challenge. False if there is nothing new to
    /// answer.
    pub(crate) fn challenged_by(&mut self, response: &Response) -> bool {
        if !self.answers || self.username.is_empty() || !matches!(response.status, 401 | 403) {
            return false;
        }
        let challenge = response
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("www-authenticate"))
            .find_map(|(_, value)| digest_challenge(value));
        let Some(params) = challenge else {
            return false;
        };
        let param = |name: &str| {
            params
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        };
        let nonce = param("nonce").unwrap_or_default();
        if nonce.is_empty() || nonce == self.nonce {
            return false;
        }
        self.nonce = nonce;
        self.realm = param("realm").unwrap_or_default();
        self.opaque = param("opaque").unwrap_or_default();
        if self.algorithm.is_empty() {
            self.algorithm = param("algorithm").unwrap_or_default();
        }
        if let Some(offered) = param("qop") {
            let offered: Vec<_> = offered.split(',').map(str::trim).collect();
            self.qop = ["auth", "auth-int"]
                .into_iter()
                .find(|qop| offered.contains(qop))
                .unwrap_or_default()
                .into();
        }
        self.client_nonce = uuid::Uuid::new_v4().simple().to_string();
        self.count = "00000001".into();
        true
    }

    pub(crate) fn sign(&self, request: &mut PreparedRequest) -> Result<(), PrepareError> {
        let name = self.algorithm.to_ascii_uppercase();
        let hash = match name.trim_end_matches("-SESS") {
            "" | "MD5" => |data: &[u8]| hex(&Md5::digest(data)),
            "SHA-256" => |data: &[u8]| hex(digest(&SHA256, data).as_ref()),
            "SHA-512-256" => |data: &[u8]| hex(digest(&SHA512_256, data).as_ref()),
            _ => {
                return Err(PrepareError::UnsupportedAuth(format!(
                    "Digest {}",
                    self.algorithm
                )));
            }
        };
        let text = |parts: &[&str]| hash(parts.join(":").as_bytes());
        let (nonce, client_nonce) = (self.nonce.as_str(), self.client_nonce.as_str());
        let mut secret = text(&[&self.username, &self.realm, &self.password]);
        if name.ends_with("-SESS") {
            secret = text(&[&secret, nonce, client_nonce]);
        }
        let uri = &request.url[url::Position::BeforePath..url::Position::AfterQuery];
        let action = if self.qop == "auth-int" {
            let body = hash(request.body.as_deref().unwrap_or_default());
            text(&[&request.method, uri, &body])
        } else {
            text(&[&request.method, uri])
        };
        let answer = if self.qop.is_empty() {
            text(&[&secret, nonce, &action])
        } else {
            text(&[
                &secret,
                nonce,
                &self.count,
                client_nonce,
                &self.qop,
                &action,
            ])
        };
        let quoted = |text: &str| text.replace('\\', r"\\").replace('"', "\\\"");
        let mut value = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\"",
            quoted(&self.username),
            quoted(&self.realm),
            quoted(nonce),
        );
        if !self.algorithm.is_empty() {
            let _ = write!(value, ", algorithm={}", self.algorithm);
        }
        if !self.qop.is_empty() {
            let _ = write!(value, ", qop={}, nc={}", self.qop, self.count);
        }
        if !self.qop.is_empty() || name.ends_with("-SESS") {
            let _ = write!(value, ", cnonce=\"{}\"", quoted(client_nonce));
        }
        let _ = write!(value, ", response=\"{answer}\"");
        if !self.opaque.is_empty() {
            let _ = write!(value, ", opaque=\"{}\"", quoted(&self.opaque));
        }
        request.remove_header("authorization");
        request.headers.push(("Authorization".into(), value));
        Ok(())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The parameters of the Digest challenge in a header, which may offer other
/// schemes as well.
fn digest_challenge(header: &str) -> Option<Vec<(String, String)>> {
    let mut params = Vec::new();
    let mut found = false;
    let mut rest = header.trim_start_matches([' ', ',']);
    while !rest.is_empty() {
        let end = rest.find(['=', ' ', ',']).unwrap_or(rest.len());
        let word = &rest[..end];
        let after = rest[end..].trim_start();
        if let Some(value) = after.strip_prefix('=') {
            let value = value.trim_start();
            let (value, remaining) = match value.strip_prefix('"') {
                Some(quoted) => unquote(quoted),
                None => {
                    let end = value.find(',').unwrap_or(value.len());
                    (value[..end].trim().to_owned(), &value[end..])
                }
            };
            if found {
                params.push((word.to_owned(), value));
            }
            rest = remaining;
        } else {
            if found {
                // Another scheme begins.
                break;
            }
            found = word.eq_ignore_ascii_case("digest");
            rest = after;
        }
        rest = rest.trim_start_matches([' ', ',']);
    }
    found.then_some(params)
}

fn unquote(text: &str) -> (String, &str) {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((index, char)) = chars.next() {
        match char {
            '"' => return (value, &text[index + 1..]),
            '\\' => value.extend(chars.next().map(|(_, char)| char)),
            _ => value.push(char),
        }
    }
    (value, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(algorithm: &str) -> String {
        // The example of RFC 7616, section 3.9.1.
        let digest = Digest {
            username: "Mufasa".into(),
            password: "Circle of Life".into(),
            realm: "http-auth@example.org".into(),
            nonce: "7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v".into(),
            algorithm: algorithm.into(),
            qop: "auth".into(),
            opaque: "FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS".into(),
            client_nonce: "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ".into(),
            count: "00000001".into(),
            answers: true,
        };
        let mut request = PreparedRequest {
            method: "GET".into(),
            url: "http://www.example.org/dir/index.html".parse().unwrap(),
            headers: Vec::new(),
            body: None,
            unresolved: Vec::new(),
        };
        digest.sign(&mut request).unwrap();
        request.header("authorization").unwrap().to_owned()
    }

    #[test]
    fn answers_match_the_specification() {
        assert!(signed("MD5").contains("response=\"8ca523f5e9506fed4657c9700eebdbec\""));
        let sha = "response=\"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1\"";
        assert!(signed("SHA-256").contains(sha));
    }

    #[test]
    fn challenges_are_found_among_others() {
        let header = r#"Basic realm="a, b", Digest realm="q\"x", nonce=abc, qop="auth,auth-int", Bearer realm="z""#;
        let params = digest_challenge(header).unwrap();
        let expected = [
            ("realm", "q\"x"),
            ("nonce", "abc"),
            ("qop", "auth,auth-int"),
        ];
        let expected = expected.map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(params, expected);
        assert!(digest_challenge("Basic realm=\"x\"").is_none());
    }
}
