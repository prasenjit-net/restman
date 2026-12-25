use restman_collection::Extra;
use serde_json::Value;

/// Postman's `protocolProfileBehavior`: transport settings stored in the
/// collection. None means the setting is left to the caller's defaults.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Behavior {
    pub follow_redirects: Option<bool>,
    pub max_redirects: Option<usize>,
    pub strict_ssl: Option<bool>,
    pub follow_original_method: bool,
    pub keep_authorization: bool,
    pub remove_referer: bool,
    pub disable_cookies: bool,
    pub disable_body_pruning: bool,
    /// Lower-case names of automatic headers the user switched off.
    pub disabled_headers: Vec<String>,
}

impl Behavior {
    /// Apply the settings found on a collection, folder or request, which
    /// override those inherited from further out.
    pub(crate) fn overlay(&mut self, extra: &Extra) {
        let Some(settings) = extra
            .get("protocolProfileBehavior")
            .and_then(Value::as_object)
        else {
            return;
        };
        let flag = |name: &str| settings.get(name).and_then(Value::as_bool);
        let set = |field: &mut bool, name: &str| {
            if let Some(value) = flag(name) {
                *field = value;
            }
        };
        self.follow_redirects = flag("followRedirects").or(self.follow_redirects);
        self.strict_ssl = flag("strictSSL").or(self.strict_ssl);
        if let Some(limit) = settings.get("maxRedirects").and_then(Value::as_u64) {
            self.max_redirects = Some(usize::try_from(limit).unwrap_or(usize::MAX));
        }
        set(&mut self.follow_original_method, "followOriginalHttpMethod");
        set(&mut self.keep_authorization, "followAuthorizationHeader");
        set(&mut self.remove_referer, "removeRefererHeaderOnRedirect");
        set(&mut self.disable_cookies, "disableCookies");
        set(&mut self.disable_body_pruning, "disableBodyPruning");
        if let Some(headers) = settings
            .get("disabledSystemHeaders")
            .and_then(Value::as_object)
        {
            self.disabled_headers = headers
                .iter()
                .filter(|(_, off)| off.as_bool() == Some(true))
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect();
        }
    }
}
