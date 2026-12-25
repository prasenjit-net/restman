use crate::{
    files::{OpenFile, Stored},
    history::History,
    model::{
        ItemPath, inherited_auth, insert_item, item_at, item_at_mut, move_item, path_after_insert,
        path_after_move, path_after_remove, remove_item,
    },
    run::{News, Runner, State, working_dir},
    sender::{self, Background, Changes, ConsoleLine, Exchange, Job, Pending, Poll},
    settings::{Appearance, Settings, SettingsFile, ThemeChoice},
    ui,
    workspace::{Layout, Storage, Workspace, absolute},
};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use restman_collection::{
    Auth, Body, Collection, Environment, EnvironmentValue, FileBody, FileSource, Folder, Item,
    Request, RequestItem, RequestSpec, Url, Variable,
};
use restman_convert::{Target, import_curl, snippet};
use restman_engine::{
    CookieJar, RunOptions, Scope, Step, Tokens, Variables, outline, request_token, step_for,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Variables set by scripts. They apply until the app closes and only reach a
/// file when the user says so, since they are often access tokens.
pub(crate) type SessionValues = BTreeMap<String, Option<serde_json::Value>>;

pub(crate) struct OpenCollection {
    pub(crate) file: OpenFile<Collection>,
    pub(crate) session: SessionValues,
    pub(crate) open_folders: HashSet<ItemPath>,
    /// The tree shows only the collection itself.
    pub(crate) collapsed: bool,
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
    /// A request that is in no collection.
    Draft(u64),
    Runner,
}

pub(crate) struct Draft {
    pub(crate) id: u64,
    pub(crate) item: RequestItem,
    /// Whether closing it would lose something.
    pub(crate) changed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SidebarView {
    #[default]
    Collections,
    Environments,
    History,
}

pub(crate) struct ConsoleEntry {
    pub(crate) time: String,
    /// The request it belongs to.
    pub(crate) source: String,
    pub(crate) line: ConsoleLine,
}

/// Older entries are dropped.
const CONSOLE_LIMIT: usize = 2000;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BodyMode {
    #[default]
    Pretty,
    Raw,
    Table,
}

/// How a reply is shown.
#[derive(Debug, Default)]
pub(crate) struct ReplyView {
    pub(crate) section: ReplySection,
    pub(crate) mode: BodyMode,
    /// The lines of the body whose object or list is folded away.
    pub(crate) folded: BTreeSet<usize>,
    /// The line under the pointer.
    pub(crate) hovered: Option<usize>,
}

impl ReplyView {
    /// Forget what only applied to the last reply.
    pub(crate) fn reset(&mut self) {
        self.folded.clear();
        self.hovered = None;
    }
}

/// The active request with its variables filled in.
pub(crate) struct Preview {
    item: RequestItem,
    auth: Option<Auth>,
    variables: Variables,
    target: Target,
    pub(crate) url: String,
    /// The request in the target language, or why there is none.
    pub(crate) code: Result<String, String>,
}

/// The command palette.
#[derive(Default)]
pub(crate) struct Finder {
    pub(crate) text: String,
    pub(crate) selected: usize,
}

/// A message that goes away by itself.
pub(crate) struct Toast {
    pub(crate) text: String,
    pub(crate) shown: Instant,
}

impl Toast {
    pub(crate) const DURATION: Duration = Duration::from_millis(2200);
}

pub(crate) struct Tab {
    pub(crate) id: u64,
    pub(crate) subject: Subject,
    /// Replaced by the next request opened, unless used first.
    pub(crate) preview: bool,
    /// Changed since its file was last saved.
    pub(crate) edited: bool,
    pub(crate) section: Section,
    pub(crate) reply_view: ReplyView,
    pub(crate) reply: Option<Exchange>,
    pub(crate) pending: Option<Pending>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileId {
    Collection,
    Environment(u64),
    Draft(u64),
}

/// What to go on with once unsaved changes are dealt with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Quit,
    Open(PathBuf),
    NewCollection,
    /// The tab with this id.
    CloseTab(u64),
}

/// Progress of getting an access token.
pub(crate) enum TokenNews {
    /// The user has to sign in at this address.
    SignIn(String),
    Done(Option<String>),
}

pub(crate) enum Dialog {
    Settings(Box<Settings>),
    Import(String),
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
    pub(crate) tokens: Tokens,
    pub(crate) token_request: Option<Background<TokenNews>>,
    pub(crate) settings: Settings,
    pub(crate) drafts: Vec<Draft>,
    pub(crate) sidebar: SidebarView,
    /// What the tree is searched for.
    pub(crate) filter: String,
    /// The environment whose variables the sidebar lists.
    pub(crate) unfolded: Option<u64>,
    pub(crate) layout: Layout,
    /// The window is too narrow for the sidebar next to the code.
    pub(crate) squeezed: bool,
    pub(crate) finder: Option<Finder>,
    pub(crate) toasts: Vec<Toast>,
    pub(crate) target: Target,
    pub(crate) preview: Option<Preview>,
    pub(crate) history: History,
    pub(crate) console: Vec<ConsoleEntry>,
    pub(crate) runner: Runner,
    pub(crate) runner_view: ReplyView,
    /// None keeps nothing between sessions.
    storage: Option<Storage>,
    remembered: Workspace,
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
    /// Fold the whole tree away, or back.
    FoldCollection,
    /// Open a tab, or go to it; a preview gives way to the next one.
    Show {
        subject: Subject,
        preview: bool,
    },
    Activate(usize),
    /// Put a tab in front of another one.
    MoveTab {
        from: usize,
        to: usize,
    },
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
        subject: Subject,
        field: Option<usize>,
    },
    SaveReply,
    ShowSidebar(SidebarView),
    /// Open a copy of the history entry with this index.
    OpenHistory {
        index: usize,
        preview: bool,
    },
    ClearHistory,
    ToggleSidebar,
    ToggleConsole,
    ToggleCode,
    /// Request and response side by side, or one above the other.
    ToggleAcross,
    /// Sizes of panes have changed.
    KeepLayout,
    SetAppearance(Appearance),
    SwitchTheme,
    OpenFinder,
    CloseFinder,
    CopyCode,
    /// Copy a text, and say what it was.
    Copy(String, String),
    ClearConsole,
    AskImport,
    Import(String),
    AskSettings,
    SaveSettings(Box<Settings>),
    ChooseSettingsFile(SettingsFile),
    /// Get an OAuth 2.0 access token, signing in with a browser if need be.
    RequestToken(Box<Auth>),
    CancelTokenRequest,
    ForgetToken(Box<Auth>),
    /// Set up a run of a folder, or of everything for the empty path.
    SetUpRun(ItemPath),
    StartRun,
    StopRun,
    ChooseRunData,
    ExportRun {
        junit: bool,
    },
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
            tokens: Tokens::default(),
            token_request: None,
            settings: Settings::default(),
            drafts: Vec::new(),
            sidebar: SidebarView::default(),
            filter: String::new(),
            unfolded: None,
            layout: Layout::default(),
            squeezed: false,
            finder: None,
            toasts: Vec::new(),
            target: Target::Curl,
            preview: None,
            history: History::default(),
            console: Vec::new(),
            runner: Runner::default(),
            runner_view: ReplyView::default(),
            storage: None,
            remembered: Workspace::default(),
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

    /// An app that picks up where the last session ended.
    pub(crate) fn restored(storage: Storage, collection: Option<PathBuf>) -> Self {
        let workspace = storage.workspace();
        let mut app = Self {
            history: storage.history(),
            settings: storage.settings(),
            ..Self::default()
        };
        let mut errors = Vec::new();
        for path in workspace.environments.iter().chain(&workspace.globals) {
            app.open_environment(path.clone());
            errors.extend(app.error.take());
        }
        app.layout = workspace.layout;
        app.environment = workspace.environment.as_ref().and_then(|path| {
            let mut open = app.environments.iter();
            let known = open.find(|open| open.file.path.as_ref() == Some(path));
            known.map(|open| open.id)
        });
        if let Some(path) = collection.or(workspace.collection) {
            app.open(path);
            errors.extend(app.error.take());
        }
        if !errors.is_empty() {
            app.error = Some(errors.join("\n"));
        }
        app.storage = Some(storage);
        app.remember_workspace();
        app
    }

    fn remember_workspace(&mut self) {
        let Some(storage) = &self.storage else { return };
        let path = |open: &OpenEnvironment| open.file.path.as_deref().map(absolute);
        let environments = self.environments.iter().filter(|open| open.id != GLOBALS);
        let workspace = Workspace {
            collection: self
                .collection
                .as_ref()
                .and_then(|open| open.file.path.as_deref().map(absolute)),
            environments: environments.filter_map(path).collect(),
            environment: self.environment.and_then(|id| path(self.environment(id)?)),
            globals: path(&self.environments[0]),
            layout: self.layout,
        };
        if workspace != self.remembered {
            if let Err(error) = storage.save_workspace(&workspace) {
                self.error = Some(error);
            }
            self.remembered = workspace;
        }
    }

    fn remember_history(&mut self) {
        if let Some(storage) = &self.storage
            && let Err(error) = storage.save_history(&self.history)
        {
            self.error = Some(error);
        }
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
            collapsed: false,
        });
        self.keep_tabs(|subject| !matches!(subject, Subject::Item(_) | Subject::Runner));
        self.runner = Runner::default();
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
        let environment = scope(self.environment).unwrap_or_default();
        let variables = self
            .collection
            .as_ref()
            .map_or(&[][..], |open| &open.content().variable);
        let collection = self.collection.as_ref().map_or_else(Scope::new, |open| {
            overlaid(Variables::collection_scope(variables), &open.session)
        });
        let secrets = |id: Option<u64>| {
            let open = id.and_then(|id| self.environment(id));
            let values = open.map_or(&[][..], |open| &open.file.document.content.values);
            let secret = values.iter().filter(|value| value.is_secret());
            secret.map(|value| value.key.clone())
        };
        let in_collection = variables.iter().filter(|variable| variable.is_secret());
        // A name is as secret as the value that is used for it.
        let mut secret: BTreeSet<String> = secrets(self.environment).collect();
        secret.extend(
            in_collection
                .map(|variable| variable.name().to_owned())
                .filter(|name| !environment.contains_key(name)),
        );
        secret.extend(
            secrets(Some(GLOBALS))
                .filter(|name| !environment.contains_key(name) && !collection.contains_key(name)),
        );
        Variables {
            secret,
            environment,
            environment_name: self
                .environment
                .and_then(|id| self.environment(id)?.file.document.content.name.clone()),
            globals: scope(Some(GLOBALS)).unwrap_or_default(),
            collection,
            ..Variables::default()
        }
    }

    pub(crate) fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    /// The request a tab shows, if it shows one.
    pub(crate) fn request(&self, subject: &Subject) -> Option<&RequestItem> {
        match subject {
            Subject::Item(path) => {
                match item_at(&self.collection.as_ref()?.content().item, path)? {
                    Item::Request(item) => Some(item),
                    Item::Folder(_) => None,
                }
            }
            Subject::Draft(id) => {
                let draft = self.drafts.iter().find(|draft| draft.id == *id)?;
                Some(&draft.item)
            }
            Subject::Environment(_) | Subject::Runner => None,
        }
    }

    /// The collection with the active request in it, and where. A draft is put
    /// at the end, so that it inherits the collection's settings.
    fn in_context(&self) -> Option<(Collection, ItemPath)> {
        let subject = &self.tab()?.subject;
        let item = self.request(subject)?;
        let open = self.collection.as_ref();
        let mut collection =
            open.map_or_else(|| Collection::new("Drafts"), |open| open.content().clone());
        let path = match subject {
            Subject::Item(path) => path.clone(),
            _ => {
                let item = Item::Request(Box::new(item.clone()));
                collection.item.push(item);
                vec![collection.item.len() - 1]
            }
        };
        Some((collection, path))
    }

    fn working_dir(&self) -> PathBuf {
        working_dir(
            self.collection
                .as_ref()
                .and_then(|open| open.file.path.as_deref()),
        )
    }

    fn open_draft(&mut self, item: RequestItem, changed: bool, preview: bool) {
        let id = self.new_id();
        self.drafts.push(Draft { id, item, changed });
        self.show_subject(Subject::Draft(id), preview);
    }

    /// Move a draft into the collection, starting one if none is open.
    fn adopt(&mut self, id: u64) {
        let Some(index) = self.drafts.iter().position(|draft| draft.id == id) else {
            return;
        };
        let item = self.drafts.remove(index).item;
        let open = self.collection.get_or_insert_with(|| OpenCollection {
            file: OpenFile::new(Collection::new("New collection")),
            session: SessionValues::new(),
            open_folders: HashSet::new(),
            collapsed: false,
        });
        let items = &mut open.content_mut().item;
        items.push(Item::Request(Box::new(item)));
        let path = vec![items.len() - 1];
        for tab in &mut self.tabs {
            if tab.subject == Subject::Draft(id) {
                tab.subject = Subject::Item(path.clone());
                tab.preview = false;
            }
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
                    Some(Item::Request(item)) => first_section(item),
                    None => Section::Params,
                }
            }
            (Subject::Draft(_), _) => self
                .request(&subject)
                .map_or(Section::Params, first_section),
            _ => Section::Variables,
        };
        let tab = Tab {
            id: self.new_id(),
            subject,
            preview,
            edited: false,
            section,
            reply_view: ReplyView::default(),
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
            if !self.runner.scope.is_empty() {
                self.runner.scope = new_path(&self.runner.scope).unwrap_or_default();
            }
            let skipped = std::mem::take(&mut self.runner.skipped);
            self.runner.skipped = skipped.iter().filter_map(|path| new_path(path)).collect();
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
        let mut files = Vec::new();
        for draft in self.drafts.iter().filter(|draft| draft.changed) {
            let name = draft.item.name.as_deref().unwrap_or("Untitled request");
            let name = format!("{name} (not in a collection yet)");
            files.push((FileId::Draft(draft.id), name));
        }
        if let Some(open) = self.collection.as_ref().filter(|open| open.file.dirty) {
            files.push((FileId::Collection, open.content().name().to_owned()));
        }
        for open in self.environments.iter().filter(|open| open.file.dirty) {
            files.push((FileId::Environment(open.id), environment_name(open)));
        }
        files
    }

    /// The unsaved changes that going on would lose.
    pub(crate) fn at_risk(&self, next: &Next) -> Vec<(FileId, String)> {
        let mut files = self.dirty_files();
        match next {
            Next::Quit => {}
            Next::Open(_) | Next::NewCollection => {
                files.retain(|(id, _)| *id == FileId::Collection);
            }
            Next::CloseTab(tab) => {
                let tab = self.tabs.iter().find(|open| open.id == *tab);
                let subject = tab.map(|tab| &tab.subject);
                files.retain(|(id, _)| match id {
                    FileId::Draft(id) => subject == Some(&Subject::Draft(*id)),
                    _ => false,
                });
            }
        }
        files
    }

    /// Do it now, or ask about unsaved changes first.
    fn go_on(&mut self, next: Next, ctx: &egui::Context) {
        if self.at_risk(&next).is_empty() {
            self.finish(next, ctx);
        } else {
            self.dialog = Some(Dialog::Unsaved(next));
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
            Next::CloseTab(id) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                    self.close_tab(index);
                }
            }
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
            FileId::Draft(id) => {
                self.adopt(id);
                return true;
            }
        };
        match result {
            Saved::Yes => {
                self.error = None;
                for tab in &mut self.tabs {
                    tab.edited &= match tab.subject {
                        Subject::Environment(other) => id != FileId::Environment(other),
                        _ => id != FileId::Collection,
                    };
                }
                let name = match id {
                    FileId::Environment(id) => self.environment(id).map(environment_name),
                    _ => self
                        .collection
                        .as_ref()
                        .map(|open| open.content().name().to_owned()),
                };
                self.toast(format!(
                    "Saved \u{201c}{}\u{201d}",
                    name.unwrap_or_default()
                ));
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
            FileId::Draft(_) => {}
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

    fn toast(&mut self, text: String) {
        self.toasts.push(Toast {
            text,
            shown: Instant::now(),
        });
    }

    /// The file the active tab belongs to.
    pub(crate) fn active_file(&self) -> Option<FileId> {
        match self.tab().map(|tab| &tab.subject) {
            Some(Subject::Environment(id)) => Some(FileId::Environment(*id)),
            Some(Subject::Draft(id)) => Some(FileId::Draft(*id)),
            _ => self.collection.as_ref().map(|_| FileId::Collection),
        }
    }

    fn send(&mut self, ctx: &egui::Context) {
        let Some((collection, path)) = self.in_context() else {
            return;
        };
        let job = Job {
            collection,
            path,
            variables: self.variables(),
            options: self.run_options(),
        };
        let ctx = ctx.clone();
        let pending = sender::start(job, self.environment, move || ctx.request_repaint());
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.pending = Some(pending);
            tab.preview = false;
        }
    }

    fn run_options(&self) -> RunOptions {
        RunOptions {
            client: self.settings.client(),
            working_dir: self.working_dir(),
            cookies: self.cookies.clone(),
            tokens: self.tokens.clone(),
            ..RunOptions::default()
        }
    }

    fn request_token(&mut self, auth: Auth, ctx: &egui::Context) {
        let (variables, options) = (self.variables(), self.settings.client());
        let (tokens, ctx) = (self.tokens.clone(), ctx.clone());
        self.error = None;
        let wake = move || ctx.request_repaint();
        self.token_request = Some(Background::start(wake, async move |report| {
            let browse = |address| report(TokenNews::SignIn(address));
            let outcome = request_token(&auth, &variables, &options, &tokens, browse).await;
            report(TokenNews::Done(
                outcome.err().map(|error| error.to_string()),
            ));
        }));
    }

    fn receive_token(&mut self, ctx: &egui::Context) {
        while let Some(work) = &self.token_request {
            match work.poll() {
                Poll::Nothing => break,
                Poll::Ready(TokenNews::SignIn(address)) => {
                    ctx.open_url(egui::OpenUrl::new_tab(address));
                }
                Poll::Ready(TokenNews::Done(error)) => {
                    self.error = error;
                    self.token_request = None;
                }
                Poll::Ended => self.token_request = None,
            }
        }
    }

    /// Pick up what background work has finished, whichever tab it belongs to.
    fn receive(&mut self) {
        let mut sent = false;
        for index in 0..self.tabs.len() {
            let tab = &mut self.tabs[index];
            let Some(exchange) = tab.pending.as_ref().and_then(Pending::poll) else {
                continue;
            };
            let Some(pending) = tab.pending.take() else {
                continue;
            };
            self.remember_values(
                pending.environment,
                &exchange.environment_changes,
                &exchange.collection_changes,
                &exchange.global_changes,
            );
            let name = pending.item.name.clone().unwrap_or_default();
            self.log(&name, &exchange);
            self.history.add(pending.item, &exchange);
            self.tabs[index].reply = Some(exchange);
            self.tabs[index].reply_view.reset();
            sent = true;
        }
        if sent {
            self.remember_history();
        }
        for news in self.runner.receive() {
            match news {
                News::Execution(index) => {
                    let results = self.runner.results();
                    let lines = results.and_then(|results| results.executions.get(index));
                    let lines = lines.map(|execution| {
                        (execution.name.clone(), execution.exchange.console.clone())
                    });
                    if let Some((name, lines)) = lines {
                        self.log_lines(&name, &lines);
                    }
                }
                News::Changes(environment, changes) => self.remember_values(
                    environment,
                    &changes.environment,
                    &changes.collection,
                    &changes.globals,
                ),
            }
        }
    }

    fn remember_values(
        &mut self,
        environment: Option<u64>,
        environment_changes: &Changes,
        collection_changes: &Changes,
        global_changes: &Changes,
    ) {
        let environment = environment.and_then(|id| self.environment_mut(id));
        if let Some(open) = environment {
            remember(&mut open.session, environment_changes);
        }
        remember(&mut self.environments[0].session, global_changes);
        if let Some(open) = &mut self.collection {
            remember(&mut open.session, collection_changes);
        }
    }

    fn log(&mut self, source: &str, exchange: &Exchange) {
        self.log_lines(source, &exchange.console);
    }

    fn log_lines(&mut self, source: &str, lines: &[ConsoleLine]) {
        let time = jiff::Zoned::now().strftime("%H:%M:%S").to_string();
        self.console.extend(lines.iter().map(|line| ConsoleEntry {
            time: time.clone(),
            source: source.into(),
            line: line.clone(),
        }));
        let excess = self.console.len().saturating_sub(CONSOLE_LIMIT);
        self.console.drain(..excess);
    }

    fn import(&mut self, command: &str) {
        let imported = match import_curl(command) {
            Ok(imported) => imported,
            // The dialog shows the reason.
            Err(_) => return,
        };
        self.dialog = None;
        self.error = None;
        if !imported.ignored.is_empty() {
            let ignored = imported.ignored.join(", ");
            self.error = Some(format!(
                "Imported, except for what has no counterpart: {ignored}"
            ));
        }
        // Next to the request being looked at.
        let parent = match self.tab().map(|tab| &tab.subject) {
            Some(Subject::Item(path)) if !path.is_empty() => path[..path.len() - 1].to_vec(),
            _ => ItemPath::new(),
        };
        if self.collection.is_some() {
            let at = self.end_of(parent);
            self.insert(at, Item::Request(Box::new(imported.item)));
        } else {
            self.open_draft(imported.item, true, false);
        }
    }

    /// The path a new last item of a folder gets.
    fn end_of(&self, folder: ItemPath) -> ItemPath {
        let items = self.collection.as_ref().map(|open| &open.content().item);
        let count = items.map_or(0, |items| match item_at(items, &folder) {
            Some(Item::Folder(folder)) => folder.item.len(),
            _ => items.len(),
        });
        [folder, vec![count]].concat()
    }

    /// Fill in the active request's variables, unless nothing has changed. What
    /// differs each time, such as `{{$guid}}`, would flicker otherwise.
    fn update_preview(&mut self) {
        let variables = self.variables();
        let subject = self.tab().map(|tab| tab.subject.clone());
        let item = subject.as_ref().and_then(|subject| self.request(subject));
        let (Some(subject), Some(item)) = (subject, item) else {
            self.preview = None;
            return;
        };
        let own = match &item.request {
            RequestSpec::Full(request) => request.auth.as_ref(),
            RequestSpec::Url(_) => None,
        };
        let path: &[usize] = match &subject {
            Subject::Item(path) => path,
            _ => &[],
        };
        let auth = own.or_else(|| {
            let open = self.collection.as_ref()?;
            Some(inherited_auth(open.content(), path)?.1)
        });
        let filled = auth.and_then(|auth| self.tokens.fill(auth, &variables));
        let auth = filled.or_else(|| auth.cloned());
        if self.preview.as_ref().is_some_and(|preview| {
            preview.target == self.target
                && preview.item == *item
                && preview.auth == auth
                && preview.variables == variables
        }) {
            return;
        }
        self.preview = Some(Preview {
            url: variables.resolve(&crate::model::address(item)),
            code: self.code(auth.as_ref(), &variables),
            item: item.clone(),
            auth,
            variables,
            target: self.target,
        });
    }

    /// The active request in the language chosen.
    fn code(&self, auth: Option<&Auth>, variables: &Variables) -> Result<String, String> {
        let context = self.in_context();
        let step = context.as_ref().and_then(|(collection, path)| {
            match item_at(&collection.item, path)? {
                Item::Request(item) => step_for(collection, item),
                Item::Folder(_) => None,
            }
        });
        let step = step.ok_or("There is no request to show.")?;
        let step = Step {
            auth: auth.or(step.auth),
            ..step
        };
        match outline(&step, variables) {
            Ok(request) => Ok(snippet(&request, self.target)),
            Err(error) => Err(error.to_string()),
        }
    }

    fn start_run(&mut self, ctx: &egui::Context) {
        let Some(open) = &self.collection else { return };
        let (collection, variables) = (open.content().clone(), self.variables());
        let options = self.run_options();
        let ctx = ctx.clone();
        self.runner.start(
            collection,
            variables,
            self.environment,
            options,
            move || ctx.request_repaint(),
        );
    }

    fn export_run(&mut self, junit: bool) {
        let finished = self
            .runner
            .results()
            .and_then(|results| results.finished.as_ref());
        let Some(finished) = finished else { return };
        let (name, text) = if junit {
            (
                "restman-report.xml",
                finished.report.junit(&finished.summary),
            )
        } else {
            (
                "restman-report.json",
                finished.report.json(&finished.summary),
            )
        };
        if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file()
            && let Err(error) = std::fs::write(&path, text)
        {
            self.error = Some(format!("cannot save {}: {error}", path.display()));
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
            Command::FoldCollection => {
                if let Some(open) = &mut self.collection {
                    open.collapsed = !open.collapsed;
                }
            }
            Command::Show { subject, preview } => self.show_subject(subject, preview),
            Command::Activate(index) => self.active = index,
            Command::MoveTab { from, to } => {
                if from < self.tabs.len() && to < self.tabs.len() {
                    let active = self.tabs[self.active].id;
                    let tab = self.tabs.remove(from);
                    self.tabs.insert(to, tab);
                    let place = self.tabs.iter().position(|tab| tab.id == active);
                    self.active = place.unwrap_or(0);
                }
            }
            Command::CloseTab(index) => {
                if let Some(tab) = self.tabs.get(index) {
                    self.go_on(Next::CloseTab(tab.id), ctx);
                }
            }
            Command::Add { parent, folder } => {
                if self.collection.is_none() {
                    // A quick request needs no collection.
                    if !folder {
                        self.open_draft(new_request(), false, false);
                    }
                    return;
                }
                let item = if folder {
                    Item::Folder(Box::new(Folder {
                        name: Some("New folder".into()),
                        ..Folder::default()
                    }))
                } else {
                    Item::Request(Box::new(new_request()))
                };
                let at = self.end_of(parent);
                self.insert(at, item);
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
            Command::Send if self.tab().is_some_and(|tab| tab.subject == Subject::Runner) => {
                if !matches!(self.runner.state, State::Running(_)) {
                    self.start_run(ctx);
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
                // Drafts first: they end up in the collection, to be saved with it.
                for (id, _) in self.at_risk(&next) {
                    if let FileId::Draft(id) = id {
                        self.adopt(id);
                    }
                }
                let files = self.at_risk(&next);
                if files.iter().all(|(id, _)| self.save(*id, false, false)) {
                    self.finish(next, ctx);
                }
            }
            Command::Discard(next) => self.finish(next, ctx),
            Command::CloseDialog => self.dialog = None,
            Command::DismissError => self.error = None,
            Command::ChooseBodyFile { subject, field } => {
                if let Some(file) = rfd::FileDialog::new().pick_file() {
                    self.set_body_file(&subject, field, file.display().to_string());
                }
            }
            Command::SaveReply => self.save_reply(),
            Command::ShowSidebar(view) => {
                self.sidebar = view;
                self.show_sidebar(true);
            }
            Command::OpenHistory { index, preview } => {
                if let Some(entry) = self.history.entries.get(index) {
                    self.open_draft(entry.item.clone(), false, preview);
                }
            }
            Command::ClearHistory => {
                self.history.entries.clear();
                self.remember_history();
            }
            Command::ToggleSidebar => {
                let shown = self.layout.sidebar && !self.squeezed;
                self.show_sidebar(!shown);
            }
            Command::ToggleConsole => self.layout.console = !self.layout.console,
            Command::ToggleCode => self.layout.code = !self.layout.code,
            Command::ToggleAcross => self.layout.across = !self.layout.across,
            Command::KeepLayout => {}
            Command::SetAppearance(appearance) => self.set_appearance(appearance),
            Command::SwitchTheme => self.set_appearance(Appearance {
                theme: if ui::theme::is_light() {
                    ThemeChoice::Dark
                } else {
                    ThemeChoice::Light
                },
                ..self.settings.appearance
            }),
            Command::OpenFinder => self.finder = Some(Finder::default()),
            Command::CloseFinder => self.finder = None,
            Command::CopyCode => {
                self.update_preview();
                if let Some(Ok(code)) = self.preview.as_ref().map(|preview| &preview.code) {
                    ctx.copy_text(code.clone());
                    self.toast(format!("{} copied", self.target.name()));
                }
            }
            Command::Copy(text, message) => {
                ctx.copy_text(text);
                self.toast(message);
            }
            Command::ClearConsole => self.console.clear(),
            Command::AskImport => self.dialog = Some(Dialog::Import(String::new())),
            Command::Import(text) => self.import(&text),
            Command::AskSettings => {
                self.dialog = Some(Dialog::Settings(Box::new(self.settings.clone())));
            }
            Command::SaveSettings(settings) => {
                self.settings = *settings;
                self.dialog = None;
                self.remember_settings();
            }
            Command::ChooseSettingsFile(file) => {
                if let Some(path) = rfd::FileDialog::new().pick_file()
                    && let Some(Dialog::Settings(settings)) = &mut self.dialog
                    && let Some(text) = settings.file_mut(file)
                {
                    *text = path.display().to_string();
                }
            }
            Command::RequestToken(auth) => self.request_token(*auth, ctx),
            Command::CancelTokenRequest => self.token_request = None,
            Command::ForgetToken(auth) => self.tokens.forget(&auth, &self.variables()),
            Command::SetUpRun(scope) => {
                if !matches!(self.runner.state, State::Running(_)) {
                    self.runner.scope = scope;
                    self.runner.skipped.clear();
                    self.runner.state = State::Setup;
                }
                self.show_subject(Subject::Runner, false);
            }
            Command::StartRun => self.start_run(ctx),
            Command::StopRun => self.runner.stop(),
            Command::ChooseRunData => {
                let dialog = rfd::FileDialog::new().add_filter("Data", &["csv", "json"]);
                if let Some(path) = dialog.pick_file() {
                    self.error = self.runner.load_data(path).err();
                }
            }
            Command::ExportRun { junit } => self.export_run(junit),
            Command::Quit => self.go_on(Next::Quit, ctx),
        }
        // Drafts live as long as their tab.
        let tabs = &self.tabs;
        self.drafts.retain(|draft| {
            tabs.iter()
                .any(|tab| tab.subject == Subject::Draft(draft.id))
        });
        self.remember_workspace();
    }

    fn show_sidebar(&mut self, show: bool) {
        self.layout.sidebar = show;
        if show && self.squeezed {
            self.layout.code = false;
        }
    }

    /// Applies at once, also while the settings dialog is open.
    fn set_appearance(&mut self, appearance: Appearance) {
        self.settings.appearance = appearance;
        if let Some(Dialog::Settings(settings)) = &mut self.dialog {
            settings.appearance = appearance;
        }
        self.remember_settings();
    }

    fn remember_settings(&mut self) {
        if let Some(storage) = &self.storage
            && let Err(error) = storage.save_settings(&self.settings)
        {
            self.error = Some(error);
        }
    }

    fn item_name(&self, path: &[usize]) -> Option<String> {
        let content = self.collection.as_ref()?.content();
        if path.is_empty() {
            return Some(content.name().to_owned());
        }
        Some(item_at(&content.item, path)?.name().to_owned())
    }

    fn set_body_file(&mut self, subject: &Subject, field: Option<usize>, file: String) {
        let item = match subject {
            Subject::Item(path) => {
                let items = self
                    .collection
                    .as_mut()
                    .map(|open| &mut open.content_mut().item);
                match items.and_then(|items| item_at_mut(items, path)) {
                    Some(Item::Request(item)) => item,
                    _ => return,
                }
            }
            Subject::Draft(id) => match self.drafts.iter_mut().find(|draft| draft.id == *id) {
                Some(draft) => {
                    draft.changed = true;
                    &mut draft.item
                }
                None => return,
            },
            Subject::Environment(_) | Subject::Runner => return,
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
        let Some(tab) = self.tab() else { return };
        let reply = if tab.subject == Subject::Runner {
            self.runner.selected().map(|execution| &execution.exchange)
        } else {
            tab.reply.as_ref()
        };
        let response = reply.and_then(|reply| reply.response.as_ref());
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
        self.receive_token(&ctx);
        if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
            // Close again once unsaved changes are dealt with.
            if !self.dirty_files().is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::Unsaved(Next::Quit));
            }
        }
        let mut commands = Vec::new();
        if self.dialog.is_none() && self.finder.is_none() {
            commands.extend(self.shortcut(ui));
        }
        self.toasts
            .retain(|toast| toast.shown.elapsed() < Toast::DURATION);
        self.update_preview();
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
            (command, Key::K),
            (command, Key::P),
            (command, Key::B),
            (command, Key::J),
            (command, Key::I),
            (command, Key::Backslash),
            (command, Key::Comma),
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
                Key::K | Key::P => Some(Command::OpenFinder),
                Key::B => Some(Command::ToggleSidebar),
                Key::J => Some(Command::ToggleConsole),
                Key::I => Some(Command::ToggleCode),
                Key::Backslash => Some(Command::ToggleAcross),
                Key::Comma => Some(Command::AskSettings),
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

/// Where a request has most to show.
fn first_section(item: &RequestItem) -> Section {
    let RequestSpec::Full(request) = &item.request else {
        return Section::Params;
    };
    let has_body = request
        .body
        .as_ref()
        .is_some_and(|body| body.mode.is_some() && !body.disabled);
    let has_params = match &request.url {
        Some(Url::Parts(url)) => !url.query.is_empty() || !url.variable.is_empty(),
        _ => false,
    };
    if has_body && !has_params {
        Section::Body
    } else {
        Section::Params
    }
}

fn new_request() -> RequestItem {
    RequestItem {
        name: Some("New request".into()),
        request: RequestSpec::Full(Box::new(Request {
            method: Some("GET".into()),
            ..Request::default()
        })),
        ..RequestItem::default()
    }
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
