//! The settings dialog's content.
use super::{
    theme::{self, colors},
    widgets,
};
use crate::{
    app::Command,
    settings::{Certificate, ProxyMode, Settings, SettingsFile, ThemeChoice},
};
use eframe::egui::{Align, DragValue, Layout, RichText, ScrollArea, TextEdit, Ui, vec2};
use restman_engine::HttpVersion;

const LABEL_WIDTH: f32 = 150.0;

pub(crate) fn show(ui: &mut Ui, settings: &mut Settings, commands: &mut Vec<Command>) {
    ScrollArea::vertical()
        .id_salt("settings")
        .max_height((ui.ctx().content_rect().height() - 220.0).clamp(200.0, 620.0))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            // Room for the scroll bar.
            ui.set_max_width(ui.available_width() - 14.0);
            heading(ui, "Appearance");
            let mut appearance = settings.appearance;
            row(ui, "Theme", |ui| {
                let themes = [
                    (ThemeChoice::System, "System"),
                    (ThemeChoice::Light, "Light"),
                    (ThemeChoice::Dark, "Dark"),
                ];
                widgets::segmented(ui, &mut appearance.theme, &themes);
            });
            row(ui, "Row height", |ui| {
                let heights = [(false, "Compact"), (true, "Roomy")];
                widgets::segmented(ui, &mut appearance.roomy, &heights);
            });
            row(ui, "Pointer light", |ui| {
                let choices = [(true, "On"), (false, "Off")];
                widgets::segmented(ui, &mut appearance.pointer_light, &choices);
                ui.weak("Dividers and rows brighten near the pointer");
            });
            if appearance != settings.appearance {
                commands.push(Command::SetAppearance(appearance));
            }

            heading(ui, "Requests");
            row(ui, "HTTP version", |ui| {
                let versions = [
                    (HttpVersion::Http1, "HTTP/1.1"),
                    (HttpVersion::Auto, "Automatic"),
                    (HttpVersion::Http2, "HTTP/2"),
                ];
                widgets::segmented(ui, &mut settings.http_version, &versions);
            });
            row(ui, "Time limit", |ui| {
                let limit = DragValue::new(&mut settings.timeout)
                    .range(0..=3_600_000)
                    .suffix(" ms");
                theme::named(ui.add(limit), "Time limit");
                ui.weak("0 for none");
            });
            row(ui, "", |ui| {
                widgets::checkbox(ui, &mut settings.follow_redirects, "Follow redirects");
            });

            heading(ui, "Proxy");
            row(ui, "Use", |ui| {
                let modes = [
                    (ProxyMode::Environment, "Environment"),
                    (ProxyMode::Off, "No proxy"),
                    (ProxyMode::Custom, "This one"),
                ];
                widgets::segmented(ui, &mut settings.proxy_mode, &modes);
            });
            if settings.proxy_mode == ProxyMode::Environment {
                let hint = "The HTTP_PROXY, HTTPS_PROXY and NO_PROXY variables";
                row(ui, "", |ui| ui.weak(hint));
            }
            if settings.proxy_mode == ProxyMode::Custom {
                let hint = "http://user:password@host:port";
                text(ui, "Address", &mut settings.proxy, hint);
                let hint = "Hosts, separated by commas";
                text(ui, "Connect directly to", &mut settings.proxy_bypass, hint);
            }

            heading(ui, "Certificates");
            row(ui, "", |ui| {
                widgets::checkbox(
                    ui,
                    &mut settings.verify_certificates,
                    "Verify server certificates",
                );
            });
            let extra = SettingsFile::ExtraRoots;
            let roots = &mut settings.extra_roots;
            file(ui, "Also trust", roots, "PEM file", extra, commands);

            let mut remove = None;
            for (index, certificate) in settings.certificates.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(format!("Client certificate {}", index + 1));
                        if widgets::close_button(ui, "Remove certificate").clicked() {
                            remove = Some(index);
                        }
                    });
                    let hint = "api.example.com, *.example.com:8443";
                    text(ui, "Hosts", &mut certificate.hosts, hint);
                    let place = SettingsFile::Certificate(index);
                    let path = &mut certificate.certificate;
                    file(ui, "Certificate", path, "PEM file", place, commands);
                    let place = SettingsFile::Key(index);
                    let hint = "PEM file, if separate";
                    file(
                        ui,
                        "Private key",
                        &mut certificate.key,
                        hint,
                        place,
                        commands,
                    );
                    row(ui, "Passphrase", |ui| {
                        let edit = TextEdit::singleline(&mut certificate.passphrase)
                            .password(true)
                            .margin(vec2(10.0, 5.0))
                            .desired_width(f32::INFINITY);
                        theme::named(ui.add(edit), "Passphrase");
                    });
                });
            }
            if let Some(index) = remove {
                settings.certificates.remove(index);
            }
            row(ui, "", |ui| {
                if ui.button("Add client certificate").clicked() {
                    settings.certificates.push(Certificate::default());
                }
            });
            ui.add_space(4.0);
        });
    ui.weak("Kept unencrypted in a file only your user account can read.");
}

pub(super) fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(text)
            .font(theme::bold(13.0))
            .color(colors().ink),
    );
}

pub(super) fn row<R>(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui) -> R) {
    let label = |ui: &mut Ui| {
        ui.label(RichText::new(label).color(colors().dim));
    };
    row_with(ui, label, content);
}

/// A row that begins with more than a text.
pub(super) fn row_with<R>(
    ui: &mut Ui,
    label: impl FnOnce(&mut Ui),
    content: impl FnOnce(&mut Ui) -> R,
) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(LABEL_WIDTH, 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_width(LABEL_WIDTH);
                label(ui);
            },
        );
        content(ui);
    });
}

pub(super) fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str) {
    let edit = TextEdit::singleline(text)
        .margin(vec2(10.0, 5.0))
        .align(eframe::egui::Align2::LEFT_CENTER)
        .desired_width(ui.available_width())
        .hint_text(RichText::new(hint).color(colors().faint));
    theme::named(ui.add(edit), label);
}

fn text(ui: &mut Ui, label: &str, text: &mut String, hint: &str) {
    row(ui, label, |ui| field(ui, label, text, hint));
}

fn file(
    ui: &mut Ui,
    label: &str,
    text: &mut String,
    hint: &str,
    place: SettingsFile,
    commands: &mut Vec<Command>,
) {
    row(ui, label, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Choose…").clicked() {
                commands.push(Command::ChooseSettingsFile(place));
            }
            field(ui, label, text, hint);
        });
    });
}
