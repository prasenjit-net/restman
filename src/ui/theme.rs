//! Colors, fonts and widget states, in a dark and a light variant.
use crate::settings::{Appearance, ThemeChoice};
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontFamily, FontId, Frame, Margin, Mesh, Painter, Pos2,
    Rect, Response, Shadow, Shape, Stroke, TextStyle, Theme, ThemePreference, Ui, vec2,
};
use std::{cell::Cell, sync::LazyLock};

pub(crate) struct Palette {
    /// Title bar, activity bar, tab strip and status bar.
    pub(crate) chrome: Color32,
    pub(crate) side: Color32,
    pub(crate) editor: Color32,
    pub(crate) raised: Color32,
    pub(crate) line: Color32,
    pub(crate) ink: Color32,
    pub(crate) dim: Color32,
    pub(crate) faint: Color32,
    pub(crate) accent: Color32,
    pub(crate) accent_hi: Color32,
    pub(crate) on_accent: Color32,
    pub(crate) accent_text: Color32,
    pub(crate) hover: Color32,
    pub(crate) selected: Color32,
    /// The light around the pointer, on dividers, on rows and on everything.
    halo: Color32,
    wash: Color32,
    lamp: Color32,
    get: Color32,
    post: Color32,
    put: Color32,
    patch: Color32,
    delete: Color32,
    pub(crate) key: Color32,
    pub(crate) string: Color32,
    pub(crate) number: Color32,
    pub(crate) keyword: Color32,
    pub(crate) comment: Color32,
    pub(crate) ok: Color32,
    pub(crate) bad: Color32,
    /// The phases of a request: lookup, connect, TLS, waiting, download.
    pub(crate) phases: [Color32; 5],
    shadow: Color32,
}

fn hex(value: u32) -> Color32 {
    let [_, red, green, blue] = value.to_be_bytes();
    Color32::from_rgb(red, green, blue)
}

fn clear(value: u32, alpha: f32) -> Color32 {
    hex(value).gamma_multiply(alpha)
}

static DARK: LazyLock<Palette> = LazyLock::new(|| Palette {
    chrome: hex(0x131c25),
    side: hex(0x17222c),
    editor: hex(0x1c2833),
    raised: hex(0x253542),
    line: hex(0x2d3e4c),
    ink: hex(0xe4ecf2),
    dim: hex(0xa0b1be),
    faint: hex(0x8295a4),
    accent: hex(0xffb938),
    accent_hi: hex(0xffcb6b),
    on_accent: hex(0x211500),
    accent_text: hex(0xffc45c),
    hover: clear(0xa0c3dc, 0.09),
    selected: clear(0xffb938, 0.13),
    halo: clear(0xffc45c, 0.75),
    wash: clear(0xb4d7f0, 0.10),
    lamp: clear(0x96cdf0, 0.085),
    get: hex(0x5fd3a0),
    post: hex(0x74b9ff),
    put: hex(0xc6a6ff),
    patch: hex(0xf5a3d2),
    delete: hex(0xff8d80),
    key: hex(0x8fc7ff),
    string: hex(0xa5dca0),
    number: hex(0xffc27a),
    keyword: hex(0xd3acff),
    comment: hex(0x8295a4),
    ok: hex(0x5fd3a0),
    bad: hex(0xff8d80),
    phases: [0x5b7d97, 0x6f9fc0, 0x8bbbd9, 0xffb938, 0x5fd3a0].map(hex),
    shadow: clear(0x03090e, 0.55),
});

static LIGHT: LazyLock<Palette> = LazyLock::new(|| Palette {
    chrome: hex(0xdce5ec),
    side: hex(0xeaf0f4),
    editor: hex(0xfcfdfe),
    raised: hex(0xffffff),
    line: hex(0xc6d2dc),
    ink: hex(0x15232d),
    dim: hex(0x455a69),
    faint: hex(0x5b7080),
    accent: hex(0xffb42e),
    accent_hi: hex(0xffc65c),
    on_accent: hex(0x211500),
    accent_text: hex(0x875000),
    hover: clear(0x1e4664, 0.07),
    selected: clear(0xffb42e, 0.24),
    halo: clear(0xd68200, 0.8),
    wash: clear(0x145a8c, 0.07),
    lamp: clear(0xffb028, 0.10),
    get: hex(0x0a7547),
    post: hex(0x0a5fbf),
    put: hex(0x6b3fc4),
    patch: hex(0xa32a77),
    delete: hex(0xbd2e1c),
    key: hex(0x0a5a9c),
    string: hex(0x1c6b2c),
    number: hex(0x9a4b00),
    keyword: hex(0x7335b8),
    comment: hex(0x5b7080),
    ok: hex(0x0a7547),
    bad: hex(0xbd2e1c),
    phases: [0x8aa5b8, 0x6592b0, 0x3f78a0, 0xf0a21a, 0x1b9a63].map(hex),
    shadow: clear(0x1c3448, 0.24),
});

#[derive(Clone, Copy)]
struct Current {
    light: bool,
    row_height: f32,
    glow: bool,
}

thread_local! {
    /// What the window being drawn uses. Widgets are far from the settings.
    static CURRENT: Cell<Current> = const {
        Cell::new(Current { light: false, row_height: 28.0, glow: true })
    };
}

pub(crate) fn colors() -> &'static Palette {
    if is_light() { &LIGHT } else { &DARK }
}

/// The colors of the app, for a page outside of it.
pub(crate) fn palette(light: bool) -> &'static Palette {
    if light { &LIGHT } else { &DARK }
}

pub(crate) fn is_light() -> bool {
    CURRENT.get().light
}

/// Height of rows in lists and trees.
pub(crate) fn row_height() -> f32 {
    CURRENT.get().row_height
}

/// Whether things react to the pointer coming near.
pub(crate) fn is_lit() -> bool {
    CURRENT.get().glow
}

/// Apply the settings to the frame about to be drawn.
pub(crate) fn begin_frame(ctx: &Context, appearance: &Appearance) {
    let preference = match appearance.theme {
        ThemeChoice::System => ThemePreference::System,
        ThemeChoice::Light => ThemePreference::Light,
        ThemeChoice::Dark => ThemePreference::Dark,
    };
    if ctx.options(|options| options.theme_preference) != preference {
        ctx.set_theme(preference);
    }
    CURRENT.set(Current {
        light: ctx.theme() == Theme::Light,
        row_height: if appearance.roomy { 34.0 } else { 28.0 },
        glow: appearance.pointer_light,
    });
}

pub(crate) const BOLD: &str = "bold";
pub(crate) const MONO_BOLD: &str = "mono-bold";

pub(crate) fn sans(size: f32) -> FontId {
    FontId::proportional(size)
}

pub(crate) fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub(crate) fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub(crate) fn mono_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MONO_BOLD.into()))
}

/// Name a control that shows no label of its own, for screen readers.
pub(crate) fn named(response: Response, name: &str) -> Response {
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(name));
    response
}

/// For console output.
pub(crate) fn level_color(level: &str) -> Color32 {
    let colors = colors();
    match level {
        "error" => colors.bad,
        "warn" => colors.number,
        "request" | "debug" => colors.dim,
        _ => colors.ink,
    }
}

pub(crate) fn status_color(status: u16) -> Color32 {
    let colors = colors();
    match status {
        200..=299 => colors.ok,
        300..=399 => colors.post,
        400.. => colors.bad,
        _ => colors.dim,
    }
}

/// A method in at most four letters, where that is possible.
pub(crate) fn short_method(method: &str) -> &str {
    match method {
        "DELETE" => "DEL",
        "PATCH" => "PTCH",
        "OPTIONS" => "OPT",
        other => other,
    }
}

pub(crate) fn method_color(method: &str) -> Color32 {
    let colors = colors();
    match method {
        "GET" => colors.get,
        "POST" => colors.post,
        "PUT" => colors.put,
        "PATCH" => colors.patch,
        "DELETE" => colors.delete,
        _ => colors.dim,
    }
}

/// `top` over `bottom`, for a share of it.
pub(crate) fn mix(top: Color32, bottom: Color32, share: f32) -> Color32 {
    bottom.lerp_to_gamma(top, share)
}

/// A light that fades with the distance from its center.
fn light(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    const STEPS: u32 = 48;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for step in 0..STEPS {
        let angle = std::f32::consts::TAU * step as f32 / STEPS as f32;
        let edge = center + radius * egui::Vec2::angled(angle);
        mesh.colored_vertex(edge, Color32::TRANSPARENT);
        mesh.add_triangle(0, step + 1, (step + 1) % STEPS + 1);
    }
    painter.add(Shape::mesh(mesh));
}

fn pointer(ctx: &Context) -> Option<Pos2> {
    is_lit()
        .then(|| ctx.input(|input| input.pointer.hover_pos()))
        .flatten()
}

/// The backplate the panes sit on. It shows between them as dividers, which
/// brighten near the pointer.
pub(crate) fn backplate(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, 0.0, colors().line);
    if let Some(pointer) = pointer(ui.ctx()) {
        light(ui.painter(), pointer, 280.0, colors().halo);
    }
}

/// The soft light over every pane, to be painted after them.
pub(crate) fn lamp(ui: &Ui) {
    if let Some(pointer) = pointer(ui.ctx()) {
        light(ui.painter(), pointer, 340.0, colors().lamp);
    }
}

/// The background of a row or button under the pointer.
pub(crate) fn hovered(ui: &Ui, rect: Rect, radius: f32) {
    let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, radius, colors().hover);
    if let Some(pointer) = pointer(ui.ctx()).filter(|_| radius == 0.0) {
        light(&painter, pointer, 130.0, colors().wash);
    }
}

/// Top to bottom, from one color to another.
pub(crate) fn gradient(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

/// The frame of dialogs and other things floating above the window.
pub(crate) fn floating(margin: impl Into<Margin>) -> Frame {
    let colors = colors();
    Frame::new()
        .fill(colors.raised)
        .stroke(Stroke::new(1.0, colors.line))
        .corner_radius(12)
        .shadow(shadow(colors))
        .inner_margin(margin)
}

fn shadow(colors: &Palette) -> Shadow {
    Shadow {
        offset: [0, 14],
        blur: 40,
        spread: 0,
        color: colors.shadow,
    }
}

pub(crate) fn configure_ui(ctx: &Context) {
    for (theme, colors) in [(Theme::Dark, &*DARK), (Theme::Light, &*LIGHT)] {
        let mut style = egui::Style {
            visuals: visuals(theme, colors),
            ..Default::default()
        };
        style.spacing.item_spacing = vec2(8.0, 0.0);
        style.spacing.button_padding = vec2(10.0, 3.0);
        style.spacing.interact_size = vec2(20.0, 28.0);
        style.spacing.menu_margin = Margin::same(5);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.spacing.scroll.floating_allocated_width = 0.0;
        style.spacing.combo_height = 320.0;
        style.interaction.tooltip_delay = 0.38;
        style.text_styles = [
            (TextStyle::Small, sans(11.5)),
            (TextStyle::Body, sans(13.0)),
            (TextStyle::Button, sans(13.0)),
            (TextStyle::Heading, bold(17.0)),
            (TextStyle::Monospace, mono(12.5)),
        ]
        .into();
        ctx.set_style_of(theme, style);
    }
}

fn visuals(theme: Theme, colors: &Palette) -> egui::Visuals {
    let mut visuals = theme.default_visuals();
    visuals.panel_fill = colors.editor;
    visuals.window_fill = colors.raised;
    visuals.window_stroke = Stroke::new(1.0, colors.line);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(9);
    visuals.window_shadow = shadow(colors);
    visuals.popup_shadow = shadow(colors);
    visuals.selection.bg_fill = colors.selected;
    visuals.selection.stroke = Stroke::new(1.0, colors.accent_text);
    visuals.text_edit_bg_color = Some(colors.side);
    visuals.extreme_bg_color = colors.side;
    visuals.faint_bg_color = colors.hover;
    visuals.weak_text_color = Some(colors.faint);
    visuals.hyperlink_color = colors.accent_text;
    visuals.error_fg_color = colors.bad;
    visuals.text_cursor.stroke = Stroke::new(1.5, colors.accent_text);
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.bg_fill = colors.raised;
        widget.weak_bg_fill = colors.raised;
        widget.bg_stroke = Stroke::new(1.0, colors.line);
        widget.fg_stroke = Stroke::new(1.0, colors.ink);
        widget.corner_radius = CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    widgets.noninteractive.fg_stroke.color = colors.dim;
    widgets.hovered.bg_stroke.color = colors.accent_text;
    widgets.active.bg_stroke.color = colors.accent;
    widgets.active.weak_bg_fill = colors.side;
    widgets.open.bg_stroke.color = colors.accent_text;
    visuals
}
