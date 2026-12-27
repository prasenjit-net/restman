//! The title bar: menus, the way into the command palette, and switches for
//! the panes.
use super::{
    icons::{self, Icon},
    theme::{self, colors},
    widgets::{self, shortcut},
};
use crate::{
    app::{Command, FileId, LoadCommand, RestmanApp, SidebarView, Subject},
    model::Place,
};
use eframe::egui::{
    self, Align2, Button, MenuBar, Rect, Sense, Stroke, StrokeKind, Ui, ViewportCommand,
    WidgetInfo, pos2, vec2,
};

/// Something that can be chosen from a menu or the command palette.
pub(crate) struct Entry {
    pub(crate) name: &'static str,
    pub(crate) icon: Icon,
    pub(crate) shortcut: String,
    pub(crate) enabled: bool,
    pub(crate) command: Command,
}

fn entry(name: &'static str, icon: Icon, command: Command) -> Entry {
    Entry {
        name,
        icon,
        shortcut: String::new(),
        enabled: true,
        command,
    }
}

impl Entry {
    fn key(self, key: &str) -> Self {
        Self {
            shortcut: shortcut(key),
            ..self
        }
    }

    fn when(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }
}

/// The menus, with their entries in groups.
pub(crate) fn menus(app: &RestmanApp) -> Vec<(&'static str, Vec<Vec<Entry>>)> {
    let subject = app.tab().map(|tab| &tab.subject);
    let item = match subject {
        Some(Subject::Item(place)) if !place.path.is_empty() => Some(place.clone()),
        _ => None,
    };
    let request = subject.is_some_and(|subject| app.request(subject).is_some());
    let has_collection = app.current().is_some();
    let collection = app.current().map_or(0, |open| open.id);
    let can_save = app.active_file().is_some();
    let parent = |folder| Command::Add {
        parent: None,
        folder,
    };
    let on_item = |command: fn(Place) -> Command| command(item.clone().unwrap_or_default());
    let any_item = item.is_some();
    let save = match app.active_file() {
        Some(FileId::Draft(_)) => "Save to collection",
        _ => "Save",
    };
    vec![
        (
            "File",
            vec![
                vec![
                    entry("New request", Icon::Plus, parent(false)).key("N"),
                    entry("New folder", Icon::Folder, parent(true)).when(has_collection),
                    entry("New collection", Icon::Box, Command::NewCollection),
                    entry("New environment", Icon::Variables, Command::NewEnvironment),
                ],
                vec![
                    entry("Open collection…", Icon::Box, Command::ChooseCollection).key("O"),
                    entry(
                        "Open environment…",
                        Icon::Variables,
                        Command::ChooseEnvironment,
                    ),
                    entry("Import cURL…", Icon::Prompt, Command::AskImport),
                ],
                vec![
                    entry(save, Icon::Save, Command::Save)
                        .key("S")
                        .when(can_save),
                    entry("Save as…", Icon::Save, Command::SaveAs)
                        .key(if cfg!(target_os = "macos") {
                            "⇧S"
                        } else {
                            "Shift+S"
                        })
                        .when(can_save),
                ],
                vec![
                    entry("Close tab", Icon::Cross, Command::CloseTab(app.active))
                        .key("W")
                        .when(subject.is_some()),
                    entry(
                        "Close collection",
                        Icon::Box,
                        Command::CloseCollection(collection),
                    )
                    .when(has_collection),
                    entry("Settings…", Icon::Gear, Command::AskSettings).key(","),
                ],
            ],
        ),
        (
            "Edit",
            vec![
                vec![
                    entry("Rename…", Icon::Pen, on_item(Command::AskRename)).when(any_item),
                    entry("Duplicate", Icon::Copy, on_item(Command::Duplicate)).when(any_item),
                    entry("Copy as code", Icon::Code, Command::CopyCode).when(request),
                ],
                vec![
                    entry("Find in response", Icon::Search, Command::Find)
                        .key("F")
                        .when(app.can_search()),
                ],
                vec![entry("Delete…", Icon::Trash, on_item(Command::AskDelete)).when(any_item)],
            ],
        ),
        (
            "View",
            vec![
                vec![entry("Command palette", Icon::Search, Command::OpenFinder).key("K")],
                vec![
                    entry(
                        "Collections",
                        Icon::Box,
                        Command::ShowSidebar(SidebarView::Collections),
                    ),
                    entry(
                        "Environments",
                        Icon::Variables,
                        Command::ShowSidebar(SidebarView::Environments),
                    ),
                    entry(
                        "History",
                        Icon::Clock,
                        Command::ShowSidebar(SidebarView::History),
                    ),
                ],
                vec![
                    entry("Toggle sidebar", Icon::Left, Command::ToggleSidebar).key("B"),
                    entry("Toggle console", Icon::Bottom, Command::ToggleConsole).key("J"),
                    entry("Toggle code", Icon::Code, Command::ToggleCode).key("I"),
                    entry(
                        "Change request layout",
                        Icon::Columns,
                        Command::ToggleAcross,
                    )
                    .key("\\"),
                ],
                vec![entry("Switch theme", Icon::Sun, Command::SwitchTheme)],
            ],
        ),
        (
            "Request",
            vec![
                vec![
                    entry("Send request", Icon::Run, Command::Send)
                        .key(if cfg!(target_os = "macos") {
                            "↵"
                        } else {
                            "Enter"
                        })
                        .when(request),
                ],
                vec![
                    entry(
                        "Run collection…",
                        Icon::Run,
                        Command::SetUpRun(Place::root(collection)),
                    )
                    .when(has_collection),
                    entry(
                        "Load test collection…",
                        Icon::Load,
                        Command::Load(LoadCommand::SetUp(Place::root(collection))),
                    )
                    .when(has_collection),
                    entry(
                        "Open load test report…",
                        Icon::Load,
                        Command::Load(LoadCommand::OpenReport),
                    ),
                ],
            ],
        ),
    ]
}

/// Room for the buttons macOS puts into the corner of the window.
fn corner(ui: &Ui) -> f32 {
    let fullscreen = ui.input(|input| input.viewport().fullscreen.unwrap_or(false));
    if cfg!(target_os = "macos") && !fullscreen {
        78.0
    } else {
        10.0
    }
}

pub(crate) fn show(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let rect = ui.max_rect();
    if cfg!(target_os = "macos") {
        // The system's own title bar is hidden behind this one.
        let handle = ui.interact(rect, ui.scope_id().with("handle"), Sense::click_and_drag());
        if handle.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        } else if handle.double_clicked() {
            let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
            let command = ViewportCommand::Maximized(!maximized);
            ui.ctx().send_viewport_cmd(command);
        }
    }
    let mut left = rect.left() + corner(ui);
    let center = rect.center().y;
    icons::logo(
        ui.painter(),
        pos2(left + 10.0, center),
        colors().accent,
        colors().ink,
    );
    left += 28.0;
    let name = widgets::line(
        ui,
        pos2(left, center),
        Align2::LEFT_CENTER,
        "Restman",
        theme::bold(13.5),
        colors().ink,
        120.0,
    );
    left = name.right() + 10.0;

    let place = Rect::from_min_max(pos2(left, rect.top()), pos2(left + 260.0, rect.bottom()));
    let builder = egui::UiBuilder::new().id_salt("menus").max_rect(place);
    let bar = ui.scope_builder(
        builder.layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            MenuBar::new()
                .ui(ui, |ui| {
                    ui.set_min_size(egui::Vec2::ZERO);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.fg_stroke.color = colors().dim;
                    widgets.hovered.weak_bg_fill = colors().hover;
                    widgets.open.weak_bg_fill = colors().hover;
                    widgets.active.weak_bg_fill = colors().hover;
                    let mut right = 0.0;
                    for (name, groups) in menus(app) {
                        let button = Button::new(name).corner_radius(5);
                        let (response, _) = egui::containers::menu::MenuButton::from_button(button)
                            .ui(ui, |ui| menu(ui, groups, commands));
                        right = response.rect.right();
                    }
                    right
                })
                .inner
        },
    );
    left = bar.inner;

    // From the right: switches for the panes.
    let mut right = rect.right() - 6.0;
    let panes = &app.layout;
    let theme_icon = if theme::is_light() {
        Icon::Moon
    } else {
        Icon::Sun
    };
    let switches = [
        (theme_icon, "Switch theme", "", false, Command::SwitchTheme),
        (
            Icon::Code,
            "Toggle code",
            "I",
            panes.code,
            Command::ToggleCode,
        ),
        (
            Icon::Bottom,
            "Toggle console",
            "J",
            panes.console,
            Command::ToggleConsole,
        ),
        (
            Icon::Left,
            "Toggle sidebar",
            "B",
            panes.sidebar && !app.squeezed,
            Command::ToggleSidebar,
        ),
    ];
    for (icon, name, key, on, command) in switches {
        let place = Rect::from_center_size(pos2(right - 15.0, center), vec2(30.0, 28.0));
        let builder = egui::UiBuilder::new().id_salt(name).max_rect(place);
        let hint = match key {
            "" => name.to_owned(),
            key => format!("{name}  {}", shortcut(key)),
        };
        let clicked = ui
            .scope_builder(builder, |ui| {
                widgets::toggle_button(ui, icon, &hint, on).clicked()
            })
            .inner;
        if clicked {
            commands.push(command);
        }
        right = place.left() - 2.0;
    }

    // In the middle of the window if there is room, else of what is left.
    let space = right - left - 24.0;
    let width = space.min(460.0);
    if width > 60.0 {
        let half = width / 2.0;
        let middle = rect
            .center()
            .x
            .clamp(left + 12.0 + half, right - 12.0 - half);
        let place = Rect::from_center_size(pos2(middle, center), vec2(width, 28.0));
        if search(ui, place) {
            commands.push(Command::OpenFinder);
        }
    }
}

fn menu(ui: &mut Ui, groups: Vec<Vec<Entry>>, commands: &mut Vec<Command>) {
    for (index, group) in groups.into_iter().enumerate() {
        if index > 0 {
            separator(ui);
        }
        for entry in group {
            let icon = Some(entry.icon);
            let item = widgets::menu_item(ui, entry.enabled, icon, entry.name, &entry.shortcut);
            if item.clicked() {
                commands.push(entry.command);
            }
        }
    }
}

pub(crate) fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 11.0), Sense::hover());
    let stroke = Stroke::new(1.0, colors().line);
    ui.painter().hline(rect.x_range(), rect.center().y, stroke);
}

/// Looks like a field, and opens the command palette.
fn search(ui: &Ui, rect: Rect) -> bool {
    let name = "Search requests or run a command";
    let response = ui.interact(rect, ui.scope_id().with("search"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
    let hovered = response.hovered() || response.has_focus();
    let (border, ink) = if hovered {
        (colors().accent_text, colors().ink)
    } else {
        (colors().line, colors().dim)
    };
    let painter = ui.painter();
    let stroke = Stroke::new(1.0, border);
    painter.rect(rect, 7.0, colors().side, stroke, StrokeKind::Inside);
    let center = rect.center().y;
    icons::paint(
        painter,
        pos2(rect.left() + 17.0, center),
        16.0,
        Icon::Search,
        ink,
    );
    let key = shortcut("K");
    let font = theme::mono(11.0);
    let hint = widgets::text_width(ui, &key, font.clone());
    let at = pos2(rect.right() - 9.0, center);
    widgets::line(
        ui,
        at,
        Align2::RIGHT_CENTER,
        &key,
        font,
        colors().faint,
        hint + 1.0,
    );
    let at = pos2(rect.left() + 33.0, center);
    let width = rect.width() - 33.0 - hint - 18.0;
    widgets::line(
        ui,
        at,
        Align2::LEFT_CENTER,
        name,
        theme::sans(13.0),
        ink,
        width,
    );
    response.clicked()
}
