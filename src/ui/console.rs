//! Everything sent and logged, across tabs and runs.
use super::{
    icons::Icon,
    response, sidebar,
    theme::{self, colors},
    widgets,
};
use crate::app::{Command, ConsoleEntry, RestmanApp};
use eframe::egui::{
    self, Id, Label, RichText, ScrollArea, Sense, TextFormat, Ui, WidgetInfo, pos2,
    text::LayoutJob, vec2,
};

pub(crate) fn show(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    widgets::strip(ui, |ui| {
        ui.add_space(9.0);
        ui.label(
            RichText::new("Console")
                .font(theme::bold(13.0))
                .color(colors().ink),
        );
        widgets::rest(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(6.0);
            if widgets::icon_button(ui, Icon::Cross, "Close console").clicked() {
                commands.push(Command::ToggleConsole);
            }
            if widgets::icon_button(ui, Icon::Trash, "Clear console").clicked() {
                commands.push(Command::ClearConsole);
            }
        });
    });
    ui.add_space(6.0);
    if app.console.is_empty() {
        sidebar::note(ui, "Requests and what scripts log appear here.");
        return;
    }
    ScrollArea::vertical()
        .id_salt("console")
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for (index, line) in app.console.iter().enumerate() {
                entry(ui, index, line);
            }
        });
}

/// One line, which opens if there is more to it.
fn entry(ui: &mut Ui, index: usize, entry: &ConsoleEntry) {
    let id = Id::unique(("console", index));
    let mut open = ui
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or_default();
    let has_more = !entry.line.details.is_empty();
    let background = ui.painter().add(egui::Shape::Noop);
    let shown = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (arrow, _) = ui.allocate_exact_size(vec2(20.0, 22.0), Sense::hover());
        if has_more {
            let at = pos2(arrow.right() - 4.0, arrow.center().y);
            widgets::caret(ui, ui.painter(), at, id.with("turn"), open, colors().faint);
        }
        let mut job = LayoutJob::default();
        let mut append = |text: &str, color| {
            let format = TextFormat {
                line_height: Some(22.0),
                ..TextFormat::simple(theme::mono(12.5), color)
            };
            job.append(text, 0.0, format);
        };
        append(&format!("{}  ", entry.time), colors().faint);
        append(&format!("{}  ", entry.source), colors().dim);
        append(&entry.line.text, theme::level_color(&entry.line.level));
        ui.add(Label::new(job).wrap())
    });
    let rect = shown.response.rect.with_max_x(ui.max_rect().right());
    let row = ui.interact(rect, id, Sense::click());
    if row.contains_pointer() {
        let fill = egui::Shape::rect_filled(rect, 0.0, colors().hover);
        ui.painter().set(background, fill);
    }
    if !has_more {
        return;
    }
    row.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, open, "Details"));
    // The row is above the text; a click there counts, selecting still works.
    if row.clicked() || shown.inner.clicked() {
        open = !open;
        ui.data_mut(|data| data.insert_temp(id, open));
    }
    if open {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 30,
                right: 14,
                top: 4,
                bottom: 8,
            })
            .show(ui, |ui| response::table(ui, &entry.line.details));
    }
}
