//! Settings from a configuration file, in the terms of the command line: each
//! key is the long name of an option, so both are checked by the same rules.
use crate::cli::{Cli, LoadArgs};
use clap::{ArgMatches, CommandFactory, FromArgMatches, error::ContextKind, parser::ValueSource};
use serde_json::{Map, Value};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub(crate) type Settings = Map<String, Value>;

/// Files and folders, which are looked up next to the configuration file.
pub(crate) const PATHS: [&str; 11] = [
    "collection",
    "environment",
    "globals",
    "iteration-data",
    "working-dir",
    "report",
    "html",
    "ssl-client-cert",
    "ssl-client-key",
    "ssl-client-cert-list",
    "ssl-extra-ca-certs",
];

/// Written as `name: value` in the file and `name=value` on the command line.
const VARIABLES: [&str; 2] = ["env-var", "global-var"];

/// Two ways to say how much load there is. One replaces the other.
const SIMPLE: [&str; 5] = ["users", "duration", "ramp-up", "ramp-down", "rate"];
const STAGED: [&str; 1] = ["stage"];

/// Not settings of a test, but of one call.
const NOT_IN_FILES: [&str; 5] = ["config", "controlled", "dry-run", "help", "version"];

/// The arguments with what the configuration file adds, and all settings that
/// were made in either place.
pub(crate) fn complete(arguments: Vec<OsString>) -> Result<(LoadArgs, Settings), String> {
    let matches = parse(&arguments).map_err(|error| first_line(&error))?;
    let given = matches.get_one::<PathBuf>("config");
    let Some(file) = given else {
        return finish(matches);
    };
    let text = fs::read_to_string(file)
        .map_err(|error| format!("cannot read {}: {error}", file.display()))?;
    let explain = |(key, message): (Option<String>, String)| {
        let line = key.and_then(|key| line_of(&text, &key));
        let line = line.map(|line| format!(", line {line}"));
        format!("{}{}: {message}", file.display(), line.unwrap_or_default())
    };
    let settings = read(&text).and_then(|settings| expanded(&settings));
    let mut settings = settings.map_err(|message| explain((None, message)))?;
    check_names(&settings).map_err(explain)?;
    locate(&mut settings, file);
    let is_given = |key: &str| from_command_line(&matches, key);
    settings.retain(|key, _| {
        let key = key.as_str();
        let replaced = SIMPLE.contains(&key) && STAGED.iter().any(|key| is_given(key))
            || STAGED.contains(&key) && SIMPLE.iter().any(|key| is_given(key));
        !replaced && (VARIABLES.contains(&key) || !is_given(key))
    });
    let mut all = arguments[..2].to_vec();
    all.extend(to_arguments(&settings).map_err(explain)?);
    // Later ones win, where several are allowed.
    all.extend_from_slice(&arguments[2..]);
    let matches = parse(&all).map_err(|error| {
        let argument = error.get(ContextKind::InvalidArg).map(ToString::to_string);
        let key = argument.and_then(|argument| {
            let name = argument.trim_start_matches('-');
            Some(name.split([' ', '=']).next()?.to_owned())
        });
        // The mistake may be on the command line instead.
        let key = key.filter(|key| settings.contains_key(key));
        match key {
            Some(key) => explain((Some(key), first_line(&error))),
            None => first_line(&error),
        }
    })?;
    finish(matches)
}

/// Paths in a configuration file start where the file is.
fn locate(settings: &mut Settings, file: &Path) {
    let directory = file.parent().unwrap_or(Path::new(""));
    for key in PATHS {
        if let Some(Value::String(path)) = settings.get_mut(key) {
            *path = directory.join(&*path).to_string_lossy().into_owned();
        }
    }
}

/// The settings in a file, for the app to show and change. References to
/// environment variables stay as they are.
pub(crate) fn open(file: &Path) -> Result<Settings, String> {
    let failed = |message: String| format!("cannot use {}: {message}", file.display());
    let text = fs::read_to_string(file).map_err(|error| failed(error.to_string()))?;
    let mut settings = read(&text).map_err(failed)?;
    check_names(&settings).map_err(|(_, message)| failed(message))?;
    locate(&mut settings, file);
    Ok(settings)
}

/// A configuration file with these settings, to be saved at `file`. Each note
/// becomes a comment at its top.
pub(crate) fn yaml(settings: &Settings, file: &Path, notes: &[String]) -> Result<String, String> {
    let mut settings = settings.clone();
    let directory = file.parent().unwrap_or(Path::new(""));
    for key in PATHS {
        if let Some(Value::String(path)) = settings.get_mut(key)
            && let Ok(inside) = Path::new(&*path).strip_prefix(directory)
        {
            *path = match inside.to_string_lossy() {
                here if here.is_empty() => ".".into(),
                inside => inside.replace('\\', "/"),
            };
        }
    }
    let mut text = String::from("# Load test for `restman load --config`\n");
    for line in notes.iter().flat_map(|note| note.lines()) {
        text.push_str(&format!("# {line}\n"));
    }
    text.push_str(&serde_saphyr::to_string(&settings).map_err(|error| error.to_string())?);
    Ok(text)
}

/// The settings as a command to paste into a terminal.
pub(crate) fn command_line(settings: &Settings) -> Result<String, String> {
    let arguments = to_arguments(settings).map_err(|(_, message)| message)?;
    let mut text = String::from("restman load");
    for argument in arguments {
        text.push(' ');
        text.push_str(&quoted(&argument.to_string_lossy()));
    }
    Ok(text)
}

/// For a POSIX shell, or for PowerShell on Windows.
fn quoted(argument: &str) -> String {
    let plain = |character: char| character.is_alphanumeric() || "-_=./:%+@,".contains(character);
    if !argument.is_empty() && argument.chars().all(plain) {
        return argument.to_owned();
    }
    if cfg!(windows) {
        format!("'{}'", argument.replace('\'', "''"))
    } else {
        format!("'{}'", argument.replace('\'', "'\\''"))
    }
}

/// The arguments the app stands in for.
pub(crate) fn from_settings(settings: &Settings) -> Result<(LoadArgs, Settings), String> {
    check_names(settings).map_err(|(_, message)| message)?;
    let mut arguments = vec!["restman".into(), "load".into()];
    arguments.extend(to_arguments(settings).map_err(|(_, message)| message)?);
    finish(parse(&arguments).map_err(|error| first_line(&error))?)
}

fn parse(arguments: &[OsString]) -> Result<ArgMatches, clap::Error> {
    let mut matches = Cli::command().try_get_matches_from(arguments)?;
    let (_, load) = matches.remove_subcommand().expect("`load` was given");
    Ok(load)
}

fn finish(matches: ArgMatches) -> Result<(LoadArgs, Settings), String> {
    let settings = in_effect(&matches);
    let args = LoadArgs::from_arg_matches(&matches).map_err(|error| first_line(&error))?;
    Ok((args, settings))
}

fn first_line(error: &clap::Error) -> String {
    let text = error.to_string();
    let text = text.split("\n\n").next().unwrap_or_default();
    text.trim_start_matches("error: ").trim().to_owned()
}

fn from_command_line(matches: &ArgMatches, key: &str) -> bool {
    matches.value_source(&key.replace('-', "_")) == Some(ValueSource::CommandLine)
}

fn read(text: &str) -> Result<Settings, String> {
    let value: Value = serde_saphyr::from_str(text).map_err(|error| error.to_string())?;
    match value {
        Value::Object(settings) => Ok(settings),
        Value::Null => Ok(Map::new()),
        _ => Err("expected a list of settings such as \"users: 10\"".into()),
    }
}

/// With every `${NAME}` replaced.
pub(crate) fn expanded(settings: &Settings) -> Result<Settings, String> {
    let mut settings = settings.clone();
    settings.values_mut().try_for_each(expand)?;
    Ok(settings)
}

/// Fill in `${NAME}` from the environment variables of this process. `$${` is
/// a plain `${`.
fn expand(value: &mut Value) -> Result<(), String> {
    match value {
        Value::String(text) => {
            let mut expanded = String::new();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("${") {
                if let Some(before) = rest[..start].strip_suffix('$') {
                    expanded.push_str(before);
                    expanded.push_str("${");
                    rest = &rest[start + 2..];
                    continue;
                }
                let name = &rest[start + 2..];
                let end = name.find('}').ok_or("a } is missing after ${")?;
                let found = std::env::var(&name[..end])
                    .map_err(|_| format!("the environment variable {} is not set", &name[..end]))?;
                expanded.push_str(&rest[..start]);
                expanded.push_str(&found);
                rest = &name[end + 1..];
            }
            expanded.push_str(rest);
            *text = expanded;
        }
        Value::Array(items) => items.iter_mut().try_for_each(expand)?,
        Value::Object(fields) => fields.values_mut().try_for_each(expand)?,
        _ => {}
    }
    Ok(())
}

/// What went wrong with which key.
type Problem = (Option<String>, String);

fn check_names(settings: &Settings) -> Result<(), Problem> {
    let command = Cli::command();
    let load = command.find_subcommand("load").expect("it is defined");
    let known: Vec<_> = load
        .get_arguments()
        .filter_map(|argument| argument.get_long())
        .chain(["collection"])
        .filter(|name| !NOT_IN_FILES.contains(name))
        .collect();
    for key in settings.keys() {
        if known.contains(&key.as_str()) {
            continue;
        }
        let closest = known.iter().min_by_key(|name| distance(key, name));
        let hint = closest
            .filter(|name| distance(key, name) <= 2 || name.contains(key) || key.contains(*name))
            .map(|name| format!("; did you mean \"{name}\"?"));
        let hint = hint.unwrap_or_default();
        return Err((
            Some(key.clone()),
            format!("\"{key}\" is not a setting{hint}"),
        ));
    }
    Ok(())
}

/// How many letters have to be added, removed or replaced.
fn distance(from: &str, to: &str) -> usize {
    let mut row: Vec<_> = (0..=to.chars().count()).collect();
    for (index, a) in from.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = index + 1;
        for (column, b) in to.chars().enumerate() {
            let replaced = diagonal + usize::from(a != b);
            diagonal = row[column + 1];
            row[column + 1] = replaced.min(diagonal + 1).min(row[column] + 1);
        }
    }
    row[row.len() - 1]
}

fn line_of(text: &str, key: &str) -> Option<usize> {
    let line = text.lines().position(|line| {
        let line = line.trim_start_matches(['"', '\'']);
        line.strip_prefix(key)
            .is_some_and(|rest| rest.trim_start_matches(['"', '\'', ' ']).starts_with(':'))
    });
    line.map(|line| line + 1)
}

fn to_arguments(settings: &Settings) -> Result<Vec<OsString>, Problem> {
    let mut arguments = Vec::new();
    let mut collection = None;
    for (key, value) in settings {
        let mut values = match value {
            Value::Bool(true) => {
                arguments.push(format!("--{key}").into());
                continue;
            }
            Value::Bool(false) => continue,
            Value::Array(items) => {
                let texts = items.iter().map(|item| texts(key, item));
                texts.collect::<Result<Vec<_>, _>>()?.concat()
            }
            value => texts(key, value)?,
        };
        if key == "collection" {
            collection = values.pop();
            continue;
        }
        let values = values.into_iter();
        arguments.extend(values.map(|value| format!("--{key}={value}").into()));
    }
    arguments.extend(collection.map(OsString::from));
    Ok(arguments)
}

/// A value the way the command line has it. A mapping stands for several.
fn texts(key: &str, value: &Value) -> Result<Vec<String>, Problem> {
    let problem = || (Some(key.to_owned()), format!("{key} needs a value"));
    match value {
        Value::String(text) => Ok(vec![text.clone()]),
        Value::Number(number) => Ok(vec![number.to_string()]),
        Value::Object(fields) => {
            let separator = if VARIABLES.contains(&key) { '=' } else { ':' };
            let pairs = fields.iter().map(|(name, value)| match value {
                Value::String(text) => Ok(format!("{name}{separator}{text}")),
                Value::Number(_) | Value::Bool(_) => Ok(format!("{name}{separator}{value}")),
                _ => Err(problem()),
            });
            pairs.collect()
        }
        _ => Err(problem()),
    }
}

/// What was set explicitly, with secrets hidden.
fn in_effect(matches: &ArgMatches) -> Settings {
    let command = Cli::command();
    let load = command.find_subcommand("load").expect("it is defined");
    let mut settings = Map::new();
    for argument in load.get_arguments() {
        let id = argument.get_id().as_str();
        let key = argument.get_long().unwrap_or(id);
        if NOT_IN_FILES.contains(&key) || !from_command_line(matches, id) {
            continue;
        }
        if !argument.get_action().takes_values() {
            settings.insert(key.into(), true.into());
            continue;
        }
        let raw = matches.get_raw(id).into_iter().flatten();
        let mut values: Vec<_> = raw
            .map(|value| hidden(key, &value.to_string_lossy()))
            .collect();
        let many = matches!(argument.get_action(), clap::ArgAction::Append);
        let value = if many {
            Value::Array(values)
        } else {
            values.pop().unwrap_or_default()
        };
        settings.insert(key.into(), value);
    }
    settings
}

const HIDDEN: &str = "(hidden)";

/// Remove what a report does not tell. Returns the names of it.
pub(crate) fn take_hidden(settings: &mut Settings) -> Vec<String> {
    let mut names = Vec::new();
    settings.retain(|key, value| {
        let hidden = value.to_string().contains(HIDDEN);
        if hidden {
            names.push(key.clone());
        }
        !hidden
    });
    names
}

fn hidden(key: &str, value: &str) -> Value {
    match key {
        "env-var" | "global-var" => {
            let name = value.split_once('=').map_or(value, |(name, _)| name);
            format!("{name}={HIDDEN}").into()
        }
        "ssl-client-passphrase" => HIDDEN.into(),
        // It may come with a password.
        "proxy" => match value.rsplit_once('@') {
            Some((_, host)) => format!("{HIDDEN}@{host}").into(),
            None => value.into(),
        },
        _ => match value.parse::<u64>() {
            Ok(number) => number.into(),
            Err(_) => value.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::KeepArg;
    use std::time::Duration;

    fn complete_with(file: &str, more: &[&str]) -> Result<(LoadArgs, Settings), String> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("load.yaml");
        fs::write(&path, file).unwrap();
        let mut arguments: Vec<OsString> = vec!["restman".into(), "load".into()];
        arguments.extend(more.iter().map(OsString::from));
        arguments.extend(["--config".into(), path.clone().into_os_string()]);
        let place = directory.path().to_string_lossy().into_owned();
        complete(arguments).map_err(|error| error.replace(&place, "").replace(['/', '\\'], ""))
    }

    #[test]
    fn a_file_sets_what_the_command_line_does_not() {
        // Set by cargo for every test.
        let file = "
collection: api.json
env-var:
  key: ${CARGO_PKG_NAME}!
  plain: $${KEPT}
  number: 7
users: 5
duration: 1m
keep: user
folder: [One, Two]
no-connection-reuse: true
failure-details: false
fail-if:
  - p95>500ms
  - \"failed[a: b]>1%\"
percentiles: [50, 99.9]
";
        let (args, settings) = complete_with(file, &["-u", "9", "--env-var", "key=mine"]).unwrap();
        assert_eq!(args.users, 9);
        assert_eq!(args.duration, Some(Duration::from_secs(60)));
        assert_eq!(args.keep, KeepArg::User);
        assert_eq!(args.source.folder, ["One", "Two"]);
        assert!(args.no_connection_reuse && !args.failure_details);
        assert_eq!(args.percentiles, [50.0, 99.9]);
        assert_eq!(args.fail_if.len(), 2);
        let collection = args.collection.unwrap();
        assert!(collection.is_absolute() && collection.ends_with("api.json"));
        let expected = [
            ("key", "restman!"),
            ("plain", "${KEPT}"),
            ("number", "7"),
            ("key", "mine"),
        ];
        let expected = expected.map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(args.source.env_var, expected);

        assert_eq!(settings["users"], 9);
        assert_eq!(settings["env-var"][0], "key=(hidden)");
        assert_eq!(settings["no-connection-reuse"], true);
        assert!(!settings.contains_key("grace") && !settings.contains_key("config"));
    }

    #[test]
    fn stages_replace_users_and_the_other_way_round() {
        let staged = "stage:\n  - 1m: 50\n  - 30s: 0\n";
        let (args, _) = complete_with(staged, &["a.json"]).unwrap();
        assert_eq!(args.stage.len(), 2);
        assert_eq!((args.stage[0].users, args.stage[1].users), (50, 0));
        let (args, _) = complete_with(staged, &["a.json", "--users", "3"]).unwrap();
        assert_eq!((args.stage.len(), args.users), (0, 3));
        let simple = "users: 3\nduration: 5m";
        let (args, _) = complete_with(simple, &["a.json", "--stage", "1s:2"]).unwrap();
        assert_eq!((args.stage.len(), args.duration), (1, None));
        assert!(complete_with("users: 3\nstage: 1m:2", &[]).is_err());
    }

    #[test]
    fn a_rate_allows_more_users() {
        let (args, _) = complete_with("rate: 90/m", &[]).unwrap();
        assert_eq!(
            (args.rate, args.users),
            (Some(crate::load::values::Rate(1.5)), 100)
        );
        let (args, _) = complete_with("rate: 5", &["--users", "3"]).unwrap();
        assert_eq!((args.rate.is_some(), args.users), (true, 3));
        let (args, _) = complete_with("rate: 5", &["--stage", "1m:4"]).unwrap();
        assert!(args.rate.is_none() && args.stage.len() == 1);
        let (args, _) = complete_with("stage: 1m:4", &["--rate", "7/s"]).unwrap();
        assert!(args.rate.is_some() && args.stage.is_empty());
    }

    #[test]
    fn mistakes_name_the_line() {
        for (file, expected) in [
            ("a: 1", "load.yaml, line 1: \"a\" is not a setting"),
            (
                "# x\nuser: 1",
                "load.yaml, line 2: \"user\" is not a setting; did you mean \"users\"?",
            ),
            (
                "config: x",
                "load.yaml, line 1: \"config\" is not a setting",
            ),
            (
                "\nusers: 0",
                "load.yaml, line 2: invalid value '0' for '--users <N>'",
            ),
            ("duration: 30", "30 needs a unit"),
            ("users:", "load.yaml, line 1: users needs a value"),
            ("report: ${NOT_SET_ANYWHERE}", "NOT_SET_ANYWHERE is not set"),
            ("- 1", "load.yaml: expected a list of settings"),
            ("users: [1", "load.yaml: "),
        ] {
            let error = complete_with(file, &[]).unwrap_err();
            assert!(error.contains(expected), "{file}: {error}");
        }
        // This one is not the file's fault.
        let error = complete_with("users: 3", &["--grace", "x"]);
        assert!(error.is_err());
    }

    #[test]
    fn settings_become_a_command() {
        let settings = serde_json::json!({
            "collection": "my shop.json", "stage": [{"1m": 5}], "fail-if": ["p95>1s"],
            "failure-details": true, "setup": "it's"
        });
        let command = command_line(settings.as_object().unwrap()).unwrap();
        let expected = if cfg!(windows) {
            "restman load --stage=1m:5 '--fail-if=p95>1s' --failure-details '--setup=it''s' \
             'my shop.json'"
        } else {
            "restman load --stage=1m:5 '--fail-if=p95>1s' --failure-details \
             '--setup=it'\\''s' 'my shop.json'"
        };
        assert_eq!(command, expected);
    }

    #[test]
    fn every_option_can_be_in_a_file() {
        let command = Cli::command();
        let load = command.find_subcommand("load").unwrap();
        for argument in load.get_arguments() {
            let Some(name) = argument
                .get_long()
                .filter(|name| !NOT_IN_FILES.contains(name))
            else {
                continue;
            };
            let settings = Map::from_iter([(name.to_owned(), Value::from("1"))]);
            assert_eq!(check_names(&settings), Ok(()), "{name}");
            // The value is looked up by its id, which has to match the name.
            assert_eq!(argument.get_id().as_str(), name.replace('-', "_"));
        }
        assert!(PATHS.iter().all(|path| {
            let mut arguments = load.get_arguments();
            arguments.any(|argument| argument.get_id().as_str() == path.replace('-', "_"))
        }));
    }
}
