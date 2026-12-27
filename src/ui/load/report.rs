//! A load test's numbers, while it runs and afterwards.
use super::{Icon, clock, heading, mark, remark, when};
use crate::{
    app::{Command, LoadCommand},
    load::{
        console::{count, grouped, rounded, time},
        report::{Failure, Kind, Moment, Reason, Report, Request},
        sessions::{Column, Section, Session, State, View},
    },
    runner::bytes,
    ui::{
        chart::{self, Chart, Histogram, Look, Series},
        icons, response,
        theme::{self, colors},
        widgets::{self, menu_item},
    },
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Label, Layout, Popup, Rect, Response, RichText,
    ScrollArea, Sense, Spinner, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use std::time::Duration;

/// Left and right of everything.
const MARGIN: f32 = 18.0;
/// The least a tile needs.
const TILE: f32 = 132.0;

pub(super) fn show(ui: &mut Ui, session: &Session, view: &mut View, commands: &mut Vec<Command>) {
    let margin = egui::Margin::symmetric(MARGIN as i8, 0);
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.add_space(14.0);
        head(ui, session, commands);
    });
    let report = &session.report;
    let empty = report.timeline.is_empty() && report.total.count == 0;
    match &session.state {
        State::Broken(reason) if empty => {
            widgets::empty(ui, "The test did not take place", reason, |_| {});
            return;
        }
        State::Running(_) if empty => {
            widgets::empty(ui, "", "Getting the users ready.", |ui| {
                ui.add(Spinner::new().size(18.0).color(colors().accent_text));
            });
            return;
        }
        _ => {}
    }
    ScrollArea::vertical()
        .id_salt(("report", session.id))
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                page(ui, session, view);
                ui.add_space(24.0);
            });
        });
}

/// Name, outcome and what to do.
fn head(ui: &mut Ui, session: &Session, commands: &mut Vec<Command>) {
    let report = &session.report;
    widgets::row(ui, 30.0, |ui| {
        widgets::rest(ui, |ui| {
            buttons(ui, session, commands);
            ui.with_layout(Layout::left_to_right(egui::Align::Center), |ui| {
                let (_, color, outcome) = mark(session);
                let badge = capitalized(outcome);
                let badge_width = widgets::text_width(ui, &badge, theme::bold(12.0)) + 18.0;
                let room = (ui.available_width() - badge_width - 12.0).max(40.0);
                let font = theme::bold(17.0);
                let width = widgets::text_width(ui, &report.name, font.clone()) + 1.0;
                let size = vec2(width.min(room), 24.0);
                let (place, name) = ui.allocate_exact_size(size, Sense::hover());
                name.widget_info(|| {
                    WidgetInfo::labeled(egui::Role::Heading, true, report.name.as_str())
                });
                let at = place.left_center();
                let align = Align2::LEFT_CENTER;
                widgets::line(ui, at, align, &report.name, font, colors().ink, size.x);
                ui.add_space(4.0);
                widgets::badge(ui, &badge, color);
            });
        });
    });
    ui.add_space(3.0);
    let mut facts = Vec::new();
    match report.hosts.as_slice() {
        [] => {}
        [host] => facts.push(host.clone()),
        [host, others @ ..] => facts.push(format!("{host} and {} more", others.len())),
    }
    if report.users > 0 {
        facts.push(report.outline());
    }
    if session.is_running() {
        facts.push(clock(report));
    } else {
        facts.push(when(report));
        if report.stopped {
            let after = chart::clock(report.seconds);
            facts.push(format!("stopped after {after}"));
        }
    }
    let size = vec2(ui.available_width(), 20.0);
    let (place, response) = ui.allocate_exact_size(size, Sense::hover());
    let facts = facts.join("  ·  ");
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, facts.as_str()));
    let at = place.left_center();
    let font = theme::sans(13.0);
    let color = colors().dim;
    widgets::line(ui, at, Align2::LEFT_CENTER, &facts, font, color, size.x);
    if report.hosts.len() > 1 {
        response.on_hover_text(report.hosts.join("\n"));
    }
    ui.add_space(8.0);
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
    if session.is_running() {
        ui.painter().rect_filled(bar, 1.5, colors().line);
        if let Some(planned) = report.planned_seconds {
            let share = (report.seconds / planned.max(0.1)).clamp(0.0, 1.0) as f32;
            let share = ui.ctx().animate_value_with_time(
                ui.scope_id().with(("progress", session.id)),
                share,
                0.4,
            );
            let done = bar.with_max_x(bar.left() + bar.width() * share);
            ui.painter().rect_filled(done, 1.5, colors().accent);
        }
    } else {
        let line = Stroke::new(1.0, colors().line);
        ui.painter().hline(bar.x_range(), bar.center().y, line);
    }
}

/// From the right.
fn buttons(ui: &mut Ui, session: &Session, commands: &mut Vec<Command>) {
    let id = session.id;
    let mut load = |command| commands.push(Command::Load(command));
    if let State::Running(running) = &session.state {
        match running.left() {
            None => {
                if ui.button("Stop").clicked() {
                    load(LoadCommand::Stop(id));
                }
            }
            Some(_) if running.is_stuck() => {
                let hint = "Ends the process at once, without a report";
                if ui.button("Force stop").on_hover_text(hint).clicked() {
                    load(LoadCommand::Kill(id));
                }
            }
            Some(left) => {
                ui.add_enabled(false, egui::Button::new("Stopping…"))
                    .on_disabled_hover_text("Requests under way may still finish");
                // Force stop turns up by itself.
                ui.ctx().request_repaint_after(left);
            }
        }
        return;
    }
    if ui.button("Run again").clicked() {
        load(LoadCommand::Repeat(id));
    }
    // The name of the test needs the room more.
    let roomy = ui.available_width() > 420.0;
    if roomy
        && ui
            .button("Settings")
            .on_hover_text("Change the settings before running it again")
            .clicked()
    {
        load(LoadCommand::Edit(id));
    }
    let more = widgets::icon_button(ui, Icon::Dots, "More for this test");
    Popup::menu(&more).show(|ui| {
        for (name, icon, command) in super::entries(session) {
            if roomy && matches!(command, LoadCommand::Edit(_)) {
                continue;
            }
            if menu_item(ui, true, Some(icon), name, "").clicked() {
                load(command);
            }
        }
    });
}

fn page(ui: &mut Ui, session: &Session, view: &mut View) {
    let report = &session.report;
    ui.add_space(12.0);
    if let State::Broken(reason) = &session.state {
        remark(ui, Icon::Warning, colors().bad, reason);
        ui.add_space(12.0);
    } else if !session.is_running() {
        let (icon, color) = match report.passed {
            true => (Icon::Check, colors().ok),
            false => (Icon::Cross, colors().bad),
        };
        remark(ui, icon, color, &verdict(report));
        ui.add_space(12.0);
    }
    tiles(ui, &summary(report, session.is_running()));
    for warning in &report.warnings {
        ui.add_space(8.0);
        remark(ui, Icon::Warning, colors().number, warning);
    }
    if !report.limits.is_empty() {
        limits(ui, report);
    }
    charts(ui, report, &mut view.moment);
    heading(ui, "Requests", |ui| {
        let answered = "Times are HTTP only, without scripts and connecting";
        ui.weak(answered);
    });
    requests(ui, report, view);
    if let Some(sent) = &report.by_scripts {
        ui.add_space(8.0);
        ui.weak(format!(
            "Scripts sent {} of their own: {} on average, {} failed. No other number includes them.",
            count(sent.count, "request"),
            time(sent.average),
            grouped(sent.failed)
        ));
    }
    details(ui, session, view);
}

/// Why the test passed or failed, in a sentence.
fn verdict(report: &Report) -> String {
    let total = &report.total;
    let all = count(total.count, "request");
    let failed = match total.failed {
        0 => format!("No request failed out of {}.", grouped(total.count)),
        1 => format!("1 of {all} failed."),
        failed => format!("{} of {all} failed.", grouped(failed)),
    };
    let broken = report.limits.iter().filter(|limit| limit.broken).count();
    match (report.limits.len(), broken) {
        (0, _) if total.count == 0 => "No request was completed.".into(),
        (0, _) => failed,
        (1, 0) => format!("The limit was kept. {failed}"),
        (2, 0) => format!("Both limits were kept. {failed}"),
        (all, 0) => format!("All {all} limits were kept. {failed}"),
        (1, _) => format!("The limit was broken. {failed}"),
        (all, 1) => format!("1 of {all} limits was broken. {failed}"),
        (all, broken) => format!("{broken} of {all} limits were broken. {failed}"),
    }
}

struct Tile {
    label: &'static str,
    value: String,
    unit: String,
    note: String,
    color: Color32,
}

impl Tile {
    fn new(label: &'static str, value: String, note: String) -> Self {
        let (value, unit) = match value.rsplit_once(' ') {
            Some((value, unit)) => (value.to_owned(), unit.to_owned()),
            None => (value, String::new()),
        };
        Self {
            label,
            value,
            unit,
            note,
            color: colors().ink,
        }
    }
}

/// The numbers to see first.
fn summary(report: &Report, running: bool) -> Vec<Tile> {
    let total = &report.total;
    let known = |value: f64| match total.answered() {
        0 => "–".into(),
        _ => time(value),
    };
    let last = report.timeline.last().copied().unwrap_or_default();
    let mut tiles = Vec::new();
    if running {
        let users = grouped(last.users as u64);
        tiles.push(Tile::new(
            "Users now",
            users,
            format!("of {} at most", grouped(report.users as u64)),
        ));
    }
    tiles.push(Tile::new(
        "Requests",
        grouped(total.count),
        if running {
            format!("{} received", size(total.received))
        } else {
            let iterations = count(report.iterations, "iteration");
            format!("in {iterations}")
        },
    ));
    let per_second = if running {
        rate(&last)
    } else {
        total.per_second
    };
    tiles.push(Tile::new(
        "Throughput",
        format!("{} req/s", rounded(per_second)),
        if running {
            format!("{} on average", rounded(total.per_second))
        } else {
            format!("{} received", size(total.received))
        },
    ));
    tiles.push(Tile::new(
        "Response time, p95",
        known(total.percentile(95.0)),
        match total.answered() {
            0 => "no response".into(),
            _ => spread(total),
        },
    ));
    tiles.push(Tile {
        color: if total.failed > 0 {
            colors().bad
        } else {
            colors().ink
        },
        ..Tile::new(
            "Failed",
            share(total.failed, total.count),
            match (total.failed, total.no_response) {
                (0, _) => "every request passed".into(),
                (failed, 0) => count(failed, "request"),
                (failed, none) if failed == none => {
                    format!("{}, unanswered", count(failed, "request"))
                }
                (failed, none) => {
                    format!("{}, {} unanswered", count(failed, "request"), grouped(none))
                }
            },
        )
    });
    tiles
}

/// `p50 91, p99 300 ms`, or with both units where they differ.
fn spread(request: &Request) -> String {
    let median = time(request.percentile(50.0));
    let slow = time(request.percentile(99.0));
    let median = match (median.split_once(' '), slow.split_once(' ')) {
        (Some((number, unit)), Some((_, other))) if unit == other => number,
        _ => median.as_str(),
    };
    format!("p50 {median}, p99 {slow}")
}

fn size(received: u64) -> String {
    let received = usize::try_from(received).unwrap_or(usize::MAX);
    if received >= 1_000_000_000 {
        format!("{:.2} GB", received as f64 / 1e9)
    } else {
        bytes(received)
    }
}

/// One frame, divided by thin lines.
fn tiles(ui: &mut Ui, tiles: &[Tile]) {
    const HEIGHT: f32 = 82.0;
    let width = ui.available_width();
    let fit = ((width / TILE) as usize).clamp(1, tiles.len());
    // No last row with a single tile, where that can be avoided.
    let across = if fit < tiles.len() {
        fit.min(tiles.len().div_ceil(2))
    } else {
        fit
    };
    let rows = tiles.len().div_ceil(across);
    let size = vec2(width, HEIGHT * rows as f32);
    let (frame, _) = ui.allocate_exact_size(size, Sense::hover());
    let line = Stroke::new(1.0, colors().line);
    let fill = colors().side;
    ui.painter()
        .rect(frame, 8.0, fill, line, StrokeKind::Inside);
    for (row, tiles) in tiles.chunks(across).enumerate() {
        let top = frame.top() + HEIGHT * row as f32;
        if row > 0 {
            ui.painter().hline(frame.x_range(), top, line);
        }
        let tile_width = width / tiles.len() as f32;
        for (column, tile) in tiles.iter().enumerate() {
            let left = frame.left() + tile_width * column as f32;
            let place = Rect::from_min_size(pos2(left, top), vec2(tile_width, HEIGHT));
            if column > 0 {
                let ends = egui::Rangef::new(top, top + HEIGHT);
                ui.painter().vline(left, ends, line);
            }
            let id = ui.scope_id().with(("tile", tile.label));
            let response = ui.interact(place, id, Sense::hover());
            response.widget_info(|| {
                let text = format!("{}: {} {}", tile.label, tile.value, tile.unit);
                WidgetInfo::labeled(egui::Role::Label, true, text.trim())
            });
            let x = left + 14.0;
            let room = tile_width - 22.0;
            let text = |ui: &Ui, x: f32, y: f32, text: &str, font: FontId, color| {
                let align = Align2::LEFT_BOTTOM;
                let room = room - (x - left - 14.0);
                widgets::line(ui, pos2(x, top + y), align, text, font, color, room)
            };
            text(ui, x, 27.0, tile.label, theme::sans(11.5), colors().faint);
            let value = text(ui, x, 54.0, &tile.value, theme::bold(21.0), tile.color);
            let unit = value.right() + 4.0;
            text(ui, unit, 51.5, &tile.unit, theme::sans(12.0), colors().dim);
            text(ui, x, 71.0, &tile.note, theme::sans(11.5), colors().dim);
        }
    }
}

/// A column of numbers, or the first one, which takes what is left.
#[derive(Clone, Copy)]
struct Head {
    name: &'static str,
    width: f32,
    column: Option<Column>,
}

const fn heads<const N: usize>(names: [(&'static str, f32); N]) -> [Head; N] {
    let mut heads = [Head {
        name: "",
        width: 0.0,
        column: None,
    }; N];
    let mut index = 0;
    while index < N {
        heads[index].name = names[index].0;
        heads[index].width = names[index].1;
        index += 1;
    }
    heads
}

/// Where the cells of a table are: the first from its left, the others right
/// aligned at these positions.
fn ends(rect: Rect, heads: &[Head]) -> Vec<f32> {
    let mut right = rect.right() - 10.0;
    let mut ends: Vec<_> = heads
        .iter()
        .skip(1)
        .rev()
        .map(|head| {
            let end = right;
            right -= head.width;
            end
        })
        .collect();
    ends.push(right - 8.0);
    ends.reverse();
    ends
}

/// The names of the columns. Returns the one that was clicked.
fn table_head(ui: &mut Ui, heads: &[Head], sort: Option<(Column, bool)>) -> Option<Column> {
    let size = vec2(ui.available_width(), 28.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let ends = ends(rect, heads);
    let mut clicked = None;
    for (index, head) in heads.iter().enumerate() {
        let sorted = sort.filter(|(column, _)| head.column == Some(*column));
        let font = theme::sans(12.0);
        let width = widgets::text_width(ui, head.name, font.clone());
        let center = rect.center().y;
        let left = match index {
            0 => rect.left() + 10.0,
            _ => ends[index] - width,
        };
        let place = Rect::from_min_max(
            pos2(left - 4.0, rect.top()),
            pos2(left + width + 4.0, rect.bottom()),
        );
        let mut color = colors().faint;
        if let Some(column) = head.column {
            let id = ui.scope_id().with(("sort", index));
            let response = ui.interact(place, id, Sense::click());
            response.widget_info(|| {
                let name = format!("Sort by {}", head.name.to_lowercase());
                WidgetInfo::selected(egui::Role::Button, true, sorted.is_some(), name)
            });
            if response.clicked() {
                clicked = Some(column);
            }
            if sorted.is_some() || response.hovered() || response.has_focus() {
                color = colors().ink;
            }
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let at = pos2(left, center);
        widgets::line(
            ui,
            at,
            Align2::LEFT_CENTER,
            head.name,
            font,
            color,
            width + 1.0,
        );
        if let Some((_, from_highest)) = sorted {
            let icon = if from_highest { Icon::Down } else { Icon::Up };
            let x = if index == 0 {
                left + width + 9.0
            } else {
                left - 8.0
            };
            let accent = colors().accent_text;
            icons::paint(ui.painter(), pos2(x, center), 11.0, icon, accent);
        }
    }
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, line);
    clicked
}

/// Paint the cells behind the first one.
fn cells(ui: &Ui, rect: Rect, heads: &[Head], texts: &[(String, Color32)], font: &FontId) {
    let ends = ends(rect, heads);
    for (end, (text, color)) in ends.iter().skip(1).zip(texts) {
        let at = pos2(*end, rect.center().y);
        let painter = ui.painter();
        painter.text(at, Align2::RIGHT_CENTER, text, font.clone(), *color);
    }
}

fn table_row(ui: &mut Ui, name: &str, sense: Sense) -> (Rect, Response) {
    let size = vec2(ui.available_width(), theme::row_height());
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::labeled(egui::Role::ListItem, true, name));
    (rect, response)
}

/// The text of the first cell, after an optional icon.
fn first_cell(
    ui: &Ui,
    rect: Rect,
    heads: &[Head],
    left: f32,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let at = pos2(rect.left() + left, rect.center().y);
    let width = ends(rect, heads)[0] - at.x;
    widgets::line(ui, at, Align2::LEFT_CENTER, text, font, color, width);
}

fn limits(ui: &mut Ui, report: &Report) {
    const HEADS: [Head; 3] = heads([("Fails if", 0.0), ("Measured", 110.0), ("Result", 90.0)]);
    heading(ui, "Limits", |_| {});
    table_head(ui, &HEADS, None);
    for limit in &report.limits {
        let (icon, color, outcome) = match limit.broken {
            true => (Icon::Cross, colors().bad, "broken"),
            false => (Icon::Check, colors().ok, "kept"),
        };
        let name = format!("{}, {}, {outcome}", limit.limit, limit.measured);
        let (rect, _) = table_row(ui, &name, Sense::hover());
        let at = pos2(rect.left() + 18.0, rect.center().y);
        icons::paint(ui.painter(), at, 14.0, icon, color);
        let font = theme::mono(12.0);
        first_cell(
            ui,
            rect,
            &HEADS,
            34.0,
            &limit.limit,
            font.clone(),
            colors().ink,
        );
        let texts = [
            (limit.measured.clone(), colors().ink),
            (outcome.to_owned(), color),
        ];
        cells(ui, rect, &HEADS, &texts, &font);
    }
}

fn rate(moment: &Moment) -> f64 {
    moment.count as f64 / moment.length.max(0.001)
}

fn charts(ui: &mut Ui, report: &Report, moment: &mut Option<f64>) {
    let timeline = &report.timeline;
    // One second is a point and not yet a line.
    if timeline.len() < 2 {
        return;
    }
    // Each point stands for the time since the one before.
    let times: Vec<_> = timeline
        .iter()
        .map(|moment| (moment.seconds - moment.length / 2.0).max(0.0))
        .collect();
    let end = report.planned_seconds.filter(|_| !report.stopped);
    let end = end.unwrap_or_default().max(report.seconds);
    let series = |name, color, look, value: &dyn Fn(&Moment) -> Option<f64>| Series {
        name,
        color,
        look,
        values: timeline.iter().map(value).collect(),
    };
    let answered = |time: f64| (time > 0.0).then_some(time);
    let throughput = [
        series("Users", colors().dim, Look::Aside, &|moment| {
            Some(moment.users as f64)
        }),
        series("Requests", colors().key, Look::Area, &|moment| {
            Some(rate(moment))
        }),
        Series {
            values: failures_over_time(timeline),
            ..series("Failed", colors().bad, Look::Line, &|_| None)
        },
    ];
    let latency = [
        series("p50", colors().key, Look::Thin, &|moment| {
            answered(moment.p50)
        }),
        series("p95", colors().accent, Look::Line, &|moment| {
            answered(moment.p95)
        }),
    ];
    // Without failures there is no need for a line along the axis.
    let throughput = if report.total.failed > 0 {
        &throughput[..]
    } else {
        &throughput[..2]
    };
    let before = moment.take();
    let mut pointed = before;
    let mut touched = None;
    let chart = |name, series, label| Chart {
        name,
        height: 156.0,
        times: &times,
        end,
        series,
        label,
        sides: (0.0, 0.0),
    };
    let mut charts = [
        chart("Requests per second", throughput, |value, _| {
            chart::amount(value)
        }),
        chart("Response time", &latency[..], chart::millis),
    ];
    let sides = charts.each_ref().map(|chart| chart.sides(ui));
    let sides = (sides[0].0.max(sides[1].0), sides[0].1.max(sides[1].1));
    for chart in &mut charts {
        chart.sides = sides;
        heading(ui, chart.name, |ui| chart::legend(ui, chart.series));
        let place = ui.cursor().min;
        chart.show(ui, &mut pointed, |ui, index| about(ui, &timeline[index]));
        let area = Rect::from_min_max(place, pos2(ui.max_rect().right(), ui.cursor().top()));
        if ui.rect_contains_pointer(area) {
            touched = pointed;
        }
    }
    *moment = touched;
    if *moment != before {
        // The other chart follows.
        ui.ctx().request_repaint();
    }
}

/// Failed requests per second, where there are any. A line along the axis
/// would only be in the way.
fn failures_over_time(timeline: &[Moment]) -> Vec<Option<f64>> {
    let failed = |index: usize| timeline.get(index).map_or(0, |moment| moment.failed);
    let values = timeline.iter().enumerate().map(|(index, moment)| {
        // The line starts and ends at the axis.
        let near = failed(index.wrapping_sub(1)) + moment.failed + failed(index + 1);
        (near > 0).then(|| moment.failed as f64 / moment.length.max(0.001))
    });
    values.collect()
}

/// All values of one moment.
fn about(ui: &mut Ui, moment: &Moment) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.set_width(136.0);
    let from = (moment.seconds - moment.length).max(0.0);
    let title = format!("{} – {}", chart::clock(from), chart::clock(moment.seconds));
    let known = |value: f64| match value {
        0.0 => "–".into(),
        value => time(value),
    };
    let ink = colors().ink;
    let failed = if moment.failed > 0 { colors().bad } else { ink };
    let mut line = |height: f32, name: &str, font: FontId, value: &str, color| {
        let size = vec2(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| {
            WidgetInfo::labeled(egui::Role::Label, true, format!("{name} {value}").trim())
        });
        let painter = ui.painter();
        let dim = if value.is_empty() { ink } else { colors().dim };
        painter.text(rect.left_center(), Align2::LEFT_CENTER, name, font, dim);
        let mono = theme::mono(12.0);
        painter.text(
            rect.right_center(),
            Align2::RIGHT_CENTER,
            value,
            mono,
            color,
        );
    };
    line(22.0, &title, theme::bold(12.0), "", ink);
    for (name, value, color) in [
        ("Users", grouped(moment.users as u64), ink),
        ("Requests", format!("{}/s", rounded(rate(moment))), ink),
        ("Failed", grouped(moment.failed), failed),
        ("p50", known(moment.p50), ink),
        ("p95", known(moment.p95), ink),
    ] {
        line(19.0, name, theme::sans(12.5), &value, color);
    }
}

/// The columns for a table of this width. The least important ones go first.
fn columns(width: f32) -> Vec<Head> {
    let all = [
        ("Request", 170.0, Column::Name, 0),
        ("Count", 66.0, Column::Count, 0),
        ("Per second", 80.0, Column::Rate, 4),
        ("Failed", 64.0, Column::Failed, 0),
        ("Average", 68.0, Column::Average, 5),
        ("p50", 64.0, Column::Median, 1),
        ("p95", 64.0, Column::P95, 0),
        ("p99", 64.0, Column::P99, 2),
        ("Longest", 68.0, Column::Max, 3),
    ];
    let mut dropped = 6;
    loop {
        let kept = all.iter().filter(|(_, _, _, rank)| *rank < dropped);
        let needed: f32 = kept.clone().map(|(_, width, ..)| width).sum();
        if needed <= width || dropped == 1 {
            let heads = kept.map(|(name, width, column, _)| Head {
                name,
                width: *width,
                column: Some(*column),
            });
            return heads.collect();
        }
        dropped -= 1;
    }
}

fn value(request: &Request, column: Column) -> f64 {
    match column {
        Column::Name => 0.0,
        Column::Count => request.count as f64,
        Column::Rate => request.per_second,
        Column::Failed => request.failure_rate(),
        Column::Average => request.average,
        Column::Median => request.percentile(50.0),
        Column::P95 => request.percentile(95.0),
        Column::P99 => request.percentile(99.0),
        Column::Max => request.max,
    }
}

/// Requests in the order of the table, by their index.
fn sorted(requests: &[Request], sort: Option<(Column, bool)>) -> Vec<usize> {
    let mut order: Vec<_> = (0..requests.len()).collect();
    if let Some((column, from_highest)) = sort {
        order.sort_by(|&a, &b| {
            let (a, b) = (&requests[a], &requests[b]);
            let ascending = match column {
                Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                _ => value(a, column).total_cmp(&value(b, column)),
            };
            if from_highest {
                ascending.reverse()
            } else {
                ascending
            }
        });
    }
    order
}

/// Another click turns the order around, and one more gives the usual one.
fn next_sort(sort: Option<(Column, bool)>, clicked: Column) -> Option<(Column, bool)> {
    let first = clicked != Column::Name;
    match sort {
        Some((column, highest)) if column == clicked && highest == first => Some((clicked, !first)),
        Some((column, _)) if column == clicked => None,
        _ => Some((clicked, first)),
    }
}

fn requests(ui: &mut Ui, report: &Report, view: &mut View) {
    let heads = columns(ui.available_width());
    if let Some(column) = table_head(ui, &heads, view.sort) {
        view.sort = next_sort(view.sort, column);
    }
    let texts = |request: &Request, ink: Color32| -> Vec<_> {
        let cell = |head: &Head| {
            let column = head.column.unwrap_or(Column::Name);
            let known = |value: f64| match request.answered() {
                0 => ("–".into(), colors().faint),
                _ => (time(value), ink),
            };
            match column {
                Column::Count => (grouped(request.count), ink),
                Column::Rate => (rounded(request.per_second), ink),
                Column::Failed => {
                    let color = if request.failed > 0 {
                        colors().bad
                    } else {
                        colors().dim
                    };
                    (share(request.failed, request.count), color)
                }
                column => known(value(request, column)),
            }
        };
        heads.iter().skip(1).map(cell).collect()
    };
    let font = theme::mono(12.0);
    for index in sorted(&report.requests, view.sort) {
        let request = &report.requests[index];
        let selected = view.request == Some(index);
        let (rect, response) = table_row(ui, &request.name, Sense::click());
        if selected {
            ui.painter().rect_filled(rect, 4.0, colors().selected);
        }
        if response.hovered() || response.has_focus() {
            theme::hovered(ui, rect, 4.0);
        }
        widgets::method(ui, rect.left_center() + vec2(10.0, 0.0), &request.method);
        let name = theme::sans(13.0);
        first_cell(ui, rect, &heads, 48.0, &request.name, name, colors().ink);
        cells(ui, rect, &heads, &texts(request, colors().ink), &font);
        if response.clicked() {
            view.request = (!selected).then_some(index);
            view.failure = None;
        }
    }
    if report.requests.len() > 1 {
        let (rect, _) = table_row(ui, "All requests", Sense::hover());
        let line = Stroke::new(1.0, colors().line);
        ui.painter().hline(rect.x_range(), rect.top() + 0.5, line);
        let name = theme::bold(13.0);
        first_cell(ui, rect, &heads, 10.0, "All requests", name, colors().ink);
        let font = theme::mono_bold(12.0);
        cells(ui, rect, &heads, &texts(&report.total, colors().ink), &font);
    }
}

/// `0.3%`; never 0% if there are some.
fn share(part: u64, whole: u64) -> String {
    let percent = part as f64 * 100.0 / whole.max(1) as f64;
    match percent {
        _ if part == 0 => "0%".into(),
        ..0.05 => "<0.1%".into(),
        99.95.. if part < whole => ">99.9%".into(),
        _ => format!("{}%", rounded(percent)),
    }
}

/// What is known about one request, or about all of them.
struct Scope<'a> {
    requests: Vec<&'a Request>,
    /// The same numbers added up.
    total: &'a Request,
    /// Whether to name requests.
    several: bool,
}

fn details(ui: &mut Ui, session: &Session, view: &mut View) {
    let report = &session.report;
    let chosen = view.request.and_then(|index| report.requests.get(index));
    let scope = match chosen {
        Some(request) => Scope {
            requests: vec![request],
            total: request,
            several: false,
        },
        None => Scope {
            requests: report.requests.iter().collect(),
            total: &report.total,
            several: report.requests.len() > 1,
        },
    };
    let tests = scope.requests.iter().flat_map(|request| &request.tests);
    let (passed, ran) = tests.fold((0, 0), |(passed, ran), test| {
        (passed + test.passed, ran + test.passed + test.failed)
    });
    let some = |number: u64| match number {
        0 => String::new(),
        number => grouped(number),
    };
    let tests = match ran {
        0 => String::new(),
        ran if passed == ran => "all passed".into(),
        ran => format!("{} failed", share(ran - passed, ran)),
    };
    let headings = [
        (Section::Failures, "Failures", some(scope.total.failed)),
        (Section::Tests, "Tests", tests),
        (Section::Statuses, "Status codes", String::new()),
        (Section::Times, "Response times", String::new()),
        (Section::Settings, "Settings", String::new()),
    ];
    ui.add_space(20.0);
    let strip = widgets::row(ui, 35.0, |ui| {
        ui.add_space(1.0);
        let bad = scope.total.failed > 0 || passed < ran;
        let color = if bad { colors().bad } else { colors().faint };
        let section = &mut view.section;
        widgets::sections(ui, section, &headings, color);
        ui.max_rect()
    });
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(strip.x_range(), strip.bottom() - 0.5, line);
    if view.section != Section::Settings {
        ui.add_space(8.0);
        widgets::row(ui, 24.0, |ui| match chosen {
            Some(request) => {
                ui.add_space(10.0);
                ui.weak("Only");
                let name = RichText::new(&request.name).color(colors().ink);
                ui.add(Label::new(name).truncate());
                if widgets::close_button(ui, "Show all requests").clicked() {
                    view.request = None;
                    view.failure = None;
                }
            }
            None => {
                ui.add_space(10.0);
                ui.weak("All requests. Click one in the table to see only that one.");
            }
        });
    }
    ui.add_space(6.0);
    match view.section {
        Section::Failures => failures(ui, &scope, session.is_running(), &mut view.failure),
        Section::Tests => tests_table(ui, &scope),
        Section::Statuses => statuses(ui, scope.total),
        Section::Times => times(ui, scope.total),
        Section::Settings => settings(ui, report),
    }
}

fn nothing(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(text).color(colors().dim));
    });
}

fn failures(ui: &mut Ui, scope: &Scope, running: bool, open: &mut Option<usize>) {
    const HEADS: [Head; 2] = heads([("Reason", 0.0), ("Requests", 90.0)]);
    let reasons = scope.requests.iter().flat_map(|request| {
        let reasons = request.reasons.iter();
        reasons.map(|reason| (request.name.as_str(), reason))
    });
    let mut reasons: Vec<(&str, &Reason)> = reasons.collect();
    if reasons.is_empty() {
        let text = match running {
            true => "No request has failed so far.",
            false => "No request failed.",
        };
        nothing(ui, text);
        return;
    }
    reasons.sort_by_key(|(_, reason)| std::cmp::Reverse(reason.count));
    table_head(ui, &HEADS, None);
    for (request, reason) in reasons {
        let text = describe(reason);
        let (rect, response) = table_row(ui, &text, Sense::hover());
        if response.hovered() {
            theme::hovered(ui, rect, 4.0);
        }
        let kind = match reason.kind {
            Kind::NoResponse => "no response",
            Kind::Test => "test",
            Kind::Script => "script error",
        };
        let kind_width = widgets::text_width(ui, "no response", theme::sans(11.5));
        let at = rect.left_center() + vec2(10.0, 0.0);
        let (small, faint) = (theme::sans(11.5), colors().faint);
        widgets::line(
            ui,
            at,
            Align2::LEFT_CENTER,
            kind,
            small,
            faint,
            kind_width + 1.0,
        );
        let line = text.lines().next().unwrap_or_default();
        let line = match scope.several {
            true => format!("{request}: {line}"),
            false => line.to_owned(),
        };
        let left = kind_width + 26.0;
        first_cell(
            ui,
            rect,
            &HEADS,
            left,
            &line,
            theme::sans(13.0),
            colors().ink,
        );
        let number = [(grouped(reason.count), colors().bad)];
        cells(ui, rect, &HEADS, &number, &theme::mono(12.0));
        response.on_hover_text(text);
    }
    let mut examples: Vec<_> = scope
        .requests
        .iter()
        .flat_map(|request| &request.failures)
        .collect();
    examples.sort_by(|a, b| a.at_seconds.total_cmp(&b.at_seconds));
    if examples.is_empty() {
        if running {
            ui.add_space(8.0);
            nothing(
                ui,
                "Examples of failed requests follow when the test is over.",
            );
        }
        return;
    }
    heading(ui, "Examples", |_| {});
    for (index, failure) in examples.into_iter().enumerate() {
        example(ui, index, failure, open);
    }
}

fn describe(reason: &Reason) -> String {
    match &reason.test {
        Some(test) => format!("{test}: {}", reason.message),
        None => reason.message.clone(),
    }
}

/// A failed request, with its response below while it is unfolded.
fn example(ui: &mut Ui, index: usize, failure: &Failure, open: &mut Option<usize>) {
    let unfolded = *open == Some(index);
    let name = format!("{} {}", failure.method, failure.url);
    let (rect, response) = table_row(ui, &name, Sense::click());
    if response.hovered() || response.has_focus() {
        theme::hovered(ui, rect, 4.0);
    }
    let center = rect.left_center();
    let caret = center + vec2(14.0, 0.0);
    let color = colors().dim;
    widgets::caret(ui, ui.painter(), caret, response.id, unfolded, color);
    widgets::method(ui, center + vec2(28.0, 0.0), &failure.method);
    let small = theme::mono(12.0);
    let right = rect.right() - 10.0;
    let at = pos2(right, center.y);
    let clock = chart::clock(failure.at_seconds);
    let faint = colors().faint;
    widgets::line(
        ui,
        at,
        Align2::RIGHT_CENTER,
        &clock,
        small.clone(),
        faint,
        60.0,
    );
    let (status, color) = match failure.status {
        Some(status) => (status.to_string(), theme::status_color(status)),
        None => ("no response".into(), colors().bad),
    };
    let at = pos2(right - 60.0, center.y);
    let status = widgets::line(ui, at, Align2::RIGHT_CENTER, &status, small, color, 90.0);
    let at = center + vec2(66.0, 0.0);
    let width = status.left() - 12.0 - at.x;
    let font = theme::mono(12.0);
    let ink = colors().ink;
    widgets::line(ui, at, Align2::LEFT_CENTER, &failure.url, font, ink, width);
    if response.clicked() {
        *open = (!unfolded).then_some(index);
    }
    if !unfolded {
        return;
    }
    let margin = egui::Margin {
        left: 28,
        right: 10,
        top: 4,
        bottom: 12,
    };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        for reason in &failure.reasons {
            let reason = RichText::new(reason).color(colors().bad);
            ui.add(Label::new(reason).wrap());
            ui.add_space(2.0);
        }
        let mut facts = vec![format!("Iteration {}", grouped(failure.iteration as u64))];
        facts.extend(
            failure
                .time
                .map(|millis| format!("answered in {}", time(millis))),
        );
        ui.weak(facts.join(", "));
        let Some(body) = failure.body.as_ref().filter(|body| !body.is_empty()) else {
            return;
        };
        ui.add_space(6.0);
        let frame = egui::Frame::new()
            .fill(colors().side)
            .stroke(Stroke::new(1.0, colors().line))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(10, 8));
        frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt("body")
                .max_height(220.0)
                .show(ui, |ui| {
                    let text = RichText::new(body).monospace().color(colors().ink);
                    ui.add(Label::new(text).wrap());
                });
        });
    });
}

fn tests_table(ui: &mut Ui, scope: &Scope) {
    const HEADS: [Head; 4] = heads([
        ("Test", 0.0),
        ("Passed", 84.0),
        ("Failed", 84.0),
        ("Skipped", 76.0),
    ]);
    let tests = scope.requests.iter().flat_map(|request| {
        let tests = request.tests.iter();
        tests.map(|test| (request.name.as_str(), test))
    });
    let mut tests = tests.peekable();
    if tests.peek().is_none() {
        nothing(
            ui,
            "The scripts have no tests, so every response counts as passed.",
        );
        return;
    }
    table_head(ui, &HEADS, None);
    for (request, test) in tests {
        let (rect, response) = table_row(ui, &test.name, Sense::hover());
        if response.hovered() {
            theme::hovered(ui, rect, 4.0);
        }
        let (icon, color) = match test.failed {
            0 => (Icon::Check, colors().ok),
            _ => (Icon::Cross, colors().bad),
        };
        let at = pos2(rect.left() + 18.0, rect.center().y);
        icons::paint(ui.painter(), at, 14.0, icon, color);
        let name = match scope.several {
            true => format!("{request}: {}", test.name),
            false => test.name.clone(),
        };
        first_cell(
            ui,
            rect,
            &HEADS,
            34.0,
            &name,
            theme::sans(13.0),
            colors().ink,
        );
        let number = |number: u64, color| match number {
            0 => ("0".into(), colors().faint),
            number => (grouped(number), color),
        };
        let numbers = [
            number(test.passed, colors().ink),
            number(test.failed, colors().bad),
            number(test.skipped, colors().dim),
        ];
        cells(ui, rect, &HEADS, &numbers, &theme::mono(12.0));
    }
}

fn statuses(ui: &mut Ui, request: &Request) {
    const HEADS: [Head; 3] = heads([("Status", 0.0), ("Requests", 90.0), ("Share", 76.0)]);
    let mut rows: Vec<_> = request
        .statuses
        .iter()
        .map(|(status, count)| {
            let meaning = match status {
                ..200 => "Information",
                200..300 => "Success",
                300..400 => "Redirect",
                400..500 => "Client error",
                500.. => "Server error",
            };
            let color = theme::status_color(*status);
            (status.to_string(), meaning, *count, color)
        })
        .collect();
    if request.no_response > 0 {
        rows.push(("–".into(), "No response", request.no_response, colors().bad));
    }
    if rows.is_empty() {
        nothing(ui, "No request was completed.");
        return;
    }
    table_head(ui, &HEADS, None);
    for (status, meaning, number, color) in rows {
        let (rect, _) = table_row(ui, &format!("{status} {meaning}"), Sense::hover());
        let at = rect.left_center() + vec2(10.0, 0.0);
        let align = Align2::LEFT_CENTER;
        widgets::line(ui, at, align, &status, theme::mono_bold(12.0), color, 40.0);
        first_cell(
            ui,
            rect,
            &HEADS,
            48.0,
            meaning,
            theme::sans(13.0),
            colors().dim,
        );
        // How much of all, between the name and the numbers.
        let track = Rect::from_x_y_ranges(
            rect.left() + 150.0..=ends(rect, &HEADS)[0] - 12.0,
            rect.center().y - 3.0..=rect.center().y + 3.0,
        );
        if track.width() > 40.0 {
            let part = number as f32 / request.count.max(1) as f32;
            ui.painter().rect_filled(track, 3.0, colors().hover);
            let bar = track.with_max_x(track.left() + (track.width() * part).max(3.0));
            ui.painter()
                .rect_filled(bar, 3.0, color.gamma_multiply(0.8));
        }
        let texts = [
            (grouped(number), colors().ink),
            (share(number, request.count), colors().dim),
        ];
        cells(ui, rect, &HEADS, &texts, &theme::mono(12.0));
    }
}

fn times(ui: &mut Ui, request: &Request) {
    if request.answered() == 0 {
        nothing(ui, "There was no response.");
        return;
    }
    let mut percentiles: Vec<_> = request
        .percentiles
        .iter()
        .filter_map(|(name, time)| {
            let percent: f64 = name.strip_prefix('p')?.parse().ok()?;
            Some((percent, name.clone(), *time))
        })
        .collect();
    percentiles.sort_by(|a, b| a.0.total_cmp(&b.0));
    let marks: Vec<_> = percentiles
        .iter()
        .filter(|(percent, ..)| [50.0, 95.0, 99.0].contains(percent))
        .map(|(_, name, time)| (name.clone(), *time))
        .collect();
    let histogram = Histogram {
        name: "How many responses took how long",
        height: 150.0,
        counts: &request.distribution,
        marks: &marks,
        label: chart::millis,
    };
    histogram.show(ui);
    ui.add_space(12.0);
    let mut facts = vec![("Average".to_owned(), request.average)];
    facts.extend(percentiles.into_iter().map(|(_, name, time)| (name, time)));
    facts.push(("Longest".into(), request.max));
    let across = ((ui.available_width() / 84.0) as usize).clamp(1, facts.len());
    let width = ui.available_width() / across as f32;
    for facts in facts.chunks(across) {
        let size = vec2(ui.available_width(), 42.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        for (index, (name, value)) in facts.iter().enumerate() {
            let left = rect.left() + 10.0 + width * index as f32;
            let place = Rect::from_min_size(pos2(left, rect.top()), vec2(width, size.y));
            let id = ui.scope_id().with(("time", name));
            let text = format!("{name}: {}", time(*value));
            ui.interact(place, id, Sense::hover())
                .widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, text.as_str()));
            let line = |y: f32, text: &str, font, color| {
                let at = pos2(left, rect.top() + y);
                widgets::line(ui, at, Align2::LEFT_CENTER, text, font, color, width);
            };
            line(10.0, name, theme::sans(11.5), colors().faint);
            line(28.0, &time(*value), theme::mono(13.0), colors().ink);
        }
    }
    let mut excluded = Vec::new();
    if request.scripts > 0.0 {
        excluded.push(format!("{} for scripts", time(request.scripts)));
    }
    if request.connections > 0 {
        let connections = count(request.connections, "new connection");
        excluded.push(format!(
            "{} for each of {connections}",
            time(request.connecting)
        ));
    }
    if !excluded.is_empty() {
        ui.add_space(6.0);
        nothing(
            ui,
            &format!("Not included, on average: {}.", excluded.join(", and ")),
        );
    }
}

fn settings(ui: &mut Ui, report: &Report) {
    let text = |value: &serde_json::Value| match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Bool(true) => "yes".into(),
        serde_json::Value::Array(items) => {
            let texts = items.iter().map(|item| match item.as_str() {
                Some(text) => text.to_owned(),
                None => item.to_string(),
            });
            texts.collect::<Vec<_>>().join("\n")
        }
        other => other.to_string(),
    };
    let settings = report.settings.iter();
    let settings = settings.filter(|(name, _)| !["report", "progress"].contains(&name.as_str()));
    let rows: Vec<_> = settings
        .map(|(name, value)| (name.clone(), text(value)))
        .collect();
    let started = report.started.to_zoned(jiff::tz::TimeZone::system());
    let took = Duration::from_secs(report.seconds.round() as u64);
    ui.add_space(8.0);
    nothing(
        ui,
        &format!(
            "Started {}, took {}, with Restman {}.",
            started.strftime("%Y-%m-%d %H:%M:%S %Z"),
            crate::load::values::duration_text(took),
            report.restman
        ),
    );
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        ui.add_space(10.0);
        ui.vertical(|ui| response::table(ui, &rows));
    });
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters
        .next()
        .map(|letter| letter.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::report::Limited;

    fn request(name: &str, count: u64, failed: u64, p95: f64) -> Request {
        Request {
            name: name.into(),
            count,
            failed,
            percentiles: [("p95".to_owned(), p95)].into(),
            ..Request::default()
        }
    }

    #[test]
    fn a_click_sorts_another_turns_around_and_a_third_undoes() {
        let requests = [
            request("b", 3, 0, 20.0),
            request("A", 9, 1, 10.0),
            request("c", 1, 1, 30.0),
        ];
        let mut sort = None;
        for expected in [[1, 0, 2], [2, 0, 1], [0, 1, 2]] {
            sort = next_sort(sort, Column::Count);
            assert_eq!(sorted(&requests, sort), expected);
        }
        let by_name = next_sort(Some((Column::P95, true)), Column::Name);
        assert_eq!(sorted(&requests, by_name), [1, 0, 2]);
        assert_eq!(sorted(&requests, Some((Column::P95, true))), [2, 0, 1]);
        assert_eq!(sorted(&requests, Some((Column::Failed, true))), [2, 1, 0]);
    }

    #[test]
    fn units_are_not_repeated() {
        let mut request = request("a", 1, 0, 0.0);
        request.percentiles = [("p50".to_owned(), 91.0), ("p99".to_owned(), 300.0)].into();
        assert_eq!(spread(&request), "p50 91, p99 300 ms");
        request.percentiles.insert("p99".into(), 1300.0);
        assert_eq!(spread(&request), "p50 91 ms, p99 1.3 s");
    }

    #[test]
    fn failures_are_never_rounded_away() {
        assert_eq!(share(0, 100), "0%");
        assert_eq!(share(1, 100_000), "<0.1%");
        assert_eq!(share(3, 1000), "0.3%");
        assert_eq!(share(99_999, 100_000), ">99.9%");
        assert_eq!(share(5, 5), "100%");
    }

    #[test]
    fn narrow_tables_keep_what_matters() {
        let names = |width: f32| {
            let columns = columns(width);
            columns.iter().map(|head| head.name).collect::<Vec<_>>()
        };
        assert_eq!(names(900.0).len(), 9);
        assert!(!names(660.0).contains(&"Average") && names(660.0).contains(&"p99"));
        assert_eq!(names(100.0), ["Request", "Count", "Failed", "p95"]);
    }

    #[test]
    fn the_verdict_gives_the_reason() {
        let mut report = Report {
            total: request("Total", 1200, 0, 1.0),
            ..Report::default()
        };
        assert_eq!(verdict(&report), "No request failed out of 1,200.");
        report.total.failed = 3;
        assert_eq!(verdict(&report), "3 of 1,200 requests failed.");
        let limit = |broken| Limited {
            broken,
            ..Limited::default()
        };
        report.limits = vec![limit(true), limit(false)];
        let expected = "1 of 2 limits was broken. 3 of 1,200 requests failed.";
        assert_eq!(verdict(&report), expected);
    }
}
