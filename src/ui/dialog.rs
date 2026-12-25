//! Questions that must be answered before going on.
use super::{settings, theme};
use crate::app::{Command, Dialog, RestmanApp};
use eframe::egui::{
    Align, Context, Frame, Id, Key, Layout, Modal, Response, ScrollArea, TextBuffer, TextEdit, Ui,
};
use restman_convert::{Target, import_curl, snippet};

pub(crate) fn show(app: &mut RestmanApp, ctx: &Context, commands: &mut Vec<Command>) {
    let dirty = match &app.dialog {
        Some(Dialog::Unsaved(next)) => app.at_risk(next),
        _ => Vec::new(),
    };
    let Some(dialog) = &mut app.dialog else {
        return;
    };
    let modal = Modal::new(Id::unique("dialog"))
        .frame(Frame::popup(&ctx.global_style()).inner_margin(16))
        .show(ctx, |ui| {
            let wide = matches!(
                dialog,
                Dialog::Import(_) | Dialog::Code { .. } | Dialog::Settings(_)
            );
            ui.set_width(if wide { 640.0 } else { 380.0 });
            ui.spacing_mut().item_spacing.y = 10.0;
            let cancelled = match dialog {
                Dialog::Rename { path, name } => {
                    ui.heading("Rename");
                    let field = ui.add(
                        TextEdit::singleline(name)
                            .id(Id::unique("rename"))
                            .margin(eframe::egui::vec2(6.0, 5.0))
                            .desired_width(f32::INFINITY),
                    );
                    let field = theme::named(field, "New name");
                    let entered =
                        field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                    if !field.has_focus() && !entered {
                        field.request_focus();
                    }
                    buttons(ui, |ui| {
                        let valid = !name.trim().is_empty();
                        let button = ui.add_enabled(valid, eframe::egui::Button::new("Rename"));
                        if (button.clicked() || entered) && valid {
                            commands.push(Command::Rename(path.clone(), name.trim().to_owned()));
                        }
                    })
                }
                Dialog::Settings(settings) => {
                    ui.heading("Settings");
                    settings::show(ui, settings, commands);
                    buttons(ui, |ui| {
                        if ui.button("Save").clicked() {
                            commands.push(Command::SaveSettings(settings.clone()));
                        }
                    })
                }
                Dialog::Import(text) => {
                    ui.heading("Import a cURL command");
                    let field = code(ui, text, true);
                    if !field.has_focus() && text.is_empty() {
                        field.request_focus();
                    }
                    let problem = import_curl(text).err();
                    if let Some(problem) = problem.as_ref().filter(|_| !text.trim().is_empty()) {
                        ui.colored_label(theme::ERROR, problem.to_string());
                    }
                    buttons(ui, |ui| {
                        let button = eframe::egui::Button::new("Import");
                        if ui.add_enabled(problem.is_none(), button).clicked() {
                            commands.push(Command::Import(text.clone()));
                        }
                    })
                }
                Dialog::Code {
                    request,
                    target,
                    text,
                } => {
                    ui.horizontal(|ui| {
                        ui.heading("Code");
                        ui.add_space(10.0);
                        for option in Target::ALL {
                            if ui
                                .selectable_label(*target == option, option.name())
                                .clicked()
                            {
                                *target = option;
                                *text = snippet(request, option);
                            }
                        }
                    });
                    code(ui, text, false);
                    ui.weak("Variables are filled in, including any passwords and tokens.");
                    buttons(ui, |ui| {
                        if ui.button("Copy").clicked() {
                            ui.copy_text(text.clone());
                            commands.push(Command::CloseDialog);
                        }
                    })
                }
                Dialog::Delete(path) => {
                    let item = app
                        .collection
                        .as_ref()
                        .and_then(|open| crate::model::item_at(&open.content().item, path));
                    let name = item.map(|item| item.name()).unwrap_or_default();
                    ui.heading(format!("Delete \u{201c}{name}\u{201d}?"));
                    if let Some(restman_collection::Item::Folder(folder)) = item
                        && !folder.item.is_empty()
                    {
                        ui.label("Everything in the folder is deleted too.");
                    }
                    buttons(ui, |ui| {
                        if ui.button("Delete").clicked() {
                            commands.push(Command::Delete(path.clone()));
                        }
                    })
                }
                Dialog::Unsaved(next) => {
                    ui.heading("Save your changes?");
                    for (_, name) in &dirty {
                        ui.label(name);
                    }
                    buttons(ui, |ui| {
                        if ui.button("Save").clicked() {
                            commands.push(Command::SaveAll(next.clone()));
                        }
                        if ui.button("Don’t save").clicked() {
                            commands.push(Command::Discard(next.clone()));
                        }
                    })
                }
                Dialog::ChangedOnDisk(id) => {
                    ui.heading("The file has changed on disk");
                    ui.label(
                        "Another program changed it after you opened it here. Saving replaces \
                     those changes; reloading drops yours.",
                    );
                    buttons(ui, |ui| {
                        if ui.button("Save anyway").clicked() {
                            commands.push(Command::Overwrite(*id));
                        }
                        if ui.button("Reload").clicked() {
                            commands.push(Command::Reload(*id));
                        }
                    })
                }
            };
            if cancelled {
                commands.push(Command::CloseDialog);
            }
        });
    if modal.should_close() && commands.is_empty() {
        commands.push(Command::CloseDialog);
    }
}

fn code(ui: &mut Ui, text: &mut String, editable: bool) -> Response {
    let edit = |ui: &mut Ui, buffer: &mut dyn TextBuffer| {
        let edit = TextEdit::multiline(buffer)
            .code_editor()
            .desired_width(f32::INFINITY)
            .desired_rows(12);
        theme::named(ui.add(edit), "Code")
    };
    ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| {
            if editable {
                edit(ui, text)
            } else {
                // Can be selected but not changed.
                edit(ui, &mut text.as_str())
            }
        })
        .inner
}

/// The given buttons, with Cancel to their left. Returns whether that was
/// clicked.
fn buttons(ui: &mut Ui, content: impl FnOnce(&mut Ui)) -> bool {
    ui.add_space(4.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        content(ui);
        ui.button("Cancel").clicked()
    })
    .inner
}
