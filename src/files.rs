//! Open documents and what has happened to them since they were read.
use restman_collection::{Collection, Document, Environment};
use restman_store::StoreError;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

pub(crate) trait Stored: Serialize + DeserializeOwned {
    fn load(path: &Path) -> Result<Document<Self>, StoreError>;
    fn save(path: &Path, document: &Document<Self>) -> Result<(), StoreError>;
}

impl Stored for Collection {
    fn load(path: &Path) -> Result<Document<Self>, StoreError> {
        restman_store::load_collection(path)
    }
    fn save(path: &Path, document: &Document<Self>) -> Result<(), StoreError> {
        restman_store::save_collection(path, document)
    }
}

impl Stored for Environment {
    fn load(path: &Path) -> Result<Document<Self>, StoreError> {
        restman_store::load_environment(path)
    }
    fn save(path: &Path, document: &Document<Self>) -> Result<(), StoreError> {
        restman_store::save_environment(path, document)
    }
}

pub(crate) struct OpenFile<T> {
    /// None until a new document is first saved.
    pub(crate) path: Option<PathBuf>,
    pub(crate) document: Document<T>,
    pub(crate) dirty: bool,
    /// What the file held when it was last read or written here.
    seen: Option<u64>,
}

impl<T: Stored> OpenFile<T> {
    pub(crate) fn new(content: T) -> Self {
        Self {
            path: None,
            document: Document::new(content),
            dirty: false,
            seen: None,
        }
    }

    pub(crate) fn open(path: PathBuf) -> Result<Self, StoreError> {
        // Taken first: a change in between then shows up as a conflict.
        let seen = fingerprint(&path);
        Ok(Self {
            document: T::load(&path)?,
            path: Some(path),
            dirty: false,
            seen,
        })
    }

    /// Whether someone else changed the file, so that saving would undo it.
    pub(crate) fn changed_on_disk(&self) -> bool {
        self.path
            .as_deref()
            .and_then(fingerprint)
            .is_some_and(|now| Some(now) != self.seen)
    }

    pub(crate) fn save_to(&mut self, path: PathBuf) -> Result<(), StoreError> {
        T::save(&path, &self.document)?;
        self.seen = fingerprint(&path);
        self.path = Some(path);
        self.dirty = false;
        Ok(())
    }
}

fn fingerprint(path: &Path) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    fs::read(path).ok()?.hash(&mut hasher);
    Some(hasher.finish())
}
