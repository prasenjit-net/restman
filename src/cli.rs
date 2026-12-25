//! Command-line arguments. Pure parsing, so every rule is testable.
use std::{ffi::OsString, path::PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Invocation {
    Help,
    Version,
    /// Start the desktop app, optionally with a collection.
    Open(Option<PathBuf>),
    Invalid(String),
}

pub(crate) const USAGE: &str = "\
Usage: restman [OPTIONS] [COLLECTION]

Opens the desktop app, with COLLECTION (a Postman v2.1 JSON file) if given.

Options:
  -h, --help       Show this help and exit
  -V, --version    Show the version and exit
  --               Treat what follows as a path";

pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Invocation {
    let mut path = None;
    let mut options_done = false;
    for argument in args {
        if !options_done && let Some(text) = argument.to_str() {
            match text {
                "--" => {
                    options_done = true;
                    continue;
                }
                "-h" | "--help" => return Invocation::Help,
                "-V" | "--version" => return Invocation::Version,
                // Reserved now so they never come to mean a file name.
                "run" | "mcp" if path.is_none() => {
                    return Invocation::Invalid(format!("`{text}` is not available yet"));
                }
                _ if text.starts_with('-') => {
                    return Invocation::Invalid(format!("unknown option `{text}`"));
                }
                _ => {}
            }
        }
        if path.replace(PathBuf::from(argument)).is_some() {
            return Invocation::Invalid("only one collection can be opened".into());
        }
    }
    Invocation::Open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Invocation {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn opens_at_most_one_path() {
        assert_eq!(parsed(&[]), Invocation::Open(None));
        assert_eq!(parsed(&["a.json"]), Invocation::Open(Some("a.json".into())));
        assert_eq!(parsed(&["--", "run"]), Invocation::Open(Some("run".into())));
        assert!(matches!(parsed(&["a", "b"]), Invocation::Invalid(_)));
    }

    #[test]
    fn recognizes_options_and_rejects_the_rest() {
        assert_eq!(parsed(&["--help"]), Invocation::Help);
        assert_eq!(parsed(&["-V"]), Invocation::Version);
        assert!(matches!(parsed(&["--nope"]), Invocation::Invalid(_)));
        assert!(matches!(parsed(&["run", "a.json"]), Invocation::Invalid(_)));
    }
}
