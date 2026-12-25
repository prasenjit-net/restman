//! Editors shared by requests, folders, collections and environments. Each
//! returns whether it changed anything.
use super::{syntax, theme};
use crate::{app::SessionValues, format::Language, sender::Changes};
use eframe::egui::{
    self, Checkbox, Color32, ComboBox, FontId, Id, Layout, RichText, ScrollArea, TextEdit, Ui, vec2,
};
use restman_collection::{
    Auth, Description, EnvironmentValue, FormParam, KeyValue, Variable, display_value,
};
use restman_engine::Variables;

const FIELD_HEIGHT: f32 = 24.0;

/// A row of a table: a name, a value and a switch.
pub(crate) trait Entry: Default {
    fn enabled(&self) -> bool;
    fn set_enabled(&mut self, enabled: bool);
    fn key(&self) -> &str;
    fn set_key(&mut self, key: String);
    fn value(&self) -> String;
    fn set_value(&mut self, value: String);
    /// Where the description is kept; None if the format has no place for it.
    fn description(&mut self) -> Option<&mut Option<Description>> {
        None
    }
    fn secret(&self) -> bool {
        false
    }
    /// The chosen files, for a row that sends files.
    fn files(&self) -> Option<String> {
        None
    }
}

macro_rules! entry {
    ($type:ty, $name:ident) => {
        impl Entry for $type {
            fn enabled(&self) -> bool {
                !self.disabled
            }
            fn set_enabled(&mut self, enabled: bool) {
                self.disabled = !enabled;
            }
            fn key(&self) -> &str {
                self.$name()
            }
            fn set_key(&mut self, key: String) {
                self.key = Some(key);
            }
            fn value(&self) -> String {
                self.value_text()
            }
            fn set_value(&mut self, value: String) {
                self.value = Some(value.into());
            }
            fn description(&mut self) -> Option<&mut Option<Description>> {
                Some(&mut self.description)
            }
        }
    };
}
entry!(KeyValue, key);
entry!(Variable, name);

impl Entry for FormParam {
    fn enabled(&self) -> bool {
        !self.disabled
    }
    fn set_enabled(&mut self, enabled: bool) {
        self.disabled = !enabled;
    }
    fn key(&self) -> &str {
        self.key.as_deref().unwrap_or_default()
    }
    fn set_key(&mut self, key: String) {
        self.key = Some(key);
        self.kind.get_or_insert_with(|| "text".into());
    }
    fn value(&self) -> String {
        self.value_text()
    }
    fn set_value(&mut self, value: String) {
        self.value = Some(value.into());
        self.kind.get_or_insert_with(|| "text".into());
    }
    fn description(&mut self) -> Option<&mut Option<Description>> {
        Some(&mut self.description)
    }
    fn files(&self) -> Option<String> {
        use restman_collection::FileSource;
        self.is_file().then(|| match &self.src {
            None => String::new(),
            Some(FileSource::One(path)) => path.clone(),
            Some(FileSource::Many(paths)) => paths.join(", "),
        })
    }
}

impl Entry for EnvironmentValue {
    fn enabled(&self) -> bool {
        self.is_enabled()
    }
    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = Some(enabled);
    }
    fn key(&self) -> &str {
        &self.key
    }
    fn set_key(&mut self, key: String) {
        self.key = key;
        self.enabled.get_or_insert(true);
    }
    fn value(&self) -> String {
        self.value_text()
    }
    fn set_value(&mut self, value: String) {
        self.value = Some(value.into());
        self.enabled.get_or_insert(true);
    }
    fn secret(&self) -> bool {
        self.is_secret()
    }
}

pub(crate) struct Table<'a> {
    /// Distinguishes tables, across tabs as well.
    pub(crate) id: Id,
    pub(crate) variables: &'a Variables,
    /// Names follow from elsewhere, so rows cannot be added or removed.
    pub(crate) fixed: bool,
}

impl<'a> Table<'a> {
    pub(crate) fn new(id: Id, variables: &'a Variables) -> Self {
        Self {
            id,
            variables,
            fixed: false,
        }
    }

    pub(crate) fn fixed(self) -> Self {
        Self {
            fixed: true,
            ..self
        }
    }

    /// Show the rows and an empty one to add more. `extra` may put controls at
    /// the end of each row and reports whether they changed it.
    pub(crate) fn show<T: Entry>(
        &self,
        ui: &mut Ui,
        rows: &mut Vec<T>,
        extra_width: f32,
        mut extra: impl FnMut(&mut Ui, usize, &mut T) -> bool,
    ) -> bool {
        let mut changed = false;
        let mut remove = None;
        let count = rows.len();
        let total = count + usize::from(!self.fixed);
        for index in 0..total {
            ui.push_id((self.id, index), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if index < count {
                        let row = &mut rows[index];
                        changed |= self.row(ui, index, row, extra_width, false, &mut extra);
                        if !self.fixed && theme::close_button(ui, "Remove row").clicked() {
                            remove = Some(index);
                        }
                    } else {
                        let mut row = T::default();
                        if self.row(ui, index, &mut row, extra_width, true, &mut |_, _, _| false) {
                            rows.push(row);
                            changed = true;
                        }
                    }
                });
            });
            ui.add_space(3.0);
        }
        if let Some(index) = remove {
            rows.remove(index);
            changed = true;
        }
        changed
    }

    fn row<T: Entry>(
        &self,
        ui: &mut Ui,
        index: usize,
        row: &mut T,
        extra_width: f32,
        blank: bool,
        extra: &mut impl FnMut(&mut Ui, usize, &mut T) -> bool,
    ) -> bool {
        let mut changed = false;
        let mut enabled = row.enabled();
        if blank {
            ui.add_space(26.0);
        } else if !self.fixed {
            let toggle = ui.add_sized(
                vec2(20.0, FIELD_HEIGHT),
                Checkbox::without_text(&mut enabled),
            );
            if theme::named(toggle, "Use this row")
                .on_hover_text("Use this row")
                .changed()
            {
                row.set_enabled(enabled);
                changed = true;
            }
        }
        let has_description = row.description().is_some();
        let gaps = 4.0 * 4.0;
        let remove_width = if self.fixed { 0.0 } else { 24.0 };
        let space = (ui.available_width() - remove_width - extra_width - gaps).max(120.0);
        let key_width = space * 0.3;
        let description_width = if has_description { space * 0.25 } else { 0.0 };
        let value_width = space - key_width - description_width;
        if !enabled {
            ui.multiply_opacity(0.5);
        }

        let mut key = row.key().to_owned();
        if self.fixed {
            caption(ui, key_width, RichText::new(key).monospace());
        } else if self.text(ui, (index, "key"), &mut key, key_width, "Name", false) {
            row.set_key(key);
            changed = true;
        }
        match row.files() {
            Some(files) => {
                let text = if files.is_empty() {
                    RichText::new("No file chosen").color(theme::MUTED)
                } else {
                    RichText::new(files.as_str())
                };
                ui.allocate_ui(vec2(value_width, FIELD_HEIGHT), |ui| {
                    ui.set_width(value_width);
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(files);
                });
            }
            None => {
                let mut value = row.value();
                let secret = row.secret();
                if self.text(
                    ui,
                    (index, "value"),
                    &mut value,
                    value_width,
                    "Value",
                    secret,
                ) {
                    row.set_value(value);
                    changed = true;
                }
            }
        }
        if let Some(description) = row.description() {
            let mut text = description
                .as_ref()
                .map(|description| description.text().to_owned())
                .unwrap_or_default();
            let id = (index, "description");
            if self.text(ui, id, &mut text, description_width, "Description", false) {
                set_description(description, text);
                changed = true;
            }
        }
        if extra_width > 0.0 {
            ui.allocate_ui_with_layout(
                vec2(extra_width, FIELD_HEIGHT),
                Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(extra_width);
                    changed |= extra(ui, index, row);
                },
            );
        }
        changed
    }

    fn text(
        &self,
        ui: &mut Ui,
        id: (usize, &str),
        text: &mut String,
        width: f32,
        hint: &'static str,
        secret: bool,
    ) -> bool {
        let font = FontId::monospace(syntax::CODE_SIZE);
        let mut layouter = syntax::template_layouter(self.variables, font.clone());
        let mut edit = TextEdit::singleline(text)
            .id(self.id.with(id))
            .font(font)
            .margin(vec2(6.0, 4.0))
            .desired_width(width)
            .hint_text(RichText::new(hint).color(theme::FAINT));
        edit = if secret {
            edit.password(true)
        } else {
            edit.layouter(&mut layouter)
        };
        let response = ui.add_sized(vec2(width, FIELD_HEIGHT), edit);
        theme::named(response, hint).changed()
    }
}

fn set_description(description: &mut Option<Description>, text: String) {
    match description {
        Some(Description::Detailed { content, .. }) => *content = Some(text),
        _ if text.is_empty() => *description = None,
        _ => *description = Some(Description::Text(text)),
    }
}

/// Text in a column of its own.
fn caption(ui: &mut Ui, width: f32, text: RichText) -> egui::Response {
    ui.allocate_ui_with_layout(
        vec2(width, FIELD_HEIGHT),
        Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(egui::Label::new(text).truncate())
        },
    )
    .inner
}

/// A labelled single-line field.
pub(crate) fn labelled(
    ui: &mut Ui,
    id: Id,
    label: &str,
    text: &mut String,
    variables: &Variables,
    secret: bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let label = caption(ui, 110.0, RichText::new(label).color(theme::MUTED)).id;
        let font = FontId::monospace(syntax::CODE_SIZE);
        let mut layouter = syntax::template_layouter(variables, font.clone());
        // A reference to a variable gives nothing away.
        let hide = secret && !text.starts_with("{{");
        let mut edit = TextEdit::singleline(text)
            .id(id)
            .font(font)
            .margin(vec2(6.0, 4.0))
            .desired_width(ui.available_width().min(520.0));
        edit = if hide {
            edit.password(true)
        } else {
            edit.layouter(&mut layouter)
        };
        changed = ui.add(edit).labelled_by(label).changed();
    });
    ui.add_space(4.0);
    changed
}

/// Underlined headings to switch between sections. A heading's second part is
/// a short remark, such as a count.
pub(crate) fn sections<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    sections: &[(T, &str, String)],
    remark_color: Color32,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        for (section, name, remark) in sections {
            let selected = current == section;
            let color = if selected {
                theme::BRIGHT
            } else {
                theme::MUTED
            };
            let mut job = egui::text::LayoutJob::default();
            let format = |color| egui::TextFormat::simple(FontId::proportional(12.5), color);
            job.append(name, 0.0, format(color));
            if !remark.is_empty() {
                job.append(remark, 5.0, format(remark_color));
            }
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let (rect, response) =
                ui.allocate_exact_size(vec2(galley.size().x, 26.0), egui::Sense::click());
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, *name));
            let top = rect.center().y - galley.size().y / 2.0;
            ui.painter()
                .galley(egui::pos2(rect.left(), top), galley, color);
            if selected || response.hovered() || response.has_focus() {
                let color = if selected {
                    theme::STATUS
                } else {
                    theme::FAINT
                };
                let line = egui::Stroke::new(2.0, color);
                ui.painter()
                    .hline(rect.x_range(), rect.bottom() - 1.0, line);
            }
            if response.clicked() {
                *current = *section;
            }
        }
    });
}

const SCHEMES: [(&str, &str); 4] = [
    ("noauth", "No auth"),
    ("basic", "Basic auth"),
    ("bearer", "Bearer token"),
    ("apikey", "API key"),
];

pub(crate) fn scheme_name(kind: &str) -> &str {
    SCHEMES
        .iter()
        .find(|(scheme, _)| *scheme == kind)
        .map_or(kind, |(_, name)| name)
}

/// `inherited` says what applies when nothing is set here; None if there is
/// nothing to inherit from.
pub(crate) fn auth(
    ui: &mut Ui,
    id: Id,
    auth: &mut Option<Auth>,
    inherited: Option<&str>,
    variables: &Variables,
) -> bool {
    let mut changed = false;
    let nothing = if inherited.is_some() {
        "Inherit from parent"
    } else {
        "No auth"
    };
    let current = auth.as_ref().map(|auth| auth.kind.clone());
    ui.horizontal(|ui| {
        caption(ui, 110.0, RichText::new("Type").color(theme::MUTED));
        let selected = current.as_deref().map_or(nothing, scheme_name).to_owned();
        let combo = ComboBox::from_id_salt(id.with("type"))
            .selected_text(selected)
            .width(200.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(auth.is_none(), nothing).clicked() && auth.is_some() {
                    *auth = None;
                    changed = true;
                }
                // Without a parent, an explicit "none" would say it twice.
                for (kind, name) in SCHEMES.iter().skip(usize::from(inherited.is_none())) {
                    let selected = current.as_deref() == Some(kind);
                    if ui.selectable_label(selected, *name).clicked() && !selected {
                        match auth {
                            Some(auth) => auth.kind = (*kind).into(),
                            None => *auth = Some(Auth::new(*kind)),
                        }
                        changed = true;
                    }
                }
            });
        theme::named(combo.response, "Auth type");
    });
    ui.add_space(6.0);
    let Some(auth) = auth else {
        if let Some(inherited) = inherited {
            ui.weak(inherited);
        }
        return changed;
    };
    let mut param = |ui: &mut Ui, key: &str, label: &str, secret: bool| {
        let mut text = auth.param(key).map(display_value).unwrap_or_default();
        if labelled(ui, id.with(key), label, &mut text, variables, secret) {
            auth.set_param(key, text);
            changed = true;
        }
    };
    match current.as_deref().unwrap_or_default() {
        "noauth" | "" => {
            ui.weak("Nothing is sent, whatever the parent folders say.");
        }
        "basic" => {
            param(ui, "username", "Username", false);
            param(ui, "password", "Password", true);
        }
        "bearer" => param(ui, "token", "Token", true),
        "apikey" => {
            param(ui, "key", "Name", false);
            param(ui, "value", "Value", true);
            let query = auth.param("in").is_some_and(|place| place == "query");
            ui.horizontal(|ui| {
                caption(ui, 110.0, RichText::new("Send in").color(theme::MUTED));
                for (name, value, selected) in
                    [("Header", "header", !query), ("Query", "query", query)]
                {
                    if ui.radio(selected, name).clicked() && !selected {
                        auth.set_param("in", value);
                        changed = true;
                    }
                }
            });
        }
        other => {
            ui.colored_label(
                theme::ERROR,
                format!("{other} is not supported yet. The settings are kept in the file."),
            );
        }
    }
    changed
}

/// A code editor filling the rest of the pane.
pub(crate) fn code(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    language: Language,
    hint: &'static str,
) -> bool {
    let mut changed = false;
    theme::surface(theme::INPUT_DARK).show(ui, |ui| {
        ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut layouter = syntax::code_layouter(language);
                let editor = ui.add_sized(
                    ui.available_size(),
                    TextEdit::multiline(text)
                        .id(id.with("text"))
                        .code_editor()
                        .background_color(Color32::TRANSPARENT)
                        .margin(vec2(8.0, 6.0))
                        .desired_width(f32::INFINITY)
                        .hint_text(RichText::new(hint).color(theme::FAINT))
                        .layouter(&mut layouter),
                );
                changed = theme::named(editor, "Code").changed();
            });
    });
    changed
}

/// List what scripts have changed. Returns the values the user wants in the
/// file.
pub(crate) fn session_values(ui: &mut Ui, session: &mut SessionValues) -> Changes {
    let mut keep = Changes::new();
    if session.is_empty() {
        return keep;
    }
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.label("Set by scripts");
        ui.weak("Used until you close the app; not saved in the file.");
        if ui
            .button("Keep all")
            .on_hover_text("Put these in the file")
            .clicked()
        {
            keep.extend(std::mem::take(session));
        }
        if ui.button("Discard all").clicked() {
            session.clear();
        }
    });
    ui.add_space(6.0);
    let mut done = None;
    for (key, value) in session.iter() {
        ui.horizontal(|ui| {
            if ui.small_button("Keep").clicked() {
                keep.push((key.clone(), value.clone()));
                done = Some(key.clone());
            }
            if ui.small_button("Discard").clicked() {
                done = Some(key.clone());
            }
            ui.monospace(key);
            match value {
                Some(value) => {
                    let text = RichText::new(display_value(value)).monospace();
                    ui.add(egui::Label::new(text.color(theme::MUTED)).truncate());
                }
                None => {
                    ui.weak("removed");
                }
            }
        });
        ui.add_space(3.0);
    }
    if let Some(key) = done {
        session.remove(&key);
    }
    keep
}
