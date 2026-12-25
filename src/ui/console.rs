//! Everything sent and logged, across tabs and runs.
use super::{response, theme};
use crate::app::{Command, RestmanApp};
use eframe::egui::{
    CollapsingHeader, FontId, Label, Layout, RichText, ScrollArea, TextFormat, Ui, text::LayoutJob,
};

pub(crate) fn show(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Console").color(theme::BRIGHT));
        ui.with_layout(Layout::right_to_left(eframe::egui::Align::Center), |ui| {
            if theme::close_button(ui, "Close console").clicked() {
                commands.push(Command::ToggleConsole);
            }
            if ui.button("Clear").clicked() {
                commands.push(Command::ClearConsole);
            }
        });
    });
    ui.add_space(4.0);
    if app.console.is_empty() {
        ui.weak("Requests and what scripts log appear here.");
        return;
    }
    ScrollArea::vertical()
        .id_salt("console")
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for (index, entry) in app.console.iter().enumerate() {
                let mut job = LayoutJob::default();
                let mut append = |text: &str, color| {
                    let format = TextFormat::simple(FontId::monospace(12.0), color);
                    job.append(text, 0.0, format);
                };
                append(&format!("{}  ", entry.time), theme::FAINT);
                append(&format!("{}  ", entry.source), theme::MUTED);
                append(&entry.line.text, theme::level_color(&entry.line.level));
                if entry.line.details.is_empty() {
                    ui.horizontal(|ui| {
                        // Lines up with the entries that open.
                        ui.add_space(18.0);
                        ui.add(Label::new(job).wrap());
                    });
                } else {
                    CollapsingHeader::new(job)
                        .id_salt(("entry", index))
                        .show(ui, |ui| response::table(ui, &entry.line.details));
                }
                ui.add_space(2.0);
            }
        });
}
