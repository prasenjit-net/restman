//! Editors shared by requests, folders, collections and environments. Each
//! returns whether it changed anything.
use super::{
    Session, suggest, syntax,
    theme::{self, colors},
    widgets,
};
use crate::{
    app::{Command, SessionValues},
    format::Language,
    sender::Changes,
};
use eframe::egui::{
    self, Align2, Checkbox, ComboBox, FontId, Id, Layout, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, UiBuilder, pos2, vec2,
};
use restman_collection::{
    Auth, Description, EnvironmentValue, FormParam, KeyValue, Variable, display_value,
};
use restman_engine::Variables;

const FIELD_HEIGHT: f32 = 28.0;
const LABEL_WIDTH: f32 = 110.0;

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
        let has_description = T::default().description().is_some();
        let columns = Columns::new(ui, self.fixed, has_description, extra_width);
        columns.head(ui);
        let count = rows.len();
        let total = count + usize::from(!self.fixed);
        for index in 0..total {
            let size = vec2(ui.available_width(), theme::row_height() + 3.0);
            let (place, _) = ui.allocate_exact_size(size, Sense::hover());
            let builder = UiBuilder::new().id_salt((self.id, index)).max_rect(place);
            let mut child = ui.new_child(builder);
            let ui = &mut child;
            if index < count {
                let row = &mut rows[index];
                changed |= self.row(ui, place, &columns, index, row, false, &mut extra);
                if !self.fixed {
                    let button = Rect::from_center_size(
                        pos2(place.right() - Columns::REMOVE / 2.0, place.center().y),
                        vec2(24.0, 22.0),
                    );
                    // Shows up with the pointer, or when reached by keyboard.
                    let focused =
                        ui.memory(|memory| memory.has_focus(self.id.with((index, "remove"))));
                    let shown = focused || ui.rect_contains_pointer(place);
                    let mut child = child_at(ui, "remove", button);
                    if !shown {
                        child.set_opacity(0.0);
                    }
                    if widgets::close_button(&mut child, "Remove row").clicked() {
                        remove = Some(index);
                    }
                }
            } else {
                let mut row = T::default();
                let nothing = &mut |_: &mut Ui, _: usize, _: &mut T| false;
                if self.row(ui, place, &columns, index, &mut row, true, nothing) {
                    rows.push(row);
                    changed = true;
                }
            }
        }
        if let Some(index) = remove {
            rows.remove(index);
            changed = true;
        }
        changed
    }

    #[expect(clippy::too_many_arguments, reason = "all of them describe one row")]
    fn row<T: Entry>(
        &self,
        ui: &mut Ui,
        place: Rect,
        columns: &Columns,
        index: usize,
        row: &mut T,
        blank: bool,
        extra: &mut impl FnMut(&mut Ui, usize, &mut T) -> bool,
    ) -> bool {
        let mut changed = false;
        let mut enabled = row.enabled();
        let cell = |range: egui::Rangef| Rect::from_x_y_ranges(range, place.y_range());
        if !blank && !self.fixed {
            let center = pos2(place.left() + Columns::SWITCH / 2.0, place.center().y);
            let place = Rect::from_center_size(center, vec2(18.0, 18.0));
            if check(ui, place, &mut enabled) {
                row.set_enabled(enabled);
                changed = true;
            }
        }
        if !enabled {
            ui.multiply_opacity(0.55);
        }

        let mut key = row.key().to_owned();
        let key_cell = cell(columns.key);
        if self.fixed {
            let at = key_cell.left_center() + vec2(10.0, 0.0);
            let width = key_cell.width() - 20.0;
            let font = FontId::monospace(12.5);
            let align = Align2::LEFT_CENTER;
            widgets::line(ui, at, align, &key, font, colors().ink, width);
        } else if self.text(ui, (index, "key"), &mut key, key_cell, "Key", false) {
            row.set_key(key);
            changed = true;
        }
        let value_cell = cell(columns.value);
        match row.files() {
            Some(files) => {
                let (text, color) = if files.is_empty() {
                    ("No file chosen", colors().faint)
                } else {
                    (files.as_str(), colors().ink)
                };
                let at = value_cell.left_center() + vec2(10.0, 0.0);
                let width = value_cell.width() - 20.0;
                let font = FontId::monospace(12.5);
                widgets::line(ui, at, Align2::LEFT_CENTER, text, font, color, width);
                let id = self.id.with((index, "files"));
                ui.interact(value_cell, id, Sense::hover())
                    .on_hover_text(&files);
            }
            None => {
                let mut value = row.value();
                let secret = row.secret();
                if self.text(
                    ui,
                    (index, "value"),
                    &mut value,
                    value_cell,
                    "Value",
                    secret,
                ) {
                    row.set_value(value);
                    changed = true;
                }
            }
        }
        if let (Some(range), Some(description)) = (columns.description, row.description()) {
            let mut text = description
                .as_ref()
                .map(|description| description.text().to_owned())
                .unwrap_or_default();
            let id = (index, "description");
            if self.text(ui, id, &mut text, cell(range), "Description", false) {
                set_description(description, text);
                changed = true;
            }
        }
        if !blank && columns.extra.span() > 0.0 {
            let place = cell(columns.extra).shrink2(vec2(8.0, 0.0));
            changed |= extra(&mut child_at(ui, "extra", place), index, row);
        }
        columns.borders(ui, place);
        changed
    }

    fn text(
        &self,
        ui: &mut Ui,
        id: (usize, &str),
        text: &mut String,
        place: Rect,
        hint: &'static str,
        secret: bool,
    ) -> bool {
        let font = match hint {
            "Description" => theme::sans(13.0),
            _ => FontId::monospace(12.5),
        };
        let mut layouter = syntax::template_layouter(self.variables, font.clone());
        let id = self.id.with(id);
        let mut changed = !secret && suggest::before(ui, id, text, self.variables);
        let mut edit = TextEdit::singleline(text)
            .id(id)
            .font(font.clone())
            .frame(egui::Frame::new().inner_margin(vec2(10.0, 0.0)))
            .min_size(place.size())
            .align(Align2::LEFT_CENTER)
            .desired_width(place.width())
            .hint_text(
                RichText::new(hint)
                    .font(font)
                    .color(colors().faint.gamma_multiply(0.8)),
            );
        edit = if secret {
            edit.password(true)
        } else {
            edit.layouter(&mut layouter)
        };
        let mut child = child_at(ui, hint, place);
        let response = theme::named(child.add(edit), hint);
        if response.has_focus() {
            let ring = Stroke::new(1.5, colors().accent);
            ui.painter()
                .rect_stroke(place, 0.0, ring, StrokeKind::Inside);
        }
        if !secret {
            suggest::after(ui, id, &response, response.rect, text, self.variables);
        }
        changed |= response.changed();
        changed
    }
}

/// A child for one control at a place of its own.
fn child_at(ui: &mut Ui, name: &str, place: Rect) -> Ui {
    let layout = Layout::left_to_right(egui::Align::Center);
    let builder = UiBuilder::new()
        .id_salt(name)
        .max_rect(place)
        .layout(layout);
    ui.new_child(builder)
}

/// A checkbox filled with the accent color; returns whether it changed.
fn check(ui: &mut Ui, place: Rect, on: &mut bool) -> bool {
    let response = ui.interact(place, ui.scope_id().with("use"), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, "Use this row")
    });
    let changed = response.clicked();
    if changed {
        *on = !*on;
    }
    widgets::tick(ui, place.center(), *on, &response);
    response.on_hover_text("Use this row");
    changed
}

/// Where the columns of a [`Table`] are.
struct Columns {
    key: egui::Rangef,
    value: egui::Rangef,
    description: Option<egui::Rangef>,
    extra: egui::Rangef,
}

impl Columns {
    const SWITCH: f32 = 36.0;
    const REMOVE: f32 = 36.0;

    fn new(ui: &Ui, fixed: bool, description: bool, extra: f32) -> Self {
        let space = ui.available_rect_before_wrap();
        let (switch, remove) = if fixed {
            (0.0, 0.0)
        } else {
            (Self::SWITCH, Self::REMOVE)
        };
        let left = space.left() + switch;
        let right = (space.right() - remove - extra).max(left + 60.0);
        let width = right - left;
        // Without much room, what is sent matters more than notes about it.
        let description = description && width > 330.0;
        let (key, value) = if description {
            (left + width * 0.32, left + width * 0.70)
        } else {
            (left + width * 0.42, right)
        };
        Self {
            key: egui::Rangef::new(left, key),
            value: egui::Rangef::new(key, value),
            description: description.then_some(egui::Rangef::new(value, right)),
            extra: egui::Rangef::new(right, right + extra),
        }
    }

    fn head(&self, ui: &mut Ui) {
        let size = vec2(ui.available_width(), 30.0);
        let (place, _) = ui.allocate_exact_size(size, Sense::hover());
        let title = |range: egui::Rangef, text: &str| {
            let at = pos2(range.min + 10.0, place.center().y);
            let font = theme::bold(12.0);
            let align = Align2::LEFT_CENTER;
            widgets::line(ui, at, align, text, font, colors().faint, range.span());
        };
        title(self.key, "Key");
        title(self.value, "Value");
        if let Some(range) = self.description {
            title(range, "Description");
        }
        let line = Stroke::new(1.0, colors().line);
        ui.painter()
            .hline(place.x_range(), place.bottom() - 0.5, line);
    }

    fn borders(&self, ui: &Ui, place: Rect) {
        let line = Stroke::new(1.0, colors().line);
        ui.painter()
            .hline(place.x_range(), place.bottom() - 0.5, line);
        let mut edges = vec![self.key.min, self.value.min, self.extra.min, self.extra.max];
        edges.extend(self.description.map(|range| range.min));
        for x in edges {
            if x > place.left() && x < place.right() {
                ui.painter().vline(x, place.y_range(), line);
            }
        }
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
        let label = caption(ui, LABEL_WIDTH, RichText::new(label).color(colors().dim)).id;
        let font = FontId::monospace(syntax::CODE_SIZE);
        let mut layouter = syntax::template_layouter(variables, font.clone());
        // A reference to a variable gives nothing away.
        let hide = secret && !text.starts_with("{{");
        let mut changed_here = !hide && suggest::before(ui, id, text, variables);
        let mut edit = TextEdit::singleline(text)
            .id(id)
            .font(font)
            .margin(vec2(10.0, 5.0))
            .align(Align2::LEFT_CENTER)
            .desired_width(ui.available_width().min(460.0));
        edit = if hide {
            edit.password(true)
        } else {
            edit.layouter(&mut layouter)
        };
        let response = ui.add(edit).labelled_by(label);
        if !hide {
            suggest::after(ui, id, &response, response.rect, text, variables);
        }
        changed_here |= response.changed();
        changed = changed_here;
    });
    ui.add_space(8.0);
    changed
}

const SCHEMES: [(&str, &str); 7] = [
    ("noauth", "No auth"),
    ("basic", "Basic auth"),
    ("bearer", "Bearer token"),
    ("apikey", "API key"),
    ("oauth2", "OAuth 2.0"),
    ("digest", "Digest auth"),
    ("awsv4", "AWS signature"),
];

pub(crate) fn scheme_name(kind: &str) -> &str {
    SCHEMES
        .iter()
        .find(|(scheme, _)| *scheme == kind)
        .map_or(kind, |(_, name)| name)
}

pub(crate) struct AuthContext<'a> {
    /// What applies when nothing is set here; None if there is nothing to
    /// inherit from.
    pub(crate) inherited: Option<&'a str>,
    pub(crate) variables: &'a Variables,
    pub(crate) session: &'a Session<'a>,
}

pub(crate) fn auth(
    ui: &mut Ui,
    id: Id,
    auth: &mut Option<Auth>,
    context: &AuthContext,
    commands: &mut Vec<Command>,
) -> bool {
    let AuthContext {
        inherited,
        variables,
        session,
    } = *context;
    let mut changed = false;
    let nothing = if inherited.is_some() {
        "Inherit from parent"
    } else {
        "No auth"
    };
    let current = auth.as_ref().map(|auth| auth.kind.clone());
    ui.horizontal(|ui| {
        caption(ui, LABEL_WIDTH, RichText::new("Type").color(colors().dim));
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
            let options = [("Header", "header"), ("Query", "query")];
            changed |= choice(ui, auth, "Send in", "in", &options);
        }
        "digest" => {
            param(ui, "username", "Username", false);
            param(ui, "password", "Password", true);
            ui.weak("Sent only when the server asks for it.");
        }
        "awsv4" => {
            param(ui, "accessKey", "Access key", false);
            param(ui, "secretKey", "Secret key", true);
            param(ui, "sessionToken", "Session token", true);
            param(ui, "region", "Region", false);
            param(ui, "service", "Service", false);
            let query = auth.param("addAuthDataToQuery").map(display_value);
            let mut query = query.as_deref() == Some("true");
            if ui
                .add(Checkbox::new(&mut query, "Send in the query"))
                .changed()
            {
                auth.set_param("addAuthDataToQuery", query);
                changed = true;
            }
        }
        "oauth2" => {
            token(ui, auth, variables, session, commands);
            ui.add_space(8.0);
            changed |= oauth2(ui, id, auth, variables);
        }
        other => {
            ui.colored_label(
                colors().bad,
                format!("{other} is not supported yet. The settings are kept in the file."),
            );
        }
    }
    changed
}

/// Pick one of the values of a parameter; the first one is the default.
fn choice(ui: &mut Ui, auth: &mut Auth, label: &str, key: &str, options: &[(&str, &str)]) -> bool {
    let current = auth.param(key).map(display_value).unwrap_or_default();
    let known = options.iter().any(|(_, value)| *value == current);
    let mut picked = match known {
        true => current.as_str(),
        false => options[0].1,
    };
    let values: Vec<_> = options
        .iter()
        .map(|(name, value)| (*value, *name))
        .collect();
    let mut changed = false;
    ui.horizontal(|ui| {
        caption(ui, LABEL_WIDTH, RichText::new(label).color(colors().dim));
        changed = widgets::segmented(ui, &mut picked, &values);
    });
    ui.add_space(8.0);
    if changed {
        auth.set_param(key, picked);
    }
    changed
}

const GRANTS: [(&str, &str); 4] = [
    ("authorization_code", "Authorization code"),
    (
        "authorization_code_with_pkce",
        "Authorization code with PKCE",
    ),
    ("client_credentials", "Client credentials"),
    ("password_credentials", "Password"),
];

/// How to get a token, and how to send it.
fn oauth2(ui: &mut Ui, id: Id, auth: &mut Auth, variables: &Variables) -> bool {
    let mut changed = false;
    let grant = auth.param("grant_type").map(display_value);
    let grant = grant
        .filter(|grant| !grant.is_empty())
        .unwrap_or_else(|| GRANTS[0].0.into());
    ui.horizontal(|ui| {
        caption(
            ui,
            LABEL_WIDTH,
            RichText::new("Grant type").color(colors().dim),
        );
        let name = GRANTS.iter().find(|(kind, _)| *kind == grant);
        let combo = ComboBox::from_id_salt(id.with("grant"))
            .selected_text(name.map_or(grant.as_str(), |(_, name)| name))
            .width(240.0)
            .show_ui(ui, |ui| {
                for (kind, name) in GRANTS {
                    if ui.selectable_label(kind == grant, name).clicked() && kind != grant {
                        auth.set_param("grant_type", kind);
                        changed = true;
                    }
                }
            });
        theme::named(combo.response, "Grant type");
    });
    ui.add_space(4.0);
    let signs_in = grant.starts_with("authorization_code");
    let password = grant == "password_credentials";
    for (key, label, secret, shown) in [
        ("authUrl", "Sign-in URL", false, signs_in),
        ("accessTokenUrl", "Token URL", false, true),
        ("redirect_uri", "Callback URL", false, signs_in),
        ("clientId", "Client ID", false, true),
        ("clientSecret", "Client secret", true, true),
        ("username", "Username", false, password),
        ("password", "Password", true, password),
        ("scope", "Scope", false, true),
        ("accessToken", "Access token", true, true),
    ] {
        if !shown {
            continue;
        }
        let mut text = auth.param(key).map(display_value).unwrap_or_default();
        if labelled(ui, id.with(key), label, &mut text, variables, secret) {
            auth.set_param(key, text);
            changed = true;
        }
        let hint = match key {
            "redirect_uri" => {
                "An address on this computer, such as http://127.0.0.1:8765/callback. \
                 Leave empty for any free port."
            }
            "accessToken" => "Leave empty to use a token requested above.",
            _ => continue,
        };
        ui.horizontal(|ui| {
            ui.add_space(LABEL_WIDTH + 8.0);
            ui.weak(hint);
        });
        ui.add_space(4.0);
    }
    let options = [("Header", "header"), ("Body", "body")];
    changed |= choice(
        ui,
        auth,
        "Send client in",
        "client_authentication",
        &options,
    );
    let options = [("Header", "header"), ("Query", "queryParams")];
    changed |= choice(ui, auth, "Send token in", "addTokenTo", &options);
    changed
}

/// The token received for these settings, and getting one.
fn token(
    ui: &mut Ui,
    auth: &Auth,
    variables: &Variables,
    session: &Session,
    commands: &mut Vec<Command>,
) {
    let token = session.tokens.get(auth, variables);
    ui.horizontal(|ui| {
        if session.requesting_token {
            ui.add(egui::Spinner::new().size(14.0));
            ui.label("Getting a token. If a browser opened, sign in there.");
            if ui.button("Cancel").clicked() {
                commands.push(Command::CancelTokenRequest);
            }
            return;
        }
        if ui.button("Get new token").clicked() {
            commands.push(Command::RequestToken(Box::new(auth.clone())));
        }
        let Some(token) = &token else { return };
        if ui.button("Copy token").clicked() {
            ui.copy_text(token.access.clone());
        }
        if ui.button("Forget token").clicked() {
            commands.push(Command::ForgetToken(Box::new(auth.clone())));
        }
        if token.is_expired() {
            ui.weak("The token has expired.");
            return;
        }
        let left = token
            .expires
            .map(|expires| expires.saturating_duration_since(std::time::Instant::now()));
        match left.map(|left| left.as_secs() / 60) {
            None => ui.colored_label(colors().ok, "Token received"),
            Some(0) => ui.colored_label(colors().ok, "Token received; expires within a minute"),
            Some(minutes) => ui.colored_label(
                colors().ok,
                format!("Token received; expires in {minutes} min"),
            ),
        };
    });
    ui.add_space(4.0);
    ui.weak("Tokens are kept until you close the app, and never written to your files.");
    ui.add_space(8.0);
}

/// A code editor with line numbers, filling the rest of the pane.
pub(crate) fn code(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    language: Language,
    hint: &'static str,
    suggestions: Option<&Variables>,
) -> bool {
    let digits = (text.lines().count().max(1)).to_string().len().max(2);
    let gutter = 28.0 + 8.0 * digits as f32;
    let hint = RichText::new(hint).font(theme::mono(syntax::CODE_SIZE));
    ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut layouter = syntax::code_layouter(language);
            let edited = suggestions
                .is_some_and(|variables| suggest::before(ui, id.with("text"), text, variables));
            let output = TextEdit::multiline(text)
                .id(id.with("text"))
                .code_editor()
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: gutter as i8,
                    right: 16,
                    top: 8,
                    bottom: 8,
                }))
                .min_size(ui.available_size())
                .desired_width(f32::INFINITY)
                .hint_text(hint.color(colors().faint))
                .layouter(&mut layouter)
                .show(ui);
            let mut number = 1;
            let mut starts = true;
            for row in &output.galley.rows {
                if starts {
                    let at = output.galley_pos + vec2(0.0, row.rect().center().y);
                    if ui.clip_rect().y_range().expand(12.0).contains(at.y) {
                        ui.painter().text(
                            pos2(at.x - 12.0, at.y),
                            Align2::RIGHT_CENTER,
                            number,
                            theme::mono(syntax::CODE_SIZE),
                            colors().faint,
                        );
                    }
                    number += 1;
                }
                starts = row.ends_with_newline;
            }
            let response = output.response.response.clone();
            if let Some(variables) = suggestions {
                let caret = output.cursor_range.map(|range| {
                    let caret = output.galley.pos_from_cursor(range.primary);
                    caret.translate(output.galley_pos.to_vec2())
                });
                let anchor = caret.unwrap_or(response.rect);
                suggest::after(ui, id.with("text"), &response, anchor, text, variables);
            }
            theme::named(response, "Code").changed() || edited
        })
        .inner
}

/// List what scripts have changed. Returns the values the user wants in the
/// file.
pub(crate) fn session_values(ui: &mut Ui, session: &mut SessionValues) -> Changes {
    let mut keep = Changes::new();
    if session.is_empty() {
        return keep;
    }
    let mut done = None;
    padded(ui, |ui| {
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
                        ui.add(egui::Label::new(text.color(colors().dim)).truncate());
                    }
                    None => {
                        ui.weak("removed");
                    }
                }
            });
            ui.add_space(3.0);
        }
    });
    if let Some(key) = done {
        session.remove(&key);
    }
    keep
}

/// Room around what is not a table or an editor.
pub(crate) fn padded<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, content)
        .inner
}
