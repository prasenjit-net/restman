//! Workbench layout. Components read the app and return a command; they never
//! touch files or dialogs themselves.
pub(crate) mod theme;

use crate::{
    app::{Command, OpenCollection, RestmanApp},
    model::{RowKind, TreeRow, item_at, tree_rows},
};
use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, CornerRadius, FontId, Frame, Label, Layout, Margin,
    Panel, Pos2, RichText, ScrollArea, Sense, Shape, Stroke, Ui, vec2,
};
use restman_collection::Item;

const ROW_HEIGHT: f32 = 22.0;
const INDENT: f32 = 14.0;

pub(crate) fn workbench(app: &RestmanApp, ui: &mut Ui) -> Option<Command> {
    let mut command = None;
    Panel::bottom("status")
        .exact_size(22.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(theme::STATUS)
                .inner_margin(Margin::symmetric(8, 0)),
        )
        .show(ui, |ui| status_bar(app, ui));
    Panel::left("collections")
        .default_size(280.0)
        .size_range(180.0..=520.0)
        .resizable(true)
        .show_separator_line(false)
        .frame(Frame::new().fill(theme::CANVAS).inner_margin(Margin {
            right: 2,
            ..Margin::ZERO
        }))
        .show(ui, |ui| {
            surface(theme::PANEL).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                command = sidebar(app, ui);
            });
        });
    CentralPanel::default()
        .frame(Frame::new().fill(theme::CANVAS))
        .show(ui, |ui| {
            surface(theme::BG).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if let Some(chosen) = content(app, ui) {
                    command = Some(chosen);
                }
            });
        });
    command
}

/// A pane with the shared rounded corners.
fn surface(fill: Color32) -> Frame {
    Frame::new().fill(fill).corner_radius(CornerRadius::same(5))
}

fn status_bar(app: &RestmanApp, ui: &mut Ui) {
    let text = |text: String| {
        RichText::new(text)
            .size(theme::META_SIZE)
            .color(Color32::WHITE)
    };
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        match &app.collection {
            Some(open) => {
                let count = open.document.content.requests().len();
                let noun = if count == 1 { "request" } else { "requests" };
                ui.label(text(format!("{count} {noun}")));
                ui.add(Label::new(text(open.path.display().to_string())).truncate());
            }
            None => {
                ui.label(text("No collection open".into()));
            }
        }
    });
}

fn sidebar(app: &RestmanApp, ui: &mut Ui) -> Option<Command> {
    let mut command = None;
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 32.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.add_space(8.0);
            if ui
                .button("Open…")
                .on_hover_text("Open a collection")
                .clicked()
            {
                command = Some(Command::ChooseCollection);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(10.0);
                let title = app
                    .collection
                    .as_ref()
                    .map_or("Collections", |open| open.document.content.name());
                ui.add(
                    Label::new(
                        RichText::new(title)
                            .size(theme::META_SIZE)
                            .color(theme::TEXT),
                    )
                    .truncate(),
                );
            });
        },
    );
    if let Some(open) = &app.collection {
        command = tree(open, ui).or(command);
    }
    command
}

fn tree(open: &OpenCollection, ui: &mut Ui) -> Option<Command> {
    let rows = tree_rows(&open.document.content.item, &open.open_folders);
    let mut command = None;
    ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
            for row in &rows[range] {
                let selected = open.selected.as_ref() == Some(&row.path);
                if tree_row(ui, row, selected) {
                    command = Some(match row.kind {
                        RowKind::Folder { .. } => Command::ToggleFolder(row.path.clone()),
                        RowKind::Request { .. } => Command::Select(row.path.clone()),
                    });
                }
            }
        });
    command
}

fn tree_row(ui: &mut Ui, row: &TreeRow, selected: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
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
            let short = match method {
                "DELETE" => "DEL",
                "OPTIONS" => "OPT",
                other => other,
            };
            painter.text(
                egui::pos2(x, rect.center().y),
                Align2::LEFT_CENTER,
                short,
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
    response.clicked()
}

fn caret(painter: &egui::Painter, center: Pos2, open: bool) {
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

fn content(app: &RestmanApp, ui: &mut Ui) -> Option<Command> {
    let mut command = None;
    Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.visuals_mut().widgets.noninteractive.fg_stroke.color = theme::TEXT;
        if let Some(error) = &app.error {
            ui.colored_label(theme::ERROR, error);
        }
        let Some(open) = &app.collection else {
            ui.heading("Restman");
            ui.weak("Open a Postman v2.1 collection to browse its requests.");
            if ui.button("Open collection…").clicked() {
                command = Some(Command::ChooseCollection);
            }
            return;
        };
        let selected = open
            .selected
            .as_ref()
            .and_then(|path| item_at(&open.document.content.item, path));
        if let Some(Item::Request(request)) = selected {
            ui.heading(request.name.as_deref().unwrap_or("Untitled request"));
            ui.horizontal_wrapped(|ui| {
                let method = request.request.method();
                ui.monospace(RichText::new(method).color(theme::method_color(method)));
                ui.monospace(request.request.url());
            });
        } else {
            ui.heading(open.document.content.name());
            if let Some(description) = &open.document.content.info.description {
                ui.label(description.text());
            }
            ui.weak("Select a request.");
        }
    });
    command
}
