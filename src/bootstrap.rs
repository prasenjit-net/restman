use crate::{app::RestmanApp, platform, ui::theme::configure_ui};
use eframe::egui;
use std::path::PathBuf;

/// Start the desktop app, optionally with a collection.
pub(crate) fn run(path: Option<PathBuf>) -> eframe::Result<()> {
    #[cfg(target_os = "windows")]
    platform::release_own_console();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 760.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/restman.png"))
                    .expect("the bundled icon must be a valid PNG"),
            ),
        ..Default::default()
    };
    eframe::run_native(
        "Restman",
        options,
        Box::new(|cc| {
            platform::configure_fonts(&cc.egui_ctx);
            configure_ui(&cc.egui_ctx);
            let mut app = RestmanApp::default();
            if let Some(path) = path {
                app.open(path);
            }
            Ok(Box::new(app))
        }),
    )
}
