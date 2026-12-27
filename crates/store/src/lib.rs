//! Reading and writing Postman files on disk.
use restman_collection::{Collection, Document, Environment, FormatError};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot open {}: {source}", path.display())]
    Format { path: PathBuf, source: FormatError },
    #[error("cannot save {}: {source}", path.display())]
    Write { path: PathBuf, source: io::Error },
}

pub fn load_collection(path: &Path) -> Result<Document<Collection>, StoreError> {
    Document::<Collection>::parse(&read(path)?).map_err(|source| format_error(path, source))
}

pub fn load_environment(path: &Path) -> Result<Document<Environment>, StoreError> {
    Document::<Environment>::parse(&read(path)?).map_err(|source| format_error(path, source))
}

pub fn save_collection(path: &Path, document: &Document<Collection>) -> Result<(), StoreError> {
    save(path, document.to_json().map_err(io::Error::from))
}

pub fn save_environment(path: &Path, document: &Document<Environment>) -> Result<(), StoreError> {
    save(path, document.to_json().map_err(io::Error::from))
}

fn read(path: &Path) -> Result<String, StoreError> {
    fs::read_to_string(path).map_err(|source| StoreError::Read {
        path: path.into(),
        source,
    })
}

fn format_error(path: &Path, source: FormatError) -> StoreError {
    StoreError::Format {
        path: path.into(),
        source,
    }
}

/// Save a file made for others, all at once or not at all.
pub fn save_text(path: &Path, text: &str) -> Result<(), StoreError> {
    save(path, Ok(text.into()))
}

/// Save data of the app itself, readable by the user only since it may contain
/// credentials.
pub fn save_private(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let write = || {
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        let directory = path.parent().unwrap_or(Path::new("."));
        // Temporary files are private, and keep that when renamed.
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        staged.write_all(bytes)?;
        staged.persist(path)?;
        Ok(())
    };
    write().map_err(|source| StoreError::Write {
        path: path.into(),
        source,
    })
}

fn save(path: &Path, text: io::Result<String>) -> Result<(), StoreError> {
    text.and_then(|text| write_atomically(path, text.as_bytes()))
        .map_err(|source| StoreError::Write {
            path: path.into(),
            source,
        })
}

/// Replace the file in one step, so a crash or full disk leaves the old one.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Write through a symlink instead of replacing the link itself.
    let target = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(error) => return Err(error),
    };
    let directory = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut builder = tempfile::Builder::new();
    builder.prefix(".restman-");
    // Temporary files are private by default; a new document should follow the
    // umask like any other file.
    #[cfg(unix)]
    let ordinary = {
        use std::os::unix::fs::PermissionsExt;
        fs::Permissions::from_mode(0o666)
    };
    #[cfg(unix)]
    builder.permissions(ordinary);
    let mut staged = builder.tempfile_in(directory)?;
    staged.write_all(bytes)?;
    if let Ok(metadata) = fs::metadata(&target) {
        if metadata.permissions().readonly() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file is read-only",
            ));
        }
        staged.as_file().set_permissions(metadata.permissions())?;
    }
    staged.as_file().sync_all()?;
    staged.persist(&target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_reloads_a_collection_without_leftovers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("new.json");
        let document = Document::new(Collection::new("New"));
        save_collection(&path, &document).unwrap();
        save_collection(&path, &document).unwrap();
        assert_eq!(load_collection(&path).unwrap().content, document.content);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn errors_name_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.json");
        assert!(
            load_collection(&missing)
                .unwrap_err()
                .to_string()
                .contains("missing.json")
        );
        fs::write(&missing, "{}").unwrap();
        assert!(matches!(
            load_environment(&missing),
            Err(StoreError::Format { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn saving_keeps_permissions_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let directory = tempfile::tempdir().unwrap();
        let (real, link) = (
            directory.path().join("real.json"),
            directory.path().join("link.json"),
        );
        let document = Document::new(Collection::new("Linked"));
        fs::write(&real, "{}").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&real, &link).unwrap();
        save_collection(&link, &document).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(load_collection(&real).is_ok());

        fs::set_permissions(&real, fs::Permissions::from_mode(0o440)).unwrap();
        assert!(save_collection(&real, &document).is_err());
    }
}
