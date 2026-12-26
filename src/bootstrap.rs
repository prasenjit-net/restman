use crate::{app::RestmanApp, platform, ui::theme::configure_ui, workspace::Storage};
use eframe::egui;
use std::path::PathBuf;

/// Start the desktop app, optionally with a collection.
pub(crate) fn run(path: Option<PathBuf>) -> eframe::Result<()> {
    #[cfg(target_os = "windows")]
    platform::release_own_console();
    #[allow(unused_mut, reason = "not changed on Linux")]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/restman.png"))
                    .expect("the bundled icon must be a valid PNG"),
            ),
        ..Default::default()
    };
    // Some Vulkan drivers, such as Intel's for UHD Graphics 630, crash the
    // process, which leaves no error to recover from. WGPU_BACKEND overrides it.
    #[cfg(target_os = "windows")]
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        use eframe::wgpu::Backends;
        setup.instance_descriptor.backends = (Backends::DX12 | Backends::GL).with_env();
    }
    // The app draws its own title bar, with the system's buttons on top.
    #[cfg(target_os = "macos")]
    {
        options.viewport = options
            .viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    // The default menu's Quit ends the process without a chance to save. The
    // app handles the shortcut itself.
    #[cfg(target_os = "macos")]
    {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_default_menu(false);
        }));
    }
    eframe::run_native(
        "Restman",
        options,
        Box::new(|cc| {
            platform::configure_fonts(&cc.egui_ctx);
            configure_ui(&cc.egui_ctx);
            let app = match Storage::for_user() {
                Some(storage) => RestmanApp::restored(storage, path),
                None => {
                    let mut app = RestmanApp::default();
                    if let Some(path) = path {
                        app.open(path);
                    }
                    app
                }
            };
            Ok(Box::new(app))
        }),
    )
}
