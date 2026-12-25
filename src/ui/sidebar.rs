//! The collection tree.
use super::{fields, theme};
use crate::{
    app::{Command, OpenCollection, RestmanApp, SidebarView, Subject},
    model::{ItemPath, RowKind, TreeRow, drop_target, tree_rows},
};
use eframe::egui::{
    self, Align, Align2, DragAndDrop, FontId, Label, Layout, Painter, Pos2, Response, RichText,
    ScrollArea, Sense, Shape, Stroke, Ui, vec2,
};

const ROW_HEIGHT: f32 = 22.0;
const INDENT: f32 = 14.0;

pub(crate) fn show(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 32.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.add_space(8.0);
            ui.menu_button("File", |ui| file_menu(ui, app, commands));
            if app.collection.is_some() {
                ui.menu_button("Add", |ui| add_menu(ui, &ItemPath::new(), commands));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(10.0);
                title(ui, app, commands);
            });
        },
    );
    view_switch(ui, app, commands);
    if app.sidebar == SidebarView::History {
        history(ui, app, commands);
        return;
    }
    let Some(open) = &app.collection else {
        return;
    };
    let selected = app.tab().and_then(|tab| match &tab.subject {
        Subject::Item(path) => Some(path),
        _ => None,
    });
    tree(ui, open, selected, commands);
}

fn view_switch(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let mut view = app.sidebar;
    let views = [
        (SidebarView::Collection, "Collection", String::new()),
        (SidebarView::History, "History", String::new()),
    ];
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        fields::sections(ui, &mut view, &views, theme::MUTED);
    });
    if view != app.sidebar {
        commands.push(Command::ShowSidebar(view));
    }
    ui.add_space(4.0);
}

/// Requests sent before, newest first.
fn history(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let entries = &app.history.entries;
    if entries.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.weak("Requests you send are listed here.");
        });
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        if ui.button("Clear history").clicked() {
            commands.push(Command::ClearHistory);
        }
    });
    ui.add_space(4.0);
    ScrollArea::vertical()
        .id_salt("history")
        .auto_shrink(false)
        .show_rows(ui, ROW_HEIGHT, entries.len(), |ui, range| {
            for index in range {
                let index = entries.len() - 1 - index;
                let entry = &entries[index];
                let (address, method) = (entry.address(), entry.item.request.method());
                let row = TreeRow {
                    path: vec![index],
                    name: &address,
                    kind: RowKind::Request { method },
                };
                let response = tree_row(ui, &row, false);
                let outcome = match entry.status {
                    Some(status) => format!("{status} in {} ms", entry.milliseconds),
                    None => "no response".into(),
                };
                if response.clicked() || response.double_clicked() {
                    let preview = !response.double_clicked();
                    commands.push(Command::OpenHistory { index, preview });
                }
                let name = entry.item.name.as_deref().unwrap_or_default();
                response.on_hover_text(format!("{name}\n{} · {outcome}", entry.time()));
            }
        });
}

fn title(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let text = |text: &str| {
        RichText::new(text)
            .size(theme::META_SIZE)
            .color(theme::TEXT)
    };
    let Some(open) = &app.collection else {
        ui.label(text("Collections"));
        return;
    };
    let mut name = open.content().name().to_owned();
    if open.file.dirty {
        name.push_str(" •");
    }
    let label = Label::new(text(&name))
        .truncate()
        .selectable(false)
        .sense(Sense::click());
    let response = ui
        .add(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Variables, auth and scripts of the collection");
    if response.clicked() {
        commands.push(Command::Show {
            subject: Subject::Item(ItemPath::new()),
            preview: false,
        });
    }
}

fn file_menu(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    let mut item = |ui: &mut Ui, enabled: bool, name: &str, command: Command| {
        if ui.add_enabled(enabled, egui::Button::new(name)).clicked() {
            commands.push(command);
            ui.close();
        }
    };
    item(ui, true, "New collection", Command::NewCollection);
    item(ui, true, "Open collection…", Command::ChooseCollection);
    item(ui, true, "Open environment…", Command::ChooseEnvironment);
    item(ui, true, "Import cURL…", Command::AskImport);
    let run = Command::SetUpRun(ItemPath::new());
    item(ui, app.collection.is_some(), "Run collection…", run);
    ui.separator();
    let can_save = app.active_file().is_some();
    item(ui, can_save, "Save", Command::Save);
    item(ui, can_save, "Save as…", Command::SaveAs);
    ui.separator();
    item(ui, true, "Settings…", Command::AskSettings);
}

fn add_menu(ui: &mut Ui, parent: &ItemPath, commands: &mut Vec<Command>) {
    for (name, folder) in [("New request", false), ("New folder", true)] {
        if ui.button(name).clicked() {
            let parent = parent.clone();
            commands.push(Command::Add { parent, folder });
            ui.close();
        }
    }
}

fn row_menu(ui: &mut Ui, row: &TreeRow, commands: &mut Vec<Command>) {
    if let RowKind::Folder { .. } = row.kind {
        add_menu(ui, &row.path, commands);
        if ui.button("Run folder…").clicked() {
            commands.push(Command::SetUpRun(row.path.clone()));
            ui.close();
        }
        if ui.button("Auth and scripts").clicked() {
            commands.push(Command::Show {
                subject: Subject::Item(row.path.clone()),
                preview: false,
            });
            ui.close();
        }
        ui.separator();
    }
    for (name, command) in [
        ("Rename…", Command::AskRename as fn(ItemPath) -> Command),
        ("Duplicate", Command::Duplicate),
        ("Delete…", Command::AskDelete),
    ] {
        if ui.button(name).clicked() {
            commands.push(command(row.path.clone()));
            ui.close();
        }
    }
}

/// The path of the row being dragged.
struct Dragged(ItemPath);

fn tree(
    ui: &mut Ui,
    open: &OpenCollection,
    selected: Option<&ItemPath>,
    commands: &mut Vec<Command>,
) {
    let rows = tree_rows(&open.content().item, &open.open_folders);
    ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
            for row in &rows[range] {
                let response = tree_row(ui, row, selected == Some(&row.path));
                response.context_menu(|ui| row_menu(ui, row, commands));
                response.dnd_set_drag_payload(Dragged(row.path.clone()));
                drop_zone(ui, &response, row, commands);
                let is_folder = matches!(row.kind, RowKind::Folder { .. });
                if response.clicked() && is_folder {
                    commands.push(Command::ToggleFolder(row.path.clone()));
                } else if response.clicked() || response.double_clicked() {
                    commands.push(Command::Show {
                        subject: Subject::Item(row.path.clone()),
                        preview: !response.double_clicked(),
                    });
                }
            }
        });
}

fn drop_zone(ui: &Ui, response: &Response, row: &TreeRow, commands: &mut Vec<Command>) {
    if !DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx()) || !response.contains_pointer() {
        return;
    }
    let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
        return;
    };
    let rect = response.rect;
    let target = drop_target(row, (pointer.y - rect.top()) / rect.height());
    let stroke = Stroke::new(1.5, theme::STATUS);
    if target.len() > row.path.len() {
        let inside = rect.shrink2(vec2(4.0, 0.0));
        ui.painter()
            .rect_stroke(inside, 3.0, stroke, egui::StrokeKind::Inside);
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
            from: dragged.0.clone(),
            to: target,
        });
    }
}

fn tree_row(ui: &mut Ui, row: &TreeRow, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW_HEIGHT),
        Sense::click_and_drag(),
    );
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, selected, row.name));
    let painter = ui.painter_at(rect);
    if selected || response.hovered() || response.has_focus() {
        let fill = if selected {
            theme::ACTIVE
        } else {
            theme::HOVER
        };
        painter.rect_filled(rect.shrink2(vec2(4.0, 0.0)), 3.0, fill);
    }
    let mut x = rect.left() + 10.0 + INDENT * (row.path.len() - 1) as f32;
    match row.kind {
        RowKind::Folder { open } => {
            caret(&painter, egui::pos2(x + 5.0, rect.center().y), open);
            x += 18.0;
        }
        RowKind::Request { method } => {
            painter.text(
                egui::pos2(x, rect.center().y),
                Align2::LEFT_CENTER,
                theme::short_method(method),
                FontId::monospace(10.0),
                theme::method_color(method),
            );
            x += 38.0;
        }
    }
    let mut job = egui::text::LayoutJob::simple_singleline(
        row.name.to_owned(),
        FontId::proportional(13.0),
        theme::TEXT,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 8.0 - x).max(0.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(x, top), galley, theme::TEXT);
    response
}

fn caret(painter: &Painter, center: Pos2, open: bool) {
    let points = if open {
        [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)]
    };
    painter.add(Shape::line(
        points.map(|offset| center + offset).to_vec(),
        Stroke::new(1.3, theme::MUTED),
    ));
}
