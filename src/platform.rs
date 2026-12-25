//! Native fonts and console handling.
use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};

/// Prefer the platform's own fonts, keeping egui's embedded ones as fallback.
pub(crate) fn configure_fonts(ctx: &Context) {
    #[cfg(target_os = "windows")]
    let platform_fonts = [
        (r"C:\Windows\Fonts\segoeui.ttf", FontFamily::Proportional),
        (r"C:\Windows\Fonts\consola.ttf", FontFamily::Monospace),
    ];
    #[cfg(not(target_os = "windows"))]
    let platform_fonts = [
        (
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            FontFamily::Proportional,
        ),
        ("/System/Library/Fonts/Menlo.ttc", FontFamily::Monospace),
    ];
    let mut fonts = FontDefinitions::default();
    for (path, family) in platform_fonts {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(path.into(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, path.into());
        }
    }
    ctx.set_fonts(fonts);
}

/// The executable is a console program so the command-line modes can print and
/// be waited for. Started from Explorer, Windows gives it a console of its own:
/// drop that one, but never a terminal the user launched us from.
#[cfg(target_os = "windows")]
pub(crate) fn release_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut processes = [0_u32; 2];
    // SAFETY: the buffer holds as many entries as its stated length.
    unsafe {
        if GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32) == 1 {
            FreeConsole();
        }
    }
}
