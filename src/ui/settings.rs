//! The settings dialog's content.
use super::theme;
use crate::{
    app::Command,
    settings::{Certificate, ProxyMode, Settings, SettingsFile},
};
use eframe::egui::{Align, DragValue, Layout, RichText, ScrollArea, TextEdit, Ui, vec2};
use restman_engine::HttpVersion;

const LABEL_WIDTH: f32 = 150.0;

pub(crate) fn show(ui: &mut Ui, settings: &mut Settings, commands: &mut Vec<Command>) {
    ScrollArea::vertical()
        .id_salt("settings")
        .max_height(460.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            // Room for the scroll bar.
            ui.set_max_width(ui.available_width() - 14.0);
            heading(ui, "Requests");
            row(ui, "HTTP version", |ui| {
                for (value, name) in [
                    (HttpVersion::Http1, "HTTP/1.1"),
                    (HttpVersion::Auto, "Automatic"),
                    (HttpVersion::Http2, "HTTP/2"),
                ] {
                    ui.radio_value(&mut settings.http_version, value, name);
                }
            });
            row(ui, "Time limit", |ui| {
                let limit = DragValue::new(&mut settings.timeout)
                    .range(0..=3_600_000)
                    .suffix(" ms");
                theme::named(ui.add(limit), "Time limit");
                ui.weak("0 for none");
            });
            row(ui, "", |ui| {
                ui.checkbox(&mut settings.follow_redirects, "Follow redirects");
            });

            heading(ui, "Proxy");
            row(ui, "Use", |ui| {
                for (value, name, hint) in [
                    (
                        ProxyMode::Environment,
                        "Environment",
                        "The HTTP_PROXY, HTTPS_PROXY and NO_PROXY variables",
                    ),
                    (ProxyMode::Off, "No proxy", "Always connect directly"),
                    (ProxyMode::Custom, "This one", "The proxy given below"),
                ] {
                    ui.radio_value(&mut settings.proxy_mode, value, name)
                        .on_hover_text(hint);
                }
            });
            if settings.proxy_mode == ProxyMode::Custom {
                let hint = "http://user:password@host:port";
                text(ui, "Address", &mut settings.proxy, hint);
                let hint = "Hosts, separated by commas";
                text(ui, "Connect directly to", &mut settings.proxy_bypass, hint);
            }

            heading(ui, "Certificates");
            row(ui, "", |ui| {
                ui.checkbox(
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
                        if theme::close_button(ui, "Remove certificate").clicked() {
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
                            .margin(vec2(6.0, 4.0))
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

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).color(theme::BRIGHT));
}

fn row(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(LABEL_WIDTH, 24.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_width(LABEL_WIDTH);
                ui.label(RichText::new(label).color(theme::MUTED));
            },
        );
        content(ui);
    });
}

fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str) {
    let edit = TextEdit::singleline(text)
        .margin(vec2(6.0, 4.0))
        .desired_width(ui.available_width())
        .hint_text(RichText::new(hint).color(theme::FAINT));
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
