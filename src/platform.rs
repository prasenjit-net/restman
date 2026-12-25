//! Fonts and console handling.
use crate::ui::theme::{BOLD, MONO_BOLD};
use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, Ordering};

/// Use the bundled fonts, then the platform's own for scripts they lack, then
/// egui's.
pub(crate) fn configure_fonts(ctx: &Context) {
    #[cfg(target_os = "windows")]
    let platform_fonts = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\seguisym.ttf",
    ];
    #[cfg(not(target_os = "windows"))]
    let platform_fonts = [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    let grotesk = include_bytes!("../assets/fonts/SchibstedGrotesk.ttf");
    let weight = |weight: f32| {
        let mut font = FontData::from_static(grotesk);
        font.tweak.coords = eframe::egui::epaint::text::VariationCoords::new([(b"wght", weight)]);
        font
    };
    let mono = include_bytes!("../assets/fonts/CommitMono-400-Regular.otf");
    let mono_bold = include_bytes!("../assets/fonts/CommitMono-700-Regular.otf");
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let mut platform = Vec::new();
    for path in platform_fonts {
        if let Ok(bytes) = std::fs::read(path) {
            let font = FontData::from_owned(bytes);
            fonts.font_data.insert(path.into(), font.into());
            platform.push(path.to_owned());
        }
    }
    for (family, name, font) in [
        (FontFamily::Proportional, "sans", weight(400.0)),
        (FontFamily::Name(BOLD.into()), "sans-bold", weight(650.0)),
        (FontFamily::Monospace, "mono", FontData::from_static(mono)),
        (
            FontFamily::Name(MONO_BOLD.into()),
            MONO_BOLD,
            FontData::from_static(mono_bold),
        ),
    ] {
        fonts.font_data.insert(name.into(), font.into());
        let names = [name.to_owned()].into_iter();
        let names = names.chain(platform.clone()).chain(fallback.clone());
        fonts.families.insert(family, names.collect());
    }
    ctx.set_fonts(fonts);
}

/// The executable is a console program so the command-line modes can print and
/// be waited for. Started from Explorer, Windows gives it a console of its own:
/// drop that one, but never a terminal the user launched us from. Without it,
/// nobody would see why the app cannot start, so a message box tells instead.
#[cfg(target_os = "windows")]
pub(crate) fn release_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut processes = [0_u32; 2];
    // SAFETY: the buffer holds as many entries as its stated length.
    unsafe {
        if GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32) == 1 {
            FreeConsole();
        } else {
            return;
        }
    }
    RELEASED.store(true, Ordering::Relaxed);
    let report = std::panic::take_hook();
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        // Work in the background reports its own failures.
        if std::thread::current().id() == main {
            show_failure(&panic.to_string());
        }
    }));
}

#[cfg(target_os = "windows")]
static RELEASED: AtomicBool = AtomicBool::new(false);

/// Tell why the app has to end, if there is no console to read it in.
#[cfg(target_os = "windows")]
pub(crate) fn show_failure(message: &str) {
    if RELEASED.load(Ordering::Relaxed) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Restman")
            .set_description(format!("Restman has to close.\n\n{message}"))
            .show();
    }
}
