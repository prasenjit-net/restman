//! Setting up a load test.
use super::{Around, Icon, heading, remark};
use crate::{
    app::{Command, GLOBALS, LoadCommand, environment_name},
    load::{
        HOPELESS,
        console::count,
        form::{Amount, Checked, Choice, Form, LimitRow, StageRow, Targets, choices},
        values::{MOST_USERS, duration, duration_text, pause, rate},
    },
    ui::{
        chart::{self, Chart, Look, Series},
        settings::{row, row_with},
        theme::{self, colors},
        widgets::{self, menu_item},
    },
};
use eframe::egui::{
    self, Align2, ComboBox, DragValue, Popup, RichText, ScrollArea, Sense, TextEdit, Ui,
    WidgetInfo, vec2,
};

/// What can be limited, and how it is called.
const METRICS: [(&str, &str); 9] = [
    ("p50", "p50 response time"),
    ("p90", "p90 response time"),
    ("p95", "p95 response time"),
    ("p99", "p99 response time"),
    ("avg", "Average response time"),
    ("max", "Longest response time"),
    ("failed", "Failed requests"),
    ("no-response", "Unanswered requests"),
    ("rate", "Requests per second"),
];
/// Beyond this, labels and fields are too far apart to read.
const WIDEST: f32 = 700.0;

pub(super) fn show(
    ui: &mut Ui,
    form: &mut Form,
    running: usize,
    around: &Around,
    commands: &mut Vec<Command>,
) {
    let open = around.collections.iter();
    let Some(open) = open.clone().find(|open| open.id == form.collection) else {
        return;
    };
    let choices = choices(open.content());
    let checked = form.check();
    let targets = form.targets(open.content(), around.variables);
    let margin = egui::Margin::symmetric(18, 0);
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.add_space(14.0);
        head(ui, &checked, &targets, commands);
        ui.add_space(10.0);
        let line = egui::Stroke::new(1.0, colors().line);
        let (x, y) = (ui.max_rect().x_range(), ui.cursor().top());
        ui.painter().hline(x, y, line);
    });
    ScrollArea::vertical()
        .id_salt("load-form")
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(WIDEST));
                ui.spacing_mut().item_spacing.y = 6.0;
                if running > 0 {
                    ui.add_space(8.0);
                    let tests = match running {
                        1 => "Another test is running.".into(),
                        _ => format!("{running} other tests are running."),
                    };
                    let text = format!(
                        "{tests} Tests on one computer share its processor and network, \
                         and can distort each other's results."
                    );
                    remark(ui, Icon::Warning, colors().number, &text);
                }
                what(ui, form, &choices, around, commands);
                load(ui, form, checked.as_ref().ok());
                limits(ui, form, targets.as_ref().ok());
                state(ui, form, &choices, commands);
                advanced(ui, form);
                ui.add_space(24.0);
            });
        });
}

fn head(
    ui: &mut Ui,
    checked: &Result<Checked, String>,
    targets: &Result<Targets, String>,
    commands: &mut Vec<Command>,
) {
    let mut load = |command| commands.push(Command::Load(command));
    widgets::row(ui, 30.0, |ui| {
        let title = RichText::new("New load test").font(theme::bold(17.0));
        ui.label(title.color(colors().ink));
        widgets::rest(ui, |ui| {
            let ready = checked.is_ok() && targets.is_ok();
            if widgets::primary(ui, ready, "Start test").clicked() {
                load(LoadCommand::Start);
            }
            let more = widgets::icon_button(ui, Icon::Dots, "More for these settings");
            Popup::menu(&more).show(|ui| {
                for (icon, name, command) in [
                    (Icon::Folder, "Open YAML…", LoadCommand::OpenSettings),
                    (Icon::Save, "Save as YAML…", LoadCommand::SaveSettings),
                    (Icon::Prompt, "Copy command", LoadCommand::CopyCommand),
                ] {
                    if menu_item(ui, true, Some(icon), name, "").clicked() {
                        load(command);
                    }
                }
            });
        });
    });
    ui.add_space(3.0);
    let (text, color) = match (checked, targets) {
        (Err(error), _) | (_, Err(error)) => (sentence(error), colors().bad),
        (Ok(checked), Ok(targets)) => (summary(checked, targets), colors().dim),
    };
    let size = vec2(ui.available_width(), 20.0);
    let (place, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, text.as_str()));
    let at = place.left_center();
    let font = theme::sans(13.0);
    let shown = widgets::line(ui, at, Align2::LEFT_CENTER, &text, font, color, size.x);
    if shown.width() > size.x - 2.0 {
        response.on_hover_text(text);
    }
}

/// What will happen.
fn summary(checked: &Checked, targets: &Targets) -> String {
    let mut hosts: Vec<_> = targets.hosts.iter().map(String::as_str).collect();
    if targets.unknown {
        hosts.push("addresses set by scripts");
    }
    let shape = &checked.shape;
    let users = count(shape.users.users() as u64, "user");
    let mut load = match shape.highest_rate() {
        Some(rate) => format!("{} iterations per second", chart::amount(rate)),
        None => users.clone(),
    };
    if let Some(time) = shape.users.duration() {
        load.push_str(&format!(" for {}", duration_text(time)));
    }
    if shape.rate.is_some() {
        load.push_str(&format!(", up to {users}"));
    }
    let requests = count(targets.requests.len() as u64, "request");
    let hosts = hosts.join(", ");
    [hosts, load, format!("{requests} in each iteration")].join("  ·  ")
}

fn sentence(error: &str) -> String {
    let mut letters = error.chars();
    let first = letters
        .next()
        .map(|letter| letter.to_uppercase().to_string());
    format!("{}{}", first.unwrap_or_default(), letters.as_str())
}

/// A menu of values named `label`.
fn combo<R>(
    ui: &mut Ui,
    label: &str,
    chosen: &str,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let combo = ComboBox::from_id_salt(label)
        .width(width)
        .truncate()
        .selected_text(chosen)
        .show_ui(ui, |ui| {
            ui.set_min_width(width);
            content(ui)
        });
    theme::named(combo.response, label);
    combo.inner
}

/// A short text that turns red while `valid` does not hold.
fn text(ui: &mut Ui, label: &str, value: &mut String, hint: &str, valid: bool) {
    sized_text(ui, label, value, hint, valid, 84.0);
}

fn sized_text(ui: &mut Ui, label: &str, value: &mut String, hint: &str, valid: bool, width: f32) {
    let color = if valid { colors().ink } else { colors().bad };
    let edit = TextEdit::singleline(value)
        .margin(vec2(10.0, 5.0))
        .align(Align2::LEFT_CENTER)
        .text_color(color)
        .desired_width(width)
        .hint_text(RichText::new(hint).color(colors().faint));
    theme::named(ui.add(edit), label);
}

/// A number as wide as the texts are, so that what follows lines up.
fn number(ui: &mut Ui, label: &str, value: DragValue) {
    let size = vec2(84.0, ui.spacing().interact_size.y);
    theme::named(ui.add_sized(size, value), label);
}

/// A length of time, or a variable from the environment.
fn time(ui: &mut Ui, label: &str, value: &mut String, hint: &str) {
    let empty = value.trim().is_empty();
    let valid = empty || value.contains("${") || duration(value).is_ok();
    text(ui, label, value, hint, valid);
}

fn choice_text(choice: &Choice) -> String {
    let indent = "    ".repeat(choice.path.len() - 1);
    match &choice.method {
        Some(method) => format!("{indent}{} {}", theme::short_method(method), choice.label),
        None => format!("{indent}{}", choice.label),
    }
}

fn what(
    ui: &mut Ui,
    form: &mut Form,
    choices: &[Choice],
    around: &Around,
    commands: &mut Vec<Command>,
) {
    heading(ui, "What to send", |_| {});
    let name = |id: u64| {
        let mut open = around.collections.iter();
        let open = open.find(|open| open.id == id);
        open.map(|open| open.content().name()).unwrap_or_default()
    };
    row(ui, "Collection", |ui| {
        combo(ui, "Collection", name(form.collection), 280.0, |ui| {
            for open in around.collections {
                let on = open.id == form.collection;
                if ui.selectable_label(on, open.content().name()).clicked() && !on {
                    // Nothing that names a part of the other one fits.
                    form.collection = open.id;
                    form.folders.clear();
                    form.setup = None;
                    form.limits
                        .iter_mut()
                        .for_each(|limit| limit.request = None);
                }
            }
        });
    });
    row(ui, "Requests", |ui| {
        let chosen = match form.folders.as_slice() {
            [] => "All".to_owned(),
            names => names.join(", "),
        };
        combo(ui, "Requests", &chosen, 280.0, |ui| {
            if ui
                .selectable_label(form.folders.is_empty(), "All")
                .clicked()
            {
                form.folders.clear();
            }
            for choice in choices {
                let on = form.folders.contains(&choice.name);
                if ui.selectable_label(on, choice_text(choice)).clicked() {
                    form.folders = vec![choice.name.clone()];
                }
            }
        });
    });
    row(ui, "Environment", |ui| {
        const NONE: &str = "No environment";
        let environments = around.environments.iter();
        let environments = environments.filter(|open| open.id != GLOBALS);
        let current = environments
            .clone()
            .find(|open| Some(open.id) == around.environment);
        let chosen = current.map_or_else(|| NONE.into(), environment_name);
        combo(ui, "Environment of the test", &chosen, 280.0, |ui| {
            if ui.selectable_label(current.is_none(), NONE).clicked() {
                commands.push(Command::UseEnvironment(None));
            }
            for open in environments {
                let on = Some(open.id) == around.environment;
                if ui.selectable_label(on, environment_name(open)).clicked() {
                    commands.push(Command::UseEnvironment(Some(open.id)));
                }
            }
        });
    });
}

fn load(ui: &mut Ui, form: &mut Form, checked: Option<&Checked>) {
    heading(ui, "Load", |_| {});
    row(ui, "Users", |ui| {
        let kinds = [
            (Amount::Users, "Fixed number"),
            (Amount::Stages, "In stages"),
            (Amount::Rate, "For a fixed rate"),
        ];
        widgets::segmented(ui, &mut form.amount, &kinds);
    });
    if form.amount == Amount::Stages {
        stages(ui, form);
    } else {
        steady(ui, form);
    }
    row(ui, "Iterations", |ui| {
        let number = form.iterations.trim();
        let valid = number.is_empty() || number.parse::<u64>().is_ok_and(|number| number > 0);
        text(ui, "Iterations", &mut form.iterations, "no limit", valid);
        if form.amount == Amount::Rate {
            ui.label("in total");
        } else {
            let kinds = [(false, "In total"), (true, "For each user")];
            widgets::segmented(ui, &mut form.per_user, &kinds);
        }
        ui.weak("The test ends at whichever limit comes first");
    });
    if let Some(checked) = checked {
        sketch(ui, checked);
    }
}

/// How many users there are when.
fn stages(ui: &mut Ui, form: &mut Form) {
    let mut remove = None;
    let last = form.stages.len();
    for (index, stage) in form.stages.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            row(ui, if index == 0 { "Stages" } else { "" }, |ui| {
                ui.label("Within");
                let label = format!("Time of stage {}", index + 1);
                time(ui, &label, &mut stage.time, "1m");
                ui.label("go to");
                let users = DragValue::new(&mut stage.users).range(0..=MOST_USERS);
                number(ui, &format!("Users of stage {}", index + 1), users);
                ui.label(if stage.users == 1 { "user" } else { "users" });
                if last > 1 && widgets::close_button(ui, "Remove stage").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        form.stages.remove(index);
    }
    row(ui, "", |ui| {
        if ui.button("Add stage").clicked() {
            let users = form.stages.last().map_or(10, |stage| stage.users);
            form.stages.push(StageRow::new("1m", users));
        }
    });
}

/// The same load for the whole test, except for the ramps.
fn steady(ui: &mut Ui, form: &mut Form) {
    if form.amount == Amount::Rate {
        row(ui, "Rate", |ui| {
            let valid = form.rate.contains("${") || rate(&form.rate).is_ok();
            text(ui, "Rate", &mut form.rate, "20/s", valid);
            ui.weak("iterations to start, such as 20/s or 90/m, however slow the server is");
        });
        row(ui, "At most", |ui| {
            let users = DragValue::new(&mut form.most_users).range(1..=MOST_USERS);
            number(ui, "Most users", users);
            ui.weak("users at once; if all are busy, iterations start late");
        });
    } else {
        row(ui, "", |ui| {
            let users = DragValue::new(&mut form.users).range(1..=MOST_USERS);
            number(ui, "Number of users", users);
            ui.weak("at once, each going through the requests again and again");
        });
    }
    row(ui, "Duration", |ui| {
        time(ui, "Duration", &mut form.duration, "none");
        ui.weak("such as 90s, 5m or 1h30m");
    });
    row(ui, "Ramp up", |ui| {
        time(ui, "Ramp up", &mut form.ramp_up, "0s");
        ui.add_space(10.0);
        ui.label("Ramp down");
        time(ui, "Ramp down", &mut form.ramp_down, "0s");
        ui.weak("within the duration");
    });
}

/// The load over time, if it is known when the test ends.
fn sketch(ui: &mut Ui, checked: &Checked) {
    let Some(end) = checked.shape.users.duration() else {
        return;
    };
    ui.add_space(6.0);
    let (name, profile) = match &checked.shape.rate {
        Some(rate) => ("Iterations per second", rate),
        None => ("Users", &checked.shape.users),
    };
    let points = profile.points();
    let times: Vec<_> = points.iter().map(|(at, _)| at.as_secs_f64()).collect();
    let load = [Series {
        name,
        color: colors().accent,
        look: Look::Area,
        values: points.iter().map(|(_, users)| Some(*users)).collect(),
    }];
    let sketch = Chart {
        name: "Load over time",
        height: 104.0,
        times: &times,
        end: end.as_secs_f64(),
        series: &load,
        label: |value, _| chart::amount(value),
        sides: (0.0, 0.0),
    };
    sketch.show(ui, &mut None, |ui, index| {
        let value = points[index].1;
        let value = match checked.shape.rate {
            Some(_) => format!("{} iterations per second", chart::amount(value)),
            None => count(value as u64, "user"),
        };
        ui.label(format!("{value} at {}", chart::clock(times[index])));
    });
}

fn limits(ui: &mut Ui, form: &mut Form, targets: Option<&Targets>) {
    heading(ui, "Limits", |_| {});
    let mut remove = None;
    for (index, limit) in form.limits.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            let mut does_end = limit.ends;
            let kind = |ui: &mut Ui| {
                let kinds = [(false, "Fail if"), (true, "Stop if")];
                let (_, chosen) = kinds[usize::from(does_end)];
                combo(ui, "What a limit does", chosen, 92.0, |ui| {
                    for (ends, name) in kinds {
                        ui.selectable_value(&mut does_end, ends, name);
                    }
                });
            };
            row_with(ui, kind, |ui| {
                limited_value(ui, limit);
                let sides = [(true, "above"), (false, "below")];
                widgets::segmented(ui, &mut limit.above, &sides);
                let valid = limit.text().parse::<crate::load::Limit>().is_ok();
                let hint = LimitRow::new(&limit.metric).value;
                // This row has the most to show.
                sized_text(ui, "Limit", &mut limit.value, &hint, valid, 64.0);
                ui.label("for");
                limited_requests(ui, limit, targets);
                if widgets::close_button(ui, "Remove limit").clicked() {
                    remove = Some(index);
                }
            });
            limit.ends = does_end;
        });
    }
    if let Some(index) = remove {
        form.limits.remove(index);
    }
    row(ui, "", |ui| {
        if ui.button("Add limit").clicked() {
            form.limits.push(LimitRow::default());
        }
        if form.limits.iter().any(|limit| limit.ends) {
            ui.weak(format!(
                "\u{201c}Stop if\u{201d} also ends the test, once it was true for {HOPELESS} seconds"
            ));
        } else if form.limits.is_empty() {
            ui.weak("Without limits, the test fails if any request fails");
        }
    });
}

/// What the limit is for, such as the p95 response time.
fn limited_value(ui: &mut Ui, limit: &mut LimitRow) {
    let known = METRICS.iter().find(|(metric, _)| *metric == limit.metric);
    let own = format!("{} response time", limit.metric);
    let name = known.map_or(own.as_str(), |(_, name)| *name);
    combo(ui, "Limited value", name, 168.0, |ui| {
        for (metric, name) in METRICS {
            let on = limit.metric == metric;
            if ui.selectable_label(on, name).clicked() && !on {
                let request = limit.request.take();
                *limit = LimitRow {
                    ends: limit.ends,
                    request,
                    ..LimitRow::new(metric)
                };
            }
        }
    });
}

fn limited_requests(ui: &mut Ui, limit: &mut LimitRow, targets: Option<&Targets>) {
    let every = "all requests";
    let chosen = limit.request.clone().unwrap_or_else(|| every.into());
    let width = (ui.available_width() - 40.0).clamp(90.0, 170.0);
    combo(ui, "Limited requests", &chosen, width, |ui| {
        if ui
            .selectable_label(limit.request.is_none(), every)
            .clicked()
        {
            limit.request = None;
        }
        for name in targets.iter().flat_map(|targets| &targets.requests) {
            let on = limit.request.as_ref() == Some(name);
            if ui.selectable_label(on, name).clicked() {
                limit.request = Some(name.clone());
            }
        }
    });
}

/// What iterations start with.
fn state(ui: &mut Ui, form: &mut Form, choices: &[Choice], commands: &mut Vec<Command>) {
    heading(ui, "Data and variables", |_| {});
    row(ui, "Data file", |ui| {
        if ui
            .button("Choose…")
            .on_hover_text("CSV or JSON with variables, one row for each iteration")
            .clicked()
        {
            commands.push(Command::Load(LoadCommand::ChooseData));
        }
        let rows = form.data_rows();
        let Some(path) = &form.data else {
            ui.weak("None");
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match rows {
            Some(Err(error)) => ui.colored_label(colors().bad, format!("{name}: {error}")),
            Some(Ok(rows)) => ui.label(format!("{name}, {}", count(rows as u64, "row"))),
            None => ui.label(name),
        };
        if widgets::close_button(ui, "Remove data file").clicked() {
            form.data = None;
        }
    });
    if form.data.is_some() {
        row(ui, "Rows", |ui| {
            let kinds = [(false, "In order"), (true, "At random")];
            widgets::segmented(ui, &mut form.random_data, &kinds);
        });
    }
    row(ui, "Run once before", |ui| {
        let chosen = form.setup.clone().unwrap_or_else(|| "Nothing".into());
        combo(ui, "Setup", &chosen, 280.0, |ui| {
            if ui
                .selectable_label(form.setup.is_none(), "Nothing")
                .clicked()
            {
                form.setup = None;
            }
            for choice in choices {
                let on = form.setup.as_ref() == Some(&choice.name);
                if ui.selectable_label(on, choice_text(choice)).clicked() {
                    form.setup = Some(choice.name.clone());
                }
            }
        });
        ui.weak("such as a login");
    });
    row(ui, "Every iteration", |ui| {
        let kinds = [(false, "Starts afresh"), (true, "Goes on")];
        widgets::segmented(ui, &mut form.keep_user, &kinds);
        ui.weak(if form.keep_user {
            "with the variables and cookies of the same user"
        } else {
            "with the same variables and cookies"
        });
    });
}

fn advanced(ui: &mut Ui, form: &mut Form) {
    ui.add_space(14.0);
    let (rect, response) = ui.allocate_exact_size(vec2(110.0, 26.0), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(
            egui::Role::DisclosureTriangle,
            true,
            form.advanced,
            "Advanced",
        )
    });
    let ink = colors().ink;
    let at = rect.left_center() + vec2(5.0, 0.0);
    widgets::caret(ui, ui.painter(), at, response.id, form.advanced, ink);
    let at = rect.left_center() + vec2(18.0, 0.0);
    widgets::line(
        ui,
        at,
        Align2::LEFT_CENTER,
        "Advanced",
        theme::bold(13.0),
        ink,
        90.0,
    );
    if response.clicked() {
        form.advanced = !form.advanced;
    }
    if !form.advanced {
        return;
    }
    if form.amount != Amount::Rate {
        row(ui, "Pause of a user", |ui| {
            let valid = form.pause.contains("${") || pause(&form.pause).is_ok();
            text(ui, "Pause", &mut form.pause, "0s", valid);
            ui.weak("between iterations; 1s-5s picks a random one each time");
        });
    }
    row(ui, "Between requests", |ui| {
        let delay = DragValue::new(&mut form.delay_request)
            .range(0..=600_000)
            .suffix(" ms");
        number(ui, "Delay between requests", delay);
    });
    row(ui, "Time limit", |ui| {
        let limit = DragValue::new(&mut form.timeout)
            .range(0..=3_600_000)
            .suffix(" ms");
        number(ui, "Time limit", limit);
        ui.weak("for each request; 0 for none");
    });
    row(ui, "At the end", |ui| {
        ui.label("Wait");
        time(ui, "Grace period", &mut form.grace, "10s");
        ui.weak("for requests under way");
    });
    row(ui, "Connections", |ui| {
        let kinds = [(false, "Kept open"), (true, "New for each request")];
        widgets::segmented(ui, &mut form.new_connections, &kinds);
    });
    row(ui, "Failures", |ui| {
        let name = "Keep the beginning of failed responses";
        widgets::checkbox(ui, &mut form.failure_details, name);
    });
    let mut remove = None;
    for (index, (name, value)) in form.other.iter().enumerate() {
        ui.push_id(name, |ui| {
            row(ui, if index == 0 { "From the file" } else { "" }, |ui| {
                let value = match value {
                    serde_json::Value::Bool(true) => String::new(),
                    // Names are enough: values may be secrets.
                    serde_json::Value::Array(_) | serde_json::Value::Object(_) => ": …".into(),
                    serde_json::Value::String(text) => format!(": {text}"),
                    value => format!(": {value}"),
                };
                let shown = match name.as_str() {
                    "ssl-client-passphrase" | "proxy" => format!("{name}: …"),
                    _ => format!("{name}{value}"),
                };
                ui.add(egui::Label::new(RichText::new(shown).monospace()).truncate());
                if widgets::close_button(ui, &format!("Remove {name}")).clicked() {
                    remove = Some(name.clone());
                }
            });
        });
    }
    if let Some(name) = remove {
        form.other.shift_remove(&name);
    }
}
