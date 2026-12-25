//! The command palette: find a request, or something to do.
use super::{
    icons,
    theme::{self, colors},
    title::{self, Entry},
    widgets,
};
use crate::{
    app::{Command, Finder, GLOBALS, OpenCollection, RestmanApp, Subject, environment_name},
    model::{Place, item_at, request_paths},
};
use eframe::egui::{
    self, Align2, Area, Context, FontId, Id, Key, Modal, Modifiers, ScrollArea, Sense, Stroke,
    TextEdit, Ui, WidgetInfo, pos2, text::LayoutJob, vec2,
};
use restman_collection::{Item, RequestItem};

const ROW_HEIGHT: f32 = 34.0;

enum Hit<'a> {
    Request {
        item: &'a RequestItem,
        folder: &'a str,
        /// Named if there are others.
        collection: Option<&'a str>,
        place: Place,
    },
    Command(Entry),
    Environment {
        id: u64,
        name: String,
    },
}

impl Hit<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Request { item, .. } => item.name.as_deref().unwrap_or("Untitled request"),
            Self::Command(entry) => entry.name,
            Self::Environment { name, .. } => name,
        }
    }

    fn command(self) -> Command {
        match self {
            Self::Request { place, .. } => Command::Show {
                subject: Subject::Item(place),
                preview: false,
            },
            Self::Command(entry) => entry.command,
            Self::Environment { id, .. } => Command::UseEnvironment(Some(id)),
        }
    }
}

/// The places in `text` of the letters of `search`, in this order; None if
/// some are missing.
fn matching(search: &str, text: &str) -> Option<Vec<usize>> {
    let mut letters = search.chars().flat_map(char::to_lowercase).peekable();
    let mut places = Vec::new();
    for (index, letter) in text.char_indices() {
        let Some(wanted) = letters.peek() else { break };
        if letter.to_lowercase().next() == Some(*wanted) {
            places.push(index);
            letters.next();
        }
    }
    letters.peek().is_none().then_some(places)
}

/// The requests of a collection, each with the name of its folder.
fn requests<'a>(open: &'a OpenCollection, alone: bool, hits: &mut Vec<Hit<'a>>) {
    let content = open.content();
    for path in request_paths(&content.item) {
        let Some(Item::Request(item)) = item_at(&content.item, &path) else {
            continue;
        };
        let folder = item_at(&content.item, &path[..path.len() - 1]);
        hits.push(Hit::Request {
            item,
            folder: folder.map_or("", Item::name),
            collection: (!alone || folder.is_none()).then(|| content.name()),
            place: Place::new(open.id, path),
        });
    }
}

/// What the text finds, best first, with the letters that matched.
fn find<'a>(app: &'a RestmanApp, text: &str) -> Vec<(Hit<'a>, Vec<usize>)> {
    let text = text.trim();
    let only_commands = text.strip_prefix('>');
    let phrase = only_commands.unwrap_or(text).trim().to_lowercase();
    let search: String = phrase.split_whitespace().collect();
    let mut hits = Vec::new();
    if only_commands.is_none() {
        // The collection in use comes first.
        let current = app.current().map(|open| open.id);
        let mut collections: Vec<_> = app.collections.iter().collect();
        collections.sort_by_key(|open| Some(open.id) != current);
        for open in &collections {
            requests(open, collections.len() == 1, &mut hits);
        }
    }
    let entries = title::menus(app).into_iter().flat_map(|(_, groups)| groups);
    hits.extend(
        entries
            .flatten()
            .filter(|entry| entry.enabled)
            .map(Hit::Command),
    );
    for open in app.environments.iter().filter(|open| open.id != GLOBALS) {
        hits.push(Hit::Environment {
            id: open.id,
            name: format!("Use environment: {}", environment_name(open)),
        });
    }
    let mut found: Vec<_> = hits
        .into_iter()
        .filter_map(|hit| {
            let places = matching(&search, hit.name())?;
            Some((hit, places))
        })
        .collect();
    if !phrase.is_empty() {
        found.sort_by_key(|(hit, _)| !hit.name().to_lowercase().contains(&phrase));
    }
    found
}

pub(crate) fn show(app: &mut RestmanApp, ctx: &Context, commands: &mut Vec<Command>) {
    let Some(mut finder) = app.finder.take() else {
        return;
    };
    let window = ctx.content_rect();
    let area = Area::new(Id::unique("finder"))
        .kind(egui::UiKind::Modal)
        .sense(Sense::hover())
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, 64.0));
    let modal = Modal::new(Id::unique("finder"))
        .area(area)
        .frame(theme::floating(0))
        .show(ctx, |ui| {
            ui.set_width((window.width() - 24.0).min(620.0));
            list(ui, app, &mut finder, window.height() * 0.7 - 60.0, commands)
        });
    if modal.inner || modal.should_close() {
        commands.push(Command::CloseFinder);
    }
    app.finder = Some(finder);
}

/// Returns whether something was chosen.
fn list(
    ui: &mut Ui,
    app: &RestmanApp,
    finder: &mut Finder,
    height: f32,
    commands: &mut Vec<Command>,
) -> bool {
    // Before the field sees them.
    let (mut step, mut entered) = (0, false);
    ui.input_mut(|input| {
        step += input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize;
        step -= input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
        entered = input.consume_key(Modifiers::NONE, Key::Enter);
    });
    let edit = TextEdit::singleline(&mut finder.text)
        .id(Id::unique("finder-text"))
        .font(theme::sans(15.0))
        .frame(egui::Frame::new().inner_margin(vec2(16.0, 14.0)))
        .desired_width(f32::INFINITY)
        .hint_text("Search requests, or type > for commands");
    let field = theme::named(ui.add(edit), "Search requests and commands");
    if !field.has_focus() {
        field.request_focus();
    }
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(field.rect.x_range(), field.rect.bottom(), line);
    if field.changed() {
        finder.selected = 0;
    }
    let mut found = find(app, &finder.text);
    if found.is_empty() {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.weak("Nothing matches. Try fewer letters.");
        });
        ui.add_space(14.0);
        return false;
    }
    let count = found.len() as isize;
    finder.selected = (finder.selected as isize + step).rem_euclid(count) as usize;
    let mut chosen = entered.then_some(finder.selected);
    egui::Frame::new().inner_margin(6).show(ui, |ui| {
        let mut area = ScrollArea::vertical()
            .id_salt("found")
            .max_height(height.clamp(120.0, 460.0));
        if step != 0 || field.changed() {
            // Keep the selection in view, with a row around it.
            let top = finder.selected as f32 * ROW_HEIGHT;
            let id = ui.scope_id().with("top");
            let shown = ui.data(|data| data.get_temp::<(f32, f32)>(id));
            let (offset, size) = shown.unwrap_or_default();
            let offset = offset.min(top).max(top + ROW_HEIGHT - size);
            area = area.vertical_scroll_offset(offset.max(0.0));
        }
        let output = area.show_rows(ui, ROW_HEIGHT, found.len(), |ui, range| {
            for index in range {
                let (hit, places) = &found[index];
                let response = row(ui, hit, places, index == finder.selected);
                if response.hovered() && ui.input(|input| input.pointer.is_moving()) {
                    finder.selected = index;
                }
                if response.clicked() {
                    chosen = Some(index);
                }
            }
        });
        let shown = (output.state.clamped_offset().y, output.inner_rect.height());
        ui.data_mut(|data| data.insert_temp(ui.scope_id().with("top"), shown));
    });
    let Some(index) = chosen else { return false };
    let (hit, _) = found.swap_remove(index);
    // Closing comes first, so that a command may open something else.
    commands.push(Command::CloseFinder);
    commands.push(hit.command());
    false
}

fn row(ui: &mut Ui, hit: &Hit, places: &[usize], selected: bool) -> egui::Response {
    let size = vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        let name = format!("Go to {}", hit.name());
        WidgetInfo::selected(egui::Role::ListItem, true, selected, name)
    });
    let ink = if selected {
        ui.painter().rect_filled(rect, 6.0, colors().selected);
        colors().ink
    } else {
        colors().dim
    };
    let center = rect.center().y;
    let mut left = rect.left() + 10.0;
    let hint = match hit {
        Hit::Request {
            item,
            folder,
            collection,
            ..
        } => {
            widgets::method(ui, pos2(left, center), item.request.method());
            left += 42.0;
            match collection {
                Some(name) if folder.is_empty() => (*name).to_owned(),
                Some(name) => format!("{folder} · {name}"),
                None => (*folder).to_owned(),
            }
        }
        Hit::Command(entry) => {
            icons::paint(
                ui.painter(),
                pos2(left + 8.0, center),
                16.0,
                entry.icon,
                ink,
            );
            left += 26.0;
            entry.shortcut.clone()
        }
        Hit::Environment { .. } => {
            let icon = icons::Icon::Variables;
            icons::paint(ui.painter(), pos2(left + 8.0, center), 16.0, icon, ink);
            left += 26.0;
            String::new()
        }
    };
    let at = pos2(rect.right() - 10.0, center);
    let hint = widgets::line(
        ui,
        at,
        Align2::RIGHT_CENTER,
        &hint,
        theme::sans(12.0),
        colors().faint,
        200.0,
    );
    let mut job = LayoutJob::default();
    for (index, letter) in hit.name().char_indices() {
        let format = |font: FontId, color| egui::TextFormat::simple(font, color);
        let format = if places.contains(&index) {
            format(theme::bold(13.0), colors().accent_text)
        } else {
            format(theme::sans(13.0), ink)
        };
        job.append(letter.encode_utf8(&mut [0; 4]), 0.0, format);
    }
    let width = (hint.left() - 10.0 - left).max(0.0);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let top = center - galley.size().y / 2.0;
    ui.painter().galley(pos2(left, top), galley, ink);
    response
}

#[cfg(test)]
mod tests {
    use super::matching;

    #[test]
    fn letters_match_in_order() {
        assert_eq!(matching("crsh", "Create shipment"), Some(vec![0, 1, 7, 8]));
        assert_eq!(matching("", "Any"), Some(vec![]));
        assert_eq!(matching("ba", "ab"), None);
        assert_eq!(matching("é", "Café"), Some(vec![3]));
    }
}
