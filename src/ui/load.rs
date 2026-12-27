//! The Load tab: tests that run, reports of earlier ones, and setting up more.
mod form;
mod report;

use super::{
    icons::{self, Icon},
    sidebar::{head, note},
    theme::{self, colors},
    widgets::{self, area, menu_item},
};
use crate::{
    app::{Command, Intent, LoadCommand, OpenCollection, OpenEnvironment},
    load::{
        console::count,
        figures::amount,
        report::Report,
        sessions::{Loads, Session, State},
    },
};
use eframe::egui::{
    self, Align2, Popup, Rect, ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use restman_engine::Variables;
use std::time::Duration;

const LIST_WIDTH: f32 = 218.0;
/// Below this width, the list makes room for the report.
const NARROW: f32 = 760.0;
const ROW: f32 = 46.0;

/// What a test can be made of.
pub(crate) struct Around<'a> {
    pub(crate) collections: &'a [OpenCollection],
    pub(crate) environments: &'a [OpenEnvironment],
    /// The one in use.
    pub(crate) environment: Option<u64>,
    /// As seen by the collection of the form.
    pub(crate) variables: &'a Variables,
}

pub(crate) fn show(ui: &mut Ui, loads: &mut Loads, around: &Around, commands: &mut Vec<Command>) {
    let space = ui.available_rect_before_wrap();
    let line = Stroke::new(1.0, colors().line);
    let main = if space.width() < NARROW {
        let top = space.with_max_y(space.top() + 35.0);
        area(ui, "load-picker", top, colors().editor, |ui| {
            widgets::strip(ui, |ui| picker(ui, loads, commands));
        });
        space.with_min_y(top.bottom())
    } else {
        let list = space.with_max_x(space.left() + LIST_WIDTH);
        area(ui, "load-list", list, colors().side, |ui| {
            sessions(ui, loads, commands);
        });
        ui.painter()
            .vline(list.right() + 0.5, space.y_range(), line);
        space.with_min_x(list.right() + 1.0)
    };
    area(ui, "load-main", main, colors().editor, |ui| {
        let shown = loads.shown;
        let others = loads.active();
        let Loads {
            sessions,
            view,
            form,
            ..
        } = loads;
        let session = sessions.iter().find(|session| Some(session.id) == shown);
        match (session, form) {
            (Some(session), _) => {
                report::show(ui, session, sessions, view, commands);
            }
            (None, Some(form)) => form::show(ui, form, others, around, commands),
            (None, None) => {
                let text = "Open the collection whose requests you want to send.";
                widgets::empty(ui, "Nothing to test yet", text, |ui| {
                    if ui.button("Open collection…").clicked() {
                        commands.push(Command::ChooseCollection);
                    }
                });
            }
        }
    });
}

/// What to do besides looking at a test, from the right.
fn actions(ui: &mut Ui, loads: &mut Loads, commands: &mut Vec<Command>) {
    let more = widgets::icon_button(ui, Icon::Dots, "More for load tests");
    Popup::menu(&more).show(|ui| {
        if menu_item(ui, true, Some(Icon::Folder), "Open report…", "").clicked() {
            commands.push(Command::Load(LoadCommand::OpenReport));
        }
    });
    if widgets::icon_button(ui, Icon::Plus, "New load test").clicked() {
        loads.show(None);
    }
}

fn sessions(ui: &mut Ui, loads: &mut Loads, commands: &mut Vec<Command>) {
    head(ui, "Load tests", |ui| {
        actions(ui, loads, commands);
    });
    if loads.sessions.is_empty() {
        note(ui, "Tests you start are listed here with their results.");
        return;
    }
    ScrollArea::vertical()
        .id_salt("sessions")
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut chosen = None;
            for (title, running) in [("Running", true), ("Finished", false)] {
                let sessions = loads.sessions.iter();
                let mut sessions = sessions
                    .filter(|session| session.is_running() == running)
                    .peekable();
                if sessions.peek().is_none() {
                    continue;
                }
                let size = vec2(ui.available_width(), 26.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let at = pos2(rect.left() + 14.0, rect.center().y + 1.0);
                let (font, color) = (theme::sans(11.5), colors().faint);
                ui.painter()
                    .text(at, Align2::LEFT_CENTER, title, font, color);
                for session in sessions {
                    if row(ui, session, loads.shown == Some(session.id), commands) {
                        chosen = Some(session.id);
                    }
                }
                ui.add_space(6.0);
            }
            if chosen.is_some() {
                loads.show(chosen);
            }
        });
}

/// One test in the list. Returns whether it was clicked.
fn row(ui: &mut Ui, session: &Session, selected: bool, commands: &mut Vec<Command>) -> bool {
    let report = &session.report;
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (_, _, outcome) = mark(session);
    let name = format!("{}, {outcome}, {}", report.name, when(report));
    response.widget_info(|| WidgetInfo::selected(egui::Role::ListItem, true, selected, &name));
    if selected {
        ui.painter().rect_filled(rect, 0.0, colors().selected);
    }
    if response.hovered() || response.has_focus() {
        theme::hovered(ui, rect, 0.0);
    }
    let first = rect.top() + 16.0;
    show_mark(ui, pos2(rect.left() + 21.0, first), session);
    let left = rect.left() + 36.0;
    let width = rect.right() - 10.0 - left;
    let ink = if selected || response.hovered() {
        colors().ink
    } else {
        colors().dim
    };
    let at = pos2(left, first);
    let font = theme::sans(13.0);
    widgets::line(ui, at, Align2::LEFT_CENTER, &report.name, font, ink, width);
    let time = if session.is_running() {
        clock(report)
    } else {
        when(report)
    };
    let details = match report.users {
        // It never began.
        0 => time,
        users => format!("{} · {time}", count(users as u64, "user")),
    };
    let at = pos2(left, rect.top() + 32.0);
    let (font, color) = (theme::sans(11.5), colors().faint);
    widgets::line(ui, at, Align2::LEFT_CENTER, &details, font, color, width);
    Popup::context_menu(&response).show(|ui| {
        if !session.is_running() && menu_item(ui, true, Some(Icon::Run), "Run again", "").clicked()
        {
            commands.push(Command::Load(LoadCommand::Repeat(session.id)));
        }
        for (name, icon, command) in entries(session) {
            if menu_item(ui, true, Some(icon), name, "").clicked() {
                commands.push(Command::Load(command));
            }
        }
    });
    response.clicked()
}

/// What else to do with a test.
fn entries(session: &Session) -> Vec<(&'static str, Icon, LoadCommand)> {
    let id = session.id;
    if session.is_running() {
        return vec![("Stop", Icon::Cross, LoadCommand::Stop(id))];
    }
    let mut entries = vec![("Settings…", Icon::Gear, LoadCommand::Edit(id))];
    let broken = matches!(session.state, State::Broken(_));
    if !broken {
        entries.push(("Export HTML…", Icon::Download, LoadCommand::ExportPage(id)));
        entries.push(("Export JSON…", Icon::Download, LoadCommand::Export(id)));
    }
    entries.push(if session.foreign || broken {
        ("Remove from the list", Icon::Cross, LoadCommand::Delete(id))
    } else {
        ("Delete…", Icon::Trash, LoadCommand::AskDelete(id))
    });
    entries
}

/// All tests in a menu, where there is no room for the list.
fn picker(ui: &mut Ui, loads: &mut Loads, commands: &mut Vec<Command>) {
    let current = loads.shown.and_then(|id| loads.session(id));
    let name = match current {
        Some(session) => format!("{}, {}", session.report.name, when(&session.report)),
        None => "New load test".into(),
    };
    let mut chosen = None;
    let width = (ui.available_width() - 90.0).min(300.0);
    let combo = egui::ComboBox::from_id_salt("load-sessions")
        .width(width)
        .truncate()
        .selected_text(name)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(loads.shown.is_none(), "New load test")
                .clicked()
            {
                chosen = Some(None);
            }
            for session in &loads.sessions {
                let (_, _, outcome) = mark(session);
                let text = format!("{}, {outcome}", when(&session.report));
                let text = format!("{}: {text}", session.report.name);
                let on = loads.shown == Some(session.id);
                if ui.selectable_label(on, text).clicked() {
                    chosen = Some(Some(session.id));
                }
            }
        });
    theme::named(combo.response, "Load test");
    if let Some(chosen) = chosen {
        loads.show(chosen);
    }
    widgets::rest(ui, |ui| {
        ui.add_space(6.0);
        actions(ui, loads, commands);
    });
}

/// The state of a test as an icon, a color and a word.
fn mark(session: &Session) -> (Icon, egui::Color32, &'static str) {
    match &session.state {
        State::Running(running) if running.stopping.is_some() => {
            (Icon::Load, colors().dim, "stopping")
        }
        State::Running(_) => (Icon::Load, colors().accent_text, "running"),
        State::Broken(_) => (Icon::Warning, colors().bad, "no report"),
        State::Done if session.report.passed => (Icon::Check, colors().ok, "passed"),
        State::Done => (Icon::Cross, colors().bad, "failed"),
    }
}

fn show_mark(ui: &Ui, center: egui::Pos2, session: &Session) {
    let (icon, color, _) = mark(session);
    if session.is_running() {
        // A ring that fills up as the time goes by.
        let report = &session.report;
        let share = report
            .planned_seconds
            .map(|planned| report.seconds / planned.max(0.1));
        let painter = ui.painter();
        painter.circle_stroke(center, 5.5, Stroke::new(2.0, colors().line));
        let share = share.unwrap_or(1.0).clamp(0.02, 1.0) as f32;
        let steps = (share * 32.0).ceil() as usize;
        let points = (0..=steps).map(|step| {
            let turn = share * step as f32 / steps as f32 - 0.25;
            center + 5.5 * egui::Vec2::angled(turn * std::f32::consts::TAU)
        });
        painter.add(egui::Shape::line(points.collect(), Stroke::new(2.0, color)));
        return;
    }
    icons::paint(ui.painter(), center, 14.0, icon, color);
}

/// `2:14 of 6:30`
fn clock(report: &Report) -> String {
    let now = super::chart::clock(report.seconds);
    match report.planned_seconds {
        Some(planned) => format!("{now} of {}", super::chart::clock(planned)),
        None => now,
    }
}

/// `today 10:12`, `yesterday 9:30`, `3 Dec 14:05`
pub(crate) fn when(report: &Report) -> String {
    let zone = jiff::tz::TimeZone::system();
    let started = report.started.to_zoned(zone);
    let today = jiff::Zoned::now().date();
    let time = started.strftime("%H:%M");
    let date = started.date();
    if date == today {
        format!("today {time}")
    } else if today.yesterday().is_ok_and(|yesterday| yesterday == date) {
        format!("yesterday {time}")
    } else if date.year() == today.year() {
        format!("{} {time}", started.strftime("%-d %b"))
    } else {
        format!("{}", started.strftime("%-d %b %Y"))
    }
}

/// What the user agrees to by starting a test.
pub(crate) fn question(intent: &Intent) -> String {
    let users = count(intent.users as u64, "user");
    let hosts = match intent.hosts.as_slice() {
        [] => "servers that are not known yet".into(),
        [host] => host.clone(),
        [hosts @ .., last] => format!("{} and {last}", hosts.join(", ")),
    };
    let time = intent.time.map(|time| format!(" for {}", spoken(time)));
    let time = time.unwrap_or_default();
    match intent.rate {
        Some(rate) => format!(
            "Restman will send requests to {hosts}{time}, starting {} iterations per second \
             as up to {users}.",
            amount(rate)
        ),
        None => format!("Restman will send requests to {hosts} as {users}{time}."),
    }
}

/// `1 hour 30 minutes`
fn spoken(time: Duration) -> String {
    let seconds = time.as_secs_f64().ceil() as u64;
    let parts = [
        (seconds / 3600, "hour"),
        (seconds / 60 % 60, "minute"),
        (seconds % 60, "second"),
    ];
    let parts = parts.into_iter().filter(|(number, _)| *number > 0);
    let parts: Vec<_> = parts.map(|(number, unit)| count(number, unit)).collect();
    parts.join(" ")
}

/// A heading inside the page, with room for something at its right end.
fn heading(ui: &mut Ui, text: &str, right: impl FnOnce(&mut Ui)) {
    ui.add_space(18.0);
    widgets::row(ui, 22.0, |ui| {
        let text = egui::RichText::new(text).font(theme::bold(13.0));
        ui.label(text.color(colors().ink));
        widgets::rest(ui, right);
    });
    ui.add_space(4.0);
}

/// Something to know, with an icon and a colored edge.
fn remark(ui: &mut Ui, icon: Icon, color: egui::Color32, text: &str) {
    let shown = egui::Frame::new()
        .fill(theme::mix(color, colors().editor, 0.09))
        .corner_radius(5)
        .inner_margin(egui::Margin {
            left: 14,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (place, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                icons::paint(ui.painter(), place.center(), 15.0, icon, color);
                let text = egui::RichText::new(text).color(colors().ink);
                ui.add(egui::Label::new(text).wrap());
            });
        });
    let rect = shown.response.rect;
    let edge = Rect::from_min_max(
        rect.left_top() + vec2(0.0, 1.0),
        pos2(rect.left() + 3.0, rect.bottom() - 1.0),
    );
    ui.painter().rect_filled(edge, 1.5, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_what_will_happen() {
        let mut intent = Intent {
            hosts: vec!["a.test".into()],
            unknown: false,
            users: 50,
            rate: None,
            time: Some(Duration::from_secs(3690)),
        };
        assert_eq!(
            question(&intent),
            "Restman will send requests to a.test as 50 users for 1 hour 1 minute 30 seconds."
        );
        intent.hosts.extend(["b.test".into(), "c.test:81".into()]);
        intent.time = None;
        assert!(question(&intent).contains("a.test, b.test and c.test:81 as 50 users."));
        intent.hosts.truncate(1);
        (intent.rate, intent.time) = (Some(1.5), Some(Duration::from_secs(60)));
        assert_eq!(
            question(&intent),
            "Restman will send requests to a.test for 1 minute, starting 1.5 iterations per \
             second as up to 50 users."
        );
    }
}
