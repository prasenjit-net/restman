//! Workbench layout. Components show the app's state, edit documents in place,
//! and return commands for the rest; they never touch files themselves.
mod chart;
mod console;
mod dialog;
mod editor;
mod environment;
mod fields;
mod finder;
mod icons;
mod inspector;
mod load;
mod request;
mod response;
mod runner;
mod settings;
mod sidebar;
mod suggest;
mod syntax;
mod tabs;
pub(crate) mod theme;
mod title;
mod widgets;
mod wire;

use crate::{
    app::{Command, OpenCollection, RestmanApp, Section, Subject, Tab, environment_name},
    format::shortened,
    model::{Place, ancestors, item_at, item_at_mut},
    workspace::Layout as Panes,
};
use eframe::egui::{
    self, Align2, Id, Label, Margin, Order, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use icons::Icon;
use restman_collection::{Item, RequestItem};
use restman_engine::{CookieJar, Tokens, Variables};
use theme::colors;
use widgets::{area, grip};

const TITLE_HEIGHT: f32 = 42.0;
const STATUS_HEIGHT: f32 = 26.0;
const ACTIVITY_WIDTH: f32 = 50.0;
/// The narrowest a request can be shown.
const CENTER_WIDTH: f32 = 400.0;

pub(crate) fn workbench(app: &mut RestmanApp, ui: &mut Ui, commands: &mut Vec<Command>) {
    let ctx = ui.ctx().clone();
    theme::begin_frame(&ctx, &app.settings.appearance);
    dialog::show(app, &ctx, commands);
    finder::show(app, &ctx, commands);

    // The panes lie on one backplate, a point apart from each other.
    let window = ctx.content_rect();
    ui.set_clip_rect(window);
    theme::backplate(ui, window);
    let title = window.with_max_y(window.top() + TITLE_HEIGHT);
    let status = window.with_min_y(window.bottom() - STATUS_HEIGHT);
    let middle = Rect::from_min_max(
        pos2(window.left(), title.bottom() + 1.0),
        pos2(window.right(), status.top() - 1.0),
    );
    area(ui, "title", title, colors().chrome, |ui| {
        title::show(ui, app, commands);
    });
    area(ui, "status", status, colors().chrome, |ui| {
        status_bar(ui, app, commands);
    });
    let activity = middle.with_max_x(middle.left() + ACTIVITY_WIDTH);
    area(ui, "activity", activity, colors().chrome, |ui| {
        activity_bar(ui, app, commands);
    });

    let mut center = middle.with_min_x(activity.right() + 1.0);
    let panes = app.layout;
    let code_width = panes.code_width.clamp(240.0, 620.0);
    let side_width = panes.sidebar_width.clamp(190.0, 460.0);
    // It has nothing to say about load tests, whose reports need the room.
    let code = panes.code && app.tab().is_none_or(|tab| tab.subject != Subject::Load);
    app.squeezed = code && center.width() - side_width - code_width - 2.0 < CENTER_WIDTH;
    let code = code.then(|| {
        // At the smallest window size, the code still leaves room for the rest.
        let width = code_width.min(center.width() - 320.0);
        let pane = center.with_min_x(center.right() - width);
        center.max.x = pane.left() - 1.0;
        pane
    });
    let side = (panes.sidebar && !app.squeezed).then(|| {
        let pane = center.with_max_x(center.left() + side_width);
        center.min.x = pane.right() + 1.0;
        pane
    });
    if let Some(rect) = side {
        area(ui, "sidebar", rect, colors().side, |ui| {
            sidebar::show(ui, app, commands);
        });
    }
    if let Some(rect) = code {
        area(ui, "code", rect, colors().side, |ui| {
            inspector::show(ui, app, commands);
        });
    }
    let tab_strip = center.with_max_y(center.top() + tabs::HEIGHT);
    area(ui, "tabs", tab_strip, colors().chrome, |ui| {
        tabs::show(ui, app, commands);
    });
    let mut work = center.with_min_y(tab_strip.bottom() + 1.0);
    let console = panes.console.then(|| {
        let height = panes.console_height.clamp(90.0, middle.height() * 0.7);
        let pane = work.with_min_y(work.bottom() - height);
        work.max.y = pane.top() - 1.0;
        pane
    });
    if let Some(rect) = console {
        area(ui, "console", rect, colors().editor, |ui| {
            console::show(ui, app, commands);
        });
    }
    area(ui, "work", work, colors().editor, |ui| {
        content(ui, app, commands);
    });

    // Last, so that they are above the panes they divide.
    let default = Panes::default();
    if let Some(pane) = side {
        let place = Rect::from_x_y_ranges(pane.right() - 3.0..=pane.right() + 4.0, pane.y_range());
        let grip = grip(ui, "sidebar", place, true);
        resize(
            &grip,
            &mut app.layout.sidebar_width,
            default.sidebar_width,
            commands,
            |at| (at.x - pane.left()).clamp(190.0, 460.0),
        );
    }
    if let Some(pane) = code {
        let place = Rect::from_x_y_ranges(pane.left() - 4.0..=pane.left() + 3.0, pane.y_range());
        let grip = grip(ui, "code", place, true);
        resize(
            &grip,
            &mut app.layout.code_width,
            default.code_width,
            commands,
            |at| (pane.right() - at.x).clamp(240.0, 620.0),
        );
    }
    if let Some(pane) = console {
        let place = Rect::from_x_y_ranges(pane.x_range(), pane.top() - 4.0..=pane.top() + 3.0);
        let grip = grip(ui, "console", place, false);
        resize(
            &grip,
            &mut app.layout.console_height,
            default.console_height,
            commands,
            |at| (pane.bottom() - at.y).clamp(90.0, middle.height() * 0.7),
        );
    }
    theme::lamp(ui);
    toasts(app, &ctx, status.top(), commands);
}

/// Follow a grip; a double click goes back to the usual size.
fn resize(
    grip: &egui::Response,
    size: &mut f32,
    default: f32,
    commands: &mut Vec<Command>,
    at: impl Fn(egui::Pos2) -> f32,
) {
    if grip.double_clicked() {
        *size = default;
        commands.push(Command::KeepLayout);
    } else if grip.dragged()
        && let Some(pointer) = grip.interact_pointer_pos()
    {
        *size = at(pointer);
    } else if grip.drag_stopped() {
        commands.push(Command::KeepLayout);
    }
}

fn activity_bar(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    use crate::app::SidebarView;
    let rect = ui.max_rect();
    let button = |ui: &Ui, y: f32, icon, name: &str, on: bool| {
        let place = Rect::from_center_size(pos2(rect.center().x, y), vec2(40.0, 40.0));
        let response = ui.interact(place, ui.scope_id().with(name), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
        if on {
            ui.painter().rect_filled(place, 9.0, colors().selected);
        }
        let hovered = response.hovered() || response.has_focus();
        let color = match (on, hovered) {
            (true, _) => colors().accent_text,
            (false, true) => colors().ink,
            (false, false) => colors().faint,
        };
        let grown = ui.ctx().animate_bool_with_time(response.id, hovered, 0.15);
        let size = 21.0 * (1.0 + 0.1 * grown);
        icons::paint(ui.painter(), place.center(), size, icon, color);
        let tip = egui::Tooltip::for_enabled(&response);
        tip.gap(8.0).show(|ui| ui.label(name));
        response.clicked()
    };
    let shown = app.layout.sidebar && !app.squeezed;
    let mut y = rect.top() + 26.0;
    for (view, icon, name) in [
        (SidebarView::Collections, Icon::Box, "Collections"),
        (SidebarView::Environments, Icon::Variables, "Environments"),
        (SidebarView::History, Icon::Clock, "History"),
    ] {
        let on = shown && app.sidebar == view;
        if button(ui, y, icon, name, on) {
            commands.push(if on {
                Command::ToggleSidebar
            } else {
                Command::ShowSidebar(view)
            });
        }
        y += 44.0;
    }
    let running = app.tab().is_some_and(|tab| tab.subject == Subject::Runner);
    if !app.collections.is_empty() && button(ui, y, Icon::Run, "Runner", running) {
        commands.push(Command::Show {
            subject: Subject::Runner,
            preview: false,
        });
    }
    y += 44.0;
    let testing = app.tab().is_some_and(|tab| tab.subject == Subject::Load);
    let known = !app.collections.is_empty() || !app.loads.sessions.is_empty();
    if known && button(ui, y, Icon::Load, "Load tests", testing) {
        commands.push(Command::Show {
            subject: Subject::Load,
            preview: false,
        });
    }
    if app.loads.active() > 0 {
        // Something is going on, whatever tab is open.
        let at = pos2(rect.center().x + 10.0, y - 10.0);
        ui.painter().circle_filled(at, 5.5, colors().chrome);
        ui.painter().circle_filled(at, 3.5, colors().accent);
    }
    if button(ui, rect.bottom() - 26.0, Icon::Gear, "Settings", false) {
        commands.push(Command::AskSettings);
    }
}

fn status_bar(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let rect = ui.max_rect();
    let entry = |ui: &Ui, x: f32, right: bool, icon: Option<Icon>, text: &str, name: &str| {
        let text_width = widgets::text_width(ui, text, theme::sans(12.0));
        let width = 20.0 + text_width + if icon.is_some() { 19.0 } else { 0.0 };
        let left = if right { x - width } else { x };
        let place = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
        let response = ui.interact(place, ui.scope_id().with(name), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let color = if response.hovered() || response.has_focus() {
            colors().ink
        } else {
            colors().dim
        };
        let mut at = pos2(place.left() + 10.0, place.center().y);
        if let Some(icon) = icon {
            icons::paint(ui.painter(), at + vec2(6.5, 0.0), 13.0, icon, color);
            at.x += 19.0;
        }
        let align = Align2::LEFT_CENTER;
        widgets::line(
            ui,
            at,
            align,
            text,
            theme::sans(12.0),
            color,
            text_width + 1.0,
        );
        response
    };
    let mut left = environment::picker(ui, app, commands);
    if let Some(open) = app.current() {
        let count = open.content().requests().len();
        let noun = if count == 1 { "request" } else { "requests" };
        let mut text = format!("{count} {noun}");
        if app.collections.len() > 1 {
            text = format!("{}: {text}", shortened(open.content().name(), 30));
        }
        let place = match &open.file.path {
            Some(path) => path.display().to_string(),
            None => "Not saved yet".into(),
        };
        let response = entry(ui, left, false, Some(Icon::Box), &text, &text);
        left = response.rect.right();
        if response.on_hover_text(place).clicked() {
            commands.push(Command::Show {
                subject: Subject::Item(Place::root(open.id)),
                preview: false,
            });
        }
    }

    let (icon, text) = if theme::is_light() {
        (Icon::Sun, "Light")
    } else {
        (Icon::Moon, "Dark")
    };
    let theme = entry(ui, rect.right(), true, Some(icon), text, "Theme");
    if theme.clicked() {
        commands.push(Command::SwitchTheme);
    }
    // Replies have a section called Console as well.
    let name = "Show or hide the console";
    let console = entry(
        ui,
        theme.rect.left(),
        true,
        Some(Icon::Prompt),
        "Console",
        name,
    );
    if console.clicked() {
        commands.push(Command::ToggleConsole);
    }
    if let Some(last) = app.history.entries.last() {
        let outcome = match last.status {
            Some(status) => format!("{status}, {} ms", last.milliseconds),
            None => "failed".into(),
        };
        let text = format!("Last request {outcome}");
        let width = widgets::text_width(ui, &text, theme::sans(12.0)) + 20.0;
        if console.rect.left() - width > left
            && entry(ui, console.rect.left(), true, None, &text, "Last request").clicked()
        {
            commands.push(Command::ShowSidebar(crate::app::SidebarView::History));
        }
    }
}

fn toasts(app: &mut RestmanApp, ctx: &egui::Context, bottom: f32, commands: &mut Vec<Command>) {
    let mut offset = 0.0;
    for (index, toast) in app.toasts.iter_mut().enumerate().rev() {
        let age = toast.shown.elapsed();
        let arrived = (age.as_secs_f32() / 0.18).min(1.0);
        let window = ctx.content_rect();
        let place = pos2(
            window.right() - 16.0 + 16.0 * (1.0 - arrived),
            bottom - 14.0 - offset,
        );
        let mut deleted = app.deleted.iter().map(|deleted| deleted.id);
        let undo = toast.undo.filter(|undo| deleted.any(|id| id == *undo));
        // Not its position in the list: a button must stay the same while clicked.
        let id = match toast.undo {
            Some(undo) => Id::unique(("undo", undo)),
            None => Id::unique(("toast", index)),
        };
        let shown = egui::Area::new(id)
            .order(Order::Tooltip)
            .interactable(undo.is_some())
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(place)
            .show(ctx, |ui| {
                ui.multiply_opacity(arrived);
                let frame = theme::floating(Margin::symmetric(14, 9)).corner_radius(7);
                let response = frame.show(ui, |ui| {
                    ui.set_max_width(420.0);
                    ui.horizontal(|ui| {
                        ui.add(Label::new(&toast.text).wrap_mode(egui::TextWrapMode::Extend));
                        if let Some(undo) = undo {
                            ui.add_space(6.0);
                            if ui.button("Undo").clicked() {
                                commands.push(Command::UndoDelete(undo));
                            }
                        }
                    });
                });
                let rect = response.response.rect;
                let edge = rect.with_max_x(rect.left() + 3.0).shrink2(vec2(0.0, 4.0));
                ui.painter().rect_filled(edge, 1.5, colors().accent);
            });
        let rect = shown.response.rect;
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        if undo.is_some() && pointer.is_some_and(|pointer| rect.contains(pointer)) {
            toast.held = Some(std::time::Instant::now());
        }
        offset += rect.height() + 8.0;
        if arrived < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(toast.left());
        }
    }
}

/// The method, for requests, and the name of a tab.
fn describe(app: &RestmanApp, subject: &Subject) -> (String, String) {
    match subject {
        Subject::Environment(id) => {
            let name = app.environment(*id).map(environment_name);
            (String::new(), name.unwrap_or_default())
        }
        Subject::Draft(_) => {
            let Some(item) = app.request(subject) else {
                return Default::default();
            };
            let name = item.name.clone().unwrap_or_default();
            (item.request.method().to_owned(), name)
        }
        Subject::Runner => (String::new(), "Runner".into()),
        Subject::Load => (String::new(), "Load".into()),
        Subject::Item(place) => {
            let Some(open) = app.collection(place.collection) else {
                return Default::default();
            };
            match item_at(&open.content().item, &place.path) {
                Some(item @ Item::Request(request)) => {
                    (request.request.method().to_owned(), item.name().to_owned())
                }
                Some(item) => (String::new(), item.name().to_owned()),
                None => (String::new(), open.content().name().to_owned()),
            }
        }
    }
}

fn error_banner(ui: &mut Ui, error: &str, commands: &mut Vec<Command>) {
    let shown = egui::Frame::new()
        .fill(theme::mix(colors().bad, colors().editor, 0.12))
        .inner_margin(Margin::symmetric(14, 7))
        .show(ui, |ui| {
            // As tall as the message, however many lines it takes.
            ui.horizontal_top(|ui| {
                let width = ui.available_width() - 34.0;
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(2.0);
                    ui.add(Label::new(RichText::new(error).color(colors().bad)).wrap());
                });
                if widgets::close_button(ui, "Dismiss").clicked() {
                    commands.push(Command::DismissError);
                }
            });
        });
    let rect = shown.response.rect;
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, line);
}

fn content(ui: &mut Ui, app: &mut RestmanApp, commands: &mut Vec<Command>) {
    if let Some(error) = app.error.clone() {
        error_banner(ui, &error, commands);
    }
    let variables = app.variables();
    let RestmanApp {
        collections,
        environments,
        tabs,
        active,
        cookies,
        tokens,
        token_request,
        drafts,
        runner,
        runner_view,
        loads,
        environment,
        layout,
        preview,
        ..
    } = app;
    let Some(tab) = tabs.get_mut(*active) else {
        welcome(ui, !collections.is_empty(), commands);
        return;
    };
    let session = Session {
        cookies,
        tokens,
        requesting_token: token_request.is_some(),
    };
    let mut page = Page {
        layout,
        address: preview.as_ref().map_or("", |preview| &preview.url),
        within: Vec::new(),
        inherited: String::new(),
        variables: &variables,
        session: &session,
        requests: Vec::new(),
    };
    // Only scripts need them.
    let requests = |open: &OpenCollection| -> Vec<String> {
        let requests = open.content().requests().into_iter();
        requests.filter_map(|item| item.name.clone()).collect()
    };
    let scripting = matches!(tab.section, Section::PreRequest | Section::Tests);
    let mut changed = false;
    match tab.subject.clone() {
        Subject::Environment(id) => {
            if let Some(open) = environments.iter_mut().find(|open| open.id == id) {
                changed = environment::editor(ui, tab, open, &variables);
                open.file.dirty |= changed;
            }
        }
        Subject::Draft(id) => {
            if let Some(draft) = drafts.iter_mut().find(|draft| draft.id == id) {
                let several = collections.len() > 1;
                let mut open = collections.iter();
                let open = open.find(|open| Some(open.id) == draft.collection);
                page.within = vec![match open {
                    Some(open) if several => format!("Draft for {}", open.content().name()),
                    _ => "Drafts".into(),
                }];
                if let Some(open) = open.filter(|_| scripting) {
                    page.requests = requests(open);
                }
                page.inherited = match open {
                    Some(open) => request::inherited_text(open, &[]),
                    None => "There is no collection to inherit from, so nothing is sent.".into(),
                };
                changed = request_tab(ui, tab, &mut draft.item, page, commands);
                draft.changed |= changed;
            }
        }
        Subject::Runner => {
            let mut open = collections.iter();
            if let Some(open) = open.find(|open| open.id == runner.scope.collection) {
                runner::show(
                    ui,
                    runner,
                    runner_view,
                    open.content(),
                    layout,
                    cookies,
                    commands,
                );
            }
        }
        Subject::Load => {
            let around = load::Around {
                collections,
                environments,
                environment: *environment,
                variables: &variables,
            };
            load::show(ui, loads, &around, commands);
        }
        Subject::Item(place) => {
            let mut open = collections.iter_mut();
            let Some(open) = open.find(|open| open.id == place.collection) else {
                return;
            };
            if scripting {
                page.requests = requests(open);
            }
            page.within = ancestors(open.content(), &place.path);
            page.inherited = request::inherited_text(open, &place.path);
            let item = item_at_mut(&mut open.file.document.content.item, &place.path);
            changed = if let Some(Item::Request(item)) = item {
                request_tab(ui, tab, item, page, commands)
            } else {
                request::container(ui, tab, &place, open, &page, commands)
            };
            open.file.dirty |= changed;
        }
    }
    tab.preview &= !changed;
    tab.edited |= changed;
    if changed {
        // The code and the resolved address follow in the next frame.
        ui.ctx().request_repaint();
    }
}

/// What requests share while the app is open.
pub(crate) struct Session<'a> {
    pub(crate) cookies: &'a CookieJar,
    pub(crate) tokens: &'a Tokens,
    /// An access token is on its way.
    pub(crate) requesting_token: bool,
}

/// What surrounds the request, folder or collection in a tab.
pub(crate) struct Page<'a> {
    pub(crate) layout: &'a mut Panes,
    /// The address with its variables filled in.
    pub(crate) address: &'a str,
    /// The names of the collection and folders it is in.
    pub(crate) within: Vec<String>,
    /// What auth it inherits, in words.
    pub(crate) inherited: String,
    pub(crate) variables: &'a Variables,
    pub(crate) session: &'a Session<'a>,
    /// The names of the requests in the collection, where scripts are shown.
    pub(crate) requests: Vec<String>,
}

/// A request, the wire, and its response.
fn request_tab(
    ui: &mut Ui,
    tab: &mut Tab,
    item: &mut RequestItem,
    page: Page,
    commands: &mut Vec<Command>,
) -> bool {
    let rect = ui.max_rect();
    let tint = theme::mix(
        theme::method_color(item.request.method()),
        colors().editor,
        0.15,
    );
    let top = rect.with_max_y((rect.top() + 150.0).min(rect.bottom()));
    if ui.cursor().top() < rect.top() + 1.0 {
        theme::gradient(ui.painter(), top, tint, colors().editor);
    }
    let mut changed = request::address(ui, tab, item, &page, commands);
    let space = ui.available_rect_before_wrap();
    let (upper, wire, lower) = wire::split(space, page.layout);
    area(ui, "request", upper, egui::Color32::TRANSPARENT, |ui| {
        changed |= request::sections(ui, tab, item, &page, commands);
    });
    area(ui, "response", lower, colors().editor, |ui| {
        response::show(ui, tab, page.session.cookies, commands);
    });
    wire::show(ui, wire, space, tab, page.layout, commands);
    changed
}

fn welcome(ui: &mut Ui, has_collection: bool, commands: &mut Vec<Command>) {
    let rect = ui.available_rect_before_wrap();
    wire::sketch(
        ui,
        rect.center_top() + vec2(0.0, rect.height() * 0.42 - 60.0),
    );
    let new_request = |ui: &mut Ui, commands: &mut Vec<Command>| {
        if ui.button("New request").clicked() {
            commands.push(Command::Add {
                parent: None,
                folder: false,
            });
        }
    };
    if has_collection {
        let text = "Pick one from Collections, or start a new one.";
        widgets::empty(ui, "No request open", text, |ui| {
            centered(ui, |ui| {
                new_request(ui, commands);
                if ui.button("Search").clicked() {
                    commands.push(Command::OpenFinder);
                }
            });
        });
        return;
    }
    let text = "Open a Postman v2.1 collection, or start a new one.";
    widgets::empty(ui, "Restman", text, |ui| {
        centered(ui, |ui| {
            if widgets::primary(ui, true, "Open collection…").clicked() {
                commands.push(Command::ChooseCollection);
            }
            if ui.button("New collection").clicked() {
                commands.push(Command::NewCollection);
            }
            new_request(ui, commands);
        });
    });
}

/// Buttons in a row in the middle, as wide as they were in the last frame.
fn centered(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with("centered");
    let known = ui.data(|data| data.get_temp::<f32>(id));
    widgets::row(ui, 28.0, |ui| {
        ui.add_space(((ui.available_width() - known.unwrap_or(200.0)) / 2.0).max(0.0));
        let left = ui.cursor().left();
        content(ui);
        let width = ui.cursor().left() - ui.spacing().item_spacing.x - left;
        if known.is_none_or(|known| (known - width).abs() > 0.5) {
            ui.data_mut(|data| data.insert_temp(id, width));
            ui.ctx().request_repaint();
        }
    });
}
