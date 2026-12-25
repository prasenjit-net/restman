//! Colors, type sizes and widget states, taken from Lumen's dark theme.
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontId, Frame, Painter, Pos2, Response, Sense, Shadow,
    Stroke, TextStyle, ThemePreference, Ui, WidgetInfo, vec2,
};

pub(crate) const META_SIZE: f32 = 11.0;

pub(crate) const BG: Color32 = Color32::from_rgb(30, 30, 30);
pub(crate) const PANEL: Color32 = Color32::from_rgb(37, 37, 38);
pub(crate) const CANVAS: Color32 = Color32::from_gray(24);
pub(crate) const STATUS: Color32 = Color32::from_rgb(0, 122, 204);
pub(crate) const ACTIVE: Color32 = Color32::from_rgb(4, 57, 94);
pub(crate) const TEXT: Color32 = Color32::from_rgb(204, 204, 204);
pub(crate) const MUTED: Color32 = Color32::from_rgb(157, 157, 157);
pub(crate) const HOVER: Color32 = Color32::from_rgb(43, 43, 43);
pub(crate) const ERROR: Color32 = Color32::from_rgb(244, 135, 113);
pub(crate) const BRIGHT: Color32 = Color32::from_rgb(235, 235, 235);
pub(crate) const FAINT: Color32 = Color32::from_rgb(105, 105, 105);
pub(crate) const GOOD: Color32 = Color32::from_rgb(137, 209, 133);
pub(crate) const REFERENCE: Color32 = Color32::from_rgb(229, 168, 91);
pub(crate) const INPUT_DARK: Color32 = Color32::from_rgb(24, 24, 24);
const BORDER: Color32 = Color32::from_rgb(43, 43, 43);
const FLOAT_BORDER: Color32 = Color32::from_rgb(69, 69, 69);
const INPUT: Color32 = Color32::from_rgb(49, 49, 49);
const BUTTON: Color32 = Color32::from_rgb(58, 61, 65);
const BUTTON_HOVER: Color32 = Color32::from_rgb(70, 73, 78);
const BUTTON_PRESSED: Color32 = Color32::from_rgb(44, 47, 51);

/// A pane with the shared rounded corners.
pub(crate) fn surface(fill: Color32) -> Frame {
    Frame::new().fill(fill).corner_radius(CornerRadius::same(5))
}

/// A cross that removes or closes something, named by `action`.
pub(crate) fn close_button(ui: &mut Ui, action: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 22.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, action));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 3.0, HOVER);
    }
    cross(ui.painter(), rect.center());
    response.on_hover_text(action)
}

pub(crate) fn cross(painter: &Painter, center: Pos2) {
    let stroke = Stroke::new(1.2, MUTED);
    for corner in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
        painter.line_segment([center - corner, center + corner], stroke);
    }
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
    match level {
        "error" => ERROR,
        "warn" => REFERENCE,
        "request" | "debug" => MUTED,
        "sent" => BRIGHT,
        _ => TEXT,
    }
}

pub(crate) fn status_color(status: u16) -> Color32 {
    match status {
        200..=299 => GOOD,
        300..=399 => Color32::from_rgb(117, 190, 255),
        400.. => ERROR,
        _ => MUTED,
    }
}

/// A method in at most five letters.
pub(crate) fn short_method(method: &str) -> &str {
    match method {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        other => other,
    }
}

pub(crate) fn method_color(method: &str) -> Color32 {
    match method {
        "GET" => Color32::from_rgb(137, 209, 133),
        "POST" => Color32::from_rgb(220, 190, 90),
        "PUT" => Color32::from_rgb(117, 190, 255),
        "PATCH" => Color32::from_rgb(197, 134, 192),
        "DELETE" => ERROR,
        _ => MUTED,
    }
}

pub(crate) fn configure_ui(ctx: &Context) {
    ctx.set_theme(ThemePreference::Dark);
    let mut style = egui::Style {
        visuals: visuals(),
        ..Default::default()
    };
    style.spacing.item_spacing = vec2(6.0, 0.0);
    style.spacing.button_padding = vec2(8.0, 2.0);
    style.spacing.interact_size = vec2(20.0, 22.0);
    style.interaction.resize_grab_radius_side = 5.0;
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(META_SIZE)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(12.5)),
        (TextStyle::Heading, FontId::proportional(18.0)),
        (TextStyle::Monospace, FontId::monospace(13.5)),
    ]
    .into();
    ctx.set_style_of(egui::Theme::Dark, style);
}

fn visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, FLOAT_BORDER);
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.menu_corner_radius = CornerRadius::same(5);
    let shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    visuals.window_shadow = shadow;
    visuals.popup_shadow = shadow;
    visuals.selection.bg_fill = ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0, TEXT);
    visuals.text_edit_bg_color = Some(INPUT);
    visuals.extreme_bg_color = BG;
    visuals.weak_text_color = Some(MUTED);
    visuals.hyperlink_color = STATUS;
    visuals.error_fg_color = ERROR;
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.bg_fill = INPUT;
        widget.weak_bg_fill = Color32::TRANSPARENT;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0, TEXT);
        widget.corner_radius = CornerRadius::same(3);
        widget.expansion = 0.0;
    }
    widgets.noninteractive.fg_stroke.color = MUTED;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.inactive.weak_bg_fill = BUTTON;
    widgets.hovered.bg_fill = HOVER;
    widgets.hovered.weak_bg_fill = BUTTON_HOVER;
    widgets.active.bg_fill = ACTIVE;
    widgets.active.weak_bg_fill = BUTTON_PRESSED;
    widgets.open.bg_fill = ACTIVE;
    widgets.open.weak_bg_fill = ACTIVE;
    visuals
}
