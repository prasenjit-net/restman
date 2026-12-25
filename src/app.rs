use crate::{
    files::{OpenFile, Stored},
    model::{
        ItemPath, insert_item, item_at, item_at_mut, move_item, path_after_insert, path_after_move,
        path_after_remove, remove_item,
    },
    sender::{self, Changes, Exchange, Job, Pending},
    ui,
};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use restman_collection::{
    Body, Collection, Environment, EnvironmentValue, FileBody, FileSource, Folder, Item, Request,
    RequestItem, RequestSpec, Variable,
};
use restman_engine::{CookieJar, RunOptions, Scope, Variables};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

/// Variables set by scripts. They apply until the app closes and only reach a
/// file when the user says so, since they are often access tokens.
pub(crate) type SessionValues = BTreeMap<String, Option<serde_json::Value>>;

pub(crate) struct OpenCollection {
    pub(crate) file: OpenFile<Collection>,
    pub(crate) session: SessionValues,
    pub(crate) open_folders: HashSet<ItemPath>,
}

pub(crate) struct OpenEnvironment {
    pub(crate) id: u64,
    pub(crate) file: OpenFile<Environment>,
    pub(crate) session: SessionValues,
}

/// The globals are kept as an environment that is always there.
pub(crate) const GLOBALS: u64 = 0;

/// What a tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Subject {
    /// A request, a folder, or (as the empty path) the collection.
    Item(ItemPath),
    Environment(u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Params,
    Variables,
    Auth,
    Headers,
    Body,
    PreRequest,
    Tests,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReplySection {
    #[default]
    Body,
    Headers,
    Cookies,
    Tests,
    Console,
    Details,
}

pub(crate) struct Tab {
    pub(crate) id: u64,
    pub(crate) subject: Subject,
    /// Replaced by the next request opened, unless used first.
    pub(crate) preview: bool,
    pub(crate) section: Section,
    pub(crate) reply_section: ReplySection,
    pub(crate) raw_reply: bool,
    pub(crate) reply: Option<Exchange>,
    pub(crate) pending: Option<Pending>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileId {
    Collection,
    Environment(u64),
}

/// What to go on with once unsaved changes are dealt with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Quit,
    Open(PathBuf),
    NewCollection,
}

pub(crate) enum Dialog {
    Rename { path: ItemPath, name: String },
    Delete(ItemPath),
    Unsaved(Next),
    ChangedOnDisk(FileId),
}

pub(crate) struct RestmanApp {
    pub(crate) collection: Option<OpenCollection>,
    pub(crate) environments: Vec<OpenEnvironment>,
    /// The environment in use.
    pub(crate) environment: Option<u64>,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) error: Option<String>,
    pub(crate) cookies: CookieJar,
    next_id: u64,
    quitting: bool,
}

/// What a component asks the app to do.
pub(crate) enum Command {
    ChooseCollection,
    NewCollection,
    ChooseEnvironment,
    NewEnvironment,
    UseEnvironment(Option<u64>),
    ToggleFolder(ItemPath),
    /// Open a tab, or go to it; a preview gives way to the next one.
    Show {
        subject: Subject,
        preview: bool,
    },
    Activate(usize),
    CloseTab(usize),
    Add {
        parent: ItemPath,
        folder: bool,
    },
    AskRename(ItemPath),
    Rename(ItemPath, String),
    Duplicate(ItemPath),
    AskDelete(ItemPath),
    Delete(ItemPath),
    Move {
        from: ItemPath,
        to: ItemPath,
    },
    Send,
    Cancel,
    Save,
    SaveAs,
    /// Save although the file has changed on disk.
    Overwrite(FileId),
    Reload(FileId),
    SaveAll(Next),
    Discard(Next),
    CloseDialog,
    DismissError,
    /// Pick a file to send: the body, or the form field with this index.
    ChooseBodyFile {
        path: ItemPath,
        field: Option<usize>,
    },
    SaveReply,
    Quit,
}

impl Default for RestmanApp {
    fn default() -> Self {
        let mut globals = Environment {
            name: Some("Globals".into()),
            ..Environment::default()
        };
        globals
            .extra
            .insert("_postman_variable_scope".into(), "globals".into());
        Self {
            collection: None,
            environments: vec![OpenEnvironment {
                id: GLOBALS,
                file: OpenFile::new(globals),
                session: SessionValues::new(),
            }],
            environment: None,
            tabs: Vec::new(),
            active: 0,
            dialog: None,
            error: None,
            cookies: CookieJar::default(),
            next_id: GLOBALS + 1,
            quitting: false,
        }
    }
}

impl OpenCollection {
    pub(crate) fn content(&self) -> &Collection {
        &self.file.document.content
    }

    fn content_mut(&mut self) -> &mut Collection {
        self.file.dirty = true;
        &mut self.file.document.content
    }
}

/// A file's variables with the session's values on top.
pub(crate) fn overlaid(mut scope: Scope, session: &SessionValues) -> Scope {
    for (key, value) in session {
        match value {
            Some(value) => scope.insert(key.clone(), value.clone()),
            None => scope.remove(key),
        };
    }
    scope
}

impl RestmanApp {
    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// A file that cannot be opened leaves the current collection in place.
    pub(crate) fn open(&mut self, path: PathBuf) {
        match OpenFile::open(path) {
            Ok(file) => self.show_collection(file),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn show_collection(&mut self, file: OpenFile<Collection>) {
        self.collection = Some(OpenCollection {
            file,
            session: SessionValues::new(),
            open_folders: HashSet::new(),
        });
        self.keep_tabs(|subject| matches!(subject, Subject::Environment(_)));
        self.error = None;
    }

    pub(crate) fn open_environment(&mut self, path: PathBuf) {
        let file = match OpenFile::<Environment>::open(path) {
            Ok(file) => file,
            Err(error) => return self.error = Some(error.to_string()),
        };
        self.error = None;
        if file.document.content.is_globals() {
            if self.environments[0].file.dirty {
                self.error = Some("Save the current globals before opening others.".into());
                return;
            }
            self.environments[0].file = file;
            self.environments[0].session.clear();
            return;
        }
        // Opening a file again only selects it.
        let known = self
            .environments
            .iter()
            .find(|open| open.file.path.is_some() && open.file.path == file.path)
            .map(|open| open.id);
        self.environment = known.or_else(|| Some(self.add_environment(file)));
    }

    fn add_environment(&mut self, file: OpenFile<Environment>) -> u64 {
        let id = self.new_id();
        self.environments.push(OpenEnvironment {
            id,
            file,
            session: SessionValues::new(),
        });
        id
    }

    pub(crate) fn environment(&self, id: u64) -> Option<&OpenEnvironment> {
        self.environments.iter().find(|open| open.id == id)
    }

    fn environment_mut(&mut self, id: u64) -> Option<&mut OpenEnvironment> {
        self.environments.iter_mut().find(|open| open.id == id)
    }

    /// The variables a request would see now.
    pub(crate) fn variables(&self) -> Variables {
        let scope = |id: Option<u64>| {
            let open = self.environment(id?)?;
            let scope = Variables::environment_scope(&open.file.document.content);
            Some(overlaid(scope, &open.session))
        };
        Variables {
            environment: scope(self.environment).unwrap_or_default(),
            environment_name: self
                .environment
                .and_then(|id| self.environment(id)?.file.document.content.name.clone()),
            globals: scope(Some(GLOBALS)).unwrap_or_default(),
            collection: self.collection.as_ref().map_or_else(Scope::new, |open| {
                let scope = Variables::collection_scope(&open.content().variable);
                overlaid(scope, &open.session)
            }),
            ..Variables::default()
        }
    }

    pub(crate) fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    /// Path of the request in the active tab.
    fn active_request(&self) -> Option<&ItemPath> {
        match &self.tab()?.subject {
            Subject::Item(path) => {
                let item = item_at(&self.collection.as_ref()?.content().item, path)?;
                matches!(item, Item::Request(_)).then_some(path)
            }
            Subject::Environment(_) => None,
        }
    }

    fn show_subject(&mut self, subject: Subject, preview: bool) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.subject == subject) {
            self.active = index;
            self.tabs[index].preview &= preview;
            return;
        }
        let section = match (&subject, &self.collection) {
            (Subject::Item(path), Some(open)) if !path.is_empty() => {
                match item_at(&open.content().item, path) {
                    Some(Item::Folder(_)) => Section::Auth,
                    _ => Section::Params,
                }
            }
            _ => Section::Variables,
        };
        let tab = Tab {
            id: self.new_id(),
            subject,
            preview,
            section,
            reply_section: ReplySection::default(),
            raw_reply: false,
            reply: None,
            pending: None,
        };
        match self.tabs.iter().position(|tab| tab.preview) {
            Some(index) => {
                self.tabs[index] = tab;
                self.active = index;
            }
            None => {
                self.tabs.push(tab);
                self.active = self.tabs.len() - 1;
            }
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if self.active > index || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
    }

    fn keep_tabs(&mut self, keep: impl Fn(&Subject) -> bool) {
        for index in (0..self.tabs.len()).rev() {
            if !keep(&self.tabs[index].subject) {
                self.close_tab(index);
            }
        }
    }

    /// Follow a change to the tree; None means the item is gone.
    fn remap(&mut self, new_path: impl Fn(&[usize]) -> Option<ItemPath>) {
        for index in (0..self.tabs.len()).rev() {
            let Subject::Item(path) = &mut self.tabs[index].subject else {
                continue;
            };
            // The collection itself never moves.
            if path.is_empty() {
                continue;
            }
            match new_path(path) {
                Some(moved) => *path = moved,
                None => self.close_tab(index),
            }
        }
        if let Some(open) = &mut self.collection {
            open.open_folders = open
                .open_folders
                .iter()
                .filter_map(|path| new_path(path))
                .collect();
        }
    }

    /// Insert an item and open it.
    fn insert(&mut self, at: ItemPath, item: Item) {
        let Some(open) = &mut self.collection else {
            return;
        };
        if !insert_item(&mut open.content_mut().item, &at, item) {
            return;
        }
        for depth in 1..at.len() {
            open.open_folders.insert(at[..depth].to_vec());
        }
        self.remap(|path| Some(path_after_insert(path, &at)));
        self.show_subject(Subject::Item(at), false);
    }

    pub(crate) fn dirty_files(&self) -> Vec<(FileId, String)> {
        let collection = self.collection.as_ref().filter(|open| open.file.dirty);
        let mut files: Vec<_> = collection
            .map(|open| (FileId::Collection, open.content().name().to_owned()))
            .into_iter()
            .collect();
        for open in self.environments.iter().filter(|open| open.file.dirty) {
            files.push((FileId::Environment(open.id), environment_name(open)));
        }
        files
    }

    /// Do it now, or ask about unsaved changes first.
    fn go_on(&mut self, next: Next, ctx: &egui::Context) {
        let at_risk = match next {
            Next::Quit => !self.dirty_files().is_empty(),
            Next::Open(_) | Next::NewCollection => {
                self.collection.as_ref().is_some_and(|open| open.file.dirty)
            }
        };
        if at_risk {
            self.dialog = Some(Dialog::Unsaved(next));
        } else {
            self.finish(next, ctx);
        }
    }

    fn finish(&mut self, next: Next, ctx: &egui::Context) {
        self.dialog = None;
        match next {
            Next::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Next::Open(path) => self.open(path),
            Next::NewCollection => {
                self.show_collection(OpenFile::new(Collection::new("New collection")));
                self.show_subject(Subject::Item(ItemPath::new()), false);
            }
        }
    }

    /// Returns whether the file is saved now; if not, the user has been told.
    fn save(&mut self, id: FileId, ask_path: bool, overwrite: bool) -> bool {
        let result = match id {
            FileId::Collection => match &mut self.collection {
                Some(open) => {
                    let name = format!("{}.postman_collection.json", open.content().name());
                    save_file(&mut open.file, &name, ask_path, overwrite)
                }
                None => return true,
            },
            FileId::Environment(id) => match self.environment_mut(id) {
                Some(open) => {
                    let name = format!("{}.postman_environment.json", environment_name(open));
                    save_file(&mut open.file, &name, ask_path, overwrite)
                }
                None => return true,
            },
        };
        match result {
            Saved::Yes => {
                self.error = None;
                true
            }
            Saved::Cancelled => false,
            Saved::ChangedOnDisk => {
                self.dialog = Some(Dialog::ChangedOnDisk(id));
                false
            }
            Saved::Failed(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    fn reload(&mut self, id: FileId) {
        match id {
            FileId::Collection => {
                let path = self
                    .collection
                    .as_ref()
                    .and_then(|open| open.file.path.clone());
                if let Some(path) = path {
                    self.open(path);
                }
            }
            FileId::Environment(id) => {
                let Some(open) = self.environment_mut(id) else {
                    return;
                };
                let Some(path) = open.file.path.clone() else {
                    return;
                };
                match OpenFile::open(path) {
                    Ok(file) => open.file = file,
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
        }
    }

    /// The file the active tab belongs to.
    pub(crate) fn active_file(&self) -> Option<FileId> {
        match self.tab().map(|tab| &tab.subject) {
            Some(Subject::Environment(id)) => Some(FileId::Environment(*id)),
            _ => self.collection.as_ref().map(|_| FileId::Collection),
        }
    }

    fn send(&mut self, ctx: &egui::Context) {
        let (Some(path), Some(open)) = (self.active_request().cloned(), &self.collection) else {
            return;
        };
        // Files named in request bodies are looked up next to the collection.
        let directory = open.file.path.as_deref().and_then(Path::parent);
        let working_dir = match directory {
            Some(directory) if !directory.as_os_str().is_empty() => directory.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let job = Job {
            collection: open.content().clone(),
            path,
            variables: self.variables(),
            options: RunOptions {
                working_dir,
                ..RunOptions::default()
            },
            cookies: self.cookies.clone(),
        };
        let ctx = ctx.clone();
        let pending = sender::start(job, self.environment, move || ctx.request_repaint());
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.pending = Some(pending);
            tab.preview = false;
        }
    }

    /// Pick up finished requests, whichever tab they belong to.
    fn receive(&mut self) {
        for index in 0..self.tabs.len() {
            let tab = &mut self.tabs[index];
            let Some(pending) = &tab.pending else {
                continue;
            };
            let Some(exchange) = pending.poll() else {
                continue;
            };
            let environment = pending.environment;
            tab.pending = None;
            let environment = environment.and_then(|id| self.environment_mut(id));
            if let Some(open) = environment {
                remember(&mut open.session, &exchange.environment_changes);
            }
            remember(&mut self.environments[0].session, &exchange.global_changes);
            if let Some(open) = &mut self.collection {
                remember(&mut open.session, &exchange.collection_changes);
            }
            self.tabs[index].reply = Some(exchange);
        }
    }

    pub(crate) fn apply(&mut self, command: Command, ctx: &egui::Context) {
        match command {
            Command::ChooseCollection => {
                if let Some(path) = json_dialog("Postman collection").pick_file() {
                    self.go_on(Next::Open(path), ctx);
                }
            }
            Command::NewCollection => self.go_on(Next::NewCollection, ctx),
            Command::ChooseEnvironment => {
                if let Some(path) = json_dialog("Postman environment").pick_file() {
                    self.open_environment(path);
                }
            }
            Command::NewEnvironment => {
                let mut file = OpenFile::new(Environment {
                    name: Some("New environment".into()),
                    ..Environment::default()
                });
                file.dirty = true;
                let id = self.add_environment(file);
                self.environment = Some(id);
                self.show_subject(Subject::Environment(id), false);
            }
            Command::UseEnvironment(id) => self.environment = id,
            Command::ToggleFolder(path) => {
                if let Some(open) = &mut self.collection
                    && !open.open_folders.remove(&path)
                {
                    open.open_folders.insert(path);
                }
            }
            Command::Show { subject, preview } => self.show_subject(subject, preview),
            Command::Activate(index) => self.active = index,
            Command::CloseTab(index) => self.close_tab(index),
            Command::Add { parent, folder } => {
                let Some(open) = &self.collection else {
                    return;
                };
                let count = match item_at(&open.content().item, &parent) {
                    Some(Item::Folder(folder)) => folder.item.len(),
                    _ => open.content().item.len(),
                };
                let item = if folder {
                    Item::Folder(Box::new(Folder {
                        name: Some("New folder".into()),
                        ..Folder::default()
                    }))
                } else {
                    new_request()
                };
                self.insert([parent, vec![count]].concat(), item);
            }
            Command::AskRename(path) => {
                if let Some(name) = self.item_name(&path) {
                    self.dialog = Some(Dialog::Rename { path, name });
                }
            }
            Command::Rename(path, name) => {
                self.dialog = None;
                if let Some(open) = &mut self.collection {
                    let content = open.content_mut();
                    match item_at_mut(&mut content.item, &path) {
                        Some(Item::Folder(folder)) => folder.name = Some(name),
                        Some(Item::Request(request)) => request.name = Some(name),
                        None => content.info.name = Some(name),
                    }
                }
            }
            Command::Duplicate(path) => {
                let copy = self
                    .collection
                    .as_ref()
                    .and_then(|open| item_at(&open.content().item, &path))
                    .cloned();
                if let Some(mut copy) = copy {
                    forget_ids(&mut copy);
                    let name = Some(format!("{} copy", copy.name()));
                    match &mut copy {
                        Item::Folder(folder) => folder.name = name,
                        Item::Request(request) => request.name = name,
                    }
                    let mut at = path;
                    if let Some(index) = at.last_mut() {
                        *index += 1;
                    }
                    self.insert(at, copy);
                }
            }
            Command::AskDelete(path) => self.dialog = Some(Dialog::Delete(path)),
            Command::Delete(path) => {
                self.dialog = None;
                if let Some(open) = &mut self.collection
                    && remove_item(&mut open.content_mut().item, &path).is_some()
                {
                    self.remap(|other| path_after_remove(other, &path));
                }
            }
            Command::Move { from, to } => {
                if let Some(open) = &mut self.collection
                    && let Some(target) =
                        move_item(&mut open.file.document.content.item, &from, &to)
                {
                    open.file.dirty = true;
                    self.remap(|path| Some(path_after_move(path, &from, &target)));
                }
            }
            Command::Send => self.send(ctx),
            Command::Cancel => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.pending = None;
                }
            }
            Command::Save | Command::SaveAs => {
                if let Some(id) = self.active_file() {
                    self.save(id, matches!(command, Command::SaveAs), false);
                }
            }
            Command::Overwrite(id) => {
                self.dialog = None;
                self.save(id, false, true);
            }
            Command::Reload(id) => {
                self.dialog = None;
                self.reload(id);
            }
            Command::SaveAll(next) => {
                self.dialog = None;
                let mut files = self.dirty_files();
                if next != Next::Quit {
                    files.retain(|(id, _)| *id == FileId::Collection);
                }
                if files.iter().all(|(id, _)| self.save(*id, false, false)) {
                    self.finish(next, ctx);
                }
            }
            Command::Discard(next) => self.finish(next, ctx),
            Command::CloseDialog => self.dialog = None,
            Command::DismissError => self.error = None,
            Command::ChooseBodyFile { path, field } => {
                if let Some(file) = rfd::FileDialog::new().pick_file() {
                    self.set_body_file(&path, field, file.display().to_string());
                }
            }
            Command::SaveReply => self.save_reply(),
            Command::Quit => self.go_on(Next::Quit, ctx),
        }
    }

    fn item_name(&self, path: &[usize]) -> Option<String> {
        let content = self.collection.as_ref()?.content();
        if path.is_empty() {
            return Some(content.name().to_owned());
        }
        Some(item_at(&content.item, path)?.name().to_owned())
    }

    fn set_body_file(&mut self, path: &[usize], field: Option<usize>, file: String) {
        let Some(open) = &mut self.collection else {
            return;
        };
        let Some(Item::Request(item)) = item_at_mut(&mut open.content_mut().item, path) else {
            return;
        };
        let body = item
            .request
            .full_mut()
            .body
            .get_or_insert_with(Body::default);
        match field {
            None => {
                body.file = Some(match body.file.take() {
                    Some(FileBody::Detailed { extra, .. }) => FileBody::Detailed {
                        src: Some(file),
                        content: None,
                        extra,
                    },
                    _ => FileBody::Detailed {
                        src: Some(file),
                        content: None,
                        extra: Default::default(),
                    },
                });
            }
            Some(index) => {
                if let Some(field) = body.formdata.get_mut(index) {
                    field.src = Some(FileSource::One(file));
                }
            }
        }
    }

    fn save_reply(&mut self) {
        let response = self
            .tab()
            .and_then(|tab| tab.reply.as_ref()?.response.as_ref());
        let Some(response) = response else { return };
        let name = response
            .url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|name| !name.is_empty())
            .unwrap_or("response");
        if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file()
            && let Err(error) = std::fs::write(&path, &response.body)
        {
            self.error = Some(format!("cannot save {}: {error}", path.display()));
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        self.receive();
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
            // Close again once unsaved changes are dealt with.
            if !self.dirty_files().is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::Unsaved(Next::Quit));
            }
        }
        let mut commands = Vec::new();
        if self.dialog.is_none() {
            commands.extend(self.shortcut(ui));
        }
        ui::workbench(self, ui, &mut commands);
        if !commands.is_empty() {
            for command in commands {
                self.apply(command, &ctx);
            }
            ctx.request_repaint();
        }
    }

    fn shortcut(&self, ui: &mut egui::Ui) -> Option<Command> {
        let command = Modifiers::COMMAND;
        // Longer combinations first: the shorter one would match them too.
        for (modifiers, key) in [
            (command | Modifiers::SHIFT, Key::S),
            (command, Key::S),
            (command, Key::O),
            (command, Key::N),
            (command, Key::W),
            (command, Key::Enter),
            #[cfg(target_os = "macos")]
            (command, Key::Q),
        ] {
            let shortcut = KeyboardShortcut::new(modifiers, key);
            if !ui.input_mut(|input| input.consume_shortcut(&shortcut)) {
                continue;
            }
            return match key {
                Key::S if modifiers.shift => Some(Command::SaveAs),
                Key::S => Some(Command::Save),
                Key::O => Some(Command::ChooseCollection),
                Key::N => Some(Command::Add {
                    parent: ItemPath::new(),
                    folder: false,
                }),
                Key::W => Some(Command::CloseTab(self.active)),
                Key::Enter => Some(Command::Send),
                _ => Some(Command::Quit),
            };
        }
        None
    }
}

impl eframe::App for RestmanApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

pub(crate) fn environment_name(open: &OpenEnvironment) -> String {
    let name = open.file.document.content.name.clone();
    name.unwrap_or_else(|| "Untitled environment".into())
}

fn new_request() -> Item {
    Item::Request(Box::new(RequestItem {
        name: Some("New request".into()),
        request: RequestSpec::Full(Box::new(Request {
            method: Some("GET".into()),
            ..Request::default()
        })),
        ..RequestItem::default()
    }))
}

/// A copy must not share the ids of the original.
fn forget_ids(item: &mut Item) {
    match item {
        Item::Folder(folder) => {
            folder.id = None;
            folder.extra.shift_remove("_postman_id");
            folder.item.iter_mut().for_each(forget_ids);
        }
        Item::Request(request) => {
            request.id = None;
            request.extra.shift_remove("_postman_id");
        }
    }
}

fn remember(session: &mut SessionValues, changes: &Changes) {
    session.extend(changes.iter().cloned());
}

/// Put session values into a file's own variables.
pub(crate) fn keep_in_environment(values: &mut Vec<EnvironmentValue>, changes: &Changes) {
    for (key, value) in changes {
        let existing = values
            .iter_mut()
            .rfind(|entry| entry.is_enabled() && entry.key == *key);
        match (existing, value) {
            (Some(entry), Some(value)) => entry.value = Some(value.clone()),
            (None, Some(value)) => values.push(EnvironmentValue {
                key: key.clone(),
                value: Some(value.clone()),
                enabled: Some(true),
                ..EnvironmentValue::default()
            }),
            (_, None) => values.retain(|entry| !entry.is_enabled() || entry.key != *key),
        }
    }
}

pub(crate) fn keep_in_collection(variables: &mut Vec<Variable>, changes: &Changes) {
    for (key, value) in changes {
        let existing = variables
            .iter_mut()
            .rfind(|entry| !entry.disabled && entry.name() == key);
        match (existing, value) {
            (Some(entry), Some(value)) => entry.value = Some(value.clone()),
            (None, Some(value)) => variables.push(Variable {
                key: Some(key.clone()),
                value: Some(value.clone()),
                ..Variable::default()
            }),
            (_, None) => variables.retain(|entry| entry.disabled || entry.name() != key),
        }
    }
}

enum Saved {
    Yes,
    Cancelled,
    ChangedOnDisk,
    Failed(String),
}

fn save_file<T: Stored>(
    file: &mut OpenFile<T>,
    suggested: &str,
    ask_path: bool,
    overwrite: bool,
) -> Saved {
    let path = match &file.path {
        Some(path) if !ask_path => {
            if !overwrite && file.changed_on_disk() {
                return Saved::ChangedOnDisk;
            }
            path.clone()
        }
        _ => {
            let name = suggested.replace(['/', '\\', ':'], "-");
            let mut dialog = json_dialog("JSON").set_file_name(name);
            if let Some(directory) = file.path.as_deref().and_then(Path::parent) {
                dialog = dialog.set_directory(directory);
            }
            match dialog.save_file() {
                Some(path) => path,
                None => return Saved::Cancelled,
            }
        }
    };
    match file.save_to(path) {
        Ok(()) => Saved::Yes,
        Err(error) => Saved::Failed(error.to_string()),
    }
}

fn json_dialog(kind: &str) -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter(kind, &["json"])
}

#[cfg(test)]
mod tests;
