//! Choosing and editing environments.
use super::{
    fields::{self, Table, padded},
    icons::{self, Icon},
    request::crumbs,
    sidebar::{self, head},
    theme::{self, colors},
    title::separator,
    widgets,
};
use crate::{
    app::{
        Command, GLOBALS, OpenEnvironment, RestmanApp, Subject, Tab, environment_name,
        keep_in_environment,
    },
    sender::changes,
};
use eframe::egui::{
    self, Align2, Color32, Id, Popup, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, WidgetInfo,
    pos2, vec2,
};
use restman_engine::Variables;

/// Requests in these are likely to reach real customers.
fn is_production(name: &str) -> bool {
    let name = name.to_lowercase();
    name == "live" || name.contains("prod")
}

/// The environment in use, in the corner of the status bar. Returns where it
/// ends.
pub(crate) fn picker(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) -> f32 {
    let current = app.environment.and_then(|id| app.environment(id));
    let name = current.map_or_else(|| "No environment".into(), environment_name);
    let font = theme::bold(12.0);
    let width = widgets::text_width(ui, &name, font.clone()).min(200.0);
    let bar = ui.max_rect();
    let rect = bar.with_max_x(bar.left() + 29.0 + width + 11.0);
    let response = ui.interact(rect, Id::unique("environment"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::ComboBox, true, "Environment"));
    let hovered = response.hovered() || response.has_focus();
    let (fill, ink) = match (current.is_some(), hovered) {
        (true, _) if is_production(&name) => (Color32::from_rgb(0xc0, 0x39, 0x2b), Color32::WHITE),
        (true, true) => (colors().accent_hi, colors().on_accent),
        (true, false) => (colors().accent, colors().on_accent),
        (false, true) => (colors().raised, colors().ink),
        (false, false) => (colors().side, colors().dim),
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let at = pos2(rect.left() + 16.0, rect.center().y);
    icons::paint(ui.painter(), at, 13.0, Icon::Variables, ink);
    let at = pos2(rect.left() + 28.0, rect.center().y);
    widgets::line(ui, at, Align2::LEFT_CENTER, &name, font, ink, width + 1.0);
    let response = response.on_hover_text("Switch environment");
    Popup::menu(&response).show(|ui| {
        let choice = |on: bool| if on { Icon::Check } else { Icon::Variables };
        let mut item = |ui: &mut Ui, icon, name: &str, command| {
            if widgets::menu_item(ui, true, Some(icon), name, "").clicked() {
                commands.push(command);
            }
        };
        let icon = choice(app.environment.is_none());
        item(ui, icon, "No environment", Command::UseEnvironment(None));
        for open in app.environments.iter().filter(|open| open.id != GLOBALS) {
            let icon = choice(app.environment == Some(open.id));
            let name = environment_name(open);
            item(ui, icon, &name, Command::UseEnvironment(Some(open.id)));
        }
        separator(ui);
        if let Some(id) = app.environment {
            item(ui, Icon::Pen, "Edit this environment", edit(id));
        }
        item(
            ui,
            Icon::Box,
            "Open environment…",
            Command::ChooseEnvironment,
        );
        item(ui, Icon::Plus, "New environment", Command::NewEnvironment);
    });
    rect.right()
}

/// The environments in the sidebar. One of them shows its variables, where
/// their values can be changed.
pub(crate) fn list(ui: &mut Ui, app: &mut RestmanApp, commands: &mut Vec<Command>) {
    head(ui, "Environments", |ui| {
        let add = widgets::icon_button(ui, Icon::Plus, "Add or open");
        Popup::menu(&add).show(|ui| {
            for (icon, name, command) in [
                (Icon::Plus, "New environment", Command::NewEnvironment),
                (Icon::Box, "Open environment…", Command::ChooseEnvironment),
            ] {
                if widgets::menu_item(ui, true, Some(icon), name, "").clicked() {
                    commands.push(command);
                }
            }
        });
    });
    let mut unfolded = app.unfolded;
    let used = app.environment;
    ScrollArea::vertical()
        .id_salt("environments")
        .auto_shrink(false)
        .show(ui, |ui| {
            // The globals come first in the list, but are looked for least.
            let (globals, others) = app.environments.split_at_mut(1);
            if others.is_empty() {
                let text = "An environment holds values for variables, such as the address of a \
                            test server.";
                sidebar::note(ui, text);
                ui.add_space(8.0);
            }
            for open in others.iter_mut().chain(globals) {
                let is_open = unfolded == Some(open.id);
                if entry(ui, open, is_open, used, commands) {
                    unfolded = (!is_open).then_some(open.id);
                }
                if is_open && values(ui, open) {
                    open.file.dirty = true;
                    for tab in &mut app.tabs {
                        tab.edited |= tab.subject == Subject::Environment(open.id);
                    }
                    ui.ctx().request_repaint();
                }
            }
        });
    app.unfolded = unfolded;
}

/// Returns whether it was clicked, to show or hide the variables.
fn entry(
    ui: &mut Ui,
    open: &OpenEnvironment,
    is_open: bool,
    used: Option<u64>,
    commands: &mut Vec<Command>,
) -> bool {
    let name = if open.id == GLOBALS {
        "Globals".into()
    } else {
        environment_name(open)
    };
    let size = vec2(ui.available_width(), theme::row_height() + 4.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        let name = format!("Values of {name}");
        WidgetInfo::selected(egui::Role::TreeItem, true, is_open, name)
    });
    let line = egui::Stroke::new(1.0, colors().line);
    ui.painter().hline(rect.x_range(), rect.top() + 0.5, line);
    if response.contains_pointer() || response.has_focus() {
        theme::hovered(ui, rect, 0.0);
    }
    let center = rect.center().y;
    let at = pos2(rect.left() + 16.0, center);
    widgets::caret(ui, ui.painter(), at, response.id, is_open, colors().dim);
    let buttons = rect.with_min_x(rect.left() + 80.0);
    let builder = egui::UiBuilder::new()
        .id_salt(("buttons", open.id))
        .max_rect(buttons)
        .layout(egui::Layout::right_to_left(egui::Align::Center));
    let mut child = ui.new_child(builder);
    child.spacing_mut().item_spacing.x = 4.0;
    child.add_space(8.0);
    if used == Some(open.id) {
        widgets::badge(&mut child, "Active", colors().accent_text);
    } else if open.id != GLOBALS {
        let button = egui::Button::new(RichText::new("Use").size(12.0))
            .min_size(vec2(0.0, 22.0))
            .corner_radius(6);
        let button = child.scope(|ui| {
            ui.spacing_mut().interact_size.y = 22.0;
            ui.spacing_mut().button_padding = vec2(9.0, 1.0);
            ui.add(button)
        });
        if theme::named(button.inner, &format!("Use {name}")).clicked() {
            commands.push(Command::UseEnvironment(Some(open.id)));
        }
    }
    if widgets::small_icon(&mut child, Icon::Pen, &format!("Edit {name}")).clicked() {
        commands.push(edit(open.id));
    }
    if open.file.dirty {
        let (dot, _) = child.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter()
            .circle_filled(dot.center(), 4.0, colors().accent);
    }
    let left = rect.left() + 30.0;
    let width = child.min_rect().left() - left - 6.0;
    let at = pos2(left, center);
    let font = theme::bold(13.0);
    widgets::line(
        ui,
        at,
        Align2::LEFT_CENTER,
        &name,
        font,
        colors().ink,
        width,
    );
    response.clicked()
}

/// Returns whether a value was changed.
fn values(ui: &mut Ui, open: &mut OpenEnvironment) -> bool {
    let rows = &mut open.file.document.content.values;
    if !rows.iter().any(|row| row.is_enabled()) {
        sidebar::note(ui, "No variables yet.");
        ui.add_space(6.0);
        return false;
    }
    let mut changed = false;
    let width = ui.available_width();
    let font = theme::mono(12.0);
    let names = rows.iter().filter(|row| row.is_enabled());
    let names = names.map(|row| widgets::text_width(ui, &row.key, font.clone()));
    let names = names.fold(0.0, f32::max).min(width * 0.42);
    for (index, row) in rows.iter_mut().enumerate() {
        if !row.is_enabled() {
            continue;
        }
        let (rect, _) = ui.allocate_exact_size(vec2(width, 27.0), Sense::hover());
        let at = pos2(rect.left() + 16.0, rect.center().y);
        let color = colors().accent_text;
        widgets::line(
            ui,
            at,
            Align2::LEFT_CENTER,
            &row.key,
            font.clone(),
            color,
            names + 1.0,
        );
        let place = Rect::from_min_max(
            pos2(at.x + names + 8.0, rect.top() + 1.0),
            pos2(rect.right() - 10.0, rect.bottom() - 1.0),
        );
        let mut text = row.value_text();
        let id = Id::unique(("value", open.id, index));
        let edit = TextEdit::singleline(&mut text)
            .id(id)
            .font(font.clone())
            .password(row.is_secret())
            .background_color(Color32::TRANSPARENT)
            .margin(vec2(6.0, 3.0))
            .min_size(place.size())
            .align(Align2::LEFT_CENTER)
            .desired_width(place.width());
        let builder = egui::UiBuilder::new().id_salt(id).max_rect(place);
        let mut child = ui.new_child(builder);
        let widgets = &mut child.visuals_mut().widgets;
        widgets.inactive.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.bg_stroke.color = colors().line;
        let field = theme::named(child.add(edit), &format!("Value of {}", row.key));
        if field.changed() {
            row.value = Some(text.into());
            // What was just typed wins over what a script had set.
            open.session.remove(&row.key);
            changed = true;
        }
    }
    ui.add_space(8.0);
    changed
}

fn edit(id: u64) -> Command {
    Command::Show {
        subject: Subject::Environment(id),
        preview: false,
    }
}

pub(crate) fn editor(
    ui: &mut Ui,
    tab: &Tab,
    open: &mut OpenEnvironment,
    variables: &Variables,
) -> bool {
    let id = Id::unique(("environment", tab.id));
    let mut changed = false;
    if open.id == GLOBALS {
        padded(ui, |ui| {
            ui.heading("Globals");
            ui.add_space(3.0);
            ui.weak("Available to every request, whichever environment is in use.");
        });
    } else {
        let mut name = environment_name(open);
        let within = ["Environments".to_owned()];
        if crumbs(ui, id, &within, &mut name, |_| {}) {
            open.file.document.content.name = Some(name);
            changed = true;
        }
        ui.add_space(6.0);
    }
    let rows = &mut open.file.document.content.values;
    let session = &mut open.session;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let before = rows.clone();
        let table = Table::new(id.with("values"), variables);
        let edited = table.show(ui, rows, 90.0, |ui, _, value| {
            let mut secret = value.is_secret();
            let toggled = widgets::checkbox(ui, &mut secret, "Secret").changed();
            if toggled {
                value.kind = Some(if secret { "secret" } else { "default" }.into());
            }
            toggled
        });
        if edited {
            // What was just typed wins over what a script had set.
            let scope = |rows: &Vec<_>| {
                Variables::environment_scope(&restman_collection::Environment {
                    values: rows.clone(),
                    ..Default::default()
                })
            };
            for (key, _) in changes(&scope(&before), &scope(rows)) {
                session.remove(&key);
            }
        }
        let keep = fields::session_values(ui, session);
        changed |= edited || !keep.is_empty();
        keep_in_environment(rows, &keep);
    });
    changed
}
