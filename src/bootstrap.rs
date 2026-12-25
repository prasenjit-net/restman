use crate::{
    app::RestmanApp,
    cli::{Invocation, USAGE, parse},
    platform,
    ui::theme::configure_ui,
};
use eframe::egui;

pub(crate) fn run() -> eframe::Result<()> {
    let path = match parse(std::env::args_os().skip(1)) {
        Invocation::Help => {
            println!("Restman {}\n\n{USAGE}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Invocation::Version => {
            println!("Restman {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Invocation::Invalid(message) => {
            eprintln!("restman: {message}\n\n{USAGE}");
            std::process::exit(2);
        }
        Invocation::Open(path) => path,
    };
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
