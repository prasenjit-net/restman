//! Running many requests: what to run, and how it went.
use super::{
    fields::padded,
    response,
    theme::{self, colors},
    widgets, wire,
};
use crate::{
    app::{Command, ReplyView},
    model::item_at,
    run::{Execution, Results, Runner, State},
    workspace::Layout as Panes,
};
use eframe::egui::{self, Align2, DragValue, Layout, ScrollArea, Sense, Spinner, Ui, vec2};
use restman_collection::{Collection, Item};
use restman_engine::CookieJar;
use std::time::Duration;

pub(crate) fn show(
    ui: &mut Ui,
    runner: &mut Runner,
    view: &mut ReplyView,
    collection: &Collection,
    layout: &mut Panes,
    cookies: &CookieJar,
    commands: &mut Vec<Command>,
) {
    if let State::Setup = runner.state {
        padded(ui, |ui| setup(ui, runner, collection, commands));
        return;
    }
    let before = runner.selected;
    if let (Some(index), Some(execution)) = (runner.selected, runner.selected()) {
        let space = ui.available_rect_before_wrap();
        let (upper, wire, lower) = wire::split(space, layout);
        widgets::area(ui, "run-result", lower, colors().editor, |ui| {
            let id = u64::MAX - index as u64;
            response::exchange(ui, id, view, &execution.exchange, cookies, commands);
        });
        widgets::area(ui, "run-results", upper, colors().editor, |ui| {
            padded(ui, |ui| results(ui, runner, commands));
        });
        wire::divider(ui, wire, space, layout, commands);
    } else {
        padded(ui, |ui| results(ui, runner, commands));
    }
    if runner.selected != before {
        view.reset();
    }
}

fn setup(ui: &mut Ui, runner: &mut Runner, collection: &Collection, commands: &mut Vec<Command>) {
    let choices = runner.choices(collection);
    let chosen = choices
        .iter()
        .filter(|(_, path)| !runner.skipped.contains(path))
        .count();
    ui.horizontal(|ui| {
        let name = match item_at(&collection.item, &runner.scope.path) {
            Some(folder) => folder.name(),
            None => collection.name(),
        };
        ui.heading(format!("Run {name}"));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            let label = format!(
                "Run {chosen} {}",
                if chosen == 1 { "request" } else { "requests" }
            );
            if widgets::primary(ui, chosen > 0, &label).clicked() {
                commands.push(Command::StartRun);
            }
        });
    });
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        let label = ui.label("Iterations").id;
        ui.add(DragValue::new(&mut runner.iterations).range(1..=100_000))
            .labelled_by(label);
        ui.add_space(12.0);
        let label = ui.label("Delay between requests").id;
        let delay = DragValue::new(&mut runner.delay)
            .range(0..=600_000)
            .suffix(" ms");
        ui.add(delay).labelled_by(label);
        ui.add_space(12.0);
        widgets::checkbox(ui, &mut runner.bail, "Stop at the first failure");
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .button("Data file…")
            .on_hover_text("CSV or JSON with variables, one iteration per row")
            .clicked()
        {
            commands.push(Command::ChooseRunData);
        }
        match &runner.data {
            None => {
                ui.weak("None");
            }
            Some(data) => {
                let name = data.path.file_name().unwrap_or_default().to_string_lossy();
                ui.label(format!("{name}, {} rows", data.rows.len()));
                if widgets::close_button(ui, "Remove data file").clicked() {
                    runner.data = None;
                    runner.iterations = 1;
                }
            }
        }
    });
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.weak("Requests");
        if ui.small_button("All").clicked() {
            runner.skipped.clear();
        }
        if ui.small_button("None").clicked() {
            runner
                .skipped
                .extend(choices.iter().map(|(_, path)| path.clone()));
        }
    });
    ui.add_space(4.0);
    ScrollArea::vertical()
        .id_salt("choices")
        .auto_shrink(false)
        .show_rows(ui, theme::row_height(), choices.len(), |ui, range| {
            for (_, path) in &choices[range] {
                let folders = (runner.scope.path.len() + 1..path.len())
                    .filter_map(|depth| item_at(&collection.item, &path[..depth]))
                    .map(|folder| format!("{} / ", folder.name()))
                    .collect::<String>();
                let Some(Item::Request(item)) = item_at(&collection.item, path) else {
                    continue;
                };
                let mut include = !runner.skipped.contains(path);
                ui.horizontal(|ui| {
                    ui.set_height(theme::row_height());
                    let name = item.name.as_deref().unwrap_or("Untitled request");
                    if widgets::checkbox(ui, &mut include, &format!("{folders}{name}")).changed() {
                        if include {
                            runner.skipped.remove(path);
                        } else {
                            runner.skipped.insert(path.clone());
                        }
                    }
                });
            }
        });
}

fn results(ui: &mut Ui, runner: &mut Runner, commands: &mut Vec<Command>) {
    ui.horizontal(|ui| {
        match &runner.state {
            State::Running(running) => {
                ui.add(Spinner::new().size(14.0));
                let seconds = running.started.elapsed().as_secs_f32();
                ui.label(format!("Running… {seconds:.0} s"));
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
            _ => {
                ui.heading("Results");
            }
        }
        let Some(results) = runner.results() else {
            return;
        };
        ui.add_space(8.0);
        totals(ui, results);
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            if let State::Running(_) = runner.state {
                if ui.button("Stop").clicked() {
                    commands.push(Command::StopRun);
                }
                return;
            }
            if ui.button("Run again").clicked() {
                commands.push(Command::StartRun);
            }
            if ui
                .button("Settings")
                .on_hover_text("Choose what to run")
                .clicked()
            {
                commands.push(Command::SetUpRun(runner.scope.clone()));
            }
            if results.finished.is_some() {
                ui.menu_button("Export", |ui| {
                    for (name, junit) in [("JSON…", false), ("JUnit XML…", true)] {
                        if ui.button(name).clicked() {
                            commands.push(Command::ExportRun { junit });
                            ui.close();
                        }
                    }
                });
            }
        });
    });
    ui.add_space(6.0);
    let Some(results) = runner.results() else {
        return;
    };
    if let Some(error) = &results.error {
        ui.colored_label(colors().bad, error);
        ui.add_space(4.0);
    }
    let failed = results
        .executions
        .iter()
        .filter(|execution| execution.failed())
        .count();
    let some = |count: usize| {
        if count == 0 {
            String::new()
        } else {
            count.to_string()
        }
    };
    let headings = [
        (false, "All", some(results.executions.len())),
        (true, "Failed", some(failed)),
    ];
    let mut only_failed = runner.only_failed;
    widgets::row(ui, 34.0, |ui| {
        widgets::sections(ui, &mut only_failed, &headings, colors().faint);
    });
    ui.add_space(6.0);
    let shown: Vec<_> = results
        .executions
        .iter()
        .enumerate()
        .filter(|(_, execution)| !only_failed || execution.failed())
        .collect();
    let mut selected = runner.selected;
    let numbered = runner.iterations > 1;
    ScrollArea::vertical()
        .id_salt("results")
        .auto_shrink(false)
        .stick_to_bottom(matches!(runner.state, State::Running(_)))
        .show_rows(ui, theme::row_height(), shown.len(), |ui, range| {
            for (index, execution) in &shown[range] {
                if row(ui, execution, numbered, selected == Some(*index)) {
                    selected = (selected != Some(*index)).then_some(*index);
                }
            }
        });
    runner.selected = selected;
    runner.only_failed = only_failed;
}

fn totals(ui: &mut Ui, results: &Results) {
    let (mut tests, mut failed_tests, mut failed_requests) = (0, 0, 0);
    for execution in &results.executions {
        let exchange = &execution.exchange;
        tests += exchange.tests.len();
        failed_tests += exchange
            .tests
            .iter()
            .filter(|test| test.failure.is_some())
            .count();
        failed_requests += usize::from(exchange.error.is_some());
        failed_requests += exchange.script_errors.len();
    }
    let count =
        |count: usize, noun: &str| format!("{count} {noun}{}", if count == 1 { "" } else { "s" });
    ui.weak(format!(
        "{}, {}",
        count(results.executions.len(), "request"),
        count(tests, "test")
    ));
    let failures = failed_tests + failed_requests;
    if failures > 0 {
        ui.colored_label(colors().bad, count(failures, "failure"));
    } else if results.finished.is_some() {
        ui.colored_label(colors().ok, "All passed");
    }
    if let Some(finished) = &results.finished {
        ui.weak(format!("{:.1} s", finished.summary.duration.as_secs_f32()));
    }
}

/// One result; returns whether it was clicked.
fn row(ui: &mut Ui, execution: &Execution, numbered: bool, selected: bool) -> bool {
    let exchange = &execution.exchange;
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::row_height()),
        Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &execution.name)
    });
    if selected || response.hovered() || response.has_focus() {
        let fill = if selected {
            colors().selected
        } else {
            colors().hover
        };
        ui.painter().rect_filled(rect, 3.0, fill);
    }
    let center = rect.center().y;
    let text = |x: f32, align, text: String, font, color| {
        ui.painter()
            .text(egui::pos2(x, center), align, text, font, color)
    };
    let (small, body) = (theme::mono_bold(10.5), theme::sans(13.0));
    let mark = if execution.failed() {
        colors().bad
    } else {
        colors().ok
    };
    let mark = if exchange.skipped {
        colors().faint
    } else {
        mark
    };
    ui.painter()
        .circle_filled(egui::pos2(rect.left() + 10.0, center), 3.5, mark);
    let mut x = rect.left() + 24.0;
    if numbered {
        let number = execution.iteration.to_string();
        text(
            x,
            Align2::LEFT_CENTER,
            number,
            small.clone(),
            colors().faint,
        );
        x += 34.0;
    }
    let method = theme::short_method(&execution.method).to_owned();
    text(
        x,
        Align2::LEFT_CENTER,
        method,
        small,
        theme::method_color(&execution.method),
    );
    x += 38.0;

    let right = rect.right() - 10.0;
    let time = exchange.response.as_ref();
    let time = time.map(|response| format!("{} ms", response.timings.total.as_millis()));
    let time = time.unwrap_or_default();
    text(
        right,
        Align2::RIGHT_CENTER,
        time,
        body.clone(),
        colors().dim,
    );
    let (status, color) = match (&exchange.response, exchange.skipped) {
        (Some(response), _) => (
            response.status.to_string(),
            theme::status_color(response.status),
        ),
        (None, true) => ("skipped".into(), colors().dim),
        (None, false) => ("failed".into(), colors().bad),
    };
    text(
        right - 80.0,
        Align2::RIGHT_CENTER,
        status,
        body.clone(),
        color,
    );
    if !exchange.tests.is_empty() || !exchange.script_errors.is_empty() {
        let ran = exchange.tests.iter().filter(|test| !test.skipped).count();
        let ran = ran + exchange.script_errors.len();
        let failed = exchange.failed_tests();
        let color = if failed > 0 {
            colors().bad
        } else {
            colors().dim
        };
        let tests = format!("{}/{ran} tests", ran - failed);
        text(right - 150.0, Align2::RIGHT_CENTER, tests, body, color);
    }
    let name = egui::Rect::from_min_max(
        egui::pos2(x, rect.top()),
        egui::pos2(right - 230.0, rect.bottom()),
    );
    // Painted, because the row itself already carries the name.
    let mut job = egui::text::LayoutJob::simple_singleline(
        execution.name.clone(),
        theme::sans(13.0),
        colors().ink,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(name.width().max(0.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let top = center - galley.size().y / 2.0;
    ui.painter()
        .galley(egui::pos2(name.left(), top), galley, colors().ink);
    response.clicked()
}
