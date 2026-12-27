//! The editor for bodies, queries and scripts. Works out what keys mean before
//! the text field sees them, and draws around it.
use super::{
    suggest::{self, Source},
    syntax,
    theme::{self, colors},
    widgets,
};
use crate::{
    code::{
        self, Edit, Problem,
        script::{self, Surroundings},
    },
    format::Language,
};
use eframe::egui::{
    self, Align2, Context, Event, Galley, Id, Key, Pos2, Rect, Response, RichText, ScrollArea,
    Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo,
    cache::{ComputerMut, FrameCache},
    pos2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};
use std::ops::Range;

const MESSAGE_HEIGHT: f32 = 27.0;

#[derive(Default)]
struct Checker;

impl ComputerMut<(&str, Language), Option<Problem>> for Checker {
    fn compute(&mut self, (text, language): (&str, Language)) -> Option<Problem> {
        code::problem(text, language)
    }
}

#[derive(Default)]
struct Matcher;

type Pair = Option<[Range<usize>; 2]>;

impl ComputerMut<(&str, usize, Language), Pair> for Matcher {
    fn compute(&mut self, (text, cursor, language): (&str, usize, Language)) -> Pair {
        code::matching(text, cursor, language)
    }
}

/// What is wrong in a text; only worked out anew when it changes.
fn problem(ctx: &Context, text: &str, language: Language) -> Option<Problem> {
    ctx.memory_mut(|memory| {
        let cache = memory.caches.cache::<FrameCache<_, Checker>>();
        cache.get((text, language)).clone()
    })
}

fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

fn cursor_of(text: &str, byte: usize) -> CCursor {
    CCursor::new(text[..byte].chars().count())
}

/// What is selected in a field, in bytes.
pub(crate) fn selection(ctx: &Context, id: Id, text: &str) -> Option<Range<usize>> {
    let range = TextEditState::load(ctx, id)?.cursor.char_range()?;
    let [start, end] = range.sorted_cursors();
    let at = |cursor: CCursor| byte_of(text, usize::from(cursor.index));
    Some(at(start)..at(end))
}

/// Change the text of a field in a way that one undo takes back.
pub(crate) fn apply(ctx: &Context, id: Id, text: &mut String, edit: &Edit) {
    let after = edit.apply(text);
    if let Some(mut state) = TextEditState::load(ctx, id) {
        let selected = CCursorRange::two(
            cursor_of(&after, edit.selection.start),
            cursor_of(&after, edit.selection.end),
        );
        if after != *text {
            let start = CCursorRange::one(CCursor::new(0));
            let before = state.cursor.char_range().unwrap_or(start);
            let mut undoer = state.undoer();
            undoer.add_undo(&(before, text.clone()));
            undoer.add_undo(&(selected, after.clone()));
            state.set_undoer(undoer);
        }
        state.cursor.set_char_range(Some(selected));
        state.store(ctx, id);
    }
    *text = after;
}

enum Input {
    Letter(char),
    Enter,
    Backspace,
    /// Whether back.
    Tab(bool),
}

/// The first of this frame's events that types something, if nothing before it
/// has to be handled by the field first.
fn next_input(events: &[Event]) -> Option<(usize, Input)> {
    for (index, event) in events.iter().enumerate() {
        match event {
            Event::Text(text) => {
                let mut letters = text.chars();
                let letter = letters.next()?;
                return letters
                    .next()
                    .is_none()
                    .then_some((index, Input::Letter(letter)));
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let input = match key {
                    _ if modifiers.command || modifiers.ctrl => return None,
                    Key::Enter | Key::Backspace | Key::Tab if modifiers.alt => return None,
                    Key::Enter => Input::Enter,
                    Key::Backspace => Input::Backspace,
                    Key::Tab => Input::Tab(modifiers.shift),
                    Key::ArrowUp
                    | Key::ArrowDown
                    | Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::Home
                    | Key::End
                    | Key::PageUp
                    | Key::PageDown
                    | Key::Delete
                    | Key::Escape => return None,
                    // Its letter follows as text.
                    _ => continue,
                };
                return Some((index, input));
            }
            Event::Paste(_) | Event::Cut | Event::Copy | Event::Ime(_) => return None,
            Event::PointerButton { .. } => return None,
            _ => {}
        }
    }
    None
}

/// Handle the keys that do more than add a letter. Returns whether any did.
fn keys(ui: &Ui, id: Id, text: &mut String, language: Language) -> bool {
    let ctx = ui.ctx();
    let mut handled = false;
    if !ui.memory(|memory| memory.has_focus(id)) {
        return false;
    }
    while let Some((index, input)) = ui.input(|input| next_input(&input.events))
        && let Some(selection) = selection(ctx, id, text)
    {
        let edit = match input {
            Input::Letter(letter) => code::typed(text, selection, letter, language),
            Input::Enter => code::enter(text, selection, language),
            Input::Backspace => code::backspace(text, selection, language),
            Input::Tab(back) => code::indent(text, selection, back, language),
        };
        let Some(edit) = edit else {
            break;
        };
        ui.input_mut(|input| input.events.remove(index));
        apply(ctx, id, text, &edit);
        handled = true;
    }
    handled
}

fn field_id(id: Id) -> Id {
    id.with("text")
}

/// A code editor with line numbers, filling the rest of the pane.
pub(crate) fn show(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    source: Source<'_>,
    hint: &'static str,
) -> bool {
    let language = source.language;
    let digits = (text.lines().count().max(1)).to_string().len().max(2);
    let gutter = 28.0 + 8.0 * digits as f32;
    let hint = RichText::new(hint).font(theme::mono(syntax::CODE_SIZE));
    // What is wrong is said below; that moves nothing above it.
    // A script is hardly ever right in the middle of a name.
    let ready = source.script.is_none() || !suggest::is_open(ui.ctx(), field_id(id));
    let message = problem(ui.ctx(), text, language).filter(|_| ready);
    let message = message.map(|problem| {
        let line = text[..problem.range.start].matches('\n').count() + 1;
        format!("Line {line}: {}", problem.message)
    });
    let space = message.as_ref().map_or(0.0, |_| MESSAGE_HEIGHT);
    let changed = ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink(false)
        .max_height((ui.available_height() - space).max(0.0))
        .show(ui, |ui| {
            let mut layouter = syntax::code_layouter(language);
            let id = field_id(id);
            let old = text.clone();
            let picked = suggest::before(ui, id, text, source);
            let typed = !picked && keys(ui, id, text, language);
            let output = TextEdit::multiline(text)
                .id(id)
                .code_editor()
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: gutter as i8,
                    right: 16,
                    top: 8,
                    bottom: 8,
                }))
                .min_size(ui.available_size())
                .desired_width(f32::INFINITY)
                .hint_text(hint.color(colors().faint))
                .layouter(&mut layouter)
                .show(ui);
            let response = output.response.response.clone();
            let drawn = Drawn {
                text,
                galley: &output.galley,
                origin: output.galley_pos,
            };
            let problem = problem(ui.ctx(), text, language).filter(|_| ready);
            if let Some(around) = source.script {
                drawn.explain(ui, &response, around);
            }
            let wrong = problem.as_ref().map(|problem| {
                let line = text[..problem.range.start].matches('\n').count() + 1;
                (line, problem)
            });
            drawn.line_numbers(ui, wrong.map(|(line, _)| line));
            if let Some((_, problem)) = wrong {
                let line = drawn.underline(ui, problem.range.clone());
                let gutter =
                    Rect::from_x_y_ranges(response.rect.left()..=drawn.origin.x, line.y_range());
                if ui.rect_contains_pointer(line.union(gutter)) {
                    response.clone().on_hover_text_at_pointer(&problem.message);
                }
            }
            if let Some(range) = output.cursor_range.filter(|_| response.has_focus()) {
                let caret = output.galley.pos_from_cursor(range.primary);
                let caret = caret.translate(output.galley_pos.to_vec2());
                if picked || typed {
                    ui.scroll_to_rect(caret, None);
                }
                if range.is_empty() {
                    let cursor = byte_of(text, usize::from(range.primary.index));
                    let pair = ui.memory_mut(|memory| {
                        let cache = memory.caches.cache::<FrameCache<_, Matcher>>();
                        cache.get((text.as_str(), cursor, language)).clone()
                    });
                    for part in pair.into_iter().flatten() {
                        drawn.outline(ui, part);
                    }
                }
            }
            let caret = output.cursor_range.map(|range| {
                let caret = output.galley.pos_from_cursor(range.primary);
                caret.translate(output.galley_pos.to_vec2())
            });
            let anchor = caret.unwrap_or(response.rect);
            // What was chosen may be a function that takes a name.
            let chosen = picked && source.script.is_some();
            let typed = typed || chosen || response.changed();
            suggest::after(ui, id, &response, typed, anchor, text, source);
            suggest::arguments(ui, id, typed, text, source, |at| drawn.place(at..at));
            theme::named(response, "Code");
            *text != old
        })
        .inner;
    if let Some(message) = message {
        let size = vec2(ui.available_width(), MESSAGE_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &message));
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0, colors().line));
        let at = rect.left_center() + vec2(14.0, 0.0);
        let font = theme::sans(12.0);
        let width = rect.width() - 28.0;
        widgets::line(
            ui,
            at,
            Align2::LEFT_CENTER,
            &message,
            font,
            colors().bad,
            width,
        );
    }
    if changed {
        ui.ctx().request_repaint();
    }
    changed
}

/// Text on the screen.
struct Drawn<'a> {
    text: &'a str,
    galley: &'a Galley,
    origin: Pos2,
}

impl Drawn<'_> {
    fn line_numbers(&self, ui: &Ui, wrong: Option<usize>) {
        let mut number = 1;
        let mut starts = true;
        for row in &self.galley.rows {
            if starts {
                let at = self.origin + vec2(0.0, row.rect().center().y);
                if ui.clip_rect().y_range().expand(12.0).contains(at.y) {
                    let color = if wrong == Some(number) {
                        colors().bad
                    } else {
                        colors().faint
                    };
                    ui.painter().text(
                        pos2(at.x - 12.0, at.y),
                        Align2::RIGHT_CENTER,
                        number,
                        theme::mono(syntax::CODE_SIZE),
                        color,
                    );
                }
                number += 1;
            }
            starts = row.ends_with_newline;
        }
    }

    /// The part of a range that is on the row it starts on.
    fn place(&self, range: Range<usize>) -> Rect {
        let at = |byte: usize| {
            let place = self.galley.pos_from_cursor(cursor_of(self.text, byte));
            place.translate(self.origin.to_vec2())
        };
        let start = at(range.start);
        let end = at(range.end);
        let right = if end.top() == start.top() {
            end.left()
        } else {
            self.origin.x + self.galley.rect.right()
        };
        Rect::from_min_max(start.min, pos2(right.max(start.left()), start.bottom()))
    }

    /// Draw a wave under a range. Returns the space of its row.
    fn underline(&self, ui: &Ui, range: Range<usize>) -> Rect {
        let mut place = self.place(range);
        // The end of the text has no width of its own.
        place.max.x = place.max.x.max(place.min.x + 8.0);
        let steps = (place.width() / 2.0) as usize + 1;
        let y = place.bottom() - 3.0;
        let wave = (0..=steps.min(600)).map(|step| {
            let up = if step % 2 == 0 { 0.0 } else { -2.0 };
            pos2(place.left() + step as f32 * 2.0, y + up)
        });
        let stroke = Stroke::new(1.0, colors().bad);
        ui.painter().add(Shape::line(wave.collect(), stroke));
        place
    }

    /// Tell what the word under the pointer is for.
    fn explain(&self, ui: &Ui, field: &Response, around: &Surroundings<'_>) {
        let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) else {
            return;
        };
        if !field.hovered() {
            return;
        }
        let at = self.galley.cursor_from_pos(pointer - self.origin);
        let at = byte_of(self.text, usize::from(at.index));
        let Some(help) = script::explain(self.text, at, around) else {
            return;
        };
        if !self.place(help.range).contains(pointer) {
            return;
        }
        field.clone().on_hover_ui_at_pointer(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(help.title).font(theme::mono_bold(12.0)));
            ui.label(RichText::new(help.about).font(theme::sans(12.0)));
        });
    }

    fn outline(&self, ui: &Ui, range: Range<usize>) {
        let place = self.place(range).expand2(vec2(1.0, -1.0));
        let stroke = Stroke::new(1.0, colors().accent_text.gamma_multiply(0.7));
        ui.painter()
            .rect_stroke(place, 2.0, stroke, StrokeKind::Outside);
    }
}

/// A button that indents the text of an editor, unless something is wrong in it.
/// Returns whether the text changed.
pub(crate) fn format_button(ui: &mut Ui, id: Id, text: &mut String, language: Language) -> bool {
    let usable = problem(ui.ctx(), text, language).is_none() && !text.trim().is_empty();
    let button = ui.add_enabled(usable, egui::Button::new("Format"));
    let button = button
        .on_hover_text("Indent the text")
        .on_disabled_hover_text("Works once there is text without mistakes in it");
    let formatted = button
        .clicked()
        .then(|| code::format(text, language))
        .flatten()
        .filter(|formatted| formatted != text);
    let Some(formatted) = formatted else {
        return false;
    };
    let mut edit = Edit::new(0..text.len(), formatted, 0);
    edit.selection = 0..0;
    apply(ui.ctx(), field_id(id), text, &edit);
    true
}
