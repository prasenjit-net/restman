//! Preferences that apply to every request sent from the app.
use restman_engine::{ClientCertificate, ClientOptions, HttpVersion, ProxySettings};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ProxyMode {
    /// `HTTP_PROXY` and its companions.
    #[default]
    Environment,
    Off,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) http_version: HttpVersion,
    pub(crate) follow_redirects: bool,
    pub(crate) verify_certificates: bool,
    /// Limit for a request in milliseconds; 0 for none.
    pub(crate) timeout: u64,
    pub(crate) proxy_mode: ProxyMode,
    pub(crate) proxy: String,
    pub(crate) proxy_bypass: String,
    /// PEM file with further certificate authorities; empty for none.
    pub(crate) extra_roots: String,
    pub(crate) certificates: Vec<Certificate>,
    pub(crate) appearance: Appearance,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Appearance {
    pub(crate) theme: ThemeChoice,
    /// Higher rows.
    pub(crate) roomy: bool,
    /// Dividers, rows and the Send button react to the pointer.
    pub(crate) pointer_light: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            roomy: false,
            pointer_light: true,
        }
    }
}

/// A client certificate as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Certificate {
    pub(crate) hosts: String,
    pub(crate) certificate: String,
    pub(crate) key: String,
    pub(crate) passphrase: String,
}

/// A file named in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsFile {
    ExtraRoots,
    /// Of the client certificate with this index.
    Certificate(usize),
    Key(usize),
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            http_version: HttpVersion::Http1,
            follow_redirects: true,
            verify_certificates: true,
            timeout: 0,
            proxy_mode: ProxyMode::default(),
            proxy: String::new(),
            proxy_bypass: String::new(),
            extra_roots: String::new(),
            certificates: Vec::new(),
            appearance: Appearance::default(),
        }
    }
}

impl Settings {
    pub(crate) fn client(&self) -> ClientOptions {
        let path = |text: &str| (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
        ClientOptions {
            follow_redirects: self.follow_redirects,
            verify_certificates: self.verify_certificates,
            timeout: (self.timeout > 0).then(|| Duration::from_millis(self.timeout)),
            http_version: self.http_version,
            proxy: match self.proxy_mode {
                ProxyMode::Environment => ProxySettings::from_env(),
                ProxyMode::Off => ProxySettings::default(),
                ProxyMode::Custom => ProxySettings::single(&self.proxy, &self.proxy_bypass),
            },
            certificates: self
                .certificates
                .iter()
                .filter_map(|certificate| {
                    Some(ClientCertificate {
                        matches: certificate.hosts.split(',').map(str::to_owned).collect(),
                        certificate: path(&certificate.certificate)?,
                        key: path(&certificate.key),
                        passphrase: certificate.passphrase.clone(),
                    })
                })
                .collect(),
            extra_roots: path(&self.extra_roots),
            ..ClientOptions::default()
        }
    }

    pub(crate) fn file_mut(&mut self, file: SettingsFile) -> Option<&mut String> {
        match file {
            SettingsFile::ExtraRoots => Some(&mut self.extra_roots),
            SettingsFile::Certificate(index) => {
                Some(&mut self.certificates.get_mut(index)?.certificate)
            }
            SettingsFile::Key(index) => Some(&mut self.certificates.get_mut(index)?.key),
        }
    }
}
