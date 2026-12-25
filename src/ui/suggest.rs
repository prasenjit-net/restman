//! The list of variables that opens when `{{` is typed in a field.

use super::theme::{self, colors};
use eframe::egui::{
    self, Area, Context, Frame, Id, Key, Modifiers, Order, Rect, Response, RichText, Sense, Ui,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};
use restman_collection::display_value;
use restman_engine::Variables;

const LIMIT: usize = 8;
const VALUE_WIDTH: usize = 40;

/// A variable that fits what has been typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Suggestion {
    pub name: String,
    /// None for secrets, which stay hidden.
    pub value: Option<String>,
    pub source: &'static str,
}

/// What is typed after an unclosed `{{`, as byte offsets into the text.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Open {
    start: usize,
    end: usize,
}

#[derive(Clone, Default)]
struct State {
    selected: usize,
    /// Where Escape closed the list, until the text changes around it.
    dismissed: Option<usize>,
    rows: Vec<(Rect, String)>,
}

/// The unclosed `{{` the cursor is in, if any.
fn open_reference(text: &str, cursor: usize) -> Option<Open> {
    let before = text.get(..cursor)?;
    let at = before.rfind("{{")?;
    let typed = &before[at + 2..];
    if typed.contains(['{', '}', '\n']) {
        return None;
    }
    Some(Open {
        start: at + 2,
        end: cursor,
    })
}

/// The variables whose names contain `typed`, those starting with it first.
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
            });
        }
    }
    let rank = |suggestion: &Suggestion| !suggestion.name.to_lowercase().starts_with(&typed);
    found.sort_by(|a, b| (rank(a), &a.name).cmp(&(rank(b), &b.name)));
    found
}

/// The text with the reference completed, and where the cursor goes.
fn complete(text: &str, open: Open, name: &str) -> (String, usize) {
    let after = &text[open.end..];
    let closed = after.starts_with("}}");
    let mut out = String::with_capacity(text.len() + name.len() + 2);
    out.push_str(&text[..open.start]);
    out.push_str(name);
    out.push_str("}}");
    out.push_str(if closed { &after[2..] } else { after });
    let cursor = open.start + name.len() + 2;
    let cursor = out[..cursor].chars().count();
    (out, cursor)
}

fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

fn cursor(ctx: &Context, id: Id, text: &str) -> Option<usize> {
    let range = TextEditState::load(ctx, id)?.cursor.char_range()?;
    (range.primary == range.secondary).then(|| byte_of(text, usize::from(range.primary.index)))
}

fn place_cursor(ctx: &Context, id: Id, chars: usize) {
    if let Some(mut state) = TextEditState::load(ctx, id) {
        let at = CCursor::new(chars);
        state.cursor.set_char_range(Some(CCursorRange::one(at)));
        state.store(ctx, id);
    }
}

fn pick(ui: &Ui, id: Id, text: &mut String, open: Open, name: &str) {
    let (completed, cursor) = complete(text, open, name);
    *text = completed;
    place_cursor(ui.ctx(), id, cursor);
    ui.memory_mut(|memory| memory.request_focus(id));
}

fn state(ctx: &Context, id: Id) -> State {
    ctx.data(|data| data.get_temp::<State>(id.with("suggest")))
        .unwrap_or_default()
}

fn store(ctx: &Context, id: Id, state: State) {
    ctx.data_mut(|data| data.insert_temp(id.with("suggest"), state));
}

/// Handle the keys and clicks that choose a variable. Call before the field is
/// added, so the keys do not reach it. Returns whether the text changed.
pub(crate) fn before(ui: &Ui, id: Id, text: &mut String, variables: &Variables) -> bool {
    let ctx = ui.ctx();
    let mut state = state(ctx, id);
    let focused = ui.memory(|memory| memory.has_focus(id));
    let pressed = ui.input(|input| {
        input
            .pointer
            .primary_pressed()
            .then(|| input.pointer.interact_pos())
            .flatten()
    });
    let clicked = pressed.and_then(|at| state.rows.iter().find(|(rect, _)| rect.contains(at)));
    let clicked = clicked.map(|(_, name)| name.clone());
    if !focused && clicked.is_none() {
        return false;
    }
    let Some(open) = cursor(ctx, id, text)
        .or_else(|| clicked.as_ref().map(|_| text.len()))
        .and_then(|at| open_reference(text, at))
    else {
        state.dismissed = None;
        state.rows.clear();
        store(ctx, id, state);
        return false;
    };
    if let Some(name) = clicked {
        pick(ui, id, text, open, &name);
        state.rows.clear();
        store(ctx, id, state);
        return true;
    }
    if state.dismissed == Some(open.start) {
        return false;
    }
    let options = suggestions(variables, &text[open.start..open.end]);
    let count = options.len().min(LIMIT);
    if count == 0 {
        return false;
    }
    state.selected = state.selected.min(count - 1);
    let mut changed = false;
    ui.input_mut(|input| {
        if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
            state.selected = (state.selected + 1) % count;
        } else if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
            state.selected = (state.selected + count - 1) % count;
        } else if input.consume_key(Modifiers::NONE, Key::Escape) {
            state.dismissed = Some(open.start);
        } else if input.consume_key(Modifiers::NONE, Key::Enter)
            || input.consume_key(Modifiers::NONE, Key::Tab)
        {
            changed = true;
        }
    });
    if changed {
        pick(ui, id, text, open, &options[state.selected].name);
        state.selected = 0;
    }
    store(ctx, id, state);
    changed
}

/// Show the list under the field while a reference is being typed.
pub(crate) fn after(ui: &Ui, id: Id, field: &Response, text: &str, variables: &Variables) {
    let ctx = ui.ctx();
    let mut state = state(ctx, id);
    let open = field
        .has_focus()
        .then(|| cursor(ctx, id, text))
        .flatten()
        .and_then(|at| open_reference(text, at))
        .filter(|open| state.dismissed != Some(open.start));
    let options = open
        .map(|open| suggestions(variables, &text[open.start..open.end]))
        .unwrap_or_default();
    if options.is_empty() {
        if open.is_none() {
            state.dismissed = None;
        }
        state.rows.clear();
        store(ctx, id, state);
        return;
    }
    let colors = colors();
    let selected = state.selected.min(options.len().min(LIMIT) - 1);
    let mut rows = Vec::new();
    Area::new(id.with("suggestions"))
        .order(Order::Tooltip)
        .fixed_pos(field.rect.left_bottom() + vec2(0.0, 2.0))
        .show(ctx, |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(field.rect.width().clamp(260.0, 460.0));
                for (index, option) in options.iter().take(LIMIT).enumerate() {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    if index == selected || response.hovered() {
                        ui.painter().rect_filled(rect, 4.0, colors.selected);
                    }
                    let name = RichText::new(&option.name).font(theme::mono_bold(12.0));
                    let value = match &option.value {
                        Some(value) => shorten(value),
                        None => "•••••• secret".into(),
                    };
                    let mut row =
                        ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 0.0))));
                    row.horizontal_centered(|ui| {
                        ui.label(name.color(colors.ink));
                        ui.label(
                            RichText::new(value)
                                .font(theme::mono(12.0))
                                .color(colors.dim),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(option.source)
                                    .font(theme::sans(11.0))
                                    .color(colors.faint),
                            );
                        });
                    });
                    rows.push((rect, option.name.clone()));
                }
            });
        });
    state.rows = rows;
    store(ctx, id, state);
}

fn shorten(value: &str) -> String {
    let line = value.lines().next().unwrap_or_default();
    if line.chars().count() > VALUE_WIDTH {
        let head: String = line.chars().take(VALUE_WIDTH).collect();
        format!("{head}…")
    } else {
        line.to_owned()
    }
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
        assert_eq!((open.start, open.end), (11, 13));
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
        assert_eq!(
            complete("a {{ho}}b", open, "host"),
            ("a {{host}}b".into(), 10)
        );
        let open = open_reference("a {{ho", 6).unwrap();
        assert_eq!(complete("a {{ho", open, "host"), ("a {{host}}".into(), 10));
    }
}
