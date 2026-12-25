//! Questions that must be answered before going on.
use crate::app::{Command, Dialog, FileId, RestmanApp};
use eframe::egui::{Align, Context, Frame, Id, Key, Layout, Modal, TextEdit, Ui};

pub(crate) fn show(app: &mut RestmanApp, ctx: &Context, commands: &mut Vec<Command>) {
    let dirty = app.dirty_files();
    let Some(dialog) = &mut app.dialog else {
        return;
    };
    let modal = Modal::new(Id::unique("dialog"))
        .frame(Frame::popup(&ctx.global_style()).inner_margin(16))
        .show(ctx, |ui| {
            ui.set_width(380.0);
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
                    let field = super::theme::named(field, "New name");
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
                    for (id, name) in &dirty {
                        if *next == crate::app::Next::Quit || *id == FileId::Collection {
                            ui.label(name);
                        }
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
