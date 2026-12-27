//! Questions that must be answered before going on.
use super::{
    load, settings,
    theme::{self, colors},
    widgets,
};
use crate::{
    app::{Command, Dialog, LoadCommand, RestmanApp},
    model::item_at,
};
use eframe::egui::{Align, Context, Id, Key, Layout, Modal, Response, ScrollArea, TextEdit, Ui};
use restman_convert::import_curl;

pub(crate) fn show(app: &mut RestmanApp, ctx: &Context, commands: &mut Vec<Command>) {
    let dirty = match &app.dialog {
        Some(Dialog::Unsaved(next)) => app.at_risk(next),
        _ => Vec::new(),
    };
    let Some(dialog) = &mut app.dialog else {
        return;
    };
    let modal = Modal::new(Id::unique("dialog"))
        .frame(theme::floating(22))
        .show(ctx, |ui| {
            let wide = matches!(dialog, Dialog::Import(_) | Dialog::Settings(_));
            ui.set_width(if wide { 640.0 } else { 380.0 });
            ui.spacing_mut().item_spacing.y = 10.0;
            let cancelled = match dialog {
                Dialog::Rename { place, name } => {
                    ui.heading("Rename");
                    let field = ui.add(
                        TextEdit::singleline(name)
                            .id(Id::unique("rename"))
                            .margin(eframe::egui::vec2(10.0, 6.0))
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
                        let button = widgets::primary(ui, valid, "Rename");
                        if (button.clicked() || entered) && valid {
                            commands.push(Command::Rename(place.clone(), name.trim().to_owned()));
                        }
                    })
                }
                Dialog::Settings(settings) => {
                    ui.heading("Settings");
                    settings::show(ui, settings, commands);
                    buttons(ui, |ui| {
                        if widgets::primary(ui, true, "Save").clicked() {
                            commands.push(Command::SaveSettings(settings.clone()));
                        }
                    })
                }
                Dialog::Import(text) => {
                    ui.heading("Import a cURL command");
                    let field = code(ui, text);
                    if !field.has_focus() && text.is_empty() {
                        field.request_focus();
                    }
                    let problem = import_curl(text).err();
                    if let Some(problem) = problem.as_ref().filter(|_| !text.trim().is_empty()) {
                        ui.colored_label(colors().bad, problem.to_string());
                    }
                    buttons(ui, |ui| {
                        if widgets::primary(ui, problem.is_none(), "Import").clicked() {
                            commands.push(Command::Import(text.clone()));
                        }
                    })
                }
                Dialog::Delete(place) => {
                    let mut open = app.collections.iter();
                    let open = open.find(|open| open.id == place.collection);
                    let item = open.and_then(|open| item_at(&open.content().item, &place.path));
                    let name = item.map(|item| item.name()).unwrap_or_default();
                    ui.heading(format!("Delete \u{201c}{name}\u{201d}?"));
                    if let Some(restman_collection::Item::Folder(folder)) = item
                        && !folder.item.is_empty()
                    {
                        ui.label("Everything in the folder is deleted too.");
                    }
                    buttons(ui, |ui| {
                        if widgets::primary(ui, true, "Delete").clicked() {
                            commands.push(Command::Delete(place.clone()));
                        }
                    })
                }
                Dialog::Unsaved(next) => {
                    ui.heading("Save your changes?");
                    for (_, name) in &dirty {
                        ui.label(name);
                    }
                    buttons(ui, |ui| {
                        if widgets::primary(ui, true, "Save").clicked() {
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
                        if widgets::primary(ui, true, "Save anyway").clicked() {
                            commands.push(Command::Overwrite(*id));
                        }
                        if ui.button("Reload").clicked() {
                            commands.push(Command::Reload(*id));
                        }
                    })
                }
                Dialog::StartLoad(intent) => {
                    ui.heading("Start the load test?");
                    ui.label(load::question(intent));
                    if intent.unknown {
                        ui.label(
                            "Some addresses depend on values that only scripts set, so other \
                             servers may be reached as well.",
                        );
                    }
                    ui.label("Only test servers you are allowed to.");
                    buttons(ui, |ui| {
                        if widgets::primary(ui, true, "Start").clicked() {
                            commands.push(Command::Load(LoadCommand::StartAgreed));
                        }
                    })
                }
                Dialog::DeleteLoad(id) => {
                    ui.heading("Delete this report?");
                    if let Some(session) = app.loads.session(*id) {
                        let time = load::when(&session.report);
                        ui.label(format!("{}, {time}", session.report.name));
                    }
                    buttons(ui, |ui| {
                        if widgets::primary(ui, true, "Delete").clicked() {
                            commands.push(Command::Load(LoadCommand::Delete(*id)));
                        }
                    })
                }
                Dialog::StopLoads => {
                    let running = app.loads.active();
                    ui.heading("Stop and quit?");
                    let tests = match running {
                        1 => "A load test is running.".into(),
                        _ => format!("{running} load tests are running."),
                    };
                    ui.label(format!(
                        "{tests} It ends with Restman. What it has measured so far is kept."
                    ));
                    buttons(ui, |ui| {
                        if widgets::primary(ui, true, "Stop and quit").clicked() {
                            commands.push(Command::Load(LoadCommand::StopAllAndQuit));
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

fn code(ui: &mut Ui, text: &mut String) -> Response {
    ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| {
            let edit = TextEdit::multiline(text)
                .code_editor()
                .margin(eframe::egui::vec2(10.0, 8.0))
                .desired_width(f32::INFINITY)
                .desired_rows(12);
            theme::named(ui.add(edit), "Code")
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
