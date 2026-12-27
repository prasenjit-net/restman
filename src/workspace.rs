//! What the app remembers between sessions, in the user's data folder.
use crate::{history::History, settings::Settings};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// The files that were open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Workspace {
    pub(crate) collections: Vec<PathBuf>,
    /// The collection last used. Older versions had only this one open.
    pub(crate) collection: Option<PathBuf>,
    pub(crate) environments: Vec<PathBuf>,
    /// The environment in use.
    pub(crate) environment: Option<PathBuf>,
    pub(crate) globals: Option<PathBuf>,
    pub(crate) layout: Layout,
}

/// Which panes are shown, and how large they are.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Layout {
    pub(crate) sidebar: bool,
    pub(crate) console: bool,
    pub(crate) code: bool,
    /// Request and response side by side.
    pub(crate) across: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) code_width: f32,
    pub(crate) console_height: f32,
    /// The request's share of the space it has with its response.
    pub(crate) split: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar: true,
            console: false,
            code: true,
            across: false,
            sidebar_width: 272.0,
            code_width: 320.0,
            console_height: 190.0,
            split: 0.46,
        }
    }
}

pub(crate) struct Storage {
    directory: PathBuf,
}

impl Storage {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    /// The place for this platform; None without a home directory.
    pub(crate) fn for_user() -> Option<Self> {
        let from = |name: &str| {
            env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let directory = if cfg!(target_os = "macos") {
            from("HOME")?.join("Library/Application Support/Restman")
        } else if cfg!(target_os = "windows") {
            from("APPDATA")?.join("Restman")
        } else {
            from("XDG_DATA_HOME")
                .or_else(|| Some(from("HOME")?.join(".local/share")))?
                .join("restman")
        };
        Some(Self::new(directory))
    }

    pub(crate) fn workspace(&self) -> Workspace {
        self.load("workspace.json").unwrap_or_default()
    }

    pub(crate) fn history(&self) -> History {
        self.load("history.json").unwrap_or_default()
    }

    pub(crate) fn settings(&self) -> Settings {
        self.load("settings.json").unwrap_or_default()
    }

    /// The folder for reports of load tests.
    pub(crate) fn load_tests(&self) -> PathBuf {
        self.directory.join("load-tests")
    }

    /// None if there is nothing usable, such as on the first start.
    fn load<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        let text = fs::read_to_string(self.directory.join(name)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub(crate) fn save_workspace(&self, workspace: &Workspace) -> Result<(), String> {
        self.save("workspace.json", workspace)
    }

    pub(crate) fn save_history(&self, history: &History) -> Result<(), String> {
        self.save("history.json", history)
    }

    pub(crate) fn save_settings(&self, settings: &Settings) -> Result<(), String> {
        self.save("settings.json", settings)
    }

    fn save(&self, name: &str, value: &impl Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
        restman_store::save_private(&self.directory.join(name), &bytes)
            .map_err(|error| error.to_string())
    }
}

/// Stays valid when the app is next started from another folder.
pub(crate) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether two paths lead to one file, through links or otherwise.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| absolute(path));
    real(a) == real(b)
}
