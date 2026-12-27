//! The collection tree, the environments and the history.
use super::{
    environment,
    icons::{self, Icon},
    theme::{self, colors},
    title::separator,
    widgets::{self, menu_item},
};
use crate::{
    app::{Command, FileId, LoadCommand, OpenCollection, RestmanApp, SidebarView, Subject},
    model::{ItemPath, Place, RowKind, TreeRow, drop_target, matching_rows, tree_rows},
};
use eframe::egui::{
    self, Align2, DragAndDrop, Popup, Rect, Response, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, TextEdit, Ui, WidgetInfo, pos2, vec2,
};

const INDENT: f32 = 14.0;

pub(crate) fn show(ui: &mut Ui, app: &mut RestmanApp, commands: &mut Vec<Command>) {
    match app.sidebar {
        SidebarView::Collections => collections(ui, app, commands),
        SidebarView::Environments => environment::list(ui, app, commands),
        SidebarView::History => history(ui, app, commands),
    }
}

/// The name of the view, with its buttons to the right.
pub(crate) fn head(ui: &mut Ui, title: &str, buttons: impl FnOnce(&mut Ui)) {
    widgets::row(ui, 38.0, |ui| {
        ui.add_space(14.0);
        ui.label(
            RichText::new(title)
                .font(theme::bold(13.0))
                .color(colors().ink),
        );
        widgets::rest(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(6.0);
            buttons(ui);
        });
    });
}

pub(crate) fn note(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(14, 4))
        .show(ui, |ui| {
            let text = RichText::new(text).color(colors().faint);
            ui.add(egui::Label::new(text).wrap());
        });
}

fn collections(ui: &mut Ui, app: &mut RestmanApp, commands: &mut Vec<Command>) {
    head(ui, "Collections", |ui| {
        let add = widgets::icon_button(ui, Icon::Plus, "Add or open");
        Popup::menu(&add).show(|ui| {
            if app.current().is_some() {
                add_menu(ui, None, commands);
                separator(ui);
            }
            for (name, icon, command) in [
                ("New collection", Icon::Box, Command::NewCollection),
                ("Open collection…", Icon::Box, Command::ChooseCollection),
                ("Import cURL…", Icon::Prompt, Command::AskImport),
            ] {
                if menu_item(ui, true, Some(icon), name, "").clicked() {
                    commands.push(command);
                }
            }
        });
    });
    if app.collections.is_empty() {
        let text = "Open a Postman collection to see its requests here.";
        widgets::empty(ui, "", text, |ui| {
            if ui.button("Open…").clicked() {
                commands.push(Command::ChooseCollection);
            }
        });
        return;
    }
    filter(ui, &mut app.filter);
    let subject = app.tabs.get(app.active).map(|tab| &tab.subject);
    let selected = match subject {
        Some(Subject::Item(place)) => Some(place),
        _ => None,
    };
    let reveal = app.reveal.take();
    let search = app.filter.trim();
    tree(ui, &app.collections, search, selected, reveal, commands);
}

fn filter(ui: &mut Ui, text: &mut String) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 0,
            bottom: 8,
        })
        .show(ui, |ui| {
            let edit = TextEdit::singleline(text)
                .id(egui::Id::unique("filter"))
                .background_color(colors().editor)
                .margin(egui::Margin {
                    left: 30,
                    right: 24,
                    top: 5,
                    bottom: 5,
                })
                .desired_width(f32::INFINITY)
                .hint_text(RichText::new("Filter requests").color(colors().faint));
            let field = theme::named(ui.add(edit), "Filter requests");
            let at = pos2(field.rect.left() + 16.0, field.rect.center().y);
            icons::paint(ui.painter(), at, 16.0, Icon::Search, colors().faint);
            if !text.is_empty() {
                let at = pos2(field.rect.right() - 13.0, field.rect.center().y);
                let place = Rect::from_center_size(at, vec2(20.0, 20.0));
                let clear = ui.interact(place, field.id.with("clear"), Sense::click());
                clear.widget_info(|| {
                    WidgetInfo::labeled(egui::Role::Button, true, "Clear the filter")
                });
                let color = if clear.hovered() {
                    colors().ink
                } else {
                    colors().faint
                };
                icons::paint(ui.painter(), at, 13.0, Icon::Cross, color);
                if clear.clicked() || (field.has_focus() && escape(ui)) {
                    text.clear();
                }
            }
        });
}

fn escape(ui: &Ui) -> bool {
    ui.input(|input| input.key_pressed(egui::Key::Escape))
}

/// Requests sent before, newest first.
fn history(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let entries = &app.history.entries;
    head(ui, "History", |ui| {
        if !entries.is_empty() && widgets::icon_button(ui, Icon::Trash, "Clear history").clicked() {
            commands.push(Command::ClearHistory);
        }
    });
    if entries.is_empty() {
        note(ui, "Requests you send are listed here.");
        return;
    }
    let height = theme::row_height();
    ScrollArea::vertical()
        .id_salt("history")
        .auto_shrink(false)
        .show_rows(ui, height, entries.len(), |ui, range| {
            for index in range {
                let index = entries.len() - 1 - index;
                let entry = &entries[index];
                let address = entry.address();
                let size = vec2(ui.available_width(), height);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                response.widget_info(|| {
                    WidgetInfo::labeled(egui::Role::ListItem, true, address.as_str())
                });
                let lit = response.hovered() || response.has_focus();
                if lit {
                    theme::hovered(ui, rect, 0.0);
                }
                let center = rect.center().y;
                let left = rect.left() + 14.0;
                widgets::method(ui, pos2(left, center), entry.item.request.method());
                let faint = colors().faint;
                let small = theme::sans(11.5);
                let at = pos2(rect.right() - 10.0, center);
                let time = entry.time();
                let time = widgets::line(ui, at, Align2::RIGHT_CENTER, &time, small, faint, 90.0);
                let (status, color) = match entry.status {
                    Some(status) => (status.to_string(), theme::status_color(status)),
                    None => ("ERR".into(), colors().bad),
                };
                let font = theme::mono_bold(11.5);
                let at = pos2(time.left() - 8.0, center);
                let status =
                    widgets::line(ui, at, Align2::RIGHT_CENTER, &status, font, color, 40.0);
                let ink = if lit { colors().ink } else { colors().dim };
                let at = pos2(left + 38.0, center);
                let width = status.left() - 8.0 - at.x;
                let font = theme::sans(13.0);
                widgets::line(ui, at, Align2::LEFT_CENTER, &address, font, ink, width);

                if response.clicked() || response.double_clicked() {
                    let preview = !response.double_clicked();
                    commands.push(Command::OpenHistory { index, preview });
                }
                let outcome = match entry.status {
                    Some(status) => format!("{status} in {} ms", entry.milliseconds),
                    None => "no response".into(),
                };
                let name = entry.item.name.as_deref().unwrap_or_default();
                response.on_hover_text(format!("{name}\n{address}\n{outcome}"));
            }
        });
}

fn add_menu(ui: &mut Ui, parent: Option<&Place>, commands: &mut Vec<Command>) {
    for (name, icon, folder) in [
        ("New request", Icon::Plus, false),
        ("New folder", Icon::Folder, true),
    ] {
        if menu_item(ui, true, Some(icon), name, "").clicked() {
            let parent = parent.cloned();
            commands.push(Command::Add { parent, folder });
        }
    }
}

/// Something to do with an item.
type Action = (&'static str, Icon, fn(Place) -> Command);

fn row_menu(ui: &mut Ui, place: &Place, container: bool, commands: &mut Vec<Command>) {
    if container {
        container_menu(ui, place, "Auth and scripts", commands);
    } else {
        if menu_item(ui, true, Some(Icon::Run), "Open", "").clicked() {
            commands.push(show_item(place));
        }
        load_test(ui, place, commands);
    }
    let entries: [Action; 3] = [
        ("Rename…", Icon::Pen, Command::AskRename),
        ("Duplicate", Icon::Copy, Command::Duplicate),
        ("Delete…", Icon::Trash, Command::AskDelete),
    ];
    for (name, icon, command) in entries {
        if menu_item(ui, true, Some(icon), name, "").clicked() {
            commands.push(command(place.clone()));
        }
    }
}

fn collection_menu(ui: &mut Ui, open: &OpenCollection, commands: &mut Vec<Command>) {
    let place = Place::root(open.id);
    container_menu(ui, &place, "Variables, auth and scripts", commands);
    if menu_item(ui, true, Some(Icon::Pen), "Rename…", "").clicked() {
        commands.push(Command::AskRename(place));
    }
    let unsaved = open.file.dirty || open.file.path.is_none();
    if menu_item(ui, unsaved, Some(Icon::Save), "Save", "").clicked() {
        commands.push(Command::SaveFile(FileId::Collection(open.id)));
    }
    if menu_item(ui, true, Some(Icon::Cross), "Close", "").clicked() {
        commands.push(Command::CloseCollection(open.id));
    }
}

/// What folders and collections have in common.
fn container_menu(ui: &mut Ui, place: &Place, settings: &str, commands: &mut Vec<Command>) {
    add_menu(ui, Some(place), commands);
    separator(ui);
    if menu_item(ui, true, Some(Icon::Run), "Run…", "").clicked() {
        commands.push(Command::SetUpRun(place.clone()));
    }
    load_test(ui, place, commands);
    if menu_item(ui, true, Some(Icon::Gear), settings, "").clicked() {
        commands.push(show_item(place));
    }
    separator(ui);
}

fn load_test(ui: &mut Ui, place: &Place, commands: &mut Vec<Command>) {
    if menu_item(ui, true, Some(Icon::Load), "Load test…", "").clicked() {
        commands.push(Command::Load(LoadCommand::SetUp(place.clone())));
    }
}

fn show_item(place: &Place) -> Command {
    Command::Show {
        subject: Subject::Item(place.clone()),
        preview: false,
    }
}

/// The row being dragged. It can only move within its collection.
struct Dragged(Place);

/// A line of the tree: an item, or its collection.
struct Line<'a> {
    open: &'a OpenCollection,
    row: Option<TreeRow<'a>>,
}

fn lines<'a>(collections: &'a [OpenCollection], search: &str) -> Vec<Line<'a>> {
    let mut lines = Vec::new();
    for open in collections {
        let items = &open.content().item;
        let rows = if !search.is_empty() {
            matching_rows(items, search)
        } else if open.collapsed {
            Vec::new()
        } else {
            tree_rows(items, &open.open_folders)
        };
        if search.is_empty() || !rows.is_empty() {
            lines.push(Line { open, row: None });
        }
        let rows = rows.into_iter().map(Some);
        lines.extend(rows.map(|row| Line { open, row }));
    }
    lines
}

fn tree(
    ui: &mut Ui,
    collections: &[OpenCollection],
    search: &str,
    selected: Option<&Place>,
    reveal: Option<u64>,
    commands: &mut Vec<Command>,
) {
    let searching = !search.is_empty();
    let lines = lines(collections, search);
    if lines.is_empty() {
        note(ui, &format!("No request matches \u{201c}{search}\u{201d}."));
        return;
    }
    let height = theme::row_height();
    let mut area = ScrollArea::vertical().id_salt("tree").auto_shrink(false);
    let mut roots = lines.iter();
    let revealed = roots.position(|line| line.row.is_none() && Some(line.open.id) == reveal);
    if let Some(index) = revealed {
        area = area.vertical_scroll_offset(index as f32 * height);
    }
    area.show_rows(ui, height, lines.len(), |ui, range| {
        for Line { open, row } in &lines[range] {
            let selected = selected.filter(|place| place.collection == open.id);
            let selected = selected.map(|place| &place.path);
            let Some(row) = row else {
                root(ui, open, searching, selected, commands);
                continue;
            };
            let place = Place::new(open.id, row.path.clone());
            let response = tree_row(ui, row, &place, selected == Some(&row.path), commands);
            if !searching {
                response.dnd_set_drag_payload(Dragged(place.clone()));
                drop_zone(ui, &response, open.id, row, commands);
            }
            let is_folder = matches!(row.kind, RowKind::Folder { .. });
            if response.clicked() && is_folder {
                if !searching {
                    commands.push(Command::ToggleFolder(place));
                }
            } else if response.clicked() || response.double_clicked() {
                commands.push(Command::Show {
                    subject: Subject::Item(place),
                    preview: !response.double_clicked(),
                });
            }
        }
    });
}

/// The row of a collection. Its arrow folds the tree; its name opens it.
fn root(
    ui: &mut Ui,
    open: &OpenCollection,
    searching: bool,
    selected: Option<&ItemPath>,
    commands: &mut Vec<Command>,
) {
    let name = open.content().name();
    let on = selected.is_some_and(Vec::is_empty);
    let (rect, response) = row_background(ui, name, on, Sense::click());
    let center = rect.center().y;
    let arrow = Rect::from_center_size(pos2(rect.left() + 16.0, center), vec2(24.0, rect.height()));
    let fold = ui.interact(arrow, response.id.with("fold"), Sense::click());
    fold.widget_info(|| {
        WidgetInfo::labeled(egui::Role::Button, true, format!("Fold or unfold {name}"))
    });
    let is_open = searching || !open.collapsed;
    widgets::caret(
        ui,
        ui.painter(),
        arrow.center(),
        fold.id,
        is_open,
        colors().dim,
    );
    let mut right = more(ui, rect, &response, name, |ui| {
        collection_menu(ui, open, commands);
    });
    if open.file.dirty {
        ui.painter()
            .circle_filled(pos2(right - 8.0, center), 4.0, colors().accent);
        right -= 16.0;
    }
    let at = pos2(rect.left() + 30.0, center);
    let font = theme::bold(13.0);
    let width = right - at.x - 4.0;
    widgets::line(ui, at, Align2::LEFT_CENTER, name, font, colors().ink, width);
    if fold.clicked() {
        commands.push(Command::FoldCollection(open.id));
    } else if response.clicked() {
        commands.push(show_item(&Place::root(open.id)));
    }
    response.on_hover_text("Variables, auth and scripts of the collection");
}

fn row_background(ui: &mut Ui, name: &str, selected: bool, sense: Sense) -> (Rect, Response) {
    let size = vec2(ui.available_width(), theme::row_height());
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::selected(egui::Role::TreeItem, true, selected, name));
    if selected {
        ui.painter().rect_filled(rect, 0.0, colors().selected);
    }
    if response.contains_pointer() || response.has_focus() {
        theme::hovered(ui, rect, 0.0);
    }
    (rect, response)
}

/// The menu of a row, behind a button that shows up with the pointer and
/// behind a right click. Returns where the button starts.
fn more(ui: &mut Ui, rect: Rect, row: &Response, name: &str, mut menu: impl FnMut(&mut Ui)) -> f32 {
    let center = pos2(rect.right() - 20.0, rect.center().y);
    let place = Rect::from_center_size(center, vec2(24.0, 22.0));
    let button = ui.interact(place, row.id.with("more"), Sense::click());
    button.widget_info(|| {
        WidgetInfo::labeled(egui::Role::Button, true, format!("More actions for {name}"))
    });
    let is_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&button));
    let shown = row.contains_pointer() || button.has_focus() || is_open;
    if shown {
        if button.hovered() || is_open {
            ui.painter().rect_filled(place, 4.0, colors().hover);
        }
        icons::paint(ui.painter(), center, 15.0, Icon::Dots, colors().dim);
    }
    Popup::menu(&button).show(&mut menu);
    Popup::context_menu(row)
        .id(row.id.with("context"))
        .show(&mut menu);
    if shown {
        place.left()
    } else {
        rect.right() - 8.0
    }
}

fn drop_zone(
    ui: &Ui,
    response: &Response,
    collection: u64,
    row: &TreeRow,
    commands: &mut Vec<Command>,
) {
    let dragged = DragAndDrop::payload::<Dragged>(ui.ctx());
    if dragged.is_none_or(|dragged| dragged.0.collection != collection)
        || !response.contains_pointer()
    {
        return;
    }
    let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
        return;
    };
    let rect = response.rect;
    let target = drop_target(row, (pointer.y - rect.top()) / rect.height());
    let stroke = Stroke::new(1.5, colors().accent);
    if target.len() > row.path.len() {
        let inside = rect.shrink2(vec2(4.0, 0.0));
        ui.painter()
            .rect_stroke(inside, 3.0, stroke, StrokeKind::Inside);
    } else {
        let y = if target == row.path {
            rect.top()
        } else {
            rect.bottom()
        };
        ui.painter().hline(rect.shrink(8.0).x_range(), y, stroke);
    }
    if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
        commands.push(Command::Move {
            collection,
            from: dragged.0.path.clone(),
            to: target,
        });
    }
}

fn tree_row(
    ui: &mut Ui,
    row: &TreeRow,
    place: &Place,
    selected: bool,
    commands: &mut Vec<Command>,
) -> Response {
    let (rect, response) = row_background(ui, row.name, selected, Sense::click_and_drag());
    let center = rect.center().y;
    let mut x = rect.left() + 10.0 + INDENT * row.path.len() as f32;
    match row.kind {
        RowKind::Folder { open } => {
            let color = colors().dim;
            let at = pos2(x + 6.0, center);
            widgets::caret(ui, ui.painter(), at, response.id.with("open"), open, color);
            let at = pos2(x + 26.0, center);
            icons::paint(ui.painter(), at, 16.0, Icon::Folder, color);
            x += 42.0;
        }
        RowKind::Request { method } => {
            x += 14.0;
            widgets::method(ui, pos2(x, center), method);
            x += 39.0;
        }
    }
    let container = matches!(row.kind, RowKind::Folder { .. });
    let right = more(ui, rect, &response, row.name, |ui| {
        row_menu(ui, place, container, commands);
    });
    let ink = if selected || response.contains_pointer() {
        colors().ink
    } else {
        colors().dim
    };
    let at = pos2(x, center);
    let width = right - x - 2.0;
    let font = theme::sans(13.0);
    widgets::line(ui, at, Align2::LEFT_CENTER, row.name, font, ink, width);
    response
}
