//! The list that opens while something is typed that could be completed: a
//! variable after `{{`, a name that a body has elsewhere, or what a script can
//! use. Also the line that tells what a function in a script takes.

use super::{
    editor::{apply, selection},
    theme::{self, colors},
};
use crate::{
    code::{
        Edit, choices,
        script::{self, Hint, Surroundings},
    },
    format::Language,
};
use eframe::egui::{
    self, Align, Area, Context, EventFilter, Frame, Id, Key, Label, Layout, Modifiers, Order, Rect,
    Response, RichText, ScrollArea, Sense, Ui, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use restman_collection::display_value;
use restman_engine::{DYNAMIC_VARIABLES, Variables};

const LIMIT: usize = 8;
const VALUE_WIDTH: usize = 80;
const ROW_HEIGHT: f32 = 24.0;
const ABOUT_HEIGHT: f32 = 26.0;

/// Something that fits what has been typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Suggestion {
    pub name: String,
    /// None for secrets, which stay hidden.
    pub value: Option<String>,
    pub source: &'static str,
    /// What it is for, where the name does not tell.
    pub about: &'static str,
}

/// The reference the cursor is in, as byte offsets into the text.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Open {
    /// Where the name starts, after the braces.
    start: usize,
    cursor: usize,
    /// Where the reference ends: after its closing braces if it has them, and
    /// at the cursor otherwise.
    end: usize,
}

#[derive(Clone, Default)]
struct State {
    /// The start of the reference being typed, for which the list is open.
    /// Moving the cursor into a reference is not enough to open it.
    listed: Option<usize>,
    /// The start of the reference for which Escape closed the list.
    dismissed: Option<usize>,
    selected: usize,
    /// How far the list is scrolled, and whether the selected row has to be
    /// scrolled to.
    offset: f32,
    reveal: bool,
    /// The rows that can be seen, with their place in the list.
    rows: Vec<(usize, Rect)>,
    /// Where the list is.
    space: Option<Rect>,
    /// The list was pressed; the field keeps the focus until the button is up.
    pressed: bool,
    /// The start of the arguments being typed, for which there is a hint.
    hinted: Option<usize>,
    /// The start of the arguments for which Escape closed the hint.
    unhinted: Option<usize>,
}

/// The `{{` reference the cursor is in, if any.
fn open_reference(text: &str, cursor: usize) -> Option<Open> {
    let before = text.get(..cursor)?;
    let start = before.rfind("{{")? + 2;
    if before[start..].contains(['{', '}', '\n']) {
        return None;
    }
    // The rest of the name, unless what follows is clearly something else.
    let after = &text[cursor..];
    let rest = after.find("}}").filter(|&length| {
        let rest = &after[..length];
        let other = ['{', '}', '\n', '"', '\'', ',', '/', '?', '&', '=', '<', '>'];
        !rest.contains(other) && (rest.is_empty() || !rest.trim().is_empty())
    });
    Some(Open {
        start,
        cursor,
        end: rest.map_or(cursor, |length| cursor + length + 2),
    })
}

/// The variables whose names contain `typed`, those starting with it first and
/// built-in ones last, if they start with it.
pub(crate) fn suggestions(variables: &Variables, typed: &str) -> Vec<Suggestion> {
    let scopes = [
        ("local", &variables.local),
        ("data", &variables.data),
        ("environment", &variables.environment),
        ("collection", &variables.collection),
        ("globals", &variables.globals),
    ];
    let typed = typed.trim().to_lowercase();
    let mut found: Vec<Suggestion> = Vec::new();
    for (source, scope) in scopes {
        for (name, value) in scope {
            if found.iter().any(|known| known.name == *name) {
                continue;
            }
            if !name.to_lowercase().contains(&typed) {
                continue;
            }
            let secret = variables.secret.contains(name);
            found.push(Suggestion {
                name: name.clone(),
                value: (!secret).then(|| display_value(value)),
                source,
                about: "",
            });
        }
    }
    let rank = |suggestion: &Suggestion| !suggestion.name.to_lowercase().starts_with(&typed);
    found.sort_by(|a, b| (rank(a), &a.name).cmp(&(rank(b), &b.name)));
    if !typed.is_empty() {
        let built_in = DYNAMIC_VARIABLES.iter().map(|name| format!("${name}"));
        let built_in: Vec<_> = built_in
            .filter(|name| {
                let name = name.to_lowercase();
                name.starts_with(&typed) || name[1..].starts_with(&typed)
            })
            .filter(|name| found.iter().all(|known| known.name != *name))
            .collect();
        found.extend(built_in.into_iter().map(|name| Suggestion {
            name,
            value: Some("new for every use".into()),
            source: "built-in",
            about: "",
        }));
    }
    found
}

/// What completes a reference.
fn complete(open: Open, name: &str) -> Edit {
    Edit::new(open.start..open.end, format!("{name}}}}}"), 0)
}

/// Where suggestions come from.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    variables: Option<&'a Variables>,
    pub(crate) language: Language,
    /// For scripts, what they can refer to.
    pub(crate) script: Option<&'a Surroundings<'a>>,
}

impl<'a> Source<'a> {
    pub(crate) fn of(language: Language, variables: &'a Variables) -> Self {
        Self {
            variables: Some(variables),
            language,
            script: None,
        }
    }

    pub(crate) fn script(around: &'a Surroundings<'a>) -> Self {
        Self {
            variables: Some(around.variables),
            language: Language::Script,
            script: Some(around),
        }
    }
}

impl<'a> From<&'a Variables> for Source<'a> {
    fn from(variables: &'a Variables) -> Self {
        Self::of(Language::Plain, variables)
    }
}

/// What could be meant at the cursor.
struct Offer {
    start: usize,
    options: Vec<Suggestion>,
    edits: Vec<Edit>,
}

impl Source<'_> {
    fn offer(self, text: &str, cursor: usize) -> Option<Offer> {
        let filled = |around| script::has_references(text, cursor, around);
        let reference = open_reference(text, cursor);
        if let Some(open) = reference.filter(|_| self.script.is_none_or(filled)) {
            let options = suggestions(self.variables?, &text[open.start..open.cursor]);
            let edits = options.iter();
            return Some(Offer {
                start: open.start,
                edits: edits.map(|option| complete(open, &option.name)).collect(),
                options,
            });
        }
        let (start, choices) = match self.script {
            Some(around) => script::choices(text, cursor, around),
            None => choices(text, cursor, self.language),
        }?;
        let (options, edits) = choices
            .into_iter()
            .map(|choice| {
                let option = Suggestion {
                    name: choice.name,
                    value: choice.value,
                    source: choice.kind,
                    about: choice.about,
                };
                (option, choice.edit)
            })
            .unzip();
        Some(Offer {
            start,
            options,
            edits,
        })
    }
}

/// What could be meant at the cursor of a field.
fn offer(ctx: &Context, id: Id, text: &str, source: Source<'_>) -> Option<Offer> {
    let selection = selection(ctx, id, text).filter(|selection| selection.is_empty())?;
    source.offer(text, selection.start)
}

fn state(ctx: &Context, id: Id) -> State {
    ctx.data(|data| data.get_temp::<State>(id.with("suggest")))
        .unwrap_or_default()
}

fn store(ctx: &Context, id: Id, state: State) {
    ctx.data_mut(|data| data.insert_temp(id.with("suggest"), state));
}

/// Whether there is something to choose from.
pub(crate) fn is_open(ctx: &Context, id: Id) -> bool {
    !state(ctx, id).rows.is_empty()
}

/// Handle the keys and clicks that choose from the list. Call before the field
/// is added, so the keys do not reach it. Returns whether the text changed.
pub(crate) fn before(ui: &Ui, id: Id, text: &mut String, source: Source<'_>) -> bool {
    let ctx = ui.ctx();
    let mut state = state(ctx, id);
    if !ui.memory(|memory| memory.has_focus(id)) {
        return false;
    }
    let escape = |ui: &Ui| ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    if state.rows.is_empty() && state.hinted.is_some() && escape(ui) {
        state.unhinted = state.hinted.take();
        store(ctx, id, state);
        return false;
    }
    if state.listed.is_none() {
        return false;
    }
    let Some(offer) = offer(ctx, id, text, source)
        .filter(|offer| state.listed == Some(offer.start) && !offer.edits.is_empty())
    else {
        return false;
    };
    let press = ui.input(|input| {
        let pointer = &input.pointer;
        pointer.primary_pressed().then(|| pointer.interact_pos())
    });
    let press = press.flatten();
    let mut picked = press
        .and_then(|at| state.rows.iter().find(|(_, row)| row.contains(at)))
        .map(|(index, _)| *index);
    if let (Some(at), Some(space)) = (press, state.space) {
        state.pressed = space.contains(at);
    }
    if picked.is_none() {
        let count = offer.edits.len();
        state.selected = state.selected.min(count - 1);
        let before = state.selected;
        let pressed = |key: Key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        if pressed(Key::ArrowDown) {
            state.selected = (state.selected + 1) % count;
        } else if pressed(Key::ArrowUp) {
            state.selected = (state.selected + count - 1) % count;
        } else if pressed(Key::Escape) {
            state.listed = None;
            state.dismissed = Some(offer.start);
        } else if pressed(Key::Enter) || pressed(Key::Tab) {
            picked = Some(state.selected);
        }
        state.reveal |= state.selected != before;
    }
    let edit = picked.and_then(|index| offer.edits.get(index));
    if let Some(edit) = edit {
        apply(ctx, id, text, edit);
        state.listed = None;
    }
    store(ctx, id, state);
    edit.is_some()
}

/// Show the list next to `anchor` while something that could be completed is
/// being typed. `typed` is whether the text was just changed by typing.
pub(crate) fn after(
    ui: &Ui,
    id: Id,
    field: &Response,
    typed: bool,
    anchor: Rect,
    text: &str,
    source: Source<'_>,
) {
    let ctx = ui.ctx();
    let mut state = state(ctx, id);
    if state.pressed {
        // The field gives up the focus when a click elsewhere ends.
        ui.memory_mut(|memory| memory.request_focus(id));
        state.pressed = ui.input(|input| input.pointer.any_down());
    }
    state.rows.clear();
    state.space = None;
    let focused = ui.memory(|memory| memory.has_focus(id));
    // Looking through a long text is only worth it when it matters.
    let needed = focused && (typed || state.listed.is_some() || state.dismissed.is_some());
    let offer = needed.then(|| offer(ctx, id, text, source)).flatten();
    let start = offer.as_ref().map(|offer| offer.start);
    if state.dismissed != start {
        state.dismissed = None;
    }
    if typed {
        state.selected = 0;
        state.reveal = true;
        state.listed = start.filter(|_| state.dismissed.is_none());
    } else if state.listed != start {
        state.listed = None;
    }
    let options = offer
        .filter(|_| state.listed.is_some())
        .map(|offer| offer.options)
        .unwrap_or_default();
    if !options.is_empty() {
        keep_keys(ui, id);
        let width = field.rect.width().clamp(260.0, 460.0);
        list(ctx, id, anchor, width, &options, &mut state);
    }
    store(ctx, id, state);
}

/// Tab and Escape are for what is open, not for leaving the field.
fn keep_keys(ui: &Ui, id: Id) {
    let filter = EventFilter {
        tab: true,
        escape: true,
        horizontal_arrows: true,
        vertical_arrows: true,
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
}

/// While the arguments of a function are typed, show what it takes above their
/// line. Call after [`after`]. `place` tells where a position is on the screen.
pub(crate) fn arguments(
    ui: &Ui,
    id: Id,
    typed: bool,
    text: &str,
    source: Source<'_>,
    place: impl Fn(usize) -> Rect,
) {
    let ctx = ui.ctx();
    let mut state = state(ctx, id);
    let focused = ui.memory(|memory| memory.has_focus(id));
    if !(typed || state.hinted.is_some() || state.unhinted.is_some()) {
        return;
    }
    let cursor = selection(ctx, id, text).filter(|selection| focused && selection.is_empty());
    let hint = source
        .script
        .zip(cursor.clone())
        .and_then(|(around, cursor)| {
            let hint = script::hint(text, cursor.start, around)?;
            Some((hint, place(cursor.start)))
        });
    let start = hint.as_ref().map(|(hint, _)| hint.start);
    if state.unhinted != start {
        state.unhinted = None;
    }
    if typed {
        state.hinted = start.filter(|_| state.unhinted.is_none());
    } else if state.hinted != start {
        state.hinted = None;
    }
    if let Some((hint, caret)) = hint.filter(|_| state.hinted.is_some()) {
        let covered = state.rows.first();
        if covered.is_none_or(|(_, row)| row.top() > caret.top()) {
            let left = place(hint.start).left().min(caret.left());
            keep_keys(ui, id);
            show_hint(ctx, id, pos2(left, caret.top()), &hint);
        }
    }
    store(ctx, id, state);
}

fn show_hint(ctx: &Context, id: Id, at: egui::Pos2, hint: &Hint) {
    let colors = colors();
    let area = Area::new(id.with("arguments"))
        .order(Order::Tooltip)
        .interactable(false)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(at - vec2(0.0, 2.0));
    area.show(ctx, |ui| {
        Frame::popup(ui.style()).show(ui, |ui| {
            let mut line = LayoutJob::default();
            let mut add = |text: &str, bold: bool| {
                let (font, color) = if bold {
                    (theme::mono_bold(12.0), colors.accent_text)
                } else {
                    (theme::mono(12.0), colors.dim)
                };
                line.append(text, 0.0, TextFormat::simple(font, color));
            };
            add(&format!("{}(", hint.name), false);
            for (index, name) in hint.takes.iter().enumerate() {
                if index > 0 {
                    add(", ", false);
                }
                add(name, index == hint.current);
            }
            add(")", false);
            ui.add(Label::new(line).extend());
            ui.add_space(4.0);
            let about = RichText::new(hint.about).font(theme::sans(12.0));
            ui.add(Label::new(about.color(colors.ink)).extend());
        });
    });
}

/// Draw the list below `anchor`, or above it where there is no room.
fn list(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    width: f32,
    options: &[Suggestion],
    state: &mut State,
) {
    let colors = colors();
    let more = options.len() > LIMIT;
    let explained = options.iter().any(|option| !option.about.is_empty());
    let lines = options.len().min(LIMIT + 1) as f32;
    let height = lines * ROW_HEIGHT + 24.0 + if explained { ABOUT_HEIGHT } else { 0.0 };
    let above = anchor.bottom() + height > ctx.content_rect().bottom() && anchor.top() > height;
    let (pivot, at) = if above {
        let at = anchor.left_top() - vec2(0.0, 2.0);
        (egui::Align2::LEFT_BOTTOM, at)
    } else {
        let at = anchor.left_bottom() + vec2(0.0, 2.0);
        (egui::Align2::LEFT_TOP, at)
    };
    let area = Area::new(id.with("suggestions"))
        .order(Order::Tooltip)
        .pivot(pivot)
        .fixed_pos(at);
    let shown = area.show(ctx, |ui| {
        Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let visible = ROW_HEIGHT * options.len().min(LIMIT) as f32;
            if std::mem::take(&mut state.reveal) {
                let top = state.selected as f32 * ROW_HEIGHT;
                let first = (top + ROW_HEIGHT - visible).max(0.0);
                state.offset = state.offset.clamp(first, top.max(first));
            }
            let output = ScrollArea::vertical()
                .id_salt("rows")
                .max_height(visible)
                .vertical_scroll_offset(state.offset)
                .show_rows(ui, ROW_HEIGHT, options.len(), |ui, shown| {
                    for index in shown {
                        let size = vec2(ui.available_width(), ROW_HEIGHT);
                        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                        // Enter takes the selected row, so the hovered one is fainter.
                        if index == state.selected {
                            ui.painter().rect_filled(rect, 4.0, colors.selected);
                        } else if response.hovered() {
                            let fill = colors.selected.gamma_multiply(0.4);
                            ui.painter().rect_filled(rect, 4.0, fill);
                        }
                        row(ui, rect.shrink2(vec2(8.0, 0.0)), &options[index]);
                        state.rows.push((index, rect.intersect(ui.clip_rect())));
                    }
                });
            state.offset = output.state.clamped_offset().y;
            let small = |ui: &mut Ui, text: &str, height: f32| {
                let size = vec2(ui.available_width(), height);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let layout = Layout::left_to_right(Align::Center);
                let rect = rect.shrink2(vec2(8.0, 0.0));
                let mut line = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
                let text = RichText::new(text).font(theme::sans(11.0));
                line.add(Label::new(text.color(colors.dim)).truncate());
            };
            if explained {
                let selected = options.get(state.selected);
                small(ui, selected.map_or("", |option| option.about), ABOUT_HEIGHT);
            }
            if more {
                let more = format!("{} more; type to narrow the list", options.len() - LIMIT);
                small(ui, &more, ROW_HEIGHT);
            }
        });
    });
    state.space = Some(shown.response.rect);
}

fn row(ui: &mut Ui, rect: Rect, option: &Suggestion) {
    let colors = colors();
    let layout = Layout::right_to_left(Align::Center);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    let source = RichText::new(option.source).font(theme::sans(11.0));
    row.label(source.color(colors.faint));
    row.with_layout(Layout::left_to_right(Align::Center), |ui| {
        let name = RichText::new(&option.name).font(theme::mono_bold(12.0));
        ui.add(Label::new(name.color(colors.ink)).truncate());
        let value = match &option.value {
            Some(value) => shorten(value),
            None => "•••••• secret".into(),
        };
        let value = RichText::new(value).font(theme::mono(12.0));
        ui.add(Label::new(value.color(colors.dim)).truncate());
    });
}

/// The start of a value, which may be a whole document.
fn shorten(value: &str) -> String {
    let line = value.lines().next().unwrap_or_default();
    line.chars().take(VALUE_WIDTH).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn variables() -> Variables {
        let mut variables = Variables::default();
        variables
            .environment
            .insert("host".into(), json!("api.test"));
        variables.environment.insert("token".into(), json!("abc"));
        variables.collection.insert("host".into(), json!("other"));
        variables.collection.insert("version".into(), json!(2));
        variables.globals.insert("hostname".into(), json!("g"));
        variables.secret.insert("token".into());
        variables
    }

    #[test]
    fn finds_the_open_reference() {
        let open = open_reference("{{base}}/{{ho", 13).unwrap();
        assert_eq!((open.start, open.cursor, open.end), (11, 13, 13));
        assert!(open_reference("{{base}}/x", 10).is_none());
        assert!(open_reference("{{a b\nc", 7).is_none());
        assert!(open_reference("plain", 5).is_none());
    }

    #[test]
    fn lists_by_strength_and_hides_secrets() {
        let all = suggestions(&variables(), "");
        let host = all.iter().find(|s| s.name == "host").unwrap();
        assert_eq!(
            (host.source, host.value.as_deref()),
            ("environment", Some("api.test"))
        );
        let token = all.iter().find(|s| s.name == "token").unwrap();
        assert_eq!(token.value, None);
        let names: Vec<_> = suggestions(&variables(), "HOST")
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["host", "hostname"]);
        let names: Vec<_> = suggestions(&variables(), "ame")
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["hostname"]);
    }

    #[test]
    fn completes_the_reference() {
        let open = open_reference("a {{ho}}b", 6).unwrap();
        assert_eq!(complete(open, "host").apply("a {{ho}}b"), "a {{host}}b");
        let open = open_reference("a {{ho", 6).unwrap();
        assert_eq!(complete(open, "host").apply("a {{ho"), "a {{host}}");
        // `|` is the cursor.
        for (before, after) in [
            ("{{ba|se}}/a", "{{host}}|/a"),
            ("{{|base}}/a", "{{host}}|/a"),
            ("é{{ba|/{{b}}", "é{{host}}|/{{b}}"),
            ("{\"a\":{\"b\":\"{{ba|\"}}", "{\"a\":{\"b\":\"{{host}}|\"}}"),
            ("{\"a\":{\"b\":{{ba| }}", "{\"a\":{\"b\":{{host}}| }}"),
        ] {
            let text = before.replace('|', "");
            let open = open_reference(&text, before.find('|').unwrap()).unwrap();
            let edit = complete(open, "host");
            let mut text = edit.apply(&text);
            text.insert(edit.selection.start, '|');
            assert_eq!(text, after, "{before}");
        }
    }

    #[test]
    fn built_in_variables_come_last() {
        let mut variables = variables();
        let names = |variables: &Variables, typed: &str| -> Vec<String> {
            let found = suggestions(variables, typed).into_iter();
            found.map(|suggestion| suggestion.name).collect()
        };
        assert!(
            names(&variables, "")
                .iter()
                .all(|name| !name.starts_with('$'))
        );
        assert_eq!(names(&variables, "$gu"), ["$guid"]);
        variables.globals.insert("my-guid".into(), json!(1));
        assert_eq!(names(&variables, "guid"), ["my-guid", "$guid"]);
        variables.globals.insert("$guid".into(), json!("fixed"));
        let found = suggestions(&variables, "$guid");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].value.as_deref(), Some("fixed"));
    }
}
