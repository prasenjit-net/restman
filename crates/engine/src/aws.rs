//! AWS Signature Version 4, following the `aws4` package Postman uses.
use crate::{PreparedRequest, Variables, digest::hex};
use aws_lc_rs::{
    digest::{SHA256, digest},
    hmac,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use restman_collection::{Auth, display_value};
use std::collections::BTreeMap;

const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Headers that proxies and clients may change on the way.
const UNSIGNED: [&str; 7] = [
    "authorization",
    "connection",
    "x-amzn-trace-id",
    "user-agent",
    "expect",
    "presigned-expires",
    "range",
];

const QUERY_PARAMS: [&str; 6] = [
    "X-Amz-Security-Token",
    "X-Amz-Date",
    "X-Amz-Algorithm",
    "X-Amz-Credential",
    "X-Amz-SignedHeaders",
    "X-Amz-Signature",
];

pub(crate) fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// Sign the request as it is; headers added later are not covered.
pub(crate) fn sign(request: &mut PreparedRequest, auth: &Auth, variables: &Variables, time: &str) {
    let param = |name: &str| {
        auth.param(name)
            .map(|value| variables.resolve(&display_value(value)))
            .unwrap_or_default()
    };
    let or = |value: String, default: &str| {
        if value.is_empty() {
            default.to_owned()
        } else {
            value
        }
    };
    let (key, secret, token) = (
        param("accessKey"),
        param("secretKey"),
        param("sessionToken"),
    );
    let region = or(param("region"), "us-east-1");
    let service = or(param("service"), "execute-api");
    let in_query = param("addAuthDataToQuery") == "true";
    let storage = service == "s3";

    for name in [
        "Authorization",
        "X-Amz-Date",
        "X-Amz-Security-Token",
        "X-Amz-Content-Sha256",
    ] {
        request.remove_header(name);
    }
    remove_query_params(&mut request.url, &QUERY_PARAMS);

    let date = &time[..8];
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let body = request.body.as_deref().unwrap_or_default();
    let body_hash = hex(digest(&SHA256, body).as_ref());
    if !in_query {
        if request.body.is_some() || storage {
            let header = ("X-Amz-Content-Sha256".into(), body_hash.clone());
            request.headers.push(header);
        }
        if !token.is_empty() {
            request
                .headers
                .push(("X-Amz-Security-Token".into(), token.clone()));
        }
        request.headers.push(("X-Amz-Date".into(), time.into()));
    }

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let host = &request.url[url::Position::BeforeHost..url::Position::AfterPort];
    headers.insert("host".into(), host.to_owned());
    for (name, value) in &request.headers {
        let name = name.to_ascii_lowercase();
        if UNSIGNED.contains(&name.as_str()) {
            continue;
        }
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if name == "host" {
            headers.insert(name, value);
        } else {
            headers
                .entry(name)
                .and_modify(|joined| *joined = format!("{joined},{value}"))
                .or_insert(value);
        }
    }
    let signed_headers = headers.keys().cloned().collect::<Vec<_>>().join(";");

    if in_query {
        let mut add = |name: &str, value: &str| add_query_param(&mut request.url, name, value);
        if !token.is_empty() {
            add("X-Amz-Security-Token", &token);
        }
        add("X-Amz-Date", time);
        add("X-Amz-Algorithm", "AWS4-HMAC-SHA256");
        add("X-Amz-Credential", &format!("{key}/{scope}"));
        add("X-Amz-SignedHeaders", &signed_headers);
        let has_expiry = request
            .url
            .query_pairs()
            .any(|(name, _)| name == "X-Amz-Expires");
        if storage && !has_expiry {
            add_query_param(&mut request.url, "X-Amz-Expires", "86400");
        }
    }

    let payload = if storage && in_query {
        "UNSIGNED-PAYLOAD"
    } else {
        &body_hash
    };
    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let canonical = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{payload}",
        request.method,
        canonical_path(request.url.path(), storage),
        canonical_query(request.url.query().unwrap_or_default(), storage),
    );
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{time}\n{scope}\n{}",
        hex(digest(&SHA256, canonical.as_bytes()).as_ref())
    );
    let mut signature = format!("AWS4{secret}").into_bytes();
    for part in [date, &region, &service, "aws4_request", &to_sign] {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &signature);
        signature = hmac::sign(&key, part.as_bytes()).as_ref().to_vec();
    }
    let signature = hex(&signature);
    if in_query {
        add_query_param(&mut request.url, "X-Amz-Signature", &signature);
    } else {
        let value = format!(
            "AWS4-HMAC-SHA256 Credential={key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
        );
        request.headers.push(("Authorization".into(), value));
    }
}

fn encoded(text: &[u8]) -> String {
    percent_encoding::percent_encode(text, UNRESERVED).to_string()
}

/// S3 signs the path as it is; every other service encodes it once more.
fn canonical_path(path: &str, storage: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in path.split('/').skip(1) {
        if storage {
            let part = part.replace('+', " ");
            let part = encoded(&percent_decode_str(&part).collect::<Vec<_>>());
            // Slashes separate, however they are written.
            parts.push(part.replace("%2F", "/"));
        } else {
            parts.push(encoded(part.as_bytes()));
        }
    }
    if !storage {
        // Repeated slashes count once.
        let last = parts.len().saturating_sub(1);
        let mut index = 0;
        parts.retain(|part| {
            index += 1;
            !part.is_empty() || index > last
        });
    }
    format!("/{}", parts.join("/"))
}

fn canonical_query(query: &str, storage: bool) -> String {
    let decoded = |text: &str| {
        let text = text.replace('+', " ");
        encoded(&percent_decode_str(&text).collect::<Vec<_>>())
    };
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decoded(name), decoded(value))
        })
        .filter(|(name, _)| !name.is_empty())
        .collect();
    if storage {
        // Only the first of several equal names is signed.
        let mut seen = std::collections::HashSet::new();
        pairs.retain(|(name, _)| seen.insert(name.clone()));
    }
    pairs.sort();
    let pairs: Vec<_> = pairs
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    pairs.join("&")
}

fn remove_query_params(url: &mut url::Url, names: &[&str]) {
    let Some(query) = url.query() else { return };
    let kept: Vec<_> = query
        .split('&')
        .filter(|pair| !names.contains(&pair.split('=').next().unwrap_or_default()))
        .collect();
    let kept = kept.join("&");
    if kept != query {
        url.set_query((!kept.is_empty()).then_some(&kept));
    }
}

fn add_query_param(url: &mut url::Url, name: &str, value: &str) {
    let value = utf8_percent_encode(value, UNRESERVED);
    let query = match url.query() {
        Some(query) if !query.is_empty() => format!("{query}&{name}={value}"),
        _ => format!("{name}={value}"),
    };
    url.set_query(Some(&query));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(params: &[(&str, &str)], url: &str) -> PreparedRequest {
        let mut auth = Auth::new("awsv4");
        auth.set_param("accessKey", "AKIDEXAMPLE");
        auth.set_param("secretKey", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY");
        for (key, value) in params {
            auth.set_param(key, *value);
        }
        let mut request = PreparedRequest {
            method: "GET".into(),
            url: url.parse().unwrap(),
            headers: Vec::new(),
            body: None,
            unresolved: Vec::new(),
        };
        sign(
            &mut request,
            &auth,
            &Variables::default(),
            "20150830T123600Z",
        );
        request
    }

    #[test]
    fn signatures_match_the_published_test_suite() {
        // `get-vanilla` and `get-vanilla-query-order-key-case`.
        for (url, signature) in [
            (
                "https://example.amazonaws.com/",
                "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31",
            ),
            (
                "https://example.amazonaws.com/?Param2=value2&Param1=value1",
                "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500",
            ),
        ] {
            let request = signed(&[("service", "service")], url);
            let header = request.header("authorization").unwrap();
            assert!(
                header.ends_with(&format!("Signature={signature}")),
                "{header}"
            );
        }
    }

    #[test]
    fn signatures_match_the_aws4_package() {
        // Computed with aws4 1.13, which Postman uses.
        let (storage, session) = (("service", "s3"), ("sessionToken", "to/ken="));
        let query = ("addAuthDataToQuery", "true");
        for (method, url, body, params, signature) in [
            (
                "GET",
                "http://example.test:8443/a%20b/c%2Fd//e?z=1&a=x%20y&a=b&q=%2B+&k",
                None,
                &[storage][..],
                "d0a6cf0a3607251abc733069c9e8dccbce1f678b1a94e6ddc295b6c1619c7585",
            ),
            (
                "GET",
                "http://example.test/a%20b/c%2Fd//e/?z=1&a=x%20y&a=b&k",
                None,
                &[("service", "lambda")],
                "0d22a4f68a1ab35ff2366db231c997d4962dbe73ef86d85f58095c40ad629422",
            ),
            (
                "PUT",
                "http://example.test/k~(1)*?X-Amz-Expires=60",
                Some("h\u{e9}"),
                &[storage, session, query],
                "2e0f60ad76e59b102eee10bedcfa056ea9baa08184dd9a1562052e16451f1bf2",
            ),
            (
                "GET",
                "http://example.test/",
                None,
                &[query],
                "a07b89562f3a8914cce380149cb43c67c1c0c28bf1bb481f50330abee4629732",
            ),
            (
                "POST",
                "http://example.test/x",
                Some("h\u{e9}"),
                &[("sessionToken", "tok")],
                "6c9fa2c39d9242eaa5f9d5556ea8fd81ecb600802ada869391d202d011a13efe",
            ),
        ] {
            let mut auth = Auth::new("awsv4");
            for (key, value) in [
                ("accessKey", "AK"),
                ("secretKey", "SK"),
                ("region", "eu-west-1"),
            ]
            .iter()
            .chain(params)
            {
                auth.set_param(key, *value);
            }
            let mut request = PreparedRequest {
                method: method.into(),
                url: url.parse().unwrap(),
                headers: vec![("X-One".into(), " a  b ".into())],
                body: body.map(|body| body.as_bytes().to_vec()),
                unresolved: Vec::new(),
            };
            sign(
                &mut request,
                &auth,
                &Variables::default(),
                "20150830T123600Z",
            );
            let text = format!("{:?} {}", request.header("authorization"), request.url);
            assert!(text.contains(signature), "{method} {url}: {text}");
        }
    }
}
