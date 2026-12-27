use crate::{
    files::{OpenFile, Stored},
    format::shortened,
    history::History,
    load::sessions::Loads,
    model::{
        Change, ItemPath, Place, inherited_auth, insert_item, item_at, item_at_mut, move_item,
        remove_item,
    },
    run::{News, Runner, State, working_dir},
    search::Search,
    sender::{self, Background, Changes, ConsoleLine, Exchange, Job, Origin, Pending, Poll},
    settings::{Appearance, Settings, SettingsFile, ThemeChoice},
    ui,
    workspace::{Layout, Storage, Workspace, absolute, same_file},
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

pub(crate) use deleted::Deleted;
pub(crate) use loads::{Intent, LoadCommand};

/// Variables set by scripts. They apply until the app closes and only reach a
/// file when the user says so, since they are often access tokens.
pub(crate) type SessionValues = BTreeMap<String, Option<serde_json::Value>>;

pub(crate) struct OpenCollection {
    pub(crate) id: u64,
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
    /// A request, a folder or a collection.
    Item(Place),
    Environment(u64),
    /// A request that is in no collection.
    Draft(u64),
    Runner,
    /// Load tests.
    Load,
}

impl Subject {
    fn file(&self) -> Option<FileId> {
        match self {
            Self::Item(place) => Some(FileId::Collection(place.collection)),
            Self::Environment(id) => Some(FileId::Environment(*id)),
            Self::Draft(id) => Some(FileId::Draft(*id)),
            Self::Runner | Self::Load => None,
        }
    }
}

pub(crate) struct Draft {
    pub(crate) id: u64,
    /// The collection whose settings it uses and that it is saved to. None
    /// only as long as no collection is open.
    pub(crate) collection: Option<u64>,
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
    pub(crate) search: Option<Search>,
}

impl ReplyView {
    /// Forget what only applied to the last reply.
    pub(crate) fn reset(&mut self) {
        self.folded.clear();
        self.hovered = None;
        if let Some(search) = &mut self.search {
            search.outdated();
        }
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
    /// The deleted item it offers to put back.
    pub(crate) undo: Option<u64>,
    /// When the pointer was last on it.
    pub(crate) held: Option<Instant>,
}

impl Default for Toast {
    fn default() -> Self {
        Self {
            text: String::new(),
            shown: Instant::now(),
            undo: None,
            held: None,
        }
    }
}

impl Toast {
    const DURATION: Duration = Duration::from_millis(2200);
    /// Long enough to notice a mistake.
    const UNDO_DURATION: Duration = Duration::from_secs(8);

    /// How long it is still to be seen.
    pub(crate) fn left(&self) -> Duration {
        let duration = match self.undo {
            Some(_) => Self::UNDO_DURATION,
            None => Self::DURATION,
        };
        let left = duration.saturating_sub(self.shown.elapsed());
        // It does not go away from under the pointer.
        left.max(self.held.map_or(Duration::ZERO, |held| {
            Self::DURATION.saturating_sub(held.elapsed())
        }))
    }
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
    Collection(u64),
    Environment(u64),
    Draft(u64),
}

/// What to go on with once unsaved changes are dealt with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Quit,
    CloseCollection(u64),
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
    Rename {
        place: Place,
        name: String,
    },
    Delete(Place),
    Unsaved(Next),
    ChangedOnDisk(FileId),
    /// Whether to start the load test that is set up.
    StartLoad(Intent),
    /// Whether to delete the report of the load test with this id.
    DeleteLoad(u64),
    /// Whether to stop the running load tests and quit.
    StopLoads,
}

pub(crate) struct RestmanApp {
    pub(crate) collections: Vec<OpenCollection>,
    /// The collection last used, for when the active tab belongs to none.
    recent: Option<u64>,
    /// The collection the tree has to scroll to.
    pub(crate) reveal: Option<u64>,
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
    /// In the order of the tree.
    pub(crate) deleted: Vec<Deleted>,
    pub(crate) target: Target,
    pub(crate) preview: Option<Preview>,
    pub(crate) history: History,
    pub(crate) console: Vec<ConsoleEntry>,
    pub(crate) runner: Runner,
    pub(crate) runner_view: ReplyView,
    pub(crate) loads: Loads,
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
    ToggleFolder(Place),
    /// Fold a whole collection away, or back.
    FoldCollection(u64),
    CloseCollection(u64),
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
    /// To the collection in use, unless a parent is given.
    Add {
        parent: Option<Place>,
        folder: bool,
    },
    AskRename(Place),
    Rename(Place, String),
    Duplicate(Place),
    AskDelete(Place),
    Delete(Place),
    UndoDelete(u64),
    Move {
        collection: u64,
        from: ItemPath,
        to: ItemPath,
    },
    Send,
    Cancel,
    Save,
    SaveAs,
    /// Save a file whether or not its tab is active.
    SaveFile(FileId),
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
    /// Search the reply being shown.
    Find,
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
    /// Set up a run of a folder or collection.
    SetUpRun(Place),
    StartRun,
    StopRun,
    ChooseRunData,
    ExportRun {
        junit: bool,
    },
    Load(LoadCommand),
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
            collections: Vec::new(),
            recent: None,
            reveal: None,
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
            deleted: Vec::new(),
            target: Target::Curl,
            preview: None,
            history: History::default(),
            console: Vec::new(),
            runner: Runner::default(),
            runner_view: ReplyView::default(),
            loads: Loads::default(),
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
            loads: Loads::restored(storage.load_tests()),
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
        let last = collection.as_deref().map(absolute);
        let last = last.or(workspace.collection);
        let mut paths = workspace.collections;
        paths.extend(last.clone().filter(|last| !paths.contains(last)));
        for path in paths {
            app.open(path);
            errors.extend(app.error.take());
        }
        if let Some(id) = last.and_then(|path| app.collection_of(&path)) {
            app.recent = Some(id);
            app.reveal = Some(id);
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
        let file = |open: &OpenCollection| open.file.path.as_deref().map(absolute);
        let environments = self.environments.iter().filter(|open| open.id != GLOBALS);
        let workspace = Workspace {
            collections: self.collections.iter().filter_map(file).collect(),
            collection: self.current().and_then(file),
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

    /// Open a file next to the others. One that is open already is only gone
    /// to, and read again if it has changed. Returns whether it is open now.
    pub(crate) fn open(&mut self, path: PathBuf) -> bool {
        self.error = None;
        if let Some(id) = self.collection_of(&path) {
            let open = self.collection_mut(id);
            if open.is_some_and(|open| !open.file.dirty && open.file.changed_on_disk()) {
                self.reload(FileId::Collection(id));
            }
            self.go_to_collection(id);
            return self.error.is_none();
        }
        match OpenFile::open(path) {
            Ok(file) => {
                self.add_collection(file);
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    /// Open files the user has picked, and show the last of them.
    fn open_all(&mut self, paths: Vec<PathBuf>) {
        let mut errors = Vec::new();
        let mut opened = None;
        for path in paths {
            if self.open(path) {
                opened = self.recent;
            }
            errors.extend(self.error.take());
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
        if let Some(id) = opened {
            self.filter.clear();
            self.sidebar = SidebarView::Collections;
            self.show_subject(Subject::Item(Place::root(id)), true);
        }
    }

    fn add_collection(&mut self, file: OpenFile<Collection>) -> u64 {
        let id = self.new_id();
        self.collections.push(OpenCollection {
            id,
            file,
            session: SessionValues::new(),
            open_folders: HashSet::new(),
            collapsed: false,
        });
        self.go_to_collection(id);
        id
    }

    fn go_to_collection(&mut self, id: u64) {
        if let Some(open) = self.collection_mut(id) {
            open.collapsed = false;
            self.recent = Some(id);
            self.reveal = Some(id);
        }
    }

    fn close_collection(&mut self, id: u64) {
        self.collections.retain(|open| open.id != id);
        self.forget_items(id);
        for draft in &mut self.drafts {
            draft.collection = draft.collection.filter(|collection| *collection != id);
        }
        if self.recent == Some(id) {
            self.recent = self.collections.last().map(|open| open.id);
        }
    }

    /// Close what shows items of a collection that is gone or read again.
    fn forget_items(&mut self, id: u64) {
        let runs = self.runner.scope.collection == id;
        self.keep_tabs(|subject| match subject {
            Subject::Item(place) => place.collection != id,
            Subject::Runner => !runs,
            Subject::Environment(_) | Subject::Draft(_) | Subject::Load => true,
        });
        if runs {
            self.runner = Runner::default();
        }
        let form = self.loads.form.take();
        self.loads.form = form.filter(|form| form.collection != id);
        self.deleted.retain(|deleted| !deleted.is_in(id));
    }

    pub(crate) fn collection(&self, id: u64) -> Option<&OpenCollection> {
        self.collections.iter().find(|open| open.id == id)
    }

    fn collection_mut(&mut self, id: u64) -> Option<&mut OpenCollection> {
        self.collections.iter_mut().find(|open| open.id == id)
    }

    /// The open collection from this file.
    fn collection_of(&self, file: &Path) -> Option<u64> {
        let mut open = self.collections.iter();
        let known = open.find(|open| {
            let path = open.file.path.as_deref();
            path.is_some_and(|path| same_file(path, file))
        });
        known.map(|open| open.id)
    }

    /// The collection in use: the active tab's, or else the last one used.
    pub(crate) fn current(&self) -> Option<&OpenCollection> {
        let own = match self.tab().map(|tab| &tab.subject) {
            Some(Subject::Item(place)) => Some(place.collection),
            Some(Subject::Runner) => Some(self.runner.scope.collection),
            Some(Subject::Load) => self.loads.form.as_ref().map(|form| form.collection),
            Some(Subject::Draft(id)) => {
                let draft = self.drafts.iter().find(|draft| draft.id == *id);
                draft.and_then(|draft| draft.collection)
            }
            Some(Subject::Environment(_)) | None => None,
        };
        let own = own.and_then(|id| self.collection(id));
        own.or_else(|| self.collection(self.recent?))
    }

    fn origin(&self) -> Origin {
        Origin {
            collection: self.current().map(|open| open.id),
            environment: self.environment,
        }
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
        self.variables_with(self.current())
    }

    /// The variables of requests in this collection.
    fn variables_with(&self, current: Option<&OpenCollection>) -> Variables {
        let scope = |id: Option<u64>| {
            let open = self.environment(id?)?;
            let scope = Variables::environment_scope(&open.file.document.content);
            Some(overlaid(scope, &open.session))
        };
        let environment = scope(self.environment).unwrap_or_default();
        let variables = current.map_or(&[][..], |open| &open.content().variable);
        let collection = current.map_or_else(Scope::new, |open| {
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
            Subject::Item(place) => {
                let open = self.collection(place.collection)?;
                match item_at(&open.content().item, &place.path)? {
                    Item::Request(item) => Some(item),
                    Item::Folder(_) => None,
                }
            }
            Subject::Draft(id) => {
                let draft = self.drafts.iter().find(|draft| draft.id == *id)?;
                Some(&draft.item)
            }
            Subject::Environment(_) | Subject::Runner | Subject::Load => None,
        }
    }

    /// The collection with the active request in it, and where. A draft is put
    /// at the end, so that it inherits the collection's settings.
    fn in_context(&self) -> Option<(Collection, ItemPath)> {
        let subject = &self.tab()?.subject;
        let item = self.request(subject)?;
        let mut collection = self
            .current()
            .map_or_else(|| Collection::new("Drafts"), |open| open.content().clone());
        let path = match subject {
            Subject::Item(place) => place.path.clone(),
            _ => {
                let item = Item::Request(Box::new(item.clone()));
                collection.item.push(item);
                vec![collection.item.len() - 1]
            }
        };
        Some((collection, path))
    }

    fn working_dir(&self) -> PathBuf {
        working_dir(self.current().and_then(|open| open.file.path.as_deref()))
    }

    fn open_draft(&mut self, item: RequestItem, changed: bool, preview: bool) {
        let id = self.new_id();
        self.drafts.push(Draft {
            id,
            collection: self.current().map(|open| open.id),
            item,
            changed,
        });
        self.show_subject(Subject::Draft(id), preview);
    }

    /// Move a draft into its collection, starting one if none is open.
    fn adopt(&mut self, id: u64) {
        let Some(index) = self.drafts.iter().position(|draft| draft.id == id) else {
            return;
        };
        let draft = self.drafts.remove(index);
        let known = draft.collection.or(self.recent);
        let known = known.filter(|id| self.collection(*id).is_some());
        let collection = known.unwrap_or_else(|| {
            self.add_collection(OpenFile::new(Collection::new("New collection")))
        });
        let Some(open) = self.collection_mut(collection) else {
            return;
        };
        let items = &mut open.content_mut().item;
        items.push(Item::Request(Box::new(draft.item)));
        let place = Place::new(collection, vec![items.len() - 1]);
        let name = open.content().name().to_owned();
        for tab in &mut self.tabs {
            if tab.subject == Subject::Draft(id) {
                tab.subject = Subject::Item(place.clone());
                tab.preview = false;
            }
        }
        self.toast(format!("Added to \u{201c}{name}\u{201d}"));
    }

    fn show_subject(&mut self, subject: Subject, preview: bool) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.subject == subject) {
            self.active = index;
            self.tabs[index].preview &= preview;
            return;
        }
        let section = match (&subject, self.request(&subject)) {
            (_, Some(item)) => first_section(item),
            (Subject::Item(place), None) if !place.path.is_empty() => Section::Auth,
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
        self.take_tab(index);
    }

    fn take_tab(&mut self, index: usize) -> Option<Tab> {
        let tab = (index < self.tabs.len()).then(|| self.tabs.remove(index))?;
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(tab)
    }

    fn keep_tabs(&mut self, keep: impl Fn(&Subject) -> bool) {
        for index in (0..self.tabs.len()).rev() {
            if !keep(&self.tabs[index].subject) {
                self.close_tab(index);
            }
        }
    }

    /// Follow a change to a collection's tree.
    fn remap(&mut self, collection: u64, change: &Change) {
        let new_path = |path: &[usize]| change.path(path);
        self.follow(collection, change);
        for index in (0..self.tabs.len()).rev() {
            let Subject::Item(place) = &mut self.tabs[index].subject else {
                continue;
            };
            // The collection itself never moves.
            if place.collection != collection || place.path.is_empty() {
                continue;
            }
            match new_path(&place.path) {
                Some(moved) => place.path = moved,
                None => self.close_tab(index),
            }
        }
        let scope = &mut self.runner.scope;
        if scope.collection == collection {
            if !scope.path.is_empty() {
                scope.path = new_path(&scope.path).unwrap_or_default();
            }
            let skipped = std::mem::take(&mut self.runner.skipped);
            self.runner.skipped = skipped.iter().filter_map(|path| new_path(path)).collect();
        }
        if let Some(open) = self.collection_mut(collection) {
            let folders = open.open_folders.iter();
            open.open_folders = folders.filter_map(|path| new_path(path)).collect();
        }
    }

    /// Insert an item and open it.
    fn insert(&mut self, place: Place, item: Item) {
        let Some(open) = self.collection_mut(place.collection) else {
            return;
        };
        let at = &place.path;
        if !insert_item(&mut open.content_mut().item, at, item) {
            return;
        }
        self.remap(place.collection, &Change::Insert(at));
        if let Some(open) = self.collection_mut(place.collection) {
            open.collapsed = false;
            for depth in 1..at.len() {
                open.open_folders.insert(at[..depth].to_vec());
            }
        }
        self.show_subject(Subject::Item(place), false);
    }

    pub(crate) fn dirty_files(&self) -> Vec<(FileId, String)> {
        let mut files = Vec::new();
        for draft in self.drafts.iter().filter(|draft| draft.changed) {
            let name = draft.item.name.as_deref().unwrap_or("Untitled request");
            let name = format!("{name} (not in a collection yet)");
            files.push((FileId::Draft(draft.id), name));
        }
        for open in self.collections.iter().filter(|open| open.file.dirty) {
            files.push((
                FileId::Collection(open.id),
                open.content().name().to_owned(),
            ));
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
            Next::CloseCollection(collection) => {
                files.retain(|(id, _)| *id == FileId::Collection(*collection));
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
        if next == Next::Quit && self.loads.active() > 0 {
            self.dialog = Some(Dialog::StopLoads);
        } else if self.at_risk(&next).is_empty() {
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
            Next::CloseCollection(id) => self.close_collection(id),
            Next::CloseTab(id) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                    self.close_tab(index);
                }
            }
        }
    }

    /// Returns whether the file is saved now; if not, the user has been told.
    fn save(&mut self, id: FileId, ask_path: bool, overwrite: bool) -> bool {
        let result = match id {
            FileId::Collection(id) => match self.collection_mut(id) {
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
                    tab.edited &= tab.subject.file() != Some(id);
                }
                let name = match id {
                    FileId::Environment(id) => self.environment(id).map(environment_name),
                    FileId::Collection(id) => self
                        .collection(id)
                        .map(|open| open.content().name().to_owned()),
                    FileId::Draft(_) => None,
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
            FileId::Collection(id) => {
                let Some(open) = self.collection_mut(id) else {
                    return;
                };
                let Some(path) = open.file.path.clone() else {
                    return;
                };
                match OpenFile::open(path) {
                    Ok(file) => {
                        open.file = file;
                        open.session.clear();
                        open.open_folders.clear();
                        self.error = None;
                        // Paths may lead to other items now.
                        self.forget_items(id);
                    }
                    Err(error) => self.error = Some(error.to_string()),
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
            ..Toast::default()
        });
    }

    /// The file the active tab belongs to.
    pub(crate) fn active_file(&self) -> Option<FileId> {
        let own = self.tab().and_then(|tab| tab.subject.file());
        own.or_else(|| Some(FileId::Collection(self.current()?.id)))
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
        let pending = sender::start(job, self.origin(), move || ctx.request_repaint());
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
                pending.origin,
                &exchange.environment_changes,
                &exchange.collection_changes,
                &exchange.global_changes,
            );
            let name = pending.item.name.clone().unwrap_or_default();
            self.log(&name, &exchange);
            let collection = pending.origin.collection;
            let collection = collection.and_then(|id| self.collection(id)?.file.path.as_deref());
            let collection = collection.map(absolute);
            self.history.add(pending.item, collection, &exchange);
            self.tabs[index].reply = Some(exchange);
            self.tabs[index].reply_view.reset();
            sent = true;
        }
        if sent {
            self.remember_history();
        }
        self.receive_loads();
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
                News::Changes(origin, changes) => self.remember_values(
                    origin,
                    &changes.environment,
                    &changes.collection,
                    &changes.globals,
                ),
            }
        }
    }

    fn remember_values(
        &mut self,
        origin: Origin,
        environment_changes: &Changes,
        collection_changes: &Changes,
        global_changes: &Changes,
    ) {
        let environment = origin.environment.and_then(|id| self.environment_mut(id));
        if let Some(open) = environment {
            remember(&mut open.session, environment_changes);
        }
        remember(&mut self.environments[0].session, global_changes);
        let collection = origin.collection.and_then(|id| self.collection_mut(id));
        if let Some(open) = collection {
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
            Some(Subject::Item(Place { collection, path })) if !path.is_empty() => {
                Some(Place::new(*collection, path[..path.len() - 1].to_vec()))
            }
            _ => self.current().map(|open| Place::root(open.id)),
        };
        if let Some(parent) = parent {
            let at = self.end_of(parent);
            self.insert(at, Item::Request(Box::new(imported.item)));
        } else {
            self.open_draft(imported.item, true, false);
        }
    }

    /// Where a new last item of a folder or collection goes.
    fn end_of(&self, mut folder: Place) -> Place {
        let open = self.collection(folder.collection);
        let items = open.map(|open| &open.content().item);
        let count = items.map_or(0, |items| match item_at(items, &folder.path) {
            Some(Item::Folder(folder)) => folder.item.len(),
            _ => items.len(),
        });
        folder.path.push(count);
        folder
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
            Subject::Item(place) => &place.path,
            _ => &[],
        };
        let auth = own.or_else(|| {
            let open = self.current()?;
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
        let Some(open) = self.current() else { return };
        let (collection, variables) = (open.content().clone(), self.variables());
        let options = self.run_options();
        let ctx = ctx.clone();
        self.runner
            .start(collection, variables, self.origin(), options, move || {
                ctx.request_repaint()
            });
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
                if let Some(paths) = json_dialog("Postman collection").pick_files() {
                    self.open_all(paths);
                }
            }
            Command::NewCollection => {
                let id = self.add_collection(OpenFile::new(Collection::new("New collection")));
                self.show_subject(Subject::Item(Place::root(id)), false);
            }
            Command::CloseCollection(id) => self.go_on(Next::CloseCollection(id), ctx),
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
            Command::ToggleFolder(Place { collection, path }) => {
                if let Some(open) = self.collection_mut(collection)
                    && !open.open_folders.remove(&path)
                {
                    open.open_folders.insert(path);
                }
            }
            Command::FoldCollection(id) => {
                if let Some(open) = self.collection_mut(id) {
                    open.collapsed = !open.collapsed;
                }
            }
            Command::Show { subject, preview } => {
                // A runner that was not set up for anything takes what is in use.
                if subject == Subject::Runner
                    && self.collection(self.runner.scope.collection).is_none()
                    && let Some(id) = self.current().map(|open| open.id)
                {
                    self.runner.scope = Place::root(id);
                }
                if subject == Subject::Load {
                    self.prepare_load();
                }
                self.show_subject(subject, preview);
            }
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
                let root = || Some(Place::root(self.current()?.id));
                let Some(parent) = parent.or_else(root) else {
                    // A quick request needs no collection.
                    if !folder {
                        self.open_draft(new_request(), false, false);
                    }
                    return;
                };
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
            Command::AskRename(place) => {
                if let Some(name) = self.item_name(&place) {
                    self.dialog = Some(Dialog::Rename { place, name });
                }
            }
            Command::Rename(Place { collection, path }, name) => {
                self.dialog = None;
                if let Some(open) = self.collection_mut(collection) {
                    let content = open.content_mut();
                    match item_at_mut(&mut content.item, &path) {
                        Some(Item::Folder(folder)) => folder.name = Some(name),
                        Some(Item::Request(request)) => request.name = Some(name),
                        None => content.info.name = Some(name),
                    }
                }
            }
            Command::Duplicate(mut place) => {
                let open = self.collection(place.collection);
                let copy = open
                    .and_then(|open| item_at(&open.content().item, &place.path))
                    .cloned();
                if let Some(mut copy) = copy {
                    forget_ids(&mut copy);
                    let name = Some(format!("{} copy", copy.name()));
                    match &mut copy {
                        Item::Folder(folder) => folder.name = name,
                        Item::Request(request) => request.name = name,
                    }
                    if let Some(index) = place.path.last_mut() {
                        *index += 1;
                    }
                    self.insert(place, copy);
                }
            }
            Command::AskDelete(place) => self.dialog = Some(Dialog::Delete(place)),
            Command::Delete(place) => {
                self.dialog = None;
                self.delete(place);
            }
            Command::UndoDelete(id) => self.undo_delete(id),
            Command::Move {
                collection,
                from,
                to,
            } => {
                if let Some(open) = self.collection_mut(collection)
                    && let Some(target) =
                        move_item(&mut open.file.document.content.item, &from, &to)
                {
                    open.file.dirty = true;
                    let (from, target) = (&from, &target);
                    self.remap(collection, &Change::Move { from, target });
                }
            }
            Command::Send if self.tab().is_some_and(|tab| tab.subject == Subject::Runner) => {
                if !matches!(self.runner.state, State::Running(_)) {
                    self.start_run(ctx);
                }
            }
            Command::Send if self.tab().is_some_and(|tab| tab.subject == Subject::Load) => {
                if self.loads.shown.is_none() {
                    self.start_load(false, ctx);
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
            Command::SaveFile(id) => {
                self.save(id, false, false);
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
                // Drafts first: they end up in collections, to be saved with those.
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
            Command::Find => self.find(),
            Command::ShowSidebar(view) => {
                self.sidebar = view;
                self.show_sidebar(true);
            }
            Command::OpenHistory { index, preview } => {
                if let Some(entry) = self.history.entries.get(index) {
                    let (item, file) = (entry.item.clone(), entry.collection.clone());
                    // With the variables it had then, if they are still at hand.
                    let collection = file.and_then(|file| self.collection_of(&file));
                    self.open_draft(item, false, preview);
                    if let (Some(id), Some(draft)) = (collection, self.drafts.last_mut()) {
                        draft.collection = Some(id);
                    }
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
            Command::Load(command) => self.apply_load(command, ctx),
            Command::Quit => self.go_on(Next::Quit, ctx),
        }
        // Drafts live as long as their tab.
        let tabs = &self.tabs;
        self.drafts.retain(|draft| {
            tabs.iter()
                .any(|tab| tab.subject == Subject::Draft(draft.id))
        });
        self.recent = self.current().map(|open| open.id);
        for draft in &mut self.drafts {
            draft.collection = draft.collection.or(self.recent);
        }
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

    fn item_name(&self, place: &Place) -> Option<String> {
        let content = self.collection(place.collection)?.content();
        let path = &place.path;
        if path.is_empty() {
            return Some(content.name().to_owned());
        }
        Some(item_at(&content.item, path)?.name().to_owned())
    }

    fn set_body_file(&mut self, subject: &Subject, field: Option<usize>, file: String) {
        let item = match subject {
            Subject::Item(place) => {
                let open = self.collection_mut(place.collection);
                let items = open.map(|open| &mut open.content_mut().item);
                match items.and_then(|items| item_at_mut(items, &place.path)) {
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
            Subject::Environment(_) | Subject::Runner | Subject::Load => return,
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

    /// The reply being shown.
    fn reply(&self) -> Option<&Exchange> {
        let tab = self.tab()?;
        if tab.subject == Subject::Runner {
            self.runner.selected().map(|execution| &execution.exchange)
        } else {
            tab.reply.as_ref().filter(|_| tab.pending.is_none())
        }
    }

    pub(crate) fn can_search(&self) -> bool {
        self.reply().is_some_and(|reply| {
            !reply.body_dropped && !reply.body.binary && !reply.body.raw.is_empty()
        })
    }

    fn find(&mut self) {
        if !self.can_search() {
            self.toast("There is no response to search".into());
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let view = if tab.subject == Subject::Runner {
            &mut self.runner_view
        } else {
            &mut tab.reply_view
        };
        view.section = ReplySection::Body;
        if view.mode == BodyMode::Table {
            view.mode = BodyMode::Pretty;
        }
        view.search.get_or_insert_default().focus = true;
    }

    fn save_reply(&mut self) {
        let reply = self.reply();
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
            // Close again once load tests and unsaved changes are dealt with.
            if self.loads.active() > 0 || !self.dirty_files().is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.go_on(Next::Quit, &ctx);
            }
        }
        let mut commands = Vec::new();
        if self.dialog.is_none() && self.finder.is_none() {
            commands.extend(self.shortcut(ui));
        }
        self.toasts.retain(|toast| !toast.left().is_zero());
        self.forget_deleted();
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
            (command, Key::F),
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
                    parent: None,
                    folder: false,
                }),
                Key::W => Some(Command::CloseTab(self.active)),
                Key::Enter => Some(Command::Send),
                Key::F => Some(Command::Find),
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

mod deleted;
mod loads;
#[cfg(test)]
mod tests;
