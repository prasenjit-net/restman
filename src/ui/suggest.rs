//! The list of variables that opens when `{{` is typed in a field.

use super::theme::{self, colors};
use eframe::egui::{
    self, Align, Area, Context, EventFilter, Frame, Id, Key, Label, Layout, Modifiers, Order, Rect,
    Response, RichText, Sense, Ui,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};
use restman_collection::display_value;
use restman_engine::{DYNAMIC_VARIABLES, Variables};

const LIMIT: usize = 8;
const VALUE_WIDTH: usize = 80;
const ROW_HEIGHT: f32 = 24.0;

/// A variable that fits what has been typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Suggestion {
    pub name: String,
    /// None for secrets, which stay hidden.
    pub value: Option<String>,
    pub source: &'static str,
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
    rows: Vec<(Rect, String)>,
    /// A row was pressed; the field keeps the focus until the button is up.
    pressed: bool,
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
        }));
    }
    found
}

/// The text with the reference completed, and where the cursor goes.
fn complete(text: &str, open: Open, name: &str) -> (String, usize) {
    let head = format!("{}{name}}}}}", &text[..open.start]);
    let cursor = head.chars().count();
    (head + &text[open.end..], cursor)
}

fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The reference the cursor of a field is in.
fn reference(ctx: &Context, id: Id, text: &str) -> Option<Open> {
    let range = TextEditState::load(ctx, id)?.cursor.char_range()?;
    if range.primary != range.secondary {
        return None;
    }
    open_reference(text, byte_of(text, usize::from(range.primary.index)))
}

fn pick(ctx: &Context, id: Id, text: &mut String, open: Open, name: &str) {
    let (completed, cursor) = complete(text, open, name);
    *text = completed;
    if let Some(mut state) = TextEditState::load(ctx, id) {
        let at = CCursor::new(cursor);
        state.cursor.set_char_range(Some(CCursorRange::one(at)));
        state.store(ctx, id);
    }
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
    if state.listed.is_none() || !ui.memory(|memory| memory.has_focus(id)) {
        return false;
    }
    let Some(open) = reference(ctx, id, text).filter(|open| state.listed == Some(open.start))
    else {
        return false;
    };
    let press = ui.input(|input| {
        let pointer = &input.pointer;
        pointer.primary_pressed().then(|| pointer.interact_pos())
    });
    let row = press.flatten().and_then(|at| {
        let row = state.rows.iter().find(|(rect, _)| rect.contains(at))?;
        Some(row.1.clone())
    });
    state.pressed = row.is_some();
    let mut picked = row;
    if picked.is_none() {
        let mut options = suggestions(variables, &text[open.start..open.cursor]);
        options.truncate(LIMIT);
        let count = options.len();
        if count == 0 {
            return false;
        }
        state.selected = state.selected.min(count - 1);
        let pressed = |key: Key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        if pressed(Key::ArrowDown) {
            state.selected = (state.selected + 1) % count;
        } else if pressed(Key::ArrowUp) {
            state.selected = (state.selected + count - 1) % count;
        } else if pressed(Key::Escape) {
            state.listed = None;
            state.dismissed = Some(open.start);
        } else if pressed(Key::Enter) || pressed(Key::Tab) {
            picked = Some(options.swap_remove(state.selected).name);
        }
    }
    if let Some(name) = &picked {
        pick(ctx, id, text, open, name);
        state.listed = None;
    }
    store(ctx, id, state);
    picked.is_some()
}

/// Show the list next to `anchor` while a reference is being typed.
pub(crate) fn after(
    ui: &Ui,
    id: Id,
    field: &Response,
    anchor: Rect,
    text: &str,
    variables: &Variables,
) {
    let ctx = ui.ctx();
    let mut state = state(ctx, id);
    if state.pressed {
        // The field gives up the focus when a click elsewhere ends.
        ui.memory_mut(|memory| memory.request_focus(id));
        state.pressed = ui.input(|input| input.pointer.any_down());
    }
    state.rows.clear();
    let focused = ui.memory(|memory| memory.has_focus(id));
    let open = reference(ctx, id, text).filter(|_| focused);
    let start = open.map(|open| open.start);
    if state.dismissed != start {
        state.dismissed = None;
    }
    if field.changed() {
        state.selected = 0;
        state.listed = start.filter(|_| state.dismissed.is_none());
    } else if state.listed != start {
        state.listed = None;
    }
    let options = open
        .filter(|_| state.listed.is_some())
        .map(|open| suggestions(variables, &text[open.start..open.cursor]))
        .unwrap_or_default();
    if !options.is_empty() {
        // Tab and Escape are for the list, not for leaving the field.
        let filter = EventFilter {
            tab: true,
            escape: true,
            horizontal_arrows: true,
            vertical_arrows: true,
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
        let width = field.rect.width().clamp(260.0, 460.0);
        state.rows = list(ctx, id, anchor, width, &options, state.selected);
    }
    store(ctx, id, state);
}

/// Draw the list below `anchor`, or above it where there is no room.
fn list(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    width: f32,
    options: &[Suggestion],
    selected: usize,
) -> Vec<(Rect, String)> {
    let colors = colors();
    let mut rows = Vec::new();
    let lines = options.len().min(LIMIT + 1) as f32;
    let height = lines * (ROW_HEIGHT + 8.0) + 16.0;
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
    area.show(ctx, |ui| {
        Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(width);
            for (index, option) in options.iter().take(LIMIT).enumerate() {
                let size = vec2(ui.available_width(), ROW_HEIGHT);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                // Enter takes the selected row, so the hovered one is fainter.
                if index == selected {
                    ui.painter().rect_filled(rect, 4.0, colors.selected);
                } else if response.hovered() {
                    let fill = colors.selected.gamma_multiply(0.4);
                    ui.painter().rect_filled(rect, 4.0, fill);
                }
                row(ui, rect.shrink2(vec2(8.0, 0.0)), option);
                rows.push((rect, option.name.clone()));
            }
            if options.len() > LIMIT {
                let more = format!("{} more; type to narrow the list", options.len() - LIMIT);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    let more = RichText::new(more).font(theme::sans(11.0));
                    ui.label(more.color(colors.faint));
                });
            }
        });
    });
    rows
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
        assert_eq!(
            complete("a {{ho}}b", open, "host"),
            ("a {{host}}b".into(), 10)
        );
        let open = open_reference("a {{ho", 6).unwrap();
        assert_eq!(complete("a {{ho", open, "host"), ("a {{host}}".into(), 10));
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
            let (mut text, cursor) = complete(&text, open, "host");
            text.insert(byte_of(&text, cursor), '|');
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
