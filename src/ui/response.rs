//! What came back: body, headers, cookies, tests, console and timings.
use super::{fields, syntax, theme};
use crate::{
    app::{Command, ReplySection, ReplyView, Tab},
    format::Language,
    sender::{Exchange, excerpt},
};
use eframe::egui::{self, Label, Layout, RichText, ScrollArea, Spinner, TextWrapMode, Ui, vec2};
use restman_engine::{CookieJar, Response};
use std::time::Duration;

pub(crate) fn show(ui: &mut Ui, tab: &mut Tab, cookies: &CookieJar, commands: &mut Vec<Command>) {
    if let Some(pending) = &tab.pending {
        ui.horizontal(|ui| {
            ui.add(Spinner::new().size(14.0));
            let seconds = pending.started.elapsed().as_secs_f32();
            ui.label(format!("Sending… {seconds:.1} s"));
        });
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        return;
    }
    if let Some(reply) = &tab.reply {
        exchange(ui, tab.id, &mut tab.reply_view, reply, cookies, commands);
        return;
    }
    let shortcut = if cfg!(target_os = "macos") {
        "Cmd+Enter"
    } else {
        "Ctrl+Enter"
    };
    ui.weak(format!(
        "Send the request to see its response ({shortcut})."
    ));
}

/// One request's outcome. `id` tells several of them apart.
pub(crate) fn exchange(
    ui: &mut Ui,
    id: u64,
    view: &mut ReplyView,
    reply: &Exchange,
    cookies: &CookieJar,
    commands: &mut Vec<Command>,
) {
    let passed = reply
        .tests
        .iter()
        .filter(|test| test.failure.is_none() && !test.skipped)
        .count();
    let some = |count: usize| {
        if count == 0 {
            String::new()
        } else {
            count.to_string()
        }
    };
    let ran = reply.tests.iter().filter(|test| !test.skipped).count() + reply.script_errors.len();
    let tests = if ran == 0 {
        String::new()
    } else {
        format!("{passed}/{ran}")
    };
    let cookie_list = reply
        .response
        .as_ref()
        .map(|response| cookies.matching(&response.url))
        .unwrap_or_default();
    ui.horizontal(|ui| {
        let headers = reply
            .response
            .as_ref()
            .map_or(0, |response| response.headers.len());
        fields::sections(
            ui,
            &mut view.section,
            &[
                (ReplySection::Body, "Body", String::new()),
                (ReplySection::Headers, "Headers", some(headers)),
                (ReplySection::Cookies, "Cookies", some(cookie_list.len())),
                (ReplySection::Tests, "Tests", tests),
                (
                    ReplySection::Console,
                    "Console",
                    some(
                        reply
                            .console
                            .iter()
                            .filter(|line| line.level != "sent")
                            .count(),
                    ),
                ),
                (ReplySection::Details, "Details", String::new()),
            ],
            if reply.failed_tests() > 0 {
                theme::ERROR
            } else {
                theme::GOOD
            },
        );
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(response) = &reply.response {
                summary(ui, reply, response);
            }
        });
    });
    ui.add_space(6.0);
    if let Some(error) = &reply.error {
        ui.add(Label::new(RichText::new(error).color(theme::ERROR)).wrap());
        ui.add_space(6.0);
    }
    if reply.skipped {
        ui.weak("A pre-request script skipped this request.");
    }
    match view.section {
        ReplySection::Body => {
            if let Some(response) = &reply.response {
                body(ui, id, &mut view.raw, reply, response, commands);
            }
        }
        ReplySection::Headers => {
            let headers = reply
                .response
                .as_ref()
                .map(|response| response.headers.as_slice());
            list(ui, headers.unwrap_or_default(), "No headers.");
        }
        ReplySection::Cookies => {
            if cookie_list.is_empty() {
                ui.weak("No cookies are stored for this address.");
            }
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for cookie in &cookie_list {
                    ui.horizontal(|ui| {
                        if theme::close_button(ui, "Delete cookie").clicked() {
                            cookies.remove(cookie);
                        }
                        ui.monospace(RichText::new(&cookie.name).color(theme::BRIGHT));
                        ui.monospace(&cookie.value);
                        let mut notes = format!("{}{}", cookie.domain, cookie.path);
                        if let Some(expires) = &cookie.expires {
                            notes.push_str(&format!(" · until {expires}"));
                        }
                        for (set, note) in
                            [(cookie.secure, "secure"), (cookie.http_only, "HTTP only")]
                        {
                            if set {
                                notes.push_str(&format!(" · {note}"));
                            }
                        }
                        ui.weak(notes);
                    });
                }
            });
        }
        ReplySection::Tests => test_results(ui, reply),
        ReplySection::Console => console(ui, reply),
        ReplySection::Details => details(ui, reply),
    }
}

fn summary(ui: &mut Ui, reply: &Exchange, response: &Response) {
    ui.spacing_mut().item_spacing.x = 12.0;
    ui.weak(size(response.transferred));
    ui.weak(format!("{} ms", response.timings.total.as_millis()));
    let status = format!("{} {}", response.status, response.reason);
    let color = theme::status_color(response.status);
    ui.label(RichText::new(status.trim_end()).color(color).strong());
    let failed = reply.failed_tests();
    if failed > 0 {
        let noun = if failed == 1 { "failure" } else { "failures" };
        ui.colored_label(theme::ERROR, format!("{failed} {noun}"));
    }
}

fn body(
    ui: &mut Ui,
    id: u64,
    raw: &mut bool,
    reply: &Exchange,
    response: &Response,
    commands: &mut Vec<Command>,
) {
    if reply.body_dropped {
        ui.weak("The body was not kept, to save memory in a long run.");
        return;
    }
    if response.body.is_empty() {
        ui.weak("The response has no body.");
        return;
    }
    let text = &reply.body;
    let lines = match &text.pretty {
        Some(pretty) if !*raw => pretty,
        _ => &text.raw,
    };
    ui.horizontal(|ui| {
        if text.pretty.is_some() {
            for (name, value) in [("Pretty", false), ("Raw", true)] {
                if ui.selectable_label(*raw == value, name).clicked() {
                    *raw = value;
                }
            }
        }
        if !text.binary && ui.button("Copy").clicked() {
            // The displayed lines may be broken up; copy what was received.
            let copy = if text.pretty.is_some() && !*raw {
                lines.join("\n")
            } else {
                String::from_utf8_lossy(&response.body).into_owned()
            };
            ui.copy_text(copy);
        }
        if ui.button("Save…").clicked() {
            commands.push(Command::SaveReply);
        }
    });
    ui.add_space(6.0);
    if text.binary {
        ui.weak(format!("{} of binary data.", size(response.body.len())));
        return;
    }
    let language = if *raw { Language::Plain } else { text.language };
    theme::surface(theme::INPUT_DARK).show(ui, |ui| {
        let digits = lines.len().to_string().len();
        let height = syntax::CODE_SIZE + 4.0;
        // Only the visible lines are laid out, so size does not matter.
        ScrollArea::both()
            .id_salt(("reply", id, *raw))
            .auto_shrink(false)
            .show_rows(ui, height, lines.len(), |ui, range| {
                for index in range {
                    ui.horizontal(|ui| {
                        ui.set_height(height);
                        ui.add_space(6.0);
                        let number = RichText::new(format!("{:>digits$}", index + 1))
                            .font(egui::FontId::monospace(syntax::CODE_SIZE))
                            .color(theme::FAINT);
                        ui.add(Label::new(number).selectable(false));
                        ui.add_space(6.0);
                        ui.add(
                            Label::new(syntax::code(&lines[index], language))
                                .wrap_mode(TextWrapMode::Extend),
                        );
                    });
                }
            });
    });
}

fn list(ui: &mut Ui, rows: &[(String, String)], empty: &str) {
    if rows.is_empty() {
        ui.weak(empty);
        return;
    }
    ScrollArea::vertical()
        .id_salt(empty)
        .auto_shrink(false)
        .show(ui, |ui| table(ui, rows));
}

pub(crate) fn table(ui: &mut Ui, rows: &[(String, String)]) {
    for (name, value) in rows {
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(200.0, 18.0), |ui| {
                ui.set_width(200.0);
                ui.add(Label::new(RichText::new(name).color(theme::MUTED)).truncate());
            });
            ui.add(Label::new(RichText::new(value).monospace()).wrap());
        });
        ui.add_space(3.0);
    }
}

fn test_results(ui: &mut Ui, reply: &Exchange) {
    if reply.tests.is_empty() && reply.script_errors.is_empty() {
        ui.weak("No tests ran.");
        return;
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for error in &reply.script_errors {
            result(ui, "Error", theme::ERROR, error, None);
        }
        for test in &reply.tests {
            let (mark, color) = match &test.failure {
                Some(_) => ("Fail", theme::ERROR),
                None if test.skipped => ("Skip", theme::MUTED),
                None => ("Pass", theme::GOOD),
            };
            let failure = test
                .failure
                .as_ref()
                .map(|failure| failure.message.as_str());
            result(ui, mark, color, &test.name, failure);
        }
    });
}

fn result(ui: &mut Ui, mark: &str, color: egui::Color32, text: &str, detail: Option<&str>) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(36.0, 18.0), |ui| {
            ui.set_width(36.0);
            ui.label(RichText::new(mark).color(color).strong());
        });
        ui.vertical(|ui| {
            ui.add(Label::new(text).wrap());
            if let Some(detail) = detail {
                ui.add(Label::new(RichText::new(detail).color(theme::MUTED)).wrap());
            }
        });
    });
    ui.add_space(5.0);
}

fn console(ui: &mut Ui, reply: &Exchange) {
    // The request itself is what the other sections are about.
    let mut lines = reply
        .console
        .iter()
        .filter(|line| line.level != "sent")
        .peekable();
    if lines.peek().is_none() {
        ui.weak("Scripts wrote nothing to the console.");
        return;
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for line in lines {
            let text = RichText::new(&line.text).monospace();
            ui.add(Label::new(text.color(theme::level_color(&line.level))).wrap());
            ui.add_space(3.0);
        }
    });
}

/// What was sent, and where the time went.
fn details(ui: &mut Ui, reply: &Exchange) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if let Some(response) = &reply.response {
            ui.label(RichText::new("Timing").color(theme::BRIGHT));
            ui.add_space(4.0);
            let timings = &response.timings;
            let rows = [
                ("Name lookup", timings.dns),
                ("Connect", timings.connect),
                ("TLS", timings.tls),
                ("Waiting", timings.first_byte),
                ("Download", timings.download),
                ("Total", timings.total),
            ]
            .map(|(name, time)| {
                (
                    name.into(),
                    format!("{:.1} ms", time.as_secs_f64() * 1000.0),
                )
            });
            table(ui, &rows);
            if !response.redirects.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Redirects").color(theme::BRIGHT));
                ui.add_space(4.0);
                let rows: Vec<_> = response
                    .redirects
                    .iter()
                    .map(|redirect| (redirect.status.to_string(), redirect.from.to_string()))
                    .collect();
                table(ui, &rows);
            }
            ui.add_space(8.0);
        }
        let Some(request) = &reply.request else {
            return;
        };
        ui.label(RichText::new("Request as sent").color(theme::BRIGHT));
        ui.add_space(4.0);
        let mut lines = vec![(request.method.clone(), request.url.to_string())];
        if let Some(response) = &reply.response {
            lines.push(("Protocol".into(), response.version.into()));
        }
        table(ui, &lines);
        if !request.unresolved.is_empty() {
            let names = request.unresolved.join(", ");
            ui.colored_label(theme::ERROR, format!("Variables without a value: {names}"));
            ui.add_space(3.0);
        }
        table(ui, &request.headers);
        if let Some(body) = &request.body {
            let shown = excerpt(body);
            let name = format!("Body, {}", size(body.len()));
            table(ui, &[(name, shown)]);
        }
    });
}

fn size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
