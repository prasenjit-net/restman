//! Cookies as Postman's sandbox sees them: a tough-cookie store.
use cookie_store::{Cookie, CookieDomain, CookieExpiration, CookieStore};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use time::format_description::well_known::Rfc3339;

/// Cookies shared between clients. Copies refer to the same jar.
#[derive(Clone, Default)]
pub struct CookieJar(Arc<Mutex<CookieStore>>);

impl std::fmt::Debug for CookieJar {
    // Cookies are credentials; keep them out of logs.
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("CookieJar")
    }
}

/// All cookies, also those that end with the session.
impl Serialize for CookieJar {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.lock().iter_any())
    }
}

impl<'de> Deserialize<'de> for CookieJar {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let cookies = Vec::<Cookie<'static>>::deserialize(deserializer)?;
        let store = CookieStore::from_cookies(cookies.into_iter().map(Ok), false)?;
        Ok(Self(Arc::new(Mutex::new(store))))
    }
}

/// A cookie for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// None ends with the session.
    pub expires: Option<String>,
    pub secure: bool,
    pub http_only: bool,
}

impl CookieJar {
    /// A jar of its own that starts with the same cookies.
    pub fn separate(&self) -> Self {
        Self(Arc::new(Mutex::new(self.lock().clone())))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, CookieStore> {
        // A panic elsewhere leaves the store itself usable.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cookies a request to this URL would send.
    pub fn matching(&self, url: &url::Url) -> Vec<StoredCookie> {
        self.lock()
            .matches(url)
            .into_iter()
            .map(|cookie| StoredCookie {
                name: cookie.name().into(),
                value: cookie.value().into(),
                domain: domain(cookie),
                path: cookie.path.to_string(),
                expires: expiry(cookie),
                secure: cookie.secure() == Some(true),
                http_only: cookie.http_only() == Some(true),
            })
            .collect()
    }

    pub fn remove(&self, cookie: &StoredCookie) {
        self.lock()
            .remove(&cookie.domain, &cookie.path, &cookie.name);
    }
}

fn expiry(cookie: &Cookie) -> Option<String> {
    match &cookie.expires {
        CookieExpiration::AtUtc(at) => at.format(&Rfc3339).ok(),
        CookieExpiration::SessionEnd => None,
    }
}

/// The cookies that apply to a URL, for `pm.cookies`.
pub(crate) fn for_url(store: &CookieStore, url: &url::Url) -> Value {
    store
        .matches(url)
        .into_iter()
        .map(|cookie| {
            json!({
                "name": cookie.name(),
                "value": cookie.value(),
                "domain": domain(cookie),
                "path": &*cookie.path,
                "secure": cookie.secure() == Some(true),
                "httpOnly": cookie.http_only() == Some(true),
                "hostOnly": matches!(cookie.domain, CookieDomain::HostOnly(_)),
                "session": !cookie.is_persistent(),
            })
        })
        .collect()
}

/// Run a method of tough-cookie's `Store` class.
pub(crate) fn call(
    store: &mut CookieStore,
    method: &str,
    arguments: &[Value],
) -> Result<Value, String> {
    let text = |index: usize| arguments.get(index).and_then(Value::as_str);
    let select = |store: &CookieStore, wanted: &dyn Fn(&Cookie) -> bool| -> Vec<Value> {
        store
            .iter_unexpired()
            .filter(|cookie| wanted(cookie))
            .map(to_json)
            .collect()
    };
    let matches_path = |cookie: &Cookie, path: Option<&str>| match path {
        None => true,
        Some(path) => covers(&cookie.path, path),
    };
    match method {
        "findCookie" => {
            let found = select(store, &|cookie| {
                Some(domain(cookie).as_str()) == text(0)
                    && Some(&*cookie.path) == text(1)
                    && Some(cookie.name()) == text(2)
            });
            Ok(found.into_iter().next().unwrap_or_default())
        }
        "findCookies" => {
            let host = text(0).unwrap_or_default();
            Ok(select(store, &|cookie| {
                let domain = domain(cookie);
                let inside = host
                    .strip_suffix(domain.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
                inside && matches_path(cookie, text(1))
            })
            .into())
        }
        "getAllCookies" => Ok(select(store, &|_| true).into()),
        "putCookie" => put(store, arguments.first()),
        "updateCookie" => put(store, arguments.get(1)),
        "removeCookie" => {
            if let (Some(domain), Some(path), Some(name)) = (text(0), text(1), text(2)) {
                store.remove(domain, path, name);
            }
            Ok(Value::Null)
        }
        "removeCookies" => {
            let doomed: Vec<_> = store
                .iter_any()
                .filter(|cookie| Some(domain(cookie).as_str()) == text(0))
                .filter(|cookie| text(1).is_none_or(|path| &*cookie.path == path))
                .map(|cookie| {
                    (
                        domain(cookie),
                        cookie.path.to_string(),
                        cookie.name().to_owned(),
                    )
                })
                .collect();
            for (domain, path, name) in doomed {
                store.remove(&domain, &path, &name);
            }
            Ok(Value::Null)
        }
        "removeAllCookies" => {
            store.clear();
            Ok(Value::Null)
        }
        other => Err(format!("CookieStore: invalid method name '{other}'")),
    }
}

fn domain(cookie: &Cookie) -> String {
    cookie.domain.as_cow().unwrap_or_default().into_owned()
}

fn covers(cookie_path: &str, path: &str) -> bool {
    path.strip_prefix(cookie_path)
        .is_some_and(|rest| rest.is_empty() || cookie_path.ends_with('/') || rest.starts_with('/'))
}

fn to_json(cookie: &Cookie) -> Value {
    json!({
        "key": cookie.name(),
        "value": cookie.value(),
        "domain": domain(cookie),
        "path": &*cookie.path,
        "expires": expiry(cookie).unwrap_or_else(|| "Infinity".into()),
        "secure": cookie.secure() == Some(true),
        "httpOnly": cookie.http_only() == Some(true),
        "hostOnly": matches!(cookie.domain, CookieDomain::HostOnly(_)),
    })
}

/// Store a tough-cookie JSON object by way of the equivalent `Set-Cookie`.
fn put(store: &mut CookieStore, cookie: Option<&Value>) -> Result<Value, String> {
    let cookie = cookie.ok_or("CookieStore: no cookie given")?;
    let field = |name: &str| cookie.get(name).and_then(Value::as_str);
    let flag = |name: &str| cookie.get(name).and_then(Value::as_bool) == Some(true);
    let (name, value) = (
        field("key").unwrap_or_default(),
        field("value").unwrap_or_default(),
    );
    let (domain, path) = (
        field("domain").unwrap_or_default(),
        field("path").unwrap_or("/"),
    );
    let mut header = format!("{name}={value}; Path={path}");
    if !flag("hostOnly") {
        header.push_str(&format!("; Domain={domain}"));
    }
    if flag("secure") {
        header.push_str("; Secure");
    }
    if flag("httpOnly") {
        header.push_str("; HttpOnly");
    }
    if let Some(age) = cookie.get("maxAge").and_then(Value::as_i64) {
        header.push_str(&format!("; Max-Age={age}"));
    } else if let Some(at) = field("expires").and_then(|text| text.parse::<jiff::Timestamp>().ok())
    {
        header.push_str(&format!(
            "; Expires={}",
            at.strftime("%a, %d %b %Y %H:%M:%S GMT")
        ));
    }
    let scheme = if flag("secure") { "https" } else { "http" };
    let url = format!("{scheme}://{domain}{path}");
    let invalid = |reason: String| format!("CookieStore: cannot store \"{name}\": {reason}");
    let url = url
        .parse()
        .map_err(|error: url::ParseError| invalid(error.to_string()))?;
    store
        .parse(&header, &url)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_reach_another_process() {
        let (jar, url) = (CookieJar::default(), "http://a.test/x".parse().unwrap());
        for cookie in ["session=1; Path=/", "kept=2; Max-Age=600; HttpOnly"] {
            jar.lock().parse(cookie, &url).unwrap();
        }
        let text = serde_json::to_string(&jar).unwrap();
        let received: CookieJar = serde_json::from_str(&text).unwrap();
        let mut cookies = received.matching(&url);
        cookies.sort_by(|a, b| b.name.cmp(&a.name));
        let values = cookies.iter().map(|cookie| (&*cookie.name, &*cookie.value));
        assert_eq!(
            values.collect::<Vec<_>>(),
            [("session", "1"), ("kept", "2")]
        );
        // Fractions of a second are lost on the way.
        assert!(cookies[0].expires.is_none() && cookies[1].expires.is_some());
        assert!(cookies[1].http_only);
        assert_eq!(
            serde_json::from_str::<CookieJar>("[]")
                .unwrap()
                .matching(&url),
            []
        );
    }
}
