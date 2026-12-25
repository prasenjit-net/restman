//! The active request as code, up to date while it is edited.
use super::{
    icons::Icon,
    theme::{self, colors},
    widgets,
};
use crate::{
    app::{Command, RestmanApp},
    format::Language,
};
use eframe::egui::{self, Align2, Label, RichText, ScrollArea, Sense, Stroke, Ui, vec2};
use restman_convert::Target;

pub(crate) fn show(ui: &mut Ui, app: &mut RestmanApp, commands: &mut Vec<Command>) {
    widgets::row(ui, 37.0, |ui| {
        ui.add_space(14.0);
        ui.label(
            RichText::new("Code")
                .font(theme::bold(13.0))
                .color(colors().ink),
        );
        widgets::rest(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(6.0);
            if widgets::icon_button(ui, Icon::Cross, "Close code").clicked() {
                commands.push(Command::ToggleCode);
            }
            let ready = app.preview.as_ref().is_some_and(|shown| shown.code.is_ok());
            if ready && widgets::icon_button(ui, Icon::Copy, "Copy code").clicked() {
                commands.push(Command::CopyCode);
            }
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        ui.add_space(8.0);
        for target in Target::ALL {
            if language(ui, target.name(), app.target == target) {
                app.target = target;
                ui.ctx().request_repaint();
            }
        }
    });
    ui.add_space(10.0);
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(ui.max_rect().x_range(), ui.cursor().top(), line);

    let Some(preview) = &app.preview else {
        widgets::empty(ui, "", "Open a request to see it as code.", |_| {});
        return;
    };
    let code = match &preview.code {
        Ok(code) => code,
        Err(error) => {
            widgets::empty(ui, "", error, |_| {});
            return;
        }
    };
    let note = 44.0;
    let height = (ui.available_height() - note).max(0.0);
    let language = match app.target {
        Target::JavaScript => Language::JavaScript,
        Target::Curl | Target::Python => Language::Shell,
    };
    ScrollArea::both()
        .id_salt("code")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    let mut job = super::syntax::code(code, language);
                    for section in &mut job.sections {
                        section.format.line_height = Some(20.0);
                    }
                    let label = Label::new(job).wrap_mode(egui::TextWrapMode::Extend);
                    ui.add(label);
                });
        });
    ui.painter()
        .hline(ui.max_rect().x_range(), ui.cursor().top(), line);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let note = "Variables are filled in, including any passwords and tokens.";
        ui.vertical(|ui| {
            ui.add(Label::new(RichText::new(note).size(11.5).color(colors().faint)).wrap());
        });
    });
}

/// Returns whether it was picked.
fn language(ui: &mut Ui, name: &str, on: bool) -> bool {
    let width = widgets::text_width(ui, name, theme::bold(13.0));
    let (rect, response) = ui.allocate_exact_size(vec2(width + 20.0, 25.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    let (font, color) = match (on, response.hovered() || response.has_focus()) {
        (true, _) => {
            ui.painter().rect_filled(rect, 6.0, colors().selected);
            (theme::bold(13.0), colors().accent_text)
        }
        (false, true) => {
            ui.painter().rect_filled(rect, 6.0, colors().hover);
            (theme::sans(13.0), colors().ink)
        }
        (false, false) => (theme::sans(13.0), colors().dim),
    };
    let center = rect.center();
    widgets::line(
        ui,
        center,
        Align2::CENTER_CENTER,
        name,
        font,
        color,
        rect.width(),
    );
    response.clicked() && !on
}
