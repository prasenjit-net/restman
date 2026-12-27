//! What came back: body, headers, cookies, tests, console and timings.
use super::{
    fields::padded,
    icons::{self, Icon},
    syntax,
    theme::{self, colors},
    widgets,
};
use crate::{
    app::{BodyMode, Command, ReplySection, ReplyView, Tab},
    format::{BodyText, Grid, Language},
    search::{LIMIT, Search},
    sender::{Exchange, excerpt},
};
use eframe::egui::{
    self, Align2, Id, Key, Label, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit,
    TextWrapMode, Ui, WidgetInfo, pos2,
    text::{CCursor, CCursorRange},
    vec2,
};
use restman_engine::{CookieJar, Response};
use std::{collections::BTreeSet, time::Duration};

pub(crate) fn show(ui: &mut Ui, tab: &mut Tab, cookies: &CookieJar, commands: &mut Vec<Command>) {
    if tab.pending.is_some() {
        widgets::empty(ui, "", "Waiting for the response.", |_| {});
    } else if let Some(reply) = &tab.reply {
        exchange(ui, tab.id, &mut tab.reply_view, reply, cookies, commands);
    } else {
        let text = "Send the request and the response appears here. Afterwards, the line above \
                    shows where the time went.";
        widgets::empty(ui, "No response yet", text, |_| {});
    }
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
    let headers = reply
        .response
        .as_ref()
        .map_or(0, |response| response.headers.len());
    let logged = reply.console.iter().filter(|line| line.level != "sent");
    let failed = reply.failed_tests() > 0;
    let headings = [
        (ReplySection::Body, "Body", String::new()),
        (ReplySection::Headers, "Headers", some(headers)),
        (ReplySection::Cookies, "Cookies", some(cookie_list.len())),
        (ReplySection::Tests, "Tests", tests),
        (ReplySection::Console, "Console", some(logged.count())),
        (ReplySection::Details, "Details", String::new()),
    ];
    let remarks = if failed { colors().bad } else { colors().faint };
    // In a narrow pane, the outcome goes below the headings.
    let wide = ui.available_width() > if failed { 900.0 } else { 810.0 };
    widgets::strip(ui, |ui| {
        let section = &mut view.section;
        if wide {
            widgets::sections(ui, section, &headings, remarks);
            widgets::rest(ui, |ui| outcome(ui, view, reply, commands));
        } else {
            ScrollArea::horizontal()
                .id_salt("headings")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| widgets::sections(ui, section, &headings, remarks));
                });
        }
    });
    if !wide && reply.response.is_some() {
        widgets::strip(ui, |ui| {
            widgets::rest(ui, |ui| outcome(ui, view, reply, commands));
        });
    }
    if let Some(error) = &reply.error {
        padded(ui, |ui| {
            let title = RichText::new("There is no response").font(theme::bold(14.0));
            ui.label(title.color(colors().ink));
            ui.add_space(4.0);
            ui.add(Label::new(RichText::new(error).color(colors().bad)).wrap());
        });
    }
    if reply.skipped {
        nothing(ui, "A pre-request script skipped this request.");
    }
    match view.section {
        ReplySection::Body => {
            if let Some(response) = &reply.response {
                body(ui, id, view, reply, response, commands);
            }
        }
        ReplySection::Headers => {
            let headers = reply.response.as_ref();
            let headers = headers.map(|response| response.headers.as_slice());
            let headers = headers.unwrap_or_default();
            if headers.is_empty() {
                nothing(ui, "No headers.");
            }
            scrolled(ui, |ui| table(ui, headers));
        }
        ReplySection::Cookies => {
            if cookie_list.is_empty() {
                nothing(ui, "No cookies are stored for this address.");
            }
            scrolled(ui, |ui| {
                for cookie in &cookie_list {
                    ui.horizontal(|ui| {
                        if widgets::close_button(ui, "Delete cookie").clicked() {
                            cookies.remove(cookie);
                        }
                        ui.monospace(RichText::new(&cookie.name).color(colors().key));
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

/// Status and size, and what can be done with the body; laid out from the
/// right.
fn outcome(ui: &mut Ui, view: &mut ReplyView, reply: &Exchange, commands: &mut Vec<Command>) {
    let Some(response) = &reply.response else {
        return;
    };
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.add_space(6.0);
    let text = &reply.body;
    if view.section == ReplySection::Body && !reply.body_dropped && !response.body.is_empty() {
        if widgets::icon_button(ui, Icon::Download, "Save response to a file").clicked() {
            commands.push(Command::SaveReply);
        }
        if !text.binary && widgets::icon_button(ui, Icon::Copy, "Copy response").clicked() {
            // The displayed lines may be broken up; copy what was received.
            let copy = match &text.pretty {
                Some(lines) if view.mode != BodyMode::Raw => lines.join("\n"),
                _ => String::from_utf8_lossy(&response.body).into_owned(),
            };
            commands.push(Command::Copy(copy, "Response copied".into()));
        }
        if !text.binary {
            let on = view.search.is_some();
            let hint = format!("Find in response  {}", widgets::shortcut("F"));
            if widgets::toggle_button(ui, Icon::Search, &hint, on).clicked() {
                if on {
                    view.search = None;
                } else {
                    commands.push(Command::Find);
                }
            }
        }
        if text.pretty.is_some() {
            widgets::segmented(
                ui,
                &mut view.mode,
                &[
                    (BodyMode::Pretty, "Pretty"),
                    (BodyMode::Raw, "Raw"),
                    (BodyMode::Table, "Table"),
                ],
            );
        }
        ui.add_space(6.0);
    }
    let faint = |text: String| RichText::new(text).size(12.0).color(colors().dim);
    ui.label(faint(size(response.transferred)));
    ui.add_space(6.0);
    let status = format!("{} {}", response.status, response.reason);
    widgets::badge(ui, status.trim_end(), theme::status_color(response.status));
    let failed = reply.failed_tests();
    if failed > 0 {
        let noun = if failed == 1 { "failure" } else { "failures" };
        widgets::badge(ui, &format!("{failed} {noun}"), colors().bad);
    }
}

fn nothing(ui: &mut Ui, text: &str) {
    widgets::empty(ui, "", text, |_| {});
}

fn scrolled(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .id_salt("reply")
        .auto_shrink(false)
        .show(ui, |ui| padded(ui, content));
}

/// Which lines are left when some objects and lists are folded away.
struct Folds {
    /// For each one: the row it is in, and how many lines are hidden so far.
    folds: Vec<(usize, usize)>,
    hidden: usize,
}

impl Folds {
    fn new(text: &BodyText, folded: &BTreeSet<usize>) -> Self {
        let mut folds = Vec::new();
        let (mut hidden, mut end) = (0, None);
        for &line in folded {
            // Not those within another one.
            if end.is_some_and(|end| line <= end) {
                continue;
            }
            let Some(last) = text.nodes.get(line).and_then(|node| node.end) else {
                continue;
            };
            let row = line - hidden;
            hidden += last - line;
            folds.push((row, hidden));
            end = Some(last);
        }
        Self { folds, hidden }
    }

    fn line(&self, row: usize) -> usize {
        let before = self.folds.partition_point(|(at, _)| *at < row);
        row + before.checked_sub(1).map_or(0, |last| self.folds[last].1)
    }

    /// The row of a line that is not hidden.
    fn row(&self, line: usize) -> usize {
        let before = self.folds.partition_point(|(at, _)| self.line(*at) < line);
        line - before.checked_sub(1).map_or(0, |last| self.folds[last].1)
    }
}

/// The field to search with, its keys, and how many matches there are.
fn find_bar(ui: &mut Ui, id: u64, view: &mut ReplyView, text: &BodyText) {
    let raw = text.pretty.is_none() || view.mode == BodyMode::Raw;
    let Some(search) = &mut view.search else {
        return;
    };
    let field_id = Id::unique(("find", id));
    if ui.memory(|memory| memory.has_focus(field_id)) {
        // Before the field sees them. Shift first: the other would match too.
        let (back, on) = ui.input_mut(|input| {
            let back = input.consume_key(Modifiers::SHIFT, Key::Enter);
            (back, input.consume_key(Modifiers::NONE, Key::Enter))
        });
        if back || on {
            search.step(on);
        }
    }
    let mut close = false;
    widgets::strip(ui, |ui| {
        let width = (ui.available_width() - 210.0).clamp(80.0, 340.0);
        let edit = TextEdit::singleline(&mut search.text)
            .id(field_id)
            .margin(egui::Margin::symmetric(8, 4))
            .desired_width(width)
            .hint_text(RichText::new("Find in response").color(colors().faint));
        let field = theme::named(ui.add(edit), "Find in response");
        if std::mem::take(&mut search.focus) {
            field.request_focus();
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), field_id) {
                let end = CCursor::new(search.text.chars().count());
                let all = CCursorRange::two(CCursor::new(0), end);
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), field_id);
            }
        }
        close = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Escape));
        search.update(text, raw);
        let count = search.matches().len();
        let more = if count == LIMIT { "+" } else { "" };
        let summary = match count {
            0 if search.text.is_empty() => String::new(),
            0 => "No matches".into(),
            _ => format!("{} of {count}{more}", search.current + 1),
        };
        let color = match count {
            0 => colors().bad,
            _ => colors().dim,
        };
        ui.add_space(4.0);
        ui.label(RichText::new(summary).size(12.0).color(color));
        widgets::rest(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(6.0);
            close |= widgets::icon_button(ui, Icon::Cross, "Close the search").clicked();
            for (icon, name, forward) in [
                (Icon::Down, "Next match", true),
                (Icon::Up, "Previous match", false),
            ] {
                if widgets::icon_button(ui, icon, name).clicked() {
                    search.step(forward);
                }
            }
        });
    });
    if close {
        view.search = None;
    }
}

/// Unfold what hides the current match, if it is to be shown.
fn unfold(view: &mut ReplyView, text: &BodyText) {
    let search = view.search.as_ref().filter(|search| search.reveal);
    if let Some(found) = search.and_then(Search::current) {
        view.folded.retain(|fold| {
            let end = text.nodes.get(*fold).and_then(|node| node.end);
            found.end.0 <= *fold || end.is_none_or(|end| end < found.start.0)
        });
    }
}

/// A scroll area of lines that shows the current match if it is to be shown.
/// `left` is where the lines' text starts, `row` finds the row of a line.
fn lines_area(
    ui: &Ui,
    id: Id,
    view: &mut ReplyView,
    lines: &[String],
    left: f32,
    row: impl Fn(usize) -> usize,
) -> ScrollArea {
    let area = ScrollArea::both().id_salt(id).auto_shrink(false);
    let search = view.search.as_mut();
    let Some(search) = search.filter(|search| search.reveal) else {
        return area;
    };
    search.reveal = false;
    let Some(found) = search.current() else {
        return area;
    };
    let known = ui.data(|data| data.get_temp::<(egui::Vec2, egui::Vec2)>(id));
    let (offset, size) = known.unwrap_or((egui::Vec2::ZERO, ui.available_size()));
    let line = &lines[found.start.0];
    let to = if found.end.0 == found.start.0 {
        found.end.1
    } else {
        line.len()
    };
    let width = |text: &str| widgets::text_width(ui, text, theme::mono(syntax::CODE_SIZE));
    let start = left + width(&line[..found.start.1]);
    let end = start + width(&line[found.start.1..to]);
    let top = row(found.start.0) as f32 * syntax::LINE_HEIGHT;
    // Move no further than needed, with something around the match. Its start
    // matters most if there is no room for all of it.
    let nearest = |offset: f32, size: f32, start: f32, end: f32, around: f32| {
        let around = around.min(size * 0.2);
        offset.max(end + around - size).min(start - around).max(0.0)
    };
    let mut x = nearest(offset.x, size.x, start, end, 60.0);
    if end + 60.0 < size.x {
        // Everything before it fits as well.
        x = 0.0;
    }
    let (height, around) = (syntax::LINE_HEIGHT, 2.0 * syntax::LINE_HEIGHT);
    let y = nearest(offset.y, size.y, top, top + height, around);
    area.scroll_offset(vec2(x, y))
}

/// Note what a [`lines_area`] shows.
fn note_shown<R>(ui: &Ui, id: Id, output: &egui::scroll_area::ScrollAreaOutput<R>) {
    let shown = (output.state.clamped_offset(), output.inner_rect.size());
    ui.data_mut(|data| data.insert_temp(id, shown));
}

fn number_width(digits: usize) -> f32 {
    20.0 + 8.0 * digits.max(3) as f32
}

const PATH_HEIGHT: f32 = 28.0;

fn body(
    ui: &mut Ui,
    id: u64,
    view: &mut ReplyView,
    reply: &Exchange,
    response: &Response,
    commands: &mut Vec<Command>,
) {
    if reply.body_dropped {
        nothing(ui, "The body was not kept, to save memory in a long run.");
        return;
    }
    if response.body.is_empty() {
        nothing(ui, "The response has no body.");
        return;
    }
    let text = &reply.body;
    if text.binary {
        let what = format!("{} of binary data.", size(response.body.len()));
        nothing(ui, &what);
        return;
    }
    if text.pretty.is_some() && view.mode == BodyMode::Table {
        // Its cells are cut off, so there is no searching it.
        view.search = None;
    }
    find_bar(ui, id, view, text);
    match (&text.pretty, view.mode) {
        (Some(_), BodyMode::Table) => match text.grid() {
            Some(rows) => grid(ui, id, rows),
            None => {
                let why = "The table needs a list of objects in the response.";
                widgets::empty(ui, "Nothing to tabulate", why, |_| {});
            }
        },
        (Some(lines), BodyMode::Pretty) => {
            let space = ui.available_rect_before_wrap();
            let foot = space.with_min_y(space.bottom() - PATH_HEIGHT);
            let place = space.with_max_y(foot.top());
            widgets::area(ui, "json", place, egui::Color32::TRANSPARENT, |ui| {
                json(ui, id, lines, text, view, commands);
            });
            path(ui, foot, text, view.hovered);
        }
        _ => {
            let digits = text.raw.len().to_string().len();
            let height = syntax::LINE_HEIGHT;
            ui.add_space(6.0);
            ui.spacing_mut().interact_size.y = height;
            let area_id = Id::unique(("raw", id));
            let left = number_width(digits) + ui.spacing().item_spacing.x;
            let area = lines_area(ui, area_id, view, &text.raw, left, |line| line);
            let shown = area.show_rows(ui, height, text.raw.len(), |ui, range| {
                for index in range {
                    widgets::row(ui, height, |ui| {
                        let line = &text.raw[index];
                        number(ui, index, digits);
                        let job = syntax::marked(line, Language::Plain, &marks(view, index, line));
                        ui.add(Label::new(job).wrap_mode(TextWrapMode::Extend));
                    });
                }
            });
            note_shown(ui, area_id, &shown);
        }
    }
}

/// What the search has found in a line.
fn marks(view: &ReplyView, index: usize, line: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let search = view.search.as_ref();
    search.map_or_else(Vec::new, |search| search.marks(index, line.len()))
}

fn number(ui: &mut Ui, index: usize, digits: usize) -> Rect {
    let size = vec2(number_width(digits), syntax::LINE_HEIGHT);
    let (place, _) = ui.allocate_exact_size(size, Sense::hover());
    let at = place.right_center() - vec2(6.0, 0.0);
    let font = theme::mono(syntax::CODE_SIZE);
    let text = (index + 1).to_string();
    let color = colors().faint;
    widgets::line(ui, at, Align2::RIGHT_CENTER, &text, font, color, size.x);
    place
}

/// Indented JSON, whose objects and lists can be folded. Only the visible lines
/// are laid out, so size does not matter.
fn json(
    ui: &mut Ui,
    id: u64,
    lines: &[String],
    text: &BodyText,
    view: &mut ReplyView,
    commands: &mut Vec<Command>,
) {
    unfold(view, text);
    let folds = Folds::new(text, &view.folded);
    let digits = lines.len().to_string().len();
    let height = syntax::LINE_HEIGHT;
    let font = theme::mono(syntax::CODE_SIZE);
    let letter = ui.fonts_mut(|fonts| fonts.glyph_width(&font, ' '));
    // An object or list is marked at both ends.
    let marked = view.hovered.and_then(|line| text.nodes.get(line));
    let marked = marked
        .map(|node| node.start)
        .filter(|start| text.nodes[*start].end.is_some());
    let mut hovered = None;
    let mut toggle = None;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ui.spacing_mut().interact_size.y = height;
    const ARROW: f32 = 20.0;
    let area_id = Id::unique(("json", id));
    let left = number_width(digits) + ARROW;
    let area = lines_area(ui, area_id, view, lines, left, |line| folds.row(line));
    let shown = area.show_rows(ui, height, lines.len() - folds.hidden, |ui, range| {
        for row in range {
            let index = folds.line(row);
            let node = text.nodes[index];
            let line = &lines[index];
            let background = ui.painter().add(egui::Shape::Noop);
            let shown = ui.horizontal(|ui| {
                ui.set_height(height);
                number(ui, index, digits);
                let size = vec2(ARROW, height);
                let (arrow, _) = ui.allocate_exact_size(size, Sense::hover());
                let left = arrow.right();
                let folded = view.folded.contains(&index);
                if node.end.is_some() {
                    let place = arrow.expand2(vec2(2.0, 0.0));
                    let salt = ui.scope_id().with(("fold", index));
                    let button = ui.interact(place, salt, Sense::click());
                    button.widget_info(|| {
                        let action = if folded { "Expand" } else { "Collapse" };
                        let name = format!("{action} {}", text.path(index));
                        WidgetInfo::labeled(egui::Role::Button, true, name)
                    });
                    let color = if button.hovered() {
                        colors().accent_text
                    } else {
                        colors().faint
                    };
                    let at = arrow.center();
                    widgets::caret(ui, ui.painter(), at, button.id, !folded, color);
                    if button.clicked() {
                        toggle = Some(index);
                    }
                }
                let depth = (line.len() - line.trim_start().len()) / 2;
                let guide = Stroke::new(1.0, colors().line);
                for level in 0..depth {
                    let x = left + letter * 2.0 * level as f32 + 1.0;
                    ui.painter().vline(x, arrow.y_range(), guide);
                }
                let mut job = syntax::marked(line, text.language, &marks(view, index, line));
                if let (true, Some(end)) = (folded, node.end) {
                    let mut add = |text: &str, color, background| {
                        let mut format = egui::TextFormat::simple(font.clone(), color);
                        format.background = background;
                        format.line_height = Some(height);
                        job.append(text, 0.0, format);
                    };
                    let what = folded_text(text, index, end, line.ends_with('['));
                    add(&what, colors().faint, colors().hover);
                    let close = lines[end].trim_start();
                    add(close, colors().ink, egui::Color32::TRANSPARENT);
                }
                ui.add(Label::new(job).wrap_mode(TextWrapMode::Extend))
            });
            let place = shown.response.rect;
            let right = place.right().max(ui.clip_rect().right());
            let place = place.with_max_x(right);
            let over = ui.rect_contains_pointer(place);
            if over {
                hovered = Some(index);
            }
            if over || marked == Some(node.start) {
                let fill = egui::Shape::rect_filled(place, 0.0, colors().hover);
                ui.painter().set(background, fill);
            }
            if shown.inner.clicked() {
                let path = text.path(index);
                let message = format!("Copied {path}");
                commands.push(Command::Copy(path, message));
            }
        }
        if ui.rect_contains_pointer(ui.clip_rect()) {
            view.hovered = hovered;
        }
    });
    note_shown(ui, area_id, &shown);
    if let Some(line) = toggle
        && !view.folded.remove(&line)
    {
        view.folded.insert(line);
    }
}

fn folded_text(text: &BodyText, start: usize, end: usize, list: bool) -> String {
    let within = &text.nodes[start + 1..end];
    let count = within
        .iter()
        .enumerate()
        .filter(|(at, node)| node.is_child(start) && node.start == start + 1 + at)
        .count();
    let noun = match (list, count) {
        (true, 1) => "item",
        (true, _) => "items",
        (false, 1) => "field",
        (false, _) => "fields",
    };
    format!(" {count} {noun} ")
}

/// Where the pointer is in the JSON.
fn path(ui: &Ui, place: Rect, text: &BodyText, hovered: Option<usize>) {
    let line = Stroke::new(1.0, colors().line);
    ui.painter().hline(place.x_range(), place.top() + 0.5, line);
    let shown = match hovered.filter(|line| *line < text.nodes.len()) {
        Some(line) => text.path(line),
        None => "Hover a line for its path. Click its text to copy it.".into(),
    };
    let at = place.left_center() + vec2(14.0, 0.0);
    let font = theme::mono(12.0);
    let width = place.width() - 28.0;
    let color = colors().faint;
    widgets::line(ui, at, Align2::LEFT_CENTER, &shown, font, color, width);
}

/// A list of objects as a table.
fn grid(ui: &mut Ui, id: u64, grid: &Grid) {
    let font = theme::mono(12.5);
    let letter = ui.fonts_mut(|fonts| fonts.glyph_width(&font, ' '));
    // The first rows decide about the widths; the rest is cut off if longer.
    let widths: Vec<f32> = grid
        .columns
        .iter()
        .enumerate()
        .map(|(column, name)| {
            let cells = grid.rows.iter().take(200);
            let longest = cells.map(|row| row[column].chars().count()).max();
            let longest = longest.unwrap_or(0).max(name.chars().count() + 1);
            (letter * longest as f32).clamp(40.0, 360.0) + 24.0
        })
        .collect();
    let total: f32 = widths.iter().sum();
    let line = Stroke::new(1.0, colors().line);
    let row_height = theme::row_height() + 2.0;
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ScrollArea::both()
        .id_salt(("grid", id))
        .auto_shrink(false)
        .show_rows(ui, row_height, grid.rows.len() + 1, |ui, range| {
            let width = total.max(ui.available_width());
            let left = ui.max_rect().left();
            for row in range {
                let size = vec2(width, row_height);
                let (place, response) = ui.allocate_exact_size(size, Sense::hover());
                // The heading stays in place, on top of the first row.
                let Some(cells) = row.checked_sub(1).map(|row| &grid.rows[row]) else {
                    continue;
                };
                if response.contains_pointer() {
                    theme::hovered(ui, place, 0.0);
                }
                let mut x = left;
                for (cell, width) in cells.iter().zip(&widths) {
                    let at = pos2(x, place.top());
                    let place = Rect::from_min_size(at, vec2(*width, row_height));
                    let mut job = syntax::code(cell, Language::Json);
                    for section in &mut job.sections {
                        section.format.font_id = font.clone();
                    }
                    let inside = place.shrink2(vec2(12.0, 0.0));
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt((row, x as i32))
                            .max_rect(inside)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    child.add(Label::new(job).truncate());
                    x += width;
                }
                ui.painter()
                    .hline(place.x_range(), place.bottom() - 0.5, line);
            }
            let top = ui.clip_rect().top();
            let head = Rect::from_min_size(pos2(left, top), vec2(width, row_height));
            ui.painter().rect_filled(head, 0.0, colors().side);
            ui.painter()
                .hline(head.x_range(), head.bottom() - 0.5, line);
            let mut x = left;
            for (name, width) in grid.columns.iter().zip(&widths) {
                let at = pos2(x + 12.0, head.center().y);
                let font = theme::bold(12.0);
                let color = colors().ink;
                widgets::line(ui, at, Align2::LEFT_CENTER, name, font, color, width - 14.0);
                x += width;
            }
        });
}

/// Names and values, each value wrapped in its column.
pub(crate) fn table(ui: &mut Ui, rows: &[(String, String)]) {
    let names = (ui.available_width() * 0.3).clamp(90.0, 220.0);
    for (name, value) in rows {
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(names, 18.0), |ui| {
                ui.set_width(names);
                let name = RichText::new(name).monospace().color(colors().key);
                ui.add(Label::new(name).truncate());
            });
            let value = RichText::new(value).monospace().color(colors().ink);
            ui.add(Label::new(value).wrap());
        });
        ui.add_space(7.0);
    }
}

fn test_results(ui: &mut Ui, reply: &Exchange) {
    if reply.tests.is_empty() && reply.script_errors.is_empty() {
        nothing(ui, "No tests ran.");
        return;
    }
    ScrollArea::vertical()
        .id_salt("tests")
        .auto_shrink(false)
        .show(ui, |ui| {
            let colors = colors();
            for error in &reply.script_errors {
                result(ui, Icon::Cross, colors.bad, error, None, "script error");
            }
            for test in &reply.tests {
                let (icon, color, note) = match &test.failure {
                    Some(_) => (Icon::Cross, colors.bad, "failed"),
                    None if test.skipped => (Icon::Chevron, colors.faint, "skipped"),
                    None => (Icon::Check, colors.ok, "passed"),
                };
                let failure = test
                    .failure
                    .as_ref()
                    .map(|failure| failure.message.as_str());
                result(ui, icon, color, &test.name, failure, note);
            }
        });
}

fn result(
    ui: &mut Ui,
    icon: Icon,
    color: egui::Color32,
    text: &str,
    detail: Option<&str>,
    note: &str,
) {
    let shown = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 8))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let (place, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                icons::paint(ui.painter(), place.center(), 16.0, icon, color);
                let width = ui.available_width() - 80.0;
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add(Label::new(RichText::new(text).color(colors().ink)).wrap());
                    if let Some(detail) = detail {
                        ui.add_space(2.0);
                        let detail = RichText::new(detail).monospace().color(colors().dim);
                        ui.add(Label::new(detail).wrap());
                    }
                });
                let note = RichText::new(note).font(theme::mono(11.5));
                ui.label(note.color(colors().faint));
            });
        });
    let rect = shown.response.rect;
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(ui.max_rect().x_range(), rect.bottom() - 0.5, line);
}

fn console(ui: &mut Ui, reply: &Exchange) {
    // The request itself is what the other sections are about.
    let mut lines = reply
        .console
        .iter()
        .filter(|line| line.level != "sent")
        .peekable();
    if lines.peek().is_none() {
        nothing(ui, "Scripts wrote nothing to the console.");
        return;
    }
    scrolled(ui, |ui| {
        for line in lines {
            let text = RichText::new(&line.text).monospace();
            ui.add(Label::new(text.color(theme::level_color(&line.level))).wrap());
            ui.add_space(5.0);
        }
    });
}

/// What was sent, and where the time went.
fn details(ui: &mut Ui, reply: &Exchange) {
    let heading = |ui: &mut Ui, text: &str| {
        ui.label(
            RichText::new(text)
                .font(theme::bold(13.0))
                .color(colors().ink),
        );
        ui.add_space(7.0);
    };
    scrolled(ui, |ui| {
        if let Some(response) = &reply.response {
            heading(ui, "Timing");
            let timings = &response.timings;
            let time = |name: &str, time: Duration| {
                let milliseconds = time.as_secs_f64() * 1000.0;
                (name.to_owned(), format!("{milliseconds:.1} ms"))
            };
            let mut rows = if timings.reused {
                vec![("Connection".to_owned(), "Reused".to_owned())]
            } else {
                vec![
                    time("Name lookup", timings.dns),
                    time("Connect", timings.connect),
                    time("TLS", timings.tls),
                ]
            };
            rows.extend([
                time("Waiting", timings.first_byte),
                time("Download", timings.download),
                time("Total", timings.total),
            ]);
            table(ui, &rows);
            if !response.redirects.is_empty() {
                ui.add_space(8.0);
                heading(ui, "Redirects");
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
        heading(ui, "Request as sent");
        let mut lines = vec![(request.method.clone(), request.url.to_string())];
        if let Some(response) = &reply.response {
            lines.push(("Protocol".into(), response.version.into()));
        }
        table(ui, &lines);
        if !request.unresolved.is_empty() {
            let names = request.unresolved.join(", ");
            ui.colored_label(colors().bad, format!("Variables without a value: {names}"));
            ui.add_space(7.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_lines_are_left_out() {
        let text = BodyText::new(None, br#"{"a":[1,2],"b":{"c":[3]},"d":4}"#);
        // 0 { 1 a[ 2 3 4] 5 b{ 6 c[ 7 8] 9} 10 d 11 }
        let shown = |folded: &[usize]| {
            let folds = Folds::new(&text, &folded.iter().copied().collect());
            let rows = text.nodes.len() - folds.hidden;
            let lines: Vec<_> = (0..rows).map(|row| folds.line(row)).collect();
            assert!(
                lines
                    .iter()
                    .enumerate()
                    .all(|(row, line)| folds.row(*line) == row)
            );
            lines
        };
        assert_eq!(shown(&[]), (0..12).collect::<Vec<_>>());
        assert_eq!(shown(&[1]), [0, 1, 5, 6, 7, 8, 9, 10, 11]);
        assert_eq!(shown(&[1, 5, 6]), [0, 1, 5, 10, 11]);
        assert_eq!(shown(&[0, 6]), [0]);
        assert_eq!(folded_text(&text, 1, 4, true), " 2 items ");
        assert_eq!(folded_text(&text, 5, 9, false), " 1 field ");
    }
}
