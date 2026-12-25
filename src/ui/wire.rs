//! The wire between a request and its response: it divides them, shows that
//! something is on its way, and afterwards where the time went.
use super::{
    icons::{self, Icon},
    theme::{self, colors},
};
use crate::{
    app::{Command, Tab},
    workspace::Layout,
};
use eframe::egui::{self, CursorIcon, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use restman_engine::Timings;
use std::time::Duration;

const THICKNESS: f32 = 36.0;
const PHASES: [&str; 5] = [
    "Finding the server",
    "Connecting",
    "Securing (TLS)",
    "Waiting for the server",
    "Downloading",
];

/// Places for the request, the wire and the response.
pub(crate) fn split(space: Rect, layout: &Layout) -> (Rect, Rect, Rect) {
    let share = layout.split.clamp(0.12, 0.82);
    if layout.across {
        let least = 220.0_f32.min((space.width() - THICKNESS).max(0.0) / 2.0);
        let left = (space.width() * share)
            .min(space.width() - THICKNESS - least)
            .max(least)
            .round();
        let wire = Rect::from_min_size(
            pos2(space.left() + left, space.top()),
            vec2(THICKNESS, space.height()),
        );
        (
            space.with_max_x(wire.left()),
            wire,
            space.with_min_x(wire.right()),
        )
    } else {
        let least = 70.0_f32.min((space.height() - THICKNESS).max(0.0) / 2.0);
        let top = (space.height() * share)
            .min(space.height() - THICKNESS - least)
            .max(least)
            .round();
        let wire = Rect::from_min_size(
            pos2(space.left(), space.top() + top),
            vec2(space.width(), THICKNESS),
        );
        (
            space.with_max_y(wire.top()),
            wire,
            space.with_min_y(wire.bottom()),
        )
    }
}

fn phases(timings: &Timings) -> [Duration; 5] {
    [
        timings.dns,
        timings.connect,
        timings.tls,
        timings.first_byte,
        timings.download,
    ]
}

/// Moves along the wire, whichever way it runs.
struct Track {
    rect: Rect,
    across: bool,
}

impl Track {
    fn length(&self) -> f32 {
        if self.across {
            self.rect.height()
        } else {
            self.rect.width()
        }
    }

    /// From one distance to another, `thickness` thick.
    fn piece(&self, from: f32, to: f32, thickness: f32) -> Rect {
        let half = thickness / 2.0;
        let (rect, center) = (self.rect, self.rect.center());
        if self.across {
            Rect::from_x_y_ranges(
                center.x - half..=center.x + half,
                rect.top() + from..=rect.top() + to,
            )
        } else {
            Rect::from_x_y_ranges(
                rect.left() + from..=rect.left() + to,
                center.y - half..=center.y + half,
            )
        }
    }
}

/// Only what can be dragged, with nothing on it.
pub(crate) fn divider(
    ui: &mut Ui,
    rect: Rect,
    space: Rect,
    layout: &mut Layout,
    commands: &mut Vec<Command>,
) {
    let across = layout.across;
    let handle = ui.interact(rect, Id::unique("wire"), Sense::click_and_drag());
    let handle = handle.on_hover_and_drag_cursor(if across {
        CursorIcon::ResizeHorizontal
    } else {
        CursorIcon::ResizeVertical
    });
    if handle.double_clicked() {
        layout.split = Layout::default().split;
        commands.push(Command::KeepLayout);
    } else if handle.dragged()
        && let Some(at) = handle.interact_pointer_pos()
    {
        let share = if across {
            (at.x - space.left() - THICKNESS / 2.0) / space.width()
        } else {
            (at.y - space.top() - THICKNESS / 2.0) / space.height()
        };
        layout.split = share.clamp(0.12, 0.82);
    } else if handle.drag_stopped() {
        commands.push(Command::KeepLayout);
    }

    let fill = if handle.hovered() || handle.dragged() {
        colors().raised
    } else {
        colors().side
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let line = Stroke::new(1.0, colors().line);
    if across {
        ui.painter().vline(rect.left() + 0.5, rect.y_range(), line);
        ui.painter().vline(rect.right() - 0.5, rect.y_range(), line);
    } else {
        ui.painter().hline(rect.x_range(), rect.top() + 0.5, line);
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - 0.5, line);
    }
    let grab = if across {
        pos2(rect.center().x, rect.bottom() - 22.0)
    } else {
        pos2(rect.right() - 24.0, rect.center().y)
    };
    paint_grab(ui, grab, across);
}

pub(crate) fn show(
    ui: &mut Ui,
    rect: Rect,
    space: Rect,
    tab: &Tab,
    layout: &mut Layout,
    commands: &mut Vec<Command>,
) {
    divider(ui, rect, space, layout, commands);
    let across = layout.across;
    let timings = match (&tab.pending, &tab.reply) {
        (None, Some(reply)) => reply.response.as_ref().map(|response| &response.timings),
        _ => None,
    };
    let (text, strong) = match (&tab.pending, &tab.reply, timings) {
        (Some(pending), ..) => {
            let seconds = pending.started.elapsed().as_secs_f32();
            (format!("Sending… {seconds:.1} s"), false)
        }
        (_, _, Some(timings)) => (format!("{} ms", timings.total.as_millis()), true),
        (_, Some(reply), _) if reply.skipped => ("Skipped".into(), false),
        (_, Some(_), _) => ("Failed".into(), false),
        _ => ("Ready".into(), false),
    };
    let (font, color) = if strong {
        (theme::bold(12.0), colors().ink)
    } else {
        (theme::sans(12.0), colors().dim)
    };
    let galley = ui.fonts_mut(|fonts| fonts.layout_no_wrap(text, font, color));
    let label = galley.size();
    let track = if across {
        let at = pos2(rect.center().x + label.y / 2.0, rect.top() + 12.0);
        let shape =
            egui::epaint::TextShape::new(at, galley, color).with_angle(std::f32::consts::FRAC_PI_2);
        ui.painter().add(shape);
        Rect::from_min_max(
            pos2(rect.left(), rect.top() + 12.0 + label.x + 12.0),
            pos2(rect.right(), rect.bottom() - 44.0),
        )
    } else {
        let at = pos2(rect.left() + 16.0, rect.center().y - label.y / 2.0);
        ui.painter().galley(at, galley, color);
        Rect::from_min_max(
            pos2(rect.left() + 16.0 + label.x + 12.0, rect.top()),
            pos2(rect.right() - 44.0, rect.bottom()),
        )
    };
    let track = Track {
        rect: track,
        across,
    };
    if track.length() > 60.0 {
        segments(ui, &track, tab, timings);
    }
}

fn paint_grab(ui: &Ui, center: Pos2, across: bool) {
    if across {
        for x in [-1.5, 1.5] {
            let range = center.y - 4.0..=center.y + 4.0;
            let line = Stroke::new(1.45, colors().faint);
            ui.painter().vline(center.x + x, range, line);
        }
    } else {
        icons::paint(ui.painter(), center, 16.0, Icon::Grab, colors().faint);
    }
}

fn segments(ui: &mut Ui, track: &Track, tab: &Tab, timings: Option<&Timings>) {
    const GAP: f32 = 3.0;
    let id = Id::unique(("wire", tab.id));
    // Fills up when a response has come in.
    let filled = ui.ctx().animate_bool_with_time(
        id,
        timings.is_some(),
        if timings.is_some() { 0.35 } else { 0.0 },
    );
    let durations = timings.map(phases);
    // Without any times yet, an ordinary request's proportions.
    let times = durations.map_or([4.0, 12.0, 21.0, 96.0, 9.0], |durations| {
        durations.map(|time| time.as_secs_f32() * 1000.0)
    });
    let total: f32 = times.iter().sum::<f32>().max(0.001);
    let shares = times.map(|time| time.max(total * 0.05));
    let sum: f32 = shares.iter().sum();
    let length = track.length() - GAP * 4.0;
    let mut from = 0.0;
    let mut reached = filled * track.length();
    for (index, share) in shares.iter().enumerate() {
        let to = from + length * share / sum;
        let reach = track.piece(from, to, 22.0);
        let mut thickness = 6.0;
        if let Some(durations) = &durations {
            let response = ui.interact(reach, id.with(index), Sense::hover());
            let grown = ui
                .ctx()
                .animate_bool_with_time(response.id, response.hovered(), 0.15);
            thickness += 8.0 * grown;
            let time = durations[index];
            let time = if time.is_zero() {
                "not needed".into()
            } else {
                format!("{:.1} ms", time.as_secs_f64() * 1000.0)
            };
            response.on_hover_text(format!("{}: {time}", PHASES[index]));
        }
        let piece = track.piece(from, to, thickness);
        ui.painter().rect_filled(piece, 3.0, colors().line);
        let end = to.min(from + reached.max(0.0));
        if timings.is_some() && end > from {
            let piece = track.piece(from, end, thickness);
            ui.painter().rect_filled(piece, 3.0, colors().phases[index]);
        }
        reached -= to - from + GAP;
        from = to + GAP;
    }
    if tab.pending.is_some() {
        // How far along it is cannot be known, so this only shows life.
        let time = ui.input(|input| input.time) as f32;
        let swing = 0.5 - 0.5 * (time * 2.4).cos();
        let at = track.piece(0.0, 2.0 * swing * track.length(), 6.0).center();
        let halo = colors().accent.gamma_multiply(0.28);
        ui.painter().circle_filled(at, 11.0, halo);
        ui.painter().circle_filled(at, 6.0, colors().accent);
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// A wire with nothing on it, for when no request is open.
pub(crate) fn sketch(ui: &Ui, center: Pos2) {
    let color = colors().faint;
    let line = |points: Vec<Vec2>, color| {
        let points: Vec<_> = points.into_iter().map(|point| center + point).collect();
        ui.painter()
            .add(Shape::line(points, Stroke::new(3.0, color)));
    };
    let bend = (0..=16).map(|step| {
        let part = step as f32 / 16.0;
        let ease = part * part * (3.0 - 2.0 * part);
        vec2(-24.0 + 48.0 * part, 10.0 - 20.0 * ease)
    });
    let ends = [vec2(-60.0, 10.0)].into_iter();
    line(ends.chain(bend).chain([vec2(60.0, -10.0)]).collect(), color);
    let faded = color.gamma_multiply(0.5);
    line(vec![vec2(-60.0, -10.0), vec2(-36.0, -10.0)], faded);
    line(vec![vec2(36.0, 10.0), vec2(60.0, 10.0)], faded);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_keep_some_room() {
        for size in [vec2(300.0, 160.0), vec2(1200.0, 700.0)] {
            let space = Rect::from_min_size(Pos2::ZERO, size);
            for (across, split) in [(false, 0.0), (false, 1.0), (true, 0.0), (true, 1.0)] {
                let layout = Layout {
                    across,
                    split,
                    ..Layout::default()
                };
                let (request, wire, response) = super::split(space, &layout);
                for part in [request, wire, response] {
                    assert!(space.contains_rect(part), "{part:?} in {space:?}");
                    assert!(part.width() >= 36.0 && part.height() >= 36.0);
                }
            }
        }
    }
}
