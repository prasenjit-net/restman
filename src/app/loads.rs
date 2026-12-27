//! Load tests: set up, started and stopped from the app, each in a process of
//! its own.
use super::{
    Dialog, GLOBALS, Next, RestmanApp, SessionValues, Subject, keep_in_collection,
    keep_in_environment,
};
use crate::{
    load::{
        config::{self, Settings},
        control::Job,
        form::{Form, choices},
        html,
        report::Report,
        sessions::Session,
    },
    model::Place,
    sender::Changes,
    workspace::absolute,
};
use eframe::egui;
use restman_collection::{Collection, Environment, Item, RequestSpec};
use std::path::PathBuf;

#[derive(Clone)]
pub(crate) enum LoadCommand {
    /// Set up a test of a collection, a folder or a request.
    SetUp(Place),
    /// Start what is set up, or ask first.
    Start,
    /// Start what is set up. The user has agreed.
    StartAgreed,
    Stop(u64),
    /// End it without a report.
    Kill(u64),
    /// Start a test like this one.
    Repeat(u64),
    /// Set up a test like this one.
    Edit(u64),
    AskDelete(u64),
    Delete(u64),
    /// Save a report elsewhere.
    Export(u64),
    /// Save a report as a web page.
    ExportPage(u64),
    /// Show what changed since an earlier test, or no longer.
    Compare(u64),
    OpenReport,
    ChooseData,
    OpenSettings,
    SaveSettings,
    CopyCommand,
    StopAllAndQuit,
}

/// What the user is asked to agree to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Intent {
    pub(crate) hosts: Vec<String>,
    /// Some addresses are only known once scripts have run.
    pub(crate) unknown: bool,
    pub(crate) users: usize,
    /// Iterations started per second, if that is fixed.
    pub(crate) rate: Option<f64>,
    /// How long, if that is known.
    pub(crate) time: Option<std::time::Duration>,
}

/// Stands for addresses that are not known, among the servers agreed to.
const UNKNOWN: &str = "?";

impl RestmanApp {
    pub(super) fn apply_load(&mut self, command: LoadCommand, ctx: &egui::Context) {
        match command {
            LoadCommand::SetUp(place) => {
                self.set_up_load(&place);
                self.show_subject(Subject::Load, false);
            }
            LoadCommand::Start => self.start_load(false, ctx),
            LoadCommand::StartAgreed => {
                self.dialog = None;
                self.start_load(true, ctx);
            }
            LoadCommand::Stop(id) => self.loads.stop(id),
            LoadCommand::Kill(id) => self.loads.kill(id),
            LoadCommand::Repeat(id) => {
                if self.take_over(id) {
                    self.start_load(false, ctx);
                }
            }
            LoadCommand::Edit(id) => {
                if self.take_over(id) {
                    self.loads.show(None);
                }
            }
            LoadCommand::AskDelete(id) => self.dialog = Some(Dialog::DeleteLoad(id)),
            LoadCommand::Delete(id) => {
                self.dialog = None;
                self.error = self.loads.delete(id).err();
            }
            LoadCommand::Export(id) => {
                self.export_load(id, "json", |report| {
                    serde_json::to_string_pretty(report).map_err(|error| error.to_string())
                });
            }
            LoadCommand::ExportPage(id) => {
                self.export_load(id, "html", |report| Ok(html::page(report)));
            }
            LoadCommand::Compare(id) => {
                self.loads.show(Some(id));
                self.loads.compare();
            }
            LoadCommand::OpenReport => {
                let dialog = rfd::FileDialog::new().add_filter("Load test report", &["json"]);
                if let Some(path) = dialog.pick_file() {
                    self.error = self.loads.open(path).err();
                    self.show_subject(Subject::Load, false);
                }
            }
            LoadCommand::ChooseData => {
                let dialog = rfd::FileDialog::new().add_filter("Data", &["csv", "json"]);
                if let Some(path) = dialog.pick_file()
                    && let Some(form) = &mut self.loads.form
                {
                    form.data = Some(path);
                }
            }
            LoadCommand::OpenSettings => {
                let dialog = rfd::FileDialog::new().add_filter("Load test", &["yaml", "yml"]);
                if let Some(path) = dialog.pick_file() {
                    let opened = config::open(&path).and_then(|settings| self.fill(&settings));
                    self.error = opened.err();
                }
            }
            LoadCommand::SaveSettings => self.save_load_settings(),
            LoadCommand::CopyCommand => self.copy_load_command(ctx),
            LoadCommand::StopAllAndQuit => {
                self.dialog = None;
                self.loads.stop_all();
                self.go_on(Next::Quit, ctx);
            }
        }
    }

    pub(super) fn receive_loads(&mut self) {
        let looking = self.tab().is_some_and(|tab| tab.subject == Subject::Load);
        for message in self.loads.receive() {
            if !looking {
                self.toast(message);
            }
        }
    }

    /// Have a form to show, for the collection in use.
    pub(super) fn prepare_load(&mut self) {
        if self.loads.form.is_none()
            && let Some(id) = self.current().map(|open| open.id)
        {
            self.set_up_load(&Place::root(id));
        }
    }

    fn set_up_load(&mut self, place: &Place) {
        let Some(open) = self.collection(place.collection) else {
            return;
        };
        let choices = choices(open.content());
        let chosen = choices.into_iter().find(|choice| choice.path == place.path);
        let folders = chosen.map(|choice| choice.name).into_iter().collect();
        // Everything but what to test stays as it was.
        let form = match self.loads.form.take() {
            Some(mut form) if form.collection == place.collection => {
                form.folders = folders;
                form
            }
            _ => Form::new(place.collection, folders, self.settings.timeout),
        };
        self.loads.form = Some(form);
        self.loads.show(None);
    }

    pub(super) fn start_load(&mut self, agreed: bool, ctx: &egui::Context) {
        self.error = self.try_start_load(agreed, ctx).err();
    }

    fn try_start_load(&mut self, agreed: bool, ctx: &egui::Context) -> Result<(), String> {
        let mut form = self.loads.form.clone().ok_or("There is nothing to test.")?;
        let open = self.collection(form.collection);
        let open = open.ok_or("The collection is not open any more.")?;
        let checked = form.check()?;
        let targets = form.targets(open.content(), &self.variables_with(Some(open)))?;
        let mut hosts = targets.hosts;
        if targets.unknown {
            hosts.insert(UNKNOWN.into());
        }
        let new = self.loads.new_hosts(&hosts);
        if !new.is_empty() && !agreed {
            self.dialog = Some(Dialog::StartLoad(Intent {
                unknown: new.iter().any(|host| host == UNKNOWN),
                hosts: new.into_iter().filter(|host| host != UNKNOWN).collect(),
                users: checked.shape.users.users(),
                rate: checked.shape.highest_rate(),
                time: checked.shape.users.duration(),
            }));
            return Ok(());
        }
        self.loads.agree(new);
        let job = self.load_job(&form).ok_or("The collection is not open.")?;
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint();
        self.loads.start(job, form, checked.grace, wake)
    }

    /// Everything the test needs to know, with the values that scripts have
    /// set in the app so far.
    fn load_job(&self, form: &Form) -> Option<Job> {
        let open = self.collection(form.collection)?;
        let mut collection = open.content().clone();
        keep_in_collection(&mut collection.variable, &changes(&open.session));
        let environment = |id: u64| {
            let open = self.environment(id)?;
            let mut content: Environment = open.file.document.content.clone();
            keep_in_environment(&mut content.values, &changes(&open.session));
            Some(content)
        };
        let mut settings = self.load_sources(form);
        settings.extend(config::expanded(&form.settings()).ok()?);
        let file = open.file.path.as_deref();
        Some(Job {
            settings,
            environment: self.environment.and_then(environment),
            globals: environment(GLOBALS),
            preferences: Some(self.settings.clone()),
            working_dir: Some(absolute(&crate::run::working_dir(file))),
            cookies: self.cookies.separate(),
            tokens: self.tokens.clone(),
            collection,
        })
    }

    /// The files a test starts from, by their names in the settings.
    fn load_sources(&self, form: &Form) -> Settings {
        let mut sources = Settings::new();
        let mut set = |name: &str, path: Option<PathBuf>| {
            if let Some(path) = path {
                let path = absolute(&path).to_string_lossy().into_owned();
                sources.insert(name.into(), path.into());
            }
        };
        let open = self.collection(form.collection);
        let path = open.and_then(|open| open.file.path.clone());
        if open.is_some_and(|open| names_files(open.content())) {
            set(
                "working-dir",
                path.as_deref()
                    .map(|path| crate::run::working_dir(Some(path))),
            );
        }
        set("collection", path);
        let file = |id: u64| self.environment(id)?.file.path.clone();
        set("environment", self.environment.and_then(file));
        set("globals", file(GLOBALS));
        sources
    }

    /// Fill in the form with settings from a file or a report.
    fn fill(&mut self, settings: &Settings) -> Result<(), String> {
        let path = |name: &str| settings.get(name)?.as_str().map(PathBuf::from);
        if let Some(path) = path("collection")
            && self.collection_of(&path).is_none()
            && !self.open(path)
        {
            return Err(self.error.take().unwrap_or_default());
        }
        let known = path("collection").and_then(|path| self.collection_of(&path));
        let collection = known.or_else(|| self.current().map(|open| open.id));
        let collection = collection.ok_or("Open the collection to test first.")?;
        if let Some(path) = path("environment") {
            self.open_environment(path);
        }
        if let Some(path) = path("globals")
            && self.environments[0].file.path.as_ref() != Some(&path)
        {
            self.open_environment(path);
        }
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        let mut form = Form::new(collection, Vec::new(), self.settings.timeout);
        form.fill(settings)?;
        self.loads.form = Some(form);
        self.loads.show(None);
        Ok(())
    }

    /// Set up what an earlier test did. Returns whether that is possible.
    fn take_over(&mut self, id: u64) -> bool {
        self.error = None;
        let Some(session) = self.loads.session(id) else {
            return false;
        };
        let form = session.form.clone();
        let form = form.filter(|form| self.collection(form.collection).is_some());
        if let Some(form) = form {
            self.loads.form = Some(form);
            return true;
        }
        let shown = self.loads.shown;
        let outcome = self.fill_from_report(id);
        self.loads.show(shown);
        self.error = outcome.err();
        self.error.is_none()
    }

    fn fill_from_report(&mut self, id: u64) -> Result<(), String> {
        let Some(session) = self.loads.session(id) else {
            return Ok(());
        };
        let mut settings = session.report.settings.clone();
        let name = session.report.name.clone();
        if !settings.contains_key("collection") {
            let mut open = self.collections.iter();
            let open = open.find(|open| open.content().name() == name);
            let id = open.map(|open| open.id);
            let id =
                id.ok_or_else(|| format!("Open the collection \u{201c}{name}\u{201d} first."))?;
            self.recent = Some(id);
            self.loads.form = Some(Form::new(id, Vec::new(), 0));
        }
        let hidden = config::take_hidden(&mut settings);
        self.fill(&settings)?;
        if hidden.is_empty() {
            return Ok(());
        }
        let names = hidden.join(", ");
        Err(format!(
            "Reports do not keep secrets, so these settings are missing: {names}"
        ))
    }

    fn export_load(
        &mut self,
        id: u64,
        kind: &str,
        write: impl FnOnce(&Report) -> Result<String, String>,
    ) {
        let Some(session) = self.loads.session(id) else {
            return;
        };
        let name = format!("{} load test.{kind}", file_name(session));
        let text = write(&session.report);
        if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
            let saved = text.and_then(|text| {
                restman_store::save_text(&path, &text).map_err(|error| error.to_string())
            });
            self.error = saved.err();
        }
    }

    fn save_load_settings(&mut self) {
        let Some(form) = self.loads.form.clone() else {
            return;
        };
        let dialog = rfd::FileDialog::new().add_filter("Load test", &["yaml", "yml"]);
        if let Some(path) = dialog.set_file_name("load.yaml").save_file() {
            let (sources, notes) = (self.load_sources(&form), self.load_notes(&form));
            self.error = form.save(&path, sources, &notes).err();
        }
    }

    /// What is different in the app from the files it has open, so that the
    /// command line would test something else.
    pub(crate) fn load_notes(&self, form: &Form) -> Vec<String> {
        let mut notes = Vec::new();
        let mut names = Vec::new();
        let mut look =
            |kind: &str, name: &str, saved: bool, dirty: bool, session: &SessionValues| {
                if !saved {
                    notes.push(format!(
                        "Save the {kind} \"{name}\" to a file and add its name here."
                    ));
                } else if dirty {
                    notes.push(format!(
                        "The {kind} \"{name}\" has changes that are not saved."
                    ));
                }
                names.extend(session.keys().cloned());
            };
        if let Some(open) = self.collection(form.collection) {
            let (file, name) = (&open.file, open.content().name());
            look(
                "collection",
                name,
                file.path.is_some(),
                file.dirty,
                &open.session,
            );
        }
        let globals = self.environment(GLOBALS);
        let globals = globals.filter(|open| !open.file.document.content.values.is_empty());
        let environment = self.environment.and_then(|id| self.environment(id));
        for open in environment.into_iter().chain(globals) {
            let (file, name) = (&open.file, super::environment_name(open));
            look(
                "environment",
                &name,
                file.path.is_some(),
                file.dirty,
                &open.session,
            );
        }
        if !names.is_empty() {
            notes.push(format!(
                "Scripts have set these variables in the app, but not in the files: {}",
                names.join(", ")
            ));
        }
        notes
    }

    fn copy_load_command(&mut self, ctx: &egui::Context) {
        let Some(form) = &self.loads.form else { return };
        let sources = self.load_sources(form);
        if !sources.contains_key("collection") {
            self.error = Some("Save the collection first: the command reads its file.".into());
            return;
        }
        let settings = sources.into_iter().chain(form.settings()).collect();
        match config::command_line(&settings) {
            Ok(command) => {
                ctx.copy_text(command);
                let notes = self.load_notes(form);
                self.toast("Command copied".into());
                if !notes.is_empty() {
                    self.error = Some(format!("The command was copied. {}", notes.join(" ")));
                }
            }
            Err(error) => self.error = Some(error),
        }
    }
}

/// The values that scripts have set, as changes to a file's own.
fn changes(session: &SessionValues) -> Changes {
    let values = session.iter();
    values
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Whether requests send files, whose place then matters.
fn names_files(collection: &Collection) -> bool {
    fn any(items: &[Item]) -> bool {
        items.iter().any(|item| match item {
            Item::Folder(folder) => any(&folder.item),
            Item::Request(request) => match &request.request {
                RequestSpec::Full(full) => full.body.as_ref().is_some_and(|body| {
                    body.file.is_some() || body.formdata.iter().any(|field| field.src.is_some())
                }),
                RequestSpec::Url(_) => false,
            },
        })
    }
    any(&collection.item)
}

fn file_name(session: &Session) -> String {
    session.report.name.replace(['/', '\\', ':'], "-")
}
