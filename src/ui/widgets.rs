//! Small controls used all over the window.
use super::{
    icons::{self, Icon},
    theme::{self, colors},
};
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Id, Layout, Painter, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, text::LayoutJob, vec2,
};

/// Paint one line of text, cut off at `width`. Returns the space it takes.
pub(crate) fn line(
    ui: &Ui,
    at: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Rect {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let rect = align.anchor_size(at, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect
}

pub(crate) fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    let job = LayoutJob::simple_singleline(text.to_owned(), font, Color32::PLACEHOLDER);
    ui.fonts_mut(|fonts| fonts.layout_job(job)).size().x
}

/// A child that fills a part of the window, on its own background.
pub(crate) fn area<R>(
    ui: &mut Ui,
    name: &str,
    rect: Rect,
    fill: Color32,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.painter().rect_filled(rect, 0.0, fill);
    let builder = UiBuilder::new()
        .id_salt(name)
        .max_rect(rect)
        .layout(Layout::top_down(Align::Min));
    let mut child = ui.new_child(builder);
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    content(&mut child)
}

/// A row of a given height, laid out from its left.
pub(crate) fn row<R>(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), height);
    let layout = Layout::left_to_right(Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_size(size);
        content(ui)
    })
    .inner
}

/// Fill the rest of a [`row`] from its right.
pub(crate) fn rest<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(Layout::right_to_left(Align::Center), content)
        .inner
}

/// A circle that grows from where the button was pressed.
fn ripple(ui: &Ui, response: &Response, color: Color32) {
    const DURATION: f64 = 0.45;
    if !theme::is_lit() {
        return;
    }
    let id = response.id.with("ripple");
    let now = ui.input(|input| input.time);
    if response.clicked()
        && let Some(at) = response.interact_pointer_pos()
    {
        ui.data_mut(|data| data.insert_temp(id, (now, at)));
    }
    let Some((start, at)) = ui.data(|data| data.get_temp::<(f64, Pos2)>(id)) else {
        return;
    };
    let progress = ((now - start) / DURATION) as f32;
    if progress >= 1.0 {
        ui.data_mut(|data| data.remove::<(f64, Pos2)>(id));
        return;
    }
    let eased = 1.0 - (1.0 - progress).powi(3);
    ui.painter_at(response.rect).circle_filled(
        at,
        response.rect.width() * eased,
        color.gamma_multiply(0.28 * (1.0 - progress)),
    );
    ui.ctx().request_repaint();
}

/// A button that is only an icon, named by `action`.
pub(crate) fn icon_button(ui: &mut Ui, icon: Icon, action: &str) -> Response {
    toggle_button(ui, icon, action, false)
}

/// An icon that is lit while what it stands for is on.
pub(crate) fn toggle_button(ui: &mut Ui, icon: Icon, action: &str, on: bool) -> Response {
    sized_icon(ui, vec2(30.0, 28.0), 16.0, icon, action, on)
}

/// Smaller, for use inside rows.
pub(crate) fn small_icon(ui: &mut Ui, icon: Icon, action: &str) -> Response {
    sized_icon(ui, vec2(24.0, 22.0), 14.0, icon, action, false)
}

fn sized_icon(
    ui: &mut Ui,
    size: egui::Vec2,
    icon_size: f32,
    icon: Icon,
    action: &str,
    on: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), action.to_owned())
    });
    let hovered = response.hovered() || response.has_focus();
    if hovered {
        theme::hovered(ui, rect, 6.0);
    }
    let color = match (on, hovered) {
        (true, _) => colors().accent_text,
        (false, true) => colors().ink,
        (false, false) => colors().dim,
    };
    icons::paint(ui.painter(), rect.center(), icon_size, icon, color);
    ripple(ui, &response, color);
    response.on_hover_text(action)
}

/// A cross that removes or closes something, named by `action`.
pub(crate) fn close_button(ui: &mut Ui, action: &str) -> Response {
    small_icon(ui, Icon::Cross, action)
}

/// The one thing to do here.
pub(crate) fn primary(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let button = egui::Button::new(
        RichText::new(text)
            .font(theme::bold(13.0))
            .color(colors().on_accent),
    )
    .fill(colors().accent)
    .stroke(Stroke::NONE)
    .corner_radius(7);
    let response = ui.add_enabled(enabled, button);
    ripple(ui, &response, colors().on_accent);
    response
}

/// A big accented button that leans towards the pointer.
pub(crate) fn send_button(ui: &mut Ui, sending: bool, shortcut: &str) -> Response {
    let colors = colors();
    let label = if sending { "Cancel" } else { "Send" };
    let font = theme::bold(13.0);
    let text = text_width(ui, label, font.clone());
    let hint = text_width(ui, shortcut, theme::mono(11.0));
    let size = vec2(18.0 + text + 8.0 + hint + 16.0, 38.0);
    let (place, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.scope_id().with("send");
    let pull = ui
        .input(|input| input.pointer.hover_pos())
        .map(|pointer| pointer - place.center())
        .filter(|pull| theme::is_lit() && pull.x.abs() < size.x / 2.0 + 34.0 && pull.y.abs() < 46.0)
        .unwrap_or_default();
    let lean = |name: &str, by: f32| ui.ctx().animate_value_with_time(id.with(name), by, 0.12);
    let rect = place.translate(vec2(lean("x", pull.x * 0.09), lean("y", pull.y * 0.16)));
    // Clicks count where the button belongs as well as where it leans to.
    let response = ui.interact(rect.union(place), id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, label));
    let (fill, ink) = match (sending, response.hovered()) {
        (true, _) => (colors.raised, colors.ink),
        (false, true) => (colors.accent_hi, colors.on_accent),
        (false, false) => (colors.accent, colors.on_accent),
    };
    let shape = if response.is_pointer_button_down_on() {
        rect.shrink(1.0)
    } else {
        rect
    };
    ui.painter().rect_filled(shape, 8.0, fill);
    if response.has_focus() {
        let ring = Stroke::new(2.0, colors.ink);
        ui.painter()
            .rect_stroke(shape, 8.0, ring, StrokeKind::Inside);
    }
    if sending {
        line(
            ui,
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            ink,
            size.x,
        );
    } else {
        let at = pos2(rect.left() + 18.0, rect.center().y);
        line(ui, at, Align2::LEFT_CENTER, label, font, ink, size.x);
        let at = pos2(rect.right() - 16.0, rect.center().y);
        let faded = ink.gamma_multiply(0.75);
        line(
            ui,
            at,
            Align2::RIGHT_CENTER,
            shortcut,
            theme::mono(11.0),
            faded,
            size.x,
        );
    }
    ripple(ui, &response, ink);
    response
}

/// Pick one of a few values, side by side. Returns whether it changed.
pub(crate) fn segmented<T: Clone + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let font = |on| {
        if on {
            theme::bold(12.0)
        } else {
            theme::sans(12.0)
        }
    };
    // As wide as the bold text, so that nothing moves when picking.
    let widths: Vec<_> = options
        .iter()
        .map(|(_, name)| text_width(ui, name, font(true)) + 20.0)
        .collect();
    let size = vec2(widths.iter().sum(), 24.0);
    let (rect, whole) = ui.allocate_exact_size(size, Sense::hover());
    let mut changed = false;
    let mut left = rect.left();
    for (index, ((value, name), width)) in options.iter().zip(widths).enumerate() {
        let part = Rect::from_min_size(pos2(left, rect.top()), vec2(width, size.y));
        left += width;
        let response = ui.interact(part, whole.id.with(*name), Sense::click());
        let on = current == value;
        response.widget_info(|| {
            WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), on, *name)
        });
        let round = |here| if here { 5 } else { 0 };
        let corners = egui::CornerRadius {
            nw: round(index == 0),
            sw: round(index == 0),
            ne: round(index + 1 == options.len()),
            se: round(index + 1 == options.len()),
        };
        if on {
            ui.painter().rect_filled(part, corners, colors().selected);
        }
        if response.has_focus() {
            let ring = Stroke::new(1.5, colors().accent);
            ui.painter()
                .rect_stroke(part, corners, ring, StrokeKind::Inside);
        }
        let color = match (on, response.hovered()) {
            (true, _) => colors().accent_text,
            (false, true) => colors().ink,
            (false, false) => colors().dim,
        };
        let center = part.center();
        line(
            ui,
            center,
            Align2::CENTER_CENTER,
            name,
            font(on),
            color,
            width,
        );
        if response.clicked() && !on {
            *current = value.clone();
            changed = true;
        }
    }
    let border = Stroke::new(1.0, colors().line);
    ui.painter()
        .rect_stroke(rect, 6.0, border, StrokeKind::Inside);
    changed
}

/// Underlined headings to switch between sections. A heading's second part is
/// a short remark, such as a count.
pub(crate) fn sections<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    sections: &[(T, &str, String)],
    remark_color: Color32,
) {
    ui.spacing_mut().item_spacing.x = 2.0;
    for (section, name, remark) in sections {
        let on = current == section;
        let name_width = text_width(ui, name, theme::bold(13.0));
        let remark_width = match remark.is_empty() {
            true => 0.0,
            false => 6.0 + text_width(ui, remark, theme::sans(11.5)),
        };
        let size = vec2(18.0 + name_width + remark_width, 34.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, on, *name));
        let lit = on || response.hovered() || response.has_focus();
        let (font, color) = match (on, lit) {
            (true, _) => (theme::bold(13.0), colors().ink),
            (false, true) => (theme::sans(13.0), colors().ink),
            (false, false) => (theme::sans(13.0), colors().dim),
        };
        let center = rect.center().y;
        let left = rect.left() + 9.0;
        let at = pos2(left, center);
        line(ui, at, Align2::LEFT_CENTER, name, font, color, size.x);
        let at = pos2(left + name_width + 6.0, center + 0.5);
        let small = theme::sans(11.5);
        line(
            ui,
            at,
            Align2::LEFT_CENTER,
            remark,
            small,
            remark_color,
            size.x,
        );
        if on || response.has_focus() {
            let bar = Rect::from_min_max(
                pos2(left, rect.bottom() - 2.0),
                pos2(rect.right() - 9.0, rect.bottom()),
            );
            let corners = egui::CornerRadius {
                nw: 2,
                ne: 2,
                ..Default::default()
            };
            let color = if on { colors().accent } else { colors().faint };
            ui.painter().rect_filled(bar, corners, color);
        }
        if response.clicked() {
            *current = *section;
        }
    }
}

/// The strip above a pane, with a line under it.
pub(crate) fn strip(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let rect = row(ui, 35.0, |ui| {
        ui.add_space(8.0);
        content(ui);
        ui.max_rect()
    });
    let border = Stroke::new(1.0, colors().line);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, border);
}

/// An entry of a menu.
pub(crate) fn menu_item(
    ui: &mut Ui,
    enabled: bool,
    icon: Option<Icon>,
    text: &str,
    shortcut: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let font = theme::sans(13.0);
    let width = 36.0 + text_width(ui, text, font.clone()) + 24.0;
    let hint = theme::mono(11.0);
    let width = (width + text_width(ui, shortcut, hint.clone()) + 10.0).max(190.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), sense);
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, text));
    if enabled && (response.hovered() || response.has_focus()) {
        ui.painter().rect_filled(rect, 5.0, colors().selected);
    }
    let fade = if enabled { 1.0 } else { 0.45 };
    let ink = colors().ink.gamma_multiply(fade);
    let center = rect.center().y;
    if let Some(icon) = icon {
        let at = pos2(rect.left() + 18.0, center);
        icons::paint(ui.painter(), at, 15.0, icon, ink);
    }
    let at = pos2(rect.left() + 36.0, center);
    line(ui, at, Align2::LEFT_CENTER, text, font, ink, width);
    let at = pos2(rect.right() - 10.0, center);
    let faint = colors().faint;
    line(ui, at, Align2::RIGHT_CENTER, shortcut, hint, faint, width);
    if response.clicked() {
        ui.close();
    }
    response
}

/// A border that can be dragged. `rect` is where it can be grabbed.
pub(crate) fn grip(ui: &Ui, name: &str, rect: Rect, upright: bool) -> Response {
    let id = Id::unique(("grip", name));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let icon = if upright {
        CursorIcon::ResizeHorizontal
    } else {
        CursorIcon::ResizeVertical
    };
    let response = response.on_hover_and_drag_cursor(icon);
    let shown = ui
        .ctx()
        .animate_bool_with_time(id, response.hovered() || response.dragged(), 0.12);
    if shown > 0.0 {
        let center = rect.center();
        let bar = if upright {
            Rect::from_center_size(center, vec2(2.0, rect.height()))
        } else {
            Rect::from_center_size(center, vec2(rect.width(), 2.0))
        };
        let color = colors().accent.gamma_multiply(shown);
        ui.painter().rect_filled(bar, 0.0, color);
    }
    response
}

/// Says why there is nothing here, in the middle of the space left.
pub(crate) fn empty(ui: &mut Ui, title: &str, text: &str, buttons: impl FnOnce(&mut Ui)) {
    let height = ui.available_height();
    ui.vertical_centered(|ui| {
        ui.add_space((height * 0.42 - 34.0).max(8.0));
        // Never wider than a narrow panel, where the text has to wrap.
        ui.set_max_width((ui.available_width() - 28.0).clamp(0.0, 400.0));
        if !title.is_empty() {
            let title = RichText::new(title).font(theme::bold(16.0));
            ui.label(title.color(colors().ink));
            ui.add_space(5.0);
        }
        ui.label(RichText::new(text).color(colors().dim));
        ui.add_space(14.0);
        buttons(ui);
    });
}

/// The square of a checkbox, filled with the accent color while on.
pub(crate) fn tick(ui: &Ui, center: Pos2, on: bool, response: &Response) {
    let painter = ui.painter();
    let square = Rect::from_center_size(center, vec2(14.0, 14.0));
    if on {
        painter.rect_filled(square, 3.0, colors().accent);
        let points = [vec2(-3.4, 0.2), vec2(-1.0, 2.7), vec2(3.6, -2.6)];
        let points = points.map(|point| center + point).to_vec();
        let stroke = Stroke::new(1.8, colors().on_accent);
        painter.add(egui::Shape::line(points, stroke));
    } else {
        let color = if response.hovered() {
            colors().accent_text
        } else {
            colors().faint
        };
        painter.rect_stroke(square, 3.0, Stroke::new(1.0, color), StrokeKind::Inside);
    }
    if response.has_focus() {
        let ring = Stroke::new(1.5, colors().accent_text);
        painter.rect_stroke(square.expand(2.5), 4.0, ring, StrokeKind::Outside);
    }
}

/// A checkbox with its text.
pub(crate) fn checkbox(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = (22.0 + text_width(ui, text, font.clone())).min(ui.available_width());
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, true, *on, text));
    tick(ui, rect.left_center() + vec2(7.0, 0.0), *on, &response);
    let at = rect.left_center() + vec2(22.0, 0.0);
    let color = if *on { colors().ink } else { colors().dim };
    line(ui, at, Align2::LEFT_CENTER, text, font, color, width - 22.0);
    response
}

/// A label on a tinted background.
pub(crate) fn badge(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = theme::bold(12.0);
    let size = vec2(text_width(ui, text, font.clone()) + 18.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter()
        .rect_filled(rect, 5.0, color.gamma_multiply(0.17));
    let center = rect.center();
    line(ui, center, Align2::CENTER_CENTER, text, font, color, size.x);
    response
}

/// A colored method name in a column of its own.
pub(crate) fn method(ui: &Ui, at: Pos2, method: &str) {
    ui.painter().text(
        at,
        Align2::LEFT_CENTER,
        theme::short_method(method),
        theme::mono_bold(10.5),
        theme::method_color(method),
    );
}

/// The arrow of something that opens, turning as it does.
pub(crate) fn caret(ui: &Ui, painter: &Painter, center: Pos2, id: Id, open: bool, color: Color32) {
    let turn = ui.ctx().animate_bool_with_time(id, open, 0.12) * std::f32::consts::FRAC_PI_2;
    let turned = egui::emath::Rot2::from_angle(turn);
    let points = [vec2(-1.7, -3.2), vec2(1.7, 0.0), vec2(-1.7, 3.2)];
    painter.add(egui::Shape::line(
        points.map(|point| center + turned * point).to_vec(),
        Stroke::new(1.3, color),
    ));
}

/// How a shortcut is written on this platform.
pub(crate) fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}
