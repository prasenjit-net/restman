use crate::{model::ItemPath, ui};
use eframe::egui;
use restman_collection::{Collection, Document};
use std::{collections::HashSet, path::PathBuf};

pub(crate) struct OpenCollection {
    pub(crate) path: PathBuf,
    pub(crate) document: Document<Collection>,
    pub(crate) open_folders: HashSet<ItemPath>,
    pub(crate) selected: Option<ItemPath>,
}

#[derive(Default)]
pub(crate) struct RestmanApp {
    pub(crate) collection: Option<OpenCollection>,
    pub(crate) error: Option<String>,
}

/// What a component asks the app to do.
pub(crate) enum Command {
    ChooseCollection,
    ToggleFolder(ItemPath),
    Select(ItemPath),
}

impl RestmanApp {
    /// A file that cannot be opened leaves the current collection in place.
    pub(crate) fn open(&mut self, path: PathBuf) {
        match restman_store::load_collection(&path) {
            Ok(document) => {
                self.collection = Some(OpenCollection {
                    path,
                    document,
                    open_folders: HashSet::new(),
                    selected: None,
                });
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::ChooseCollection => {
                let file = rfd::FileDialog::new()
                    .add_filter("Postman collection", &["json"])
                    .pick_file();
                if let Some(path) = file {
                    self.open(path);
                }
            }
            Command::ToggleFolder(path) => {
                if let Some(collection) = &mut self.collection
                    && !collection.open_folders.remove(&path)
                {
                    collection.open_folders.insert(path);
                }
            }
            Command::Select(path) => {
                if let Some(collection) = &mut self.collection {
                    collection.selected = Some(path);
                }
            }
        }
    }
}

impl eframe::App for RestmanApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl RestmanApp {
    fn show(&mut self, ui: &mut egui::Ui) {
        let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);
        let command = if ui.input_mut(|input| input.consume_shortcut(&shortcut)) {
            Some(Command::ChooseCollection)
        } else {
            ui::workbench(self, ui)
        };
        if let Some(command) = command {
            self.apply(command);
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    /// Set `RESTMAN_SCREENSHOT=file.png` to also save what the window shows.
    #[test]
    fn folders_expand_and_requests_open_on_click() {
        let mut app = RestmanApp::default();
        app.open(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/crates/collection/tests/fixtures/shop.postman_collection.json"
            )
            .into(),
        );
        let mut harness = Harness::builder()
            .with_size([1280.0, 760.0])
            .build_ui_state(|ui, app: &mut RestmanApp| app.show(ui), app);
        crate::platform::configure_fonts(&harness.ctx);
        crate::ui::theme::configure_ui(&harness.ctx);
        harness.run();
        assert!(harness.query_by_label("Create order").is_none());
        harness.get_by_label("Orders").click();
        harness.run();
        harness.get_by_label("Create order").click();
        harness.run();
        harness.get_by_label("{{base}}/orders/:region?dry=1");
        if let Some(path) = std::env::var_os("RESTMAN_SCREENSHOT") {
            harness.render().unwrap().save(path).unwrap();
        }
    }

    #[test]
    fn a_failed_open_keeps_the_current_collection() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/collection/tests/fixtures/shop.postman_collection.json"
        );
        let mut app = RestmanApp::default();
        app.open(fixture.into());
        assert!(app.error.is_none());
        app.open("missing.json".into());
        assert!(app.error.as_ref().unwrap().contains("missing.json"));
        assert_eq!(app.collection.unwrap().document.content.name(), "Shop API");
    }
}
