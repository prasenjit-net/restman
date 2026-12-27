//! Editors for a request, a folder and the collection.
use super::{
    Page, editor,
    fields::{self, AuthContext, Table, padded},
    icons::{self, Icon},
    suggest::{self, Source},
    syntax,
    theme::{self, colors},
    widgets,
};
use crate::{
    app::{Command, LoadCommand, OpenCollection, Section, Subject, Tab, keep_in_collection},
    code::script::Surroundings,
    format::Language,
    model::{Place, inherited_auth, item_at_mut},
    sender::{Exchange, changes},
};
use eframe::egui::{
    self, Align2, ComboBox, Id, Key, Popup, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, Ui, WidgetInfo, pos2, vec2,
};
use restman_collection::{
    Body, Event, FileBody, FormParam, Item, RequestItem, RequestSpec, Url, display_value,
    script_source, set_script_source,
};
use restman_convert::import_curl;
use restman_engine::Variables;
use serde_json::{Value, json};

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Where something is, with its name, which can be edited.
pub(crate) fn crumbs(
    ui: &mut Ui,
    id: Id,
    within: &[String],
    name: &mut String,
    buttons: impl FnOnce(&mut Ui),
) -> bool {
    ui.add_space(6.0);
    widgets::row(ui, 26.0, |ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 5.0;
        // The name comes first where there is not enough room for all.
        let share = (ui.available_width() - 260.0).max(0.0) / within.len().max(1) as f32;
        for name in within {
            let font = theme::sans(12.0);
            let width = widgets::text_width(ui, name, font.clone()) + 1.0;
            let size = vec2(width.min(share.max(24.0)), 20.0);
            let (place, _) = ui.allocate_exact_size(size, Sense::hover());
            let at = place.left_center();
            widgets::line(
                ui,
                at,
                Align2::LEFT_CENTER,
                name,
                font,
                colors().faint,
                size.x,
            );
            let (place, _) = ui.allocate_exact_size(vec2(11.0, 20.0), Sense::hover());
            let color = colors().faint;
            icons::paint(ui.painter(), place.center(), 11.0, Icon::Chevron, color);
        }
        widgets::rest(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(12.0);
            buttons(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let font = theme::bold(12.5);
                let width = widgets::text_width(ui, name, font.clone()) + 14.0;
                let edit = TextEdit::singleline(name)
                    .id(id.with("name"))
                    .font(font)
                    .background_color(egui::Color32::TRANSPARENT)
                    .margin(vec2(4.0, 2.0))
                    .min_size(vec2(0.0, 22.0))
                    .align(Align2::LEFT_CENTER)
                    .desired_width(width.clamp(60.0, ui.available_width().max(60.0)))
                    .hint_text("Untitled");
                // The border only shows when there is something to do with it.
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.bg_stroke = Stroke::NONE;
                widgets.hovered.bg_stroke.color = colors().line;
                theme::named(ui.add(edit), "Name").changed()
            })
            .inner
        })
    })
}

/// The request's name, method and address.
pub(crate) fn address(
    ui: &mut Ui,
    tab: &Tab,
    item: &mut RequestItem,
    page: &Page,
    commands: &mut Vec<Command>,
) -> bool {
    let id = Id::unique(("request", tab.id));
    let mut name = item.name.clone().unwrap_or_default();
    let across = page.layout.across;
    let mut changed = crumbs(ui, id, &page.within, &mut name, |ui| {
        let (icon, action) = if across {
            (Icon::Rows, "Put the response below the request")
        } else {
            (Icon::Columns, "Put request and response side by side")
        };
        if widgets::small_icon(ui, icon, action).clicked() {
            commands.push(Command::ToggleAcross);
        }
        if widgets::small_icon(ui, Icon::Save, "Save this file").clicked() {
            commands.push(Command::Save);
        }
    });
    if changed {
        item.name = Some(name);
    }
    ui.add_space(5.0);
    widgets::row(ui, 38.0, |ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 8.0;
        widgets::rest(ui, |ui| {
            ui.add_space(14.0);
            let sending = tab.pending.is_some();
            let key = if cfg!(target_os = "macos") {
                "⌘↵"
            } else {
                "Ctrl ↵"
            };
            if widgets::send_button(ui, sending, key).clicked() {
                commands.push(if sending {
                    Command::Cancel
                } else {
                    Command::Send
                });
            }
            changed |= field(ui, id, item, page.variables, commands);
        });
    });
    ui.add_space(3.0);
    let size = vec2(ui.available_width(), 18.0);
    let (place, _) = ui.allocate_exact_size(size, Sense::hover());
    let at = place.left_center() + vec2(16.0, 0.0);
    let font = theme::mono(11.5);
    let width = size.x - 32.0;
    let color = colors().faint;
    widgets::line(
        ui,
        at,
        Align2::LEFT_CENTER,
        page.address,
        font,
        color,
        width,
    );
    ui.add_space(3.0);
    changed
}

/// The method and the address, in one frame.
fn field(
    ui: &mut Ui,
    id: Id,
    item: &mut RequestItem,
    variables: &Variables,
    commands: &mut Vec<Command>,
) -> bool {
    let mut changed = false;
    let size = vec2(ui.available_width(), 38.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let method = item.request.method().to_owned();
    let color = theme::method_color(&method);
    let focused = ui.memory(|memory| memory.has_focus(id.with("url")));
    if focused {
        let glow = Stroke::new(3.0, color.gamma_multiply(0.2));
        ui.painter()
            .rect_stroke(rect, 8.0, glow, StrokeKind::Outside);
    }
    let border = Stroke::new(1.0, if focused { color } else { colors().line });
    ui.painter()
        .rect(rect, 8.0, colors().side, border, StrokeKind::Inside);

    let font = theme::mono_bold(12.5);
    let width = 13.0 + widgets::text_width(ui, &method, font.clone()) + 30.0;
    let left = rect.with_max_x(rect.left() + width);
    let button = ui.interact(left, id.with("method"), Sense::click());
    button.widget_info(|| {
        WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Method {method}"))
    });
    if button.hovered() || button.has_focus() {
        let inside = left.shrink(1.0);
        let corners = egui::CornerRadius {
            nw: 7,
            sw: 7,
            ..Default::default()
        };
        ui.painter().rect_filled(inside, corners, colors().hover);
    }
    let at = pos2(left.left() + 13.0, left.center().y);
    widgets::line(ui, at, Align2::LEFT_CENTER, &method, font, color, width);
    let at = pos2(left.right() - 15.0, left.center().y);
    icons::paint(ui.painter(), at, 12.0, Icon::Down, color);
    let line = Stroke::new(1.0, colors().line);
    ui.painter()
        .vline(left.right(), rect.shrink(1.0).y_range(), line);
    Popup::menu(&button).show(|ui| {
        for option in METHODS {
            if method_item(ui, option, option == method).clicked() && option != method {
                item.request.full_mut().method = Some(option.into());
                changed = true;
            }
        }
    });

    let place = rect.with_min_x(left.right() + 1.0).shrink(1.0);
    let mut url = url_of(&item.request);
    let mut text = url.edit_text();
    let font = theme::mono(13.0);
    let hint = RichText::new("https://… or {{base}}/path, or paste a cURL command")
        .font(font.clone())
        .color(colors().faint);
    let mut layouter = syntax::address_layouter(variables, font.clone());
    let field_id = id.with("url");
    let typed = suggest::before(ui, field_id, &mut text, variables.into());
    let edit = TextEdit::singleline(&mut text)
        .id(field_id)
        .font(font)
        .frame(egui::Frame::new().inner_margin(vec2(11.0, 0.0)))
        .min_size(place.size())
        .align(Align2::LEFT_CENTER)
        .desired_width(place.width())
        .hint_text(hint)
        .layouter(&mut layouter);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("url").max_rect(place));
    let field = theme::named(child.add(edit), "URL");
    suggest::after(
        ui,
        field_id,
        &field,
        field.changed(),
        field.rect,
        &text,
        variables.into(),
    );
    if field.changed() || typed {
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
    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
        commands.push(Command::Send);
    }
    changed
}

fn method_item(ui: &mut Ui, method: &str, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(130.0, 29.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::MenuItemRadio, true, on, method));
    if on || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, colors().selected);
    }
    let at = rect.left_center() + vec2(10.0, 0.0);
    let color = theme::method_color(method);
    let font = theme::mono_bold(12.0);
    widgets::line(ui, at, Align2::LEFT_CENTER, method, font, color, 110.0);
    if response.clicked() {
        ui.close();
    }
    response
}

/// The sections of a request, with the selected one's editor.
pub(crate) fn sections(
    ui: &mut Ui,
    tab: &mut Tab,
    item: &mut RequestItem,
    page: &Page,
    commands: &mut Vec<Command>,
) -> bool {
    let id = Id::unique(("request", tab.id));
    let subject = tab.subject.clone();
    let variables = page.variables;
    headline(ui, &mut tab.section, &headings(item));
    match tab.section {
        Section::Params | Section::Variables => scrolled(ui, |ui| params(ui, id, item, variables)),
        Section::Auth => scrolled(ui, |ui| {
            let mut auth = match &item.request {
                RequestSpec::Full(request) => request.auth.clone(),
                RequestSpec::Url(_) => None,
            };
            let context = AuthContext {
                inherited: Some(&page.inherited),
                variables,
                session: page.session,
            };
            let changed = padded(ui, |ui| {
                fields::auth(ui, id.with("auth"), &mut auth, &context, commands)
            });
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
        Section::PreRequest | Section::Tests => {
            let after = tab.section == Section::Tests;
            let around = surroundings(page, after, tab.reply.as_ref());
            script(ui, id, &mut item.event, &around)
        }
    }
}

/// The headings, which scroll sideways if there is no room for all.
fn headline<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, headings: &[(T, &str, String)]) {
    widgets::strip(ui, |ui| {
        ScrollArea::horizontal()
            .id_salt("headings")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| widgets::sections(ui, current, headings, colors().faint));
            });
    });
}

/// A folder's or (for the empty path) the collection's own settings.
pub(crate) fn container(
    ui: &mut Ui,
    tab: &mut Tab,
    place: &Place,
    open: &mut OpenCollection,
    page: &Page,
    commands: &mut Vec<Command>,
) -> bool {
    let id = Id::unique(("container", tab.id));
    let path = &place.path;
    let variables = page.variables;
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
    let mut text = name.clone().unwrap_or_default();
    let mut changed = crumbs(ui, id, &page.within, &mut text, |ui| {
        if widgets::small_icon(ui, Icon::Save, "Save this file").clicked() {
            commands.push(Command::Save);
        }
        if widgets::small_icon(ui, Icon::Run, "Run these requests").clicked() {
            commands.push(Command::SetUpRun(place.clone()));
        }
        if widgets::small_icon(ui, Icon::Load, "Load test these requests").clicked() {
            commands.push(Command::Load(LoadCommand::SetUp(place.clone())));
        }
    });
    if changed {
        *name = Some(text);
    }
    ui.add_space(4.0);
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
    headline(ui, &mut tab.section, &headings);
    changed |= match tab.section {
        Section::PreRequest | Section::Tests => {
            let after = tab.section == Section::Tests;
            script(ui, id, events, &surroundings(page, after, None))
        }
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
                inherited: (!path.is_empty()).then_some(page.inherited.as_str()),
                variables,
                session: page.session,
            };
            padded(ui, |ui| {
                fields::auth(ui, id.with("auth"), auth, &context, commands)
            })
        }),
    };
    changed
}

fn scrolled(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> bool) -> bool {
    ScrollArea::vertical()
        .id_salt("section")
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
    let table = Table::new(id.with("query"), variables);
    let mut changed = table.show(ui, &mut parts.query, 0.0, |_, _, _| false);
    if !parts.variable.is_empty() {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new("Path variables").font(theme::bold(12.0)));
        });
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

/// What a script can refer to, given the last response to its request.
fn surroundings<'a>(page: &'a Page, after: bool, reply: Option<&'a Exchange>) -> Surroundings<'a> {
    let response = reply.and_then(|reply| reply.response.as_ref());
    Surroundings {
        after,
        variables: page.variables,
        requests: &page.requests,
        body: reply.map(|reply| &reply.body),
        headers: response.map_or(&[], |response| &response.headers),
    }
}

fn script(ui: &mut Ui, id: Id, events: &mut Vec<Event>, around: &Surroundings) -> bool {
    let (listen, hint) = if around.after {
        let hint = "pm.test(\"Status is 200\", () => pm.response.to.have.status(200));";
        ("test", hint)
    } else {
        ("prerequest", "pm.variables.set(\"time\", Date.now());")
    };
    let mut source = script_source(events, listen);
    let help = Source::script(around);
    let changed = editor::show(ui, id.with(listen), &mut source, help, hint);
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

fn language_of(body: &Body) -> Language {
    match body.raw_language() {
        Some("json") => Language::Json,
        Some("xml") => Language::Xml,
        Some("javascript") => Language::JavaScript,
        _ => Language::Plain,
    }
}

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
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let mut picked = mode.as_str();
        if widgets::segmented(ui, &mut picked, &MODES) {
            let body = body.get_or_insert_with(Body::default);
            body.mode = (!picked.is_empty()).then(|| picked.into());
            body.disabled = false;
            changed = true;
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
        let language = language_of(body);
        if matches!(language, Language::Json | Language::Xml) {
            let mut text = body.raw.clone().unwrap_or_default();
            if editor::format_button(ui, id.with("raw"), &mut text, language) {
                body.raw = Some(text);
                changed = true;
            }
        }
    });
    ui.add_space(8.0);
    if !mode.is_empty() && matches!(method, "GET" | "HEAD") {
        super::sidebar::note(
            ui,
            &format!("{method} requests are sent without their body, as in Postman."),
        );
        ui.add_space(4.0);
    }
    let none = "This request has no body";
    let how = "Pick a kind above to add one.";
    let Some(body) = body.as_mut() else {
        widgets::empty(ui, none, how, |_| {});
        return changed;
    };
    changed |= match mode.as_str() {
        "raw" => {
            let language = language_of(body);
            let mut text = body.raw.clone().unwrap_or_default();
            let changed = editor::show(
                ui,
                id.with("raw"),
                &mut text,
                Source::of(language, variables),
                "",
            );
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
            table.show(ui, &mut body.formdata, 164.0, |ui, index, field| {
                form_field(ui, index, field, subject, commands)
            })
        }),
        "file" => {
            let chosen = match &body.file {
                Some(FileBody::Path(path)) => Some(path.as_str()),
                Some(FileBody::Detailed { src, .. }) => src.as_deref(),
                None => None,
            };
            padded(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Choose file…").clicked() {
                        let subject = subject.clone();
                        let field = None;
                        commands.push(Command::ChooseBodyFile { subject, field });
                    }
                    ui.monospace(chosen.unwrap_or("No file chosen"));
                })
            });
            false
        }
        "graphql" => {
            let mut content = body.graphql.clone().unwrap_or_default();
            let changed = graphql(ui, id, &mut content, variables);
            if changed {
                body.graphql = Some(content);
            }
            changed
        }
        "" => {
            widgets::empty(ui, none, how, |_| {});
            false
        }
        other => {
            ui.colored_label(
                colors().bad,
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

fn graphql(ui: &mut Ui, id: Id, content: &mut Value, variables: &Variables) -> bool {
    if !content.is_object() {
        *content = json!({});
    }
    let mut changed = false;
    let half = vec2((ui.available_width() - 8.0) / 2.0, ui.available_height());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (key, language, hint) in [
            ("query", Language::GraphQl, "query { … }"),
            ("variables", Language::Json, "{ \"name\": \"value\" }"),
        ] {
            let layout = egui::Layout::top_down(egui::Align::Min);
            ui.allocate_ui_with_layout(half, layout, |ui| {
                ui.set_min_size(half);
                let mut text = display_value(&content[key]);
                let source = Source::of(language, variables);
                if editor::show(ui, id.with(key), &mut text, source, hint) {
                    content[key] = text.into();
                    changed = true;
                }
            });
        }
    });
    changed
}
