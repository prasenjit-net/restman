//! The settings of a load test as they are filled in in the app. They are the
//! same as those of a configuration file, and go to and from one.
use super::{
    Shape,
    config::{self, Settings, expanded, from_settings},
    limit, profile,
};
use restman_collection::{Collection, Item};
use restman_engine::{LoadOptions, RunOptions, Variables, host, load_steps, parse_data};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// Requests that take longer count as unanswered, unless the app has a limit of
/// its own.
const TIMEOUT: u64 = 30_000;

#[derive(Clone, Debug)]
pub(crate) struct Form {
    pub(crate) collection: u64,
    /// Folders and requests by name; empty for all.
    pub(crate) folders: Vec<String>,
    pub(crate) amount: Amount,
    pub(crate) users: u32,
    /// Iterations to start, such as `20/s`.
    pub(crate) rate: String,
    /// How many users there may be to keep the rate.
    pub(crate) most_users: u32,
    pub(crate) duration: String,
    pub(crate) ramp_up: String,
    pub(crate) ramp_down: String,
    pub(crate) stages: Vec<StageRow>,
    /// Empty for no limit.
    pub(crate) iterations: String,
    /// Each user has this many iterations, instead of all together.
    pub(crate) per_user: bool,
    pub(crate) limits: Vec<LimitRow>,
    pub(crate) data: Option<PathBuf>,
    pub(crate) random_data: bool,
    pub(crate) setup: Option<String>,
    pub(crate) keep_user: bool,
    pub(crate) pause: String,
    pub(crate) grace: String,
    /// Milliseconds.
    pub(crate) delay_request: u64,
    pub(crate) timeout: u64,
    pub(crate) new_connections: bool,
    pub(crate) failure_details: bool,
    /// Settings from a file that have no field here.
    pub(crate) other: Settings,
    /// Whether the fields that are rarely needed are shown.
    pub(crate) advanced: bool,
    checked: Option<(Settings, Result<Checked, String>)>,
    rows: Option<(PathBuf, Result<usize, String>)>,
}

/// What says how much load there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Amount {
    Users,
    Stages,
    Rate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StageRow {
    pub(crate) time: String,
    pub(crate) users: u32,
}

/// The test fails if `metric` is `above` or below `value`, or also `ends` early.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LimitRow {
    pub(crate) ends: bool,
    pub(crate) metric: String,
    /// None for all requests together.
    pub(crate) request: Option<String>,
    pub(crate) above: bool,
    pub(crate) value: String,
}

/// What the settings come to.
#[derive(Clone, Debug)]
pub(crate) struct Checked {
    pub(crate) shape: Shape,
    pub(crate) grace: Duration,
}

/// What a test would send, and where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Targets {
    /// Folders and name of each request.
    pub(crate) requests: Vec<String>,
    pub(crate) hosts: BTreeSet<String>,
    /// Some addresses depend on values that only scripts set.
    pub(crate) unknown: bool,
}

impl Default for LimitRow {
    fn default() -> Self {
        Self::new("p95")
    }
}

impl LimitRow {
    pub(crate) fn new(metric: &str) -> Self {
        let (above, value) = match metric {
            "failed" | "no-response" => (true, "1%"),
            "rate" => (false, "100/s"),
            _ => (true, "500ms"),
        };
        Self {
            ends: false,
            metric: metric.into(),
            request: None,
            above,
            value: value.into(),
        }
    }

    fn parse(text: &str, ends: bool) -> Result<Self, String> {
        let parts = limit::split(text)?;
        Ok(Self {
            ends,
            metric: parts.metric.into(),
            request: parts.request.map(str::to_owned),
            above: parts.above,
            value: parts.value.into(),
        })
    }

    pub(crate) fn text(&self) -> String {
        let request = self.request.as_ref().map(|name| format!("[{name}]"));
        let operator = if self.above { '>' } else { '<' };
        let (metric, value) = (&self.metric, self.value.trim());
        format!("{metric}{}{operator}{value}", request.unwrap_or_default())
    }
}

impl Form {
    /// `timeout` is the app's own limit for requests; 0 if there is none.
    pub(crate) fn new(collection: u64, folders: Vec<String>, timeout: u64) -> Self {
        Self {
            collection,
            folders,
            amount: Amount::Users,
            users: 10,
            rate: "20/s".into(),
            most_users: 100,
            duration: "30s".into(),
            ramp_up: "0s".into(),
            ramp_down: "0s".into(),
            stages: vec![
                StageRow::new("30s", 10),
                StageRow::new("1m", 10),
                StageRow::new("30s", 0),
            ],
            iterations: String::new(),
            per_user: false,
            limits: Vec::new(),
            data: None,
            random_data: false,
            setup: None,
            keep_user: false,
            pause: "0s".into(),
            grace: "10s".into(),
            delay_request: 0,
            timeout: if timeout > 0 { timeout } else { TIMEOUT },
            new_connections: false,
            // People look into failures here.
            failure_details: true,
            other: Map::new(),
            advanced: false,
            checked: None,
            rows: None,
        }
    }

    /// The settings by their names on the command line, without those that are
    /// as they would be anyway.
    pub(crate) fn settings(&self) -> Settings {
        let mut settings = Map::new();
        match self.folders.as_slice() {
            [] => {}
            [one] => drop(settings.insert("folder".into(), json!(one))),
            several => drop(settings.insert("folder".into(), json!(several))),
        }
        settings.extend(self.load_settings());
        let mut set = |name: &str, value: Value| settings.insert(name.to_owned(), value);
        if let Some(setup) = &self.setup {
            set("setup", setup.as_str().into());
        }
        if self.keep_user {
            set("keep", "user".into());
        }
        if let Some(path) = &self.data {
            set("iteration-data", path.to_string_lossy().into());
            if self.random_data {
                set("data-order", "random".into());
            }
        }
        for (name, ends) in [("fail-if", false), ("abort-if", true)] {
            let limits = self.limits.iter().filter(|limit| limit.ends == ends);
            let limits: Vec<_> = limits.map(LimitRow::text).collect();
            if !limits.is_empty() {
                set(name, limits.into());
            }
        }
        for (name, time, usual) in [
            ("delay-iteration", &self.pause, "0s"),
            ("grace", &self.grace, "10s"),
        ] {
            let time = time.trim();
            // With a rate, it is not up to the users when to go on.
            let ignored = name == "delay-iteration" && self.amount == Amount::Rate;
            if !time.is_empty() && time != usual && !ignored {
                set(name, time.into());
            }
        }
        for (name, number, usual) in [
            ("delay-request", self.delay_request, 0),
            ("timeout-request", self.timeout, TIMEOUT),
        ] {
            if number != usual {
                set(name, number.into());
            }
        }
        for (name, on) in [
            ("no-connection-reuse", self.new_connections),
            ("failure-details", self.failure_details),
        ] {
            if on {
                set(name, true.into());
            }
        }
        settings.extend(self.other.clone());
        settings
    }

    /// Those that say how much load there is, and until when.
    fn load_settings(&self) -> Settings {
        let mut settings = Map::new();
        let mut set = |name: &str, value: Value| settings.insert(name.to_owned(), value);
        if self.amount == Amount::Stages {
            let stages = self.stages.iter();
            let stages = stages.map(|stage| json!({stage.time.trim(): stage.users}));
            set("stage", stages.collect());
        } else {
            if self.amount == Amount::Rate {
                set("rate", self.rate.trim().into());
                set("users", self.most_users.into());
            } else {
                set("users", self.users.into());
            }
            for (name, time) in [
                ("duration", &self.duration),
                ("ramp-up", &self.ramp_up),
                ("ramp-down", &self.ramp_down),
            ] {
                let time = time.trim();
                if !time.is_empty() && time != "0s" {
                    set(name, time.into());
                }
            }
        }
        let iterations = self.iterations.trim();
        if !iterations.is_empty() {
            let name = if self.per_user && self.amount != Amount::Rate {
                "iterations-per-user"
            } else {
                "iteration-count"
            };
            let number = iterations.parse::<u64>().ok();
            set(name, number.map_or_else(|| iterations.into(), Value::from));
        }
        settings
    }

    /// Fill in settings from a file or a report. Where a test starts from and
    /// where it reports to is up to the caller.
    pub(crate) fn fill(&mut self, settings: &Settings) -> Result<(), String> {
        let mut form = Self {
            failure_details: false,
            duration: String::new(),
            ..Self::new(self.collection, Vec::new(), 0)
        };
        for (name, value) in settings {
            let text = || text_of(value).ok_or_else(|| format!("{name} needs a value"));
            let number = || {
                let number = text()?.parse::<u64>();
                number.map_err(|_| format!("{name} has to be a number here"))
            };
            let on = || value.as_bool().unwrap_or(false);
            match name.as_str() {
                "collection" | "environment" | "globals" | "report" | "html" | "progress" => {}
                "folder" => form.folders = list(value),
                "users" => {
                    form.users = number()?
                        .try_into()
                        .map_err(|_| "there are too many users")?;
                }
                "rate" => {
                    form.amount = Amount::Rate;
                    form.rate = text()?;
                }
                "duration" => form.duration = text()?,
                "ramp-up" => form.ramp_up = text()?,
                "ramp-down" => form.ramp_down = text()?,
                "stage" => {
                    form.amount = Amount::Stages;
                    let stages = list(value).into_iter().map(|stage| {
                        let (time, users) = stage.split_once(':')?;
                        let users = users.trim().parse().ok()?;
                        Some(StageRow::new(time.trim(), users))
                    });
                    let stages: Option<Vec<_>> = stages.collect();
                    form.stages = stages.ok_or("expected stages such as 1m:50")?;
                }
                "iteration-count" if form.iterations.is_empty() => form.iterations = text()?,
                "iterations-per-user" if form.iterations.is_empty() => {
                    form.iterations = text()?;
                    form.per_user = true;
                }
                "setup" => form.setup = Some(text()?),
                "keep" => form.keep_user = text()? == "user",
                "iteration-data" => form.data = Some(text()?.into()),
                "data-order" => form.random_data = text()? == "random",
                "fail-if" | "abort-if" => {
                    for text in list(value) {
                        form.limits
                            .push(LimitRow::parse(&text, name == "abort-if")?);
                    }
                }
                "delay-iteration" => form.pause = text()?,
                "grace" => form.grace = text()?,
                "delay-request" => form.delay_request = number()?,
                "timeout-request" => form.timeout = number()?,
                "no-connection-reuse" => form.new_connections = on(),
                "failure-details" => form.failure_details = on(),
                _ => drop(form.other.insert(name.clone(), value.clone())),
            }
        }
        if form.amount == Amount::Rate && settings.contains_key("users") {
            form.most_users = std::mem::replace(&mut form.users, 10);
        }
        if form.duration.is_empty() && form.iterations.is_empty() {
            form.duration = "30s".into();
        }
        form.advanced = self.advanced
            || !form.other.is_empty()
            || form.pause != "0s"
            || form.grace != "10s"
            || form.delay_request != 0
            || form.timeout != TIMEOUT
            || form.new_connections;
        *self = form;
        Ok(())
    }

    /// Whether the settings are possible, and what they come to.
    pub(crate) fn check(&mut self) -> Result<Checked, String> {
        let settings = self.settings();
        if let Some((checked, outcome)) = &self.checked
            && *checked == settings
        {
            return outcome.clone();
        }
        let outcome = self.examine(&settings);
        self.checked = Some((settings, outcome.clone()));
        outcome
    }

    fn examine(&self, settings: &Settings) -> Result<Checked, String> {
        for limit in &self.limits {
            limit.text().parse::<super::Limit>()?;
        }
        let (args, _) = from_settings(&expanded(settings)?)?;
        Ok(Checked {
            shape: profile(&args)?,
            grace: args.grace,
        })
    }

    /// How many rows the data file has.
    pub(crate) fn data_rows(&mut self) -> Option<Result<usize, String>> {
        let path = self.data.as_ref()?;
        if self.rows.as_ref().is_none_or(|(read, _)| read != path) {
            let text = fs::read_to_string(path).map_err(|error| error.to_string());
            let rows = text.and_then(|text| parse_data(&text).map_err(|error| error.to_string()));
            let rows = rows.map(|rows| rows.len());
            self.rows = Some((path.clone(), rows));
        }
        self.rows.as_ref().map(|(_, rows)| rows.clone())
    }

    /// What would be sent.
    pub(crate) fn targets(
        &self,
        collection: &Collection,
        variables: &Variables,
    ) -> Result<Targets, String> {
        let options = LoadOptions {
            run: RunOptions {
                folders: self.folders.clone(),
                ..RunOptions::default()
            },
            setup: self.setup.clone(),
            ..LoadOptions::default()
        };
        let steps = load_steps(collection, &options).map_err(|error| error.to_string())?;
        let mut targets = Targets::default();
        for step in &steps {
            let name = step.folders.iter().copied().chain([step.name()]);
            targets.requests.push(name.collect::<Vec<_>>().join(" / "));
            match host(step, variables) {
                Some(host) => drop(targets.hosts.insert(host)),
                None => targets.unknown = true,
            }
        }
        Ok(targets)
    }

    /// Save the settings, together with what is not up to this form.
    pub(crate) fn save(
        &self,
        file: &Path,
        sources: Settings,
        notes: &[String],
    ) -> Result<(), String> {
        let settings = sources.into_iter().chain(self.settings()).collect();
        let text = config::yaml(&settings, file, notes)?;
        restman_store::save_text(file, &text).map_err(|error| error.to_string())
    }
}

impl StageRow {
    pub(crate) fn new(time: &str, users: u32) -> Self {
        Self {
            time: time.into(),
            users,
        }
    }
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// One or several texts. A mapping stands for `name:value`.
fn list(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(list).collect(),
        Value::Object(fields) => fields
            .iter()
            .filter_map(|(name, value)| Some(format!("{name}:{}", text_of(value)?)))
            .collect(),
        value => text_of(value).into_iter().collect(),
    }
}

/// Folders and requests, each by the shortest name that means only this one,
/// with how deep it is in the tree.
pub(crate) fn choices(collection: &Collection) -> Vec<Choice> {
    let mut choices = Vec::new();
    collect(&collection.item, &[], &mut choices);
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for choice in &choices {
        *seen.entry(choice.label.clone()).or_default() += 1;
    }
    for choice in &mut choices {
        if seen[&choice.label] == 1 {
            choice.name.clone_from(&choice.label);
        }
    }
    choices
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    /// What settings call it.
    pub(crate) name: String,
    /// Its own name.
    pub(crate) label: String,
    pub(crate) path: Vec<usize>,
    /// None for a folder.
    pub(crate) method: Option<String>,
}

fn collect(items: &[Item], within: &[(usize, &str)], choices: &mut Vec<Choice>) {
    for (index, item) in items.iter().enumerate() {
        let mut here = within.to_vec();
        here.push((index, item.name()));
        let names: Vec<_> = here.iter().map(|(_, name)| *name).collect();
        choices.push(Choice {
            name: names.join(" / "),
            label: item.name().into(),
            path: here.iter().map(|(index, _)| *index).collect(),
            method: match item {
                Item::Folder(_) => None,
                Item::Request(request) => Some(request.request.method().into()),
            },
        });
        if let Item::Folder(folder) = item {
            collect(&folder.item, &here, choices);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(yaml: &str) -> (tempfile::TempDir, PathBuf, Settings) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("load.yaml");
        fs::write(&path, yaml).unwrap();
        let settings = config::open(&path).unwrap();
        (directory, path, settings)
    }

    #[test]
    fn a_new_form_is_ready_to_start() {
        let mut form = Form::new(1, vec!["Orders".into()], 0);
        let expected = json!({
            "folder": "Orders", "users": 10, "duration": "30s", "failure-details": true
        });
        assert_eq!(Value::Object(form.settings()), expected);
        let checked = form.check().unwrap();
        assert_eq!(checked.shape.users.users(), 10);
        assert_eq!(checked.grace, Duration::from_secs(10));
        // The app's own limit for requests is kept.
        assert_eq!(
            Form::new(1, Vec::new(), 5000).settings()["timeout-request"],
            5000
        );
    }

    #[test]
    fn mistakes_are_explained() {
        for (change, expected) in [
            (
                (|form: &mut Form| form.duration = "5".into()) as fn(&mut Form),
                "5 needs a unit",
            ),
            (|form| form.ramp_up = "1m".into(), "the ramps are longer"),
            (
                |form| form.iterations = "many".into(),
                "'many' for '--iteration-count",
            ),
            (
                |form| {
                    form.limits.push(LimitRow {
                        value: "slow".into(),
                        ..LimitRow::default()
                    });
                },
                "\"slow\" is not a unit",
            ),
            (
                |form| {
                    form.amount = Amount::Stages;
                    form.stages = vec![StageRow::new("10s", 0)];
                },
                "the stages have no users",
            ),
        ] {
            let mut form = Form::new(1, Vec::new(), 0);
            change(&mut form);
            let error = form.check().unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn a_file_survives_the_form() {
        let yaml = "
collection: shop.json
env-var:
  key: ${SECRET_THAT_IS_NOT_SET}
folder: [One, Two]
stage:
  - 1m: 50
  - 30s: 0
iterations-per-user: 3
setup: Log in
keep: user
iteration-data: rows.csv
data-order: random
fail-if:
  - p99.9[One / A]>500ms
  - rate<20/s
abort-if: failed>20%
delay-iteration: 1s-5s
grace: 3s
delay-request: 20
timeout-request: 900
no-connection-reuse: true
http-version: \"2\"
";
        let (directory, path, opened) = settings(yaml);
        let mut form = Form::new(7, Vec::new(), 0);
        form.fill(&opened).unwrap();
        assert_eq!(form.amount, Amount::Stages);
        assert!(form.per_user && form.keep_user && form.random_data);
        assert_eq!(
            form.stages,
            [StageRow::new("1m", 50), StageRow::new("30s", 0)]
        );
        assert_eq!(form.limits[0].request.as_deref(), Some("One / A"));
        assert!((form.advanced, form.failure_details) == (true, false));
        assert_eq!(
            form.other.keys().collect::<Vec<_>>(),
            ["env-var", "http-version"]
        );
        // It could not start here, but the secret is only named.
        assert!(form.check().unwrap_err().contains("SECRET_THAT_IS_NOT_SET"));

        let sources = Map::from_iter([("collection".to_owned(), opened["collection"].clone())]);
        let copy = directory.path().join("copy.yaml");
        form.save(&copy, sources, &["Two\nlines".into()]).unwrap();
        let text = fs::read_to_string(&copy).unwrap();
        assert!(text.contains("# Two\n# lines\n"), "{text}");
        assert!(text.contains("collection: shop.json\n"), "{text}");
        assert!(text.contains("${SECRET_THAT_IS_NOT_SET}"), "{text}");
        let again = config::open(&copy).unwrap();
        for (name, value) in &opened {
            assert_eq!(list(&again[name]), list(value), "{name}");
        }
        assert_eq!(again.len(), opened.len());
        assert!(path.exists());
    }

    #[test]
    fn a_rate_comes_with_the_most_users_there_may_be() {
        let mut form = Form::new(1, Vec::new(), 0);
        for (yaml, most) in [("rate: 90/m", 100), ("rate: 90/m\nusers: 7", 7)] {
            let (_directory, _, opened) = settings(yaml);
            form.fill(&opened).unwrap();
            assert_eq!(
                (form.amount, form.most_users, form.users),
                (Amount::Rate, most, 10)
            );
        }
        // What does not go together with a rate is left out.
        (form.per_user, form.iterations, form.pause) = (true, "50".into(), "1s".into());
        form.failure_details = false;
        let expected = json!({
            "rate": "90/m", "users": 7, "duration": "30s", "iteration-count": 50
        });
        assert_eq!(Value::Object(form.settings()), expected);
        let shape = form.check().unwrap().shape;
        assert_eq!(shape.highest_rate(), Some(1.5));
        assert_eq!(shape.users.users(), 7);
        form.rate = "90x".into();
        assert!(form.check().unwrap_err().contains("expected a rate"));
    }

    #[test]
    fn parts_of_a_collection_have_names_of_their_own() {
        let collection: Collection = serde_json::from_value(json!({
            "info": {"name": "c", "schema": "s"},
            "item": [
                {"name": "Users", "item": [{"name": "List", "request": "http://a.test:81/u"}]},
                {"name": "Orders", "item": [
                    {"name": "List", "request": "{{later}}/o"},
                    {"name": "Create", "request": {"method": "POST", "url": "http://b.test"}}
                ]}
            ]
        }))
        .unwrap();
        let choices = choices(&collection);
        let names: Vec<_> = choices.iter().map(|choice| choice.name.as_str()).collect();
        let expected = ["Users", "Users / List", "Orders", "Orders / List", "Create"];
        assert_eq!(names, expected);
        assert_eq!(choices[4].path, [1, 1]);
        assert_eq!(choices[4].method.as_deref(), Some("POST"));

        let variables = Variables::default();
        let mut form = Form::new(1, Vec::new(), 0);
        let targets = form.targets(&collection, &variables).unwrap();
        assert_eq!(targets.requests.len(), 3);
        assert_eq!(
            targets.hosts,
            ["a.test:81".to_owned(), "b.test".into()].into()
        );
        assert!(targets.unknown);
        form.folders = vec!["Orders".into()];
        form.setup = Some("Orders / List".into());
        let targets = form.targets(&collection, &variables).unwrap();
        assert_eq!(targets.requests, ["Orders / Create"]);
        assert!(!targets.unknown);
        form.folders = vec!["Gone".into()];
        assert!(form.targets(&collection, &variables).is_err());
    }
}
