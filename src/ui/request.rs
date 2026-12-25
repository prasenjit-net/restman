//! Editors for a request, a folder and the collection.
use super::{
    Session,
    fields::{self, AuthContext, Table},
    syntax, theme,
};
use crate::{
    app::{Command, OpenCollection, Section, Subject, Tab, keep_in_collection},
    format::{Language, pretty_json},
    model::{ItemPath, inherited_auth, item_at_mut},
    sender::changes,
};
use eframe::egui::{
    self, Button, Color32, ComboBox, FontId, Id, Key, Layout, RichText, ScrollArea, TextEdit, Ui,
    vec2,
};
use restman_collection::{
    Body, Event, FileBody, FormParam, Item, RequestItem, RequestSpec, Url, display_value,
    script_source, set_script_source,
};
use restman_convert::import_curl;
use restman_engine::Variables;
use serde_json::{Value, json};

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// The request's name, method and address.
pub(crate) fn address(
    ui: &mut Ui,
    tab: &Tab,
    item: &mut RequestItem,
    variables: &Variables,
    commands: &mut Vec<Command>,
) -> bool {
    let id = Id::unique(("request", tab.id));
    let mut changed = false;
    let mut name = item.name.clone().unwrap_or_default();
    let row = vec2(ui.available_width(), 24.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(egui::Align::Center), |ui| {
        if ui
            .button("Code")
            .on_hover_text("The request as cURL, JavaScript or Python")
            .clicked()
        {
            commands.push(Command::ShowCode);
        }
        let edit = TextEdit::singleline(&mut name)
            .id(id.with("name"))
            .font(FontId::proportional(16.0))
            .background_color(Color32::TRANSPARENT)
            .margin(vec2(2.0, 4.0))
            .desired_width(f32::INFINITY)
            .hint_text("Untitled request");
        if theme::named(ui.add(edit), "Name").changed() {
            item.name = Some(name);
            changed = true;
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let height = 30.0;
        ui.spacing_mut().interact_size.y = height;
        let method = item.request.method().to_owned();
        let combo = ComboBox::from_id_salt(id.with("method"))
            .width(92.0)
            .selected_text(
                RichText::new(&method)
                    .monospace()
                    .color(theme::method_color(&method)),
            )
            .show_ui(ui, |ui| {
                for option in METHODS {
                    let text = RichText::new(option)
                        .monospace()
                        .color(theme::method_color(option));
                    if ui.selectable_label(method == option, text).clicked() && method != option {
                        item.request.full_mut().method = Some(option.into());
                        changed = true;
                    }
                }
            });
        theme::named(combo.response, "Method");
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            let sending = tab.pending.is_some();
            let (label, color) = if sending {
                ("Cancel", None)
            } else {
                ("Send", Some(theme::STATUS))
            };
            let mut button = Button::new(RichText::new(label).size(13.5).color(theme::BRIGHT));
            if let Some(color) = color {
                button = button.fill(color);
            }
            let clicked = ui.add_sized(vec2(84.0, height), button).clicked();
            let mut url = url_of(&item.request);
            let mut text = url.edit_text();
            let font = FontId::monospace(13.0);
            let mut layouter = syntax::template_layouter(variables, font.clone());
            let field = ui.add_sized(
                vec2(ui.available_width(), height),
                TextEdit::singleline(&mut text)
                    .id(id.with("url"))
                    .font(font)
                    .margin(vec2(8.0, 7.0))
                    .hint_text(
                        RichText::new("https://… or {{base}}/path, or paste a cURL command")
                            .color(theme::FAINT),
                    )
                    .layouter(&mut layouter),
            );
            let field = theme::named(field, "URL");
            if field.changed() {
                // The field drops line breaks; look at what was pasted.
                let pasted = ui.input(|input| {
                    input.events.iter().find_map(|event| match event {
                        egui::Event::Paste(text) => import_curl(text).ok(),
                        _ => None,
                    })
                });
                match pasted.filter(|_| url.edit_text().is_empty()) {
                    Some(imported) => {
                        item.request = imported.item.request;
                        item.extra.extend(imported.item.extra);
                    }
                    None => {
                        url.set_text(&text);
                        item.request.full_mut().url = Some(url);
                    }
                }
                changed = true;
            }
            let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if clicked && sending {
                commands.push(Command::Cancel);
            } else if clicked || entered {
                commands.push(Command::Send);
            }
        });
    });
    changed
}

/// The sections of a request, with the selected one's editor.
pub(crate) fn sections(
    ui: &mut Ui,
    tab: &mut Tab,
    item: &mut RequestItem,
    inherited: &str,
    variables: &Variables,
    session: &Session,
    commands: &mut Vec<Command>,
) -> bool {
    let id = Id::unique(("request", tab.id));
    let subject = tab.subject.clone();
    fields::sections(ui, &mut tab.section, &headings(item), theme::GOOD);
    ui.add_space(8.0);
    match tab.section {
        Section::Params | Section::Variables => scrolled(ui, |ui| params(ui, id, item, variables)),
        Section::Auth => scrolled(ui, |ui| {
            let mut auth = match &item.request {
                RequestSpec::Full(request) => request.auth.clone(),
                RequestSpec::Url(_) => None,
            };
            let context = AuthContext {
                inherited: Some(inherited),
                variables,
                session,
            };
            let changed = fields::auth(ui, id.with("auth"), &mut auth, &context, commands);
            if changed {
                item.request.full_mut().auth = auth;
            }
            changed
        }),
        Section::Headers => scrolled(ui, |ui| {
            let mut headers = match &item.request {
                RequestSpec::Full(request) => request.header.to_list(),
                RequestSpec::Url(_) => Vec::new(),
            };
            let table = Table::new(id.with("headers"), variables);
            let changed = table.show(ui, &mut headers, 0.0, |_, _, _| false);
            if changed {
                *item.request.full_mut().header.list_mut() = headers;
            }
            changed
        }),
        Section::Body => {
            let method = item.request.method().to_owned();
            match &mut item.request {
                RequestSpec::Full(request) => body(
                    ui,
                    id,
                    &method,
                    &mut request.body,
                    &subject,
                    variables,
                    commands,
                ),
                RequestSpec::Url(_) => {
                    let mut new = None;
                    let changed = body(ui, id, &method, &mut new, &subject, variables, commands);
                    if changed {
                        item.request.full_mut().body = new;
                    }
                    changed
                }
            }
        }
        Section::PreRequest => script(ui, id, &mut item.event, "prerequest"),
        Section::Tests => script(ui, id, &mut item.event, "test"),
    }
}

/// A folder's or (for the empty path) the collection's own settings.
pub(crate) fn container(
    ui: &mut Ui,
    tab: &mut Tab,
    path: &ItemPath,
    open: &mut OpenCollection,
    variables: &Variables,
    shared: &Session,
    commands: &mut Vec<Command>,
) -> bool {
    let id = Id::unique(("container", tab.id));
    let inherited = (!path.is_empty()).then(|| inherited_text(open, path));
    let content = &mut open.file.document.content;
    let (name, auth, events) = match item_at_mut(&mut content.item, path) {
        Some(Item::Folder(folder)) => (&mut folder.name, &mut folder.auth, &mut folder.event),
        _ if path.is_empty() => (
            &mut content.info.name,
            &mut content.auth,
            &mut content.event,
        ),
        _ => return false,
    };
    let mut changed = false;
    let mut text = name.clone().unwrap_or_default();
    let edit = TextEdit::singleline(&mut text)
        .id(id.with("name"))
        .font(FontId::proportional(16.0))
        .background_color(Color32::TRANSPARENT)
        .margin(vec2(2.0, 4.0))
        .desired_width(f32::INFINITY);
    if theme::named(ui.add(edit), "Name").changed() {
        *name = Some(text);
        changed = true;
    }
    ui.add_space(6.0);
    let mut headings = vec![
        (Section::Auth, "Auth", dot(auth.is_some())),
        (
            Section::PreRequest,
            "Pre-request",
            dot(has_script(events, "prerequest")),
        ),
        (Section::Tests, "Tests", dot(has_script(events, "test"))),
    ];
    if path.is_empty() {
        let count = count(
            content
                .variable
                .iter()
                .filter(|variable| !variable.disabled),
        );
        headings.insert(0, (Section::Variables, "Variables", count));
    }
    fields::sections(ui, &mut tab.section, &headings, theme::GOOD);
    ui.add_space(8.0);
    changed |= match tab.section {
        Section::PreRequest => script(ui, id, events, "prerequest"),
        Section::Tests => script(ui, id, events, "test"),
        Section::Variables if path.is_empty() => {
            let (rows, session) = (&mut content.variable, &mut open.session);
            scrolled(ui, |ui| {
                let before = Variables::collection_scope(rows);
                let table = Table::new(id.with("variables"), variables);
                let mut changed = table.show(ui, rows, 0.0, |_, _, _| false);
                if changed {
                    // What was just typed wins over what a script had set.
                    for (key, _) in changes(&before, &Variables::collection_scope(rows)) {
                        session.remove(&key);
                    }
                }
                let keep = fields::session_values(ui, session);
                changed |= !keep.is_empty();
                keep_in_collection(rows, &keep);
                changed
            })
        }
        _ => scrolled(ui, |ui| {
            let context = AuthContext {
                inherited: inherited.as_deref(),
                variables,
                session: shared,
            };
            fields::auth(ui, id.with("auth"), auth, &context, commands)
        }),
    };
    changed
}

fn scrolled(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> bool) -> bool {
    ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, content)
        .inner
}

pub(crate) fn inherited_text(open: &OpenCollection, path: &[usize]) -> String {
    match inherited_auth(open.content(), path) {
        Some((name, auth)) => {
            format!(
                "Uses {} from \u{201c}{name}\u{201d}.",
                fields::scheme_name(&auth.kind)
            )
        }
        None => "No parent folder sets any, so nothing is sent.".into(),
    }
}

fn dot(show: bool) -> String {
    if show { "•".into() } else { String::new() }
}

fn count<T>(items: impl Iterator<Item = T>) -> String {
    match items.count() {
        0 => String::new(),
        count => count.to_string(),
    }
}

fn has_script(events: &[Event], listen: &str) -> bool {
    !script_source(events, listen).trim().is_empty()
}

fn headings(item: &RequestItem) -> Vec<(Section, &'static str, String)> {
    let (headers, auth, body) = match &item.request {
        RequestSpec::Full(request) => (
            count(request.header.to_list().iter().filter(|row| !row.disabled)),
            request.auth.is_some(),
            request
                .body
                .as_ref()
                .is_some_and(|body| body.mode.is_some() && !body.disabled),
        ),
        RequestSpec::Url(_) => (String::new(), false, false),
    };
    let params = match url_of(&item.request) {
        Url::Parts(parts) => count(parts.query.iter().filter(|row| !row.disabled)),
        Url::Raw(_) => String::new(),
    };
    vec![
        (Section::Params, "Params", params),
        (Section::Auth, "Auth", dot(auth)),
        (Section::Headers, "Headers", headers),
        (Section::Body, "Body", dot(body)),
        (
            Section::PreRequest,
            "Pre-request",
            dot(has_script(&item.event, "prerequest")),
        ),
        (
            Section::Tests,
            "Tests",
            dot(has_script(&item.event, "test")),
        ),
    ]
}

fn url_of(request: &RequestSpec) -> Url {
    match request {
        RequestSpec::Url(url) => Url::Raw(url.clone()),
        RequestSpec::Full(request) => request.url.clone().unwrap_or_default(),
    }
}

fn params(ui: &mut Ui, id: Id, item: &mut RequestItem, variables: &Variables) -> bool {
    // Edits a copy, so that merely looking at a request does not rewrite it.
    let mut url = url_of(&item.request);
    let parts = url.parts_mut();
    ui.weak("Query parameters");
    ui.add_space(4.0);
    let table = Table::new(id.with("query"), variables);
    let mut changed = table.show(ui, &mut parts.query, 0.0, |_, _, _| false);
    if !parts.variable.is_empty() {
        ui.add_space(10.0);
        ui.weak("Path variables");
        ui.add_space(4.0);
        let table = Table::new(id.with("path"), variables).fixed();
        changed |= table.show(ui, &mut parts.variable, 0.0, |_, _, _| false);
    }
    if changed {
        parts.update_raw();
        item.request.full_mut().url = Some(url);
    }
    changed
}

fn script(ui: &mut Ui, id: Id, events: &mut Vec<Event>, listen: &str) -> bool {
    let mut source = script_source(events, listen);
    let hint = if listen == "test" {
        "pm.test(\"Status is 200\", () => pm.response.to.have.status(200));"
    } else {
        "pm.variables.set(\"time\", Date.now());"
    };
    let changed = fields::code(ui, id.with(listen), &mut source, Language::JavaScript, hint);
    if changed {
        set_script_source(events, listen, &source);
    }
    changed
}

const MODES: [(&str, &str); 6] = [
    ("", "None"),
    ("raw", "Raw"),
    ("urlencoded", "Form"),
    ("formdata", "Multipart"),
    ("file", "File"),
    ("graphql", "GraphQL"),
];

const LANGUAGES: [(&str, &str); 5] = [
    ("text", "Text"),
    ("json", "JSON"),
    ("xml", "XML"),
    ("html", "HTML"),
    ("javascript", "JavaScript"),
];

fn body(
    ui: &mut Ui,
    id: Id,
    method: &str,
    body: &mut Option<Body>,
    subject: &Subject,
    variables: &Variables,
    commands: &mut Vec<Command>,
) -> bool {
    let mut changed = false;
    let mode = body
        .as_ref()
        .filter(|body| !body.disabled)
        .and_then(|body| body.mode.clone())
        .unwrap_or_default();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (value, name) in MODES {
            if ui.radio(mode == value, name).clicked() && mode != value {
                let body = body.get_or_insert_with(Body::default);
                body.mode = (!value.is_empty()).then(|| value.into());
                body.disabled = false;
                changed = true;
            }
        }
        let Some(body) = body.as_mut().filter(|_| mode == "raw") else {
            return;
        };
        let language = body.raw_language().unwrap_or("text").to_owned();
        let name = LANGUAGES
            .iter()
            .find(|(value, _)| *value == language)
            .map_or(language.as_str(), |(_, name)| name);
        let combo = ComboBox::from_id_salt(id.with("language"))
            .selected_text(name)
            .width(90.0)
            .show_ui(ui, |ui| {
                for (value, name) in LANGUAGES {
                    if ui.selectable_label(language == value, name).clicked() && language != value {
                        body.set_raw_language(value);
                        changed = true;
                    }
                }
            });
        theme::named(combo.response, "Language");
        if language == "json"
            && ui
                .button("Format")
                .on_hover_text("Indent the JSON")
                .clicked()
            && let Some(pretty) = body.raw.as_deref().and_then(pretty_json)
        {
            body.raw = Some(pretty);
            changed = true;
        }
    });
    ui.add_space(8.0);
    if !mode.is_empty() && matches!(method, "GET" | "HEAD") {
        ui.weak(format!(
            "{method} requests are sent without their body, as in Postman."
        ));
        ui.add_space(6.0);
    }
    let Some(body) = body.as_mut() else {
        ui.weak("This request has no body.");
        return changed;
    };
    changed |= match mode.as_str() {
        "raw" => {
            let language = match body.raw_language() {
                Some("json") => Language::Json,
                Some("javascript") => Language::JavaScript,
                _ => Language::Plain,
            };
            let mut text = body.raw.clone().unwrap_or_default();
            let changed = fields::code(ui, id.with("raw"), &mut text, language, "");
            if changed {
                body.raw = Some(text);
            }
            changed
        }
        "urlencoded" => scrolled(ui, |ui| {
            let table = Table::new(id.with("urlencoded"), variables);
            table.show(ui, &mut body.urlencoded, 0.0, |_, _, _| false)
        }),
        "formdata" => scrolled(ui, |ui| {
            let table = Table::new(id.with("formdata"), variables);
            table.show(ui, &mut body.formdata, 140.0, |ui, index, field| {
                form_field(ui, index, field, subject, commands)
            })
        }),
        "file" => {
            let chosen = match &body.file {
                Some(FileBody::Path(path)) => Some(path.as_str()),
                Some(FileBody::Detailed { src, .. }) => src.as_deref(),
                None => None,
            };
            ui.horizontal(|ui| {
                if ui.button("Choose file…").clicked() {
                    let subject = subject.clone();
                    let field = None;
                    commands.push(Command::ChooseBodyFile { subject, field });
                }
                ui.monospace(chosen.unwrap_or("No file chosen"));
            });
            false
        }
        "graphql" => {
            let mut content = body.graphql.clone().unwrap_or_default();
            let changed = graphql(ui, id, &mut content);
            if changed {
                body.graphql = Some(content);
            }
            changed
        }
        "" => {
            ui.weak("This request has no body.");
            false
        }
        other => {
            ui.colored_label(
                theme::ERROR,
                format!("Unknown body type \u{201c}{other}\u{201d}."),
            );
            false
        }
    };
    changed
}

/// Switch a multipart field between text and file, and choose the file.
fn form_field(
    ui: &mut Ui,
    index: usize,
    field: &mut FormParam,
    subject: &Subject,
    commands: &mut Vec<Command>,
) -> bool {
    let mut changed = false;
    let is_file = field.is_file();
    let combo = ComboBox::from_id_salt("kind")
        .selected_text(if is_file { "File" } else { "Text" })
        .width(58.0)
        .show_ui(ui, |ui| {
            for (kind, name, selected) in [("text", "Text", !is_file), ("file", "File", is_file)] {
                if ui.selectable_label(selected, name).clicked() && !selected {
                    field.kind = Some(kind.into());
                    changed = true;
                }
            }
        });
    theme::named(combo.response, "Kind");
    if is_file && ui.button("Choose…").clicked() {
        let field = Some(index);
        let subject = subject.clone();
        commands.push(Command::ChooseBodyFile { subject, field });
    }
    changed
}

fn graphql(ui: &mut Ui, id: Id, content: &mut Value) -> bool {
    if !content.is_object() {
        *content = json!({});
    }
    let mut changed = false;
    let half = vec2((ui.available_width() - 8.0) / 2.0, ui.available_height());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (key, language, hint) in [
            ("query", Language::Plain, "query { … }"),
            ("variables", Language::Json, "{ \"name\": \"value\" }"),
        ] {
            ui.allocate_ui(half, |ui| {
                ui.set_min_size(half);
                let mut text = display_value(&content[key]);
                if fields::code(ui, id.with(key), &mut text, language, hint) {
                    content[key] = text.into();
                    changed = true;
                }
            });
        }
    });
    changed
}
