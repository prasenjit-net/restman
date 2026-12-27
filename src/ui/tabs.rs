//! The strip of open tabs.
use super::{
    describe,
    icons::{self, Icon},
    theme::{self, colors},
    widgets,
};
use crate::app::{Command, FileId, RestmanApp, Subject, Tab};
use eframe::egui::{
    self, Align2, DragAndDrop, Rect, ScrollArea, Sense, Ui, WidgetInfo, pos2,
    scroll_area::ScrollBarVisibility, vec2,
};

pub(crate) const HEIGHT: f32 = 37.0;

/// The index of the tab being dragged.
struct Dragged(usize);

pub(crate) fn show(ui: &mut Ui, app: &RestmanApp, commands: &mut Vec<Command>) {
    ScrollArea::horizontal()
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .auto_shrink(false)
        .show(ui, |ui| {
            widgets::row(ui, HEIGHT, |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                for (index, open) in app.tabs.iter().enumerate() {
                    tab(ui, app, index, open, commands);
                }
                ui.add_space(4.0);
                if widgets::icon_button(ui, Icon::Plus, "New tab").clicked() {
                    commands.push(Command::Add {
                        parent: None,
                        folder: false,
                    });
                }
            });
        });
}

fn unsaved(app: &RestmanApp, tab: &Tab) -> bool {
    match tab.subject {
        Subject::Draft(id) => app
            .dirty_files()
            .iter()
            .any(|(file, _)| *file == FileId::Draft(id)),
        _ => tab.edited,
    }
}

fn tab(ui: &mut Ui, app: &RestmanApp, index: usize, tab: &Tab, commands: &mut Vec<Command>) {
    let (method, name) = describe(app, &tab.subject);
    let active = index == app.active;
    // There is no italic; a smaller size sets previews apart.
    let font = theme::sans(if tab.preview { 12.0 } else { 13.0 });
    let name_width = widgets::text_width(ui, &name, font.clone()).min(150.0);
    let badge = match method.as_str() {
        "" => 22.0,
        method => {
            let method = theme::short_method(method);
            widgets::text_width(ui, method, theme::mono_bold(10.5)) + 7.0
        }
    };
    let size = vec2(12.0 + badge + name_width + 7.0 + 20.0 + 6.0, HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response
        .widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, active, format!("{name} tab")));
    if active && !ui.clip_rect().contains_rect(rect) && !response.hovered() {
        response.scroll_to_me(None);
    }
    let fill = if active {
        colors().editor
    } else {
        colors().side
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let color = match method.as_str() {
        "" => colors().accent,
        method => theme::method_color(method),
    };
    if active {
        let top = rect.with_max_y(rect.top() + 2.0);
        ui.painter().rect_filled(top, 0.0, color);
    } else if response.hovered() {
        theme::hovered(ui, rect, 0.0);
    }

    let center = rect.center().y;
    let left = rect.left() + 12.0;
    if method.is_empty() {
        let icon = match tab.subject {
            Subject::Environment(_) => Icon::Variables,
            Subject::Runner => Icon::Run,
            Subject::Load => Icon::Load,
            _ => Icon::Folder,
        };
        icons::paint(ui.painter(), pos2(left + 7.0, center), 14.0, icon, color);
    } else {
        widgets::method(ui, pos2(left, center), &method);
    }
    let ink = if active || response.hovered() {
        colors().ink
    } else {
        colors().dim
    };
    let at = pos2(left + badge, center);
    widgets::line(
        ui,
        at,
        Align2::LEFT_CENTER,
        &name,
        font,
        ink,
        name_width + 1.0,
    );

    let button = Rect::from_center_size(pos2(rect.right() - 16.0, center), vec2(20.0, 20.0));
    let close = ui.interact(button, response.id.with("close"), Sense::click());
    close.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("Close {name}")));
    if close.hovered() {
        ui.painter().rect_filled(button, 4.0, colors().hover);
    }
    if unsaved(app, tab) && !close.hovered() {
        ui.painter()
            .circle_filled(button.center(), 4.0, colors().accent);
    } else if active || response.hovered() || close.hovered() || close.has_focus() {
        icons::paint(ui.painter(), button.center(), 13.0, Icon::Cross, ink);
    }

    response.dnd_set_drag_payload(Dragged(index));
    if let Some(dragged) = response.dnd_hover_payload::<Dragged>()
        && dragged.0 != index
        && DragAndDrop::has_any_payload(ui.ctx())
    {
        let edge = rect.with_max_x(rect.left() + 2.0);
        ui.painter().rect_filled(edge, 0.0, colors().accent);
    }
    if let Some(dragged) = response.dnd_release_payload::<Dragged>()
        && dragged.0 != index
    {
        let from = dragged.0;
        commands.push(Command::MoveTab { from, to: index });
    }
    if close.clicked() || response.middle_clicked() {
        commands.push(Command::CloseTab(index));
    } else if response.clicked() {
        commands.push(Command::Activate(index));
    }
}
