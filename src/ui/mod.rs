//! Workbench layout. Components show the app's state, edit documents in place,
//! and return commands for the rest; they never touch files themselves.
mod console;
mod dialog;
mod environment;
mod fields;
mod request;
mod response;
mod runner;
mod settings;
mod sidebar;
mod syntax;
pub(crate) mod theme;

use crate::{
    app::{Command, RestmanApp, Subject, Tab, environment_name},
    model::{item_at, item_at_mut},
};
use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, FontId, Frame, Label, Layout, Margin, Panel,
    RichText, ScrollArea, Sense, Ui, vec2,
};
use restman_collection::{Item, RequestItem};
use restman_engine::{CookieJar, Tokens, Variables};

pub(crate) fn workbench(app: &mut RestmanApp, ui: &mut Ui, commands: &mut Vec<Command>) {
    dialog::show(app, &ui.ctx().clone(), commands);
    Panel::bottom("status")
        .exact_size(22.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme::STATUS)
                .inner_margin(Margin::symmetric(8, 0)),
        )
        .show(ui, |ui| status_bar(app, ui, commands));
    Panel::left("collections")
        .default_size(280.0)
        .size_range(180.0..=520.0)
        .resizable(true)
        .show_separator_line(false)
        .frame(Frame::new().fill(theme::CANVAS).inner_margin(Margin {
            right: 2,
            ..Margin::ZERO
        }))
        .show(ui, |ui| {
            theme::surface(theme::PANEL).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                sidebar::show(ui, app, commands);
            });
        });
    if app.show_console {
        Panel::bottom("console")
            .default_size(200.0)
            .size_range(80.0..=600.0)
            .resizable(true)
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::CANVAS).inner_margin(Margin {
                top: 3,
                ..Margin::ZERO
            }))
            .show(ui, |ui| pane(ui, |ui| console::show(ui, app, commands)));
    }
    CentralPanel::default()
        .frame(Frame::new().fill(theme::CANVAS))
        .show(ui, |ui| {
            tab_bar(ui, app, commands);
            content(ui, app, commands);
        });
}

fn status_bar(app: &RestmanApp, ui: &mut Ui, commands: &mut Vec<Command>) {
    let text = |text: String| {
        RichText::new(text)
            .size(theme::META_SIZE)
            .color(Color32::WHITE)
    };
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let button = egui::Button::new(text("Console".into())).fill(Color32::TRANSPARENT);
        let button = ui.add(button).on_hover_text("Everything sent and logged");
        // Replies have a section called Console as well.
        if theme::named(button, "Show or hide the console").clicked() {
            commands.push(Command::ToggleConsole);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let Some(open) = &app.collection else {
                ui.label(text("No collection open".into()));
                return;
            };
            let count = open.content().requests().len();
            let noun = if count == 1 { "request" } else { "requests" };
            ui.label(text(format!("{count} {noun}")));
            let path = match &open.file.path {
                Some(path) => path.display().to_string(),
                None => "Not saved yet".into(),
            };
            ui.add(Label::new(text(path)).truncate());
        });
    });
}

const TAB_HEIGHT: f32 = 32.0;

fn tab_bar(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), TAB_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.add_space(8.0);
            environment::picker(ui, app, commands);
            ui.add_space(8.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ScrollArea::horizontal()
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        for (index, open) in app.tabs.iter().enumerate() {
                            tab(ui, app, index, open, commands);
                        }
                    });
            });
        },
    );
}

fn tab(ui: &mut Ui, app: &RestmanApp, index: usize, tab: &Tab, commands: &mut Vec<Command>) {
    let (method, name) = describe(app, &tab.subject);
    let active = index == app.active;
    let mut font = FontId::proportional(12.5);
    if tab.preview {
        // There is no italic font; a smaller size sets previews apart.
        font.size = 11.5;
    }
    let mut job =
        egui::text::LayoutJob::simple_singleline(name.clone(), font, Color32::PLACEHOLDER);
    job.wrap = egui::text::TextWrapping::truncate_at_width(170.0);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let badge = if method.is_empty() { 0.0 } else { 38.0 };
    let width = 12.0 + badge + galley.size().x + 30.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, TAB_HEIGHT), Sense::click());
    response.widget_info(|| {
        let label = format!("{name} tab");
        egui::WidgetInfo::selected(egui::Role::Tab, true, active, label)
    });
    if active && !ui.clip_rect().contains_rect(rect) && !response.hovered() {
        response.scroll_to_me(None);
    }
    let fill = match active {
        true => theme::BG,
        false if response.hovered() => theme::HOVER,
        false => theme::CANVAS,
    };
    let corners = egui::CornerRadius {
        nw: 5,
        ne: 5,
        ..Default::default()
    };
    ui.painter().rect_filled(rect, corners, fill);
    let center = rect.center().y;
    let left = rect.left() + 12.0;
    ui.painter().text(
        egui::pos2(left, center),
        Align2::LEFT_CENTER,
        theme::short_method(&method),
        FontId::monospace(10.0),
        theme::method_color(&method),
    );
    let color = if active { theme::BRIGHT } else { theme::MUTED };
    let top = center - galley.size().y / 2.0;
    ui.painter()
        .galley(egui::pos2(left + badge, top), galley, color);
    let button =
        egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, center), vec2(18.0, 18.0));
    let close = ui.interact(button, response.id.with("close"), Sense::click());
    close.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Close {name}"))
    });
    if close.hovered() {
        ui.painter().rect_filled(button, 3.0, theme::PANEL);
    }
    if active || response.hovered() || close.hovered() {
        theme::cross(ui.painter(), button.center());
    }
    if close.clicked() || response.middle_clicked() {
        commands.push(Command::CloseTab(index));
    } else if response.clicked() {
        commands.push(Command::Activate(index));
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
        Subject::Item(path) => {
            let Some(open) = &app.collection else {
                return Default::default();
            };
            match item_at(&open.content().item, path) {
                Some(item @ Item::Request(request)) => {
                    (request.request.method().to_owned(), item.name().to_owned())
                }
                Some(item) => (String::new(), item.name().to_owned()),
                None => (String::new(), open.content().name().to_owned()),
            }
        }
    }
}

fn content(ui: &mut Ui, app: &mut RestmanApp, commands: &mut Vec<Command>) {
    if let Some(error) = app.error.clone() {
        Frame::new()
            .fill(theme::PANEL)
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                // As tall as the message, however many lines it takes.
                ui.horizontal_top(|ui| {
                    let width = ui.available_width() - 30.0;
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.add(Label::new(RichText::new(error).color(theme::ERROR)).wrap());
                    });
                    if theme::close_button(ui, "Dismiss").clicked() {
                        commands.push(Command::DismissError);
                    }
                });
            });
    }
    let variables = app.variables();
    let RestmanApp {
        collection,
        environments,
        tabs,
        active,
        cookies,
        tokens,
        token_request,
        drafts,
        runner,
        runner_view,
        ..
    } = app;
    let Some(tab) = tabs.get_mut(*active) else {
        theme::surface(theme::BG).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            welcome(ui, collection.is_some(), commands);
        });
        return;
    };
    let session = Session {
        cookies,
        tokens,
        requesting_token: token_request.is_some(),
    };
    let mut changed = false;
    match (tab.subject.clone(), collection) {
        (Subject::Environment(id), _) => {
            if let Some(open) = environments.iter_mut().find(|open| open.id == id) {
                pane(ui, |ui| {
                    changed = environment::editor(ui, tab, open, &variables)
                });
                open.file.dirty |= changed;
            }
        }
        (Subject::Draft(id), collection) => {
            let inherited = match collection {
                Some(open) => request::inherited_text(open, &[]),
                None => "There is no collection to inherit from, so nothing is sent.".into(),
            };
            if let Some(draft) = drafts.iter_mut().find(|draft| draft.id == id) {
                changed = request_tab(
                    ui,
                    tab,
                    &mut draft.item,
                    &inherited,
                    &variables,
                    &session,
                    commands,
                );
                draft.changed |= changed;
            }
        }
        (Subject::Runner, Some(open)) => {
            runner::show(ui, runner, runner_view, open.content(), cookies, commands);
        }
        (Subject::Item(path), Some(open)) => {
            let inherited = request::inherited_text(open, &path);
            let item = item_at_mut(&mut open.file.document.content.item, &path);
            if let Some(Item::Request(item)) = item {
                changed = request_tab(ui, tab, item, &inherited, &variables, &session, commands);
            } else {
                pane(ui, |ui| {
                    changed =
                        request::container(ui, tab, &path, open, &variables, &session, commands)
                });
            }
            open.file.dirty |= changed;
        }
        (Subject::Item(_) | Subject::Runner, None) => {}
    }
    tab.preview &= !changed;
}

/// What requests share while the app is open.
pub(crate) struct Session<'a> {
    pub(crate) cookies: &'a CookieJar,
    pub(crate) tokens: &'a Tokens,
    /// An access token is on its way.
    pub(crate) requesting_token: bool,
}

/// A request with its response below.
fn request_tab(
    ui: &mut Ui,
    tab: &mut Tab,
    item: &mut RequestItem,
    inherited: &str,
    variables: &Variables,
    session: &Session,
    commands: &mut Vec<Command>,
) -> bool {
    lower_pane(ui, "response", |ui| {
        response::show(ui, tab, session.cookies, commands)
    });
    let mut changed = false;
    pane(ui, |ui| {
        changed = request::address(ui, tab, item, variables, commands);
        ui.add_space(8.0);
        changed |= request::sections(ui, tab, item, inherited, variables, session, commands);
    });
    changed
}

/// The resizable lower part of a tab.
fn lower_pane(ui: &mut Ui, id: &str, content: impl FnOnce(&mut Ui)) {
    let height = ui.available_height();
    Panel::bottom(id.to_owned())
        .default_size(height * 0.45)
        .size_range(90.0..=(height - 150.0).max(100.0))
        .resizable(true)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            top: 3,
            ..Margin::ZERO
        }))
        .show(ui, |ui| pane(ui, content));
}

fn pane(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    theme::surface(theme::BG)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            content(ui);
        });
}

fn welcome(ui: &mut Ui, has_collection: bool, commands: &mut Vec<Command>) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.32);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.heading("Restman");
        if has_collection {
            ui.weak("Select a request on the left, or add one.");
            return;
        }
        ui.weak("Open a Postman v2.1 collection, or start a new one.");
        if ui.button("Open collection…").clicked() {
            commands.push(Command::ChooseCollection);
        }
        if ui.button("New collection").clicked() {
            commands.push(Command::NewCollection);
        }
        if ui.button("New request").clicked() {
            commands.push(Command::Add {
                parent: Vec::new(),
                folder: false,
            });
        }
    });
}
