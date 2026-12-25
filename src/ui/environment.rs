//! Choosing and editing environments.
use super::{
    fields::{self, Table},
    theme,
};
use crate::{
    app::{
        Command, GLOBALS, OpenEnvironment, RestmanApp, Subject, Tab, environment_name,
        keep_in_environment,
    },
    sender::changes,
};
use eframe::egui::{Color32, ComboBox, FontId, Id, RichText, ScrollArea, TextEdit, Ui, vec2};
use restman_engine::Variables;

pub(crate) fn picker(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    if let Some(id) = app.environment
        && ui
            .button("Edit")
            .on_hover_text("Edit this environment")
            .clicked()
    {
        commands.push(edit(id));
    }
    let current = app
        .environment
        .and_then(|id| app.environment(id))
        .map_or_else(|| "No environment".into(), environment_name);
    let combo = ComboBox::from_id_salt("environment")
        .selected_text(current)
        .width(170.0)
        .truncate()
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(app.environment.is_none(), "No environment")
                .clicked()
            {
                commands.push(Command::UseEnvironment(None));
            }
            for open in app.environments.iter().filter(|open| open.id != GLOBALS) {
                let selected = app.environment == Some(open.id);
                if ui
                    .selectable_label(selected, environment_name(open))
                    .clicked()
                {
                    commands.push(Command::UseEnvironment(Some(open.id)));
                }
            }
            ui.separator();
            if ui.selectable_label(false, "Open environment…").clicked() {
                commands.push(Command::ChooseEnvironment);
            }
            if ui.selectable_label(false, "New environment").clicked() {
                commands.push(Command::NewEnvironment);
            }
            if ui.selectable_label(false, "Edit globals").clicked() {
                commands.push(edit(GLOBALS));
            }
        });
    theme::named(combo.response, "Environment");
}

fn edit(id: u64) -> Command {
    Command::Show {
        subject: Subject::Environment(id),
        preview: false,
    }
}

pub(crate) fn editor(
    ui: &mut Ui,
    tab: &Tab,
    open: &mut OpenEnvironment,
    variables: &Variables,
) -> bool {
    let id = Id::unique(("environment", tab.id));
    let mut changed = false;
    if open.id == GLOBALS {
        ui.heading("Globals");
        ui.weak("Available to every request, whichever environment is in use.");
    } else {
        let mut name = environment_name(open);
        let edit = TextEdit::singleline(&mut name)
            .id(id.with("name"))
            .font(FontId::proportional(16.0))
            .background_color(Color32::TRANSPARENT)
            .margin(vec2(2.0, 4.0))
            .desired_width(f32::INFINITY);
        if theme::named(ui.add(edit), "Name").changed() {
            open.file.document.content.name = Some(name);
            changed = true;
        }
    }
    ui.add_space(10.0);
    let rows = &mut open.file.document.content.values;
    let session = &mut open.session;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let before = rows.clone();
        let table = Table::new(id.with("values"), variables);
        let edited = table.show(ui, rows, 64.0, |ui, _, value| {
            let mut secret = value.is_secret();
            let text = RichText::new("Secret").color(theme::MUTED);
            let toggled = ui.checkbox(&mut secret, text).changed();
            if toggled {
                value.kind = Some(if secret { "secret" } else { "default" }.into());
            }
            toggled
        });
        if edited {
            // What was just typed wins over what a script had set.
            let scope = |rows: &Vec<_>| {
                Variables::environment_scope(&restman_collection::Environment {
                    values: rows.clone(),
                    ..Default::default()
                })
            };
            for (key, _) in changes(&scope(&before), &scope(rows)) {
                session.remove(&key);
            }
        }
        let keep = fields::session_values(ui, session);
        changed |= edited || !keep.is_empty();
        keep_in_environment(rows, &keep);
    });
    changed
}
