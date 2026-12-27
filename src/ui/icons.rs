//! Line icons, drawn on a grid of 16 by 16.
use eframe::egui::{Color32, Painter, Pos2, Shape, Stroke, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Bottom,
    Box,
    Check,
    Chevron,
    Clock,
    Code,
    Columns,
    Copy,
    Cross,
    Dots,
    Down,
    Download,
    Folder,
    Gear,
    Grab,
    Left,
    Load,
    Moon,
    Pen,
    Plus,
    Prompt,
    Rows,
    Run,
    Save,
    Search,
    Sun,
    Trash,
    Up,
    Variables,
    Warning,
}

enum Part {
    Line(&'static [(f32, f32)]),
    Closed(&'static [(f32, f32)]),
    Circle(f32, f32, f32),
    Dot(f32, f32),
}
use Part::{Circle, Closed, Dot, Line};

fn parts(icon: Icon) -> &'static [Part] {
    match icon {
        Icon::Bottom => &[FRAME, Line(&[(2.0, 9.5), (14.0, 9.5)])],
        Icon::Box => &[
            Closed(&[
                (8.0, 1.8),
                (13.5, 4.8),
                (13.5, 11.2),
                (8.0, 14.2),
                (2.5, 11.2),
                (2.5, 4.8),
            ]),
            Line(&[(2.5, 4.8), (8.0, 8.0), (13.5, 4.8)]),
            Line(&[(8.0, 8.0), (8.0, 14.0)]),
        ],
        Icon::Check => &[Line(&[(3.0, 8.5), (6.2, 11.5), (13.0, 4.5)])],
        Icon::Chevron => &[Line(&[(6.0, 4.0), (10.0, 8.0), (6.0, 12.0)])],
        Icon::Clock => &[
            Circle(8.0, 8.0, 6.0),
            Line(&[(8.0, 5.0), (8.0, 8.2), (10.2, 9.7)]),
        ],
        Icon::Code => &[
            Line(&[(5.5, 4.5), (2.0, 8.0), (5.5, 11.5)]),
            Line(&[(10.5, 4.5), (14.0, 8.0), (10.5, 11.5)]),
        ],
        Icon::Columns => &[FRAME, Line(&[(8.0, 3.0), (8.0, 13.0)])],
        Icon::Copy => &[
            Closed(&[(5.5, 5.5), (13.5, 5.5), (13.5, 13.5), (5.5, 13.5)]),
            Line(&[
                (10.5, 5.5),
                (10.5, 2.5),
                (2.5, 2.5),
                (2.5, 10.5),
                (5.5, 10.5),
            ]),
        ],
        Icon::Cross => &[
            Line(&[(4.0, 4.0), (12.0, 12.0)]),
            Line(&[(12.0, 4.0), (4.0, 12.0)]),
        ],
        Icon::Dots => &[Dot(3.5, 8.0), Dot(8.0, 8.0), Dot(12.5, 8.0)],
        Icon::Down => &[Line(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)])],
        Icon::Download => &[
            Line(&[(8.0, 2.5), (8.0, 10.0)]),
            Line(&[(5.0, 7.2), (8.0, 10.2), (11.0, 7.2)]),
            Line(&[(3.0, 13.0), (13.0, 13.0)]),
        ],
        Icon::Folder => &[Closed(&[
            (2.0, 4.5),
            (6.0, 4.5),
            (7.5, 6.0),
            (14.0, 6.0),
            (14.0, 13.0),
            (2.0, 13.0),
        ])],
        Icon::Gear => &[
            Line(&[(3.0, 4.5), (8.0, 4.5)]),
            Line(&[(11.0, 4.5), (13.0, 4.5)]),
            Line(&[(3.0, 11.5), (5.0, 11.5)]),
            Line(&[(8.0, 11.5), (13.0, 11.5)]),
            Line(&[(9.5, 3.0), (9.5, 6.0)]),
            Line(&[(6.5, 10.0), (6.5, 13.0)]),
        ],
        Icon::Grab => &[
            Line(&[(4.0, 6.5), (12.0, 6.5)]),
            Line(&[(4.0, 9.5), (12.0, 9.5)]),
        ],
        Icon::Left => &[FRAME, Line(&[(6.0, 3.0), (6.0, 13.0)])],
        // A gauge.
        Icon::Load => &[
            Line(&[
                (3.4, 12.8),
                (2.3, 10.9),
                (2.0, 8.9),
                (2.4, 6.8),
                (3.5, 5.0),
                (5.1, 3.7),
                (7.0, 3.0),
                (9.0, 3.0),
                (10.9, 3.7),
                (12.5, 5.0),
                (13.6, 6.8),
                (14.0, 8.9),
                (13.7, 10.9),
                (12.6, 12.8),
            ]),
            Line(&[(8.0, 9.6), (10.8, 6.4)]),
            Dot(8.0, 9.6),
        ],
        Icon::Moon => &[Closed(&[
            (13.5, 9.5),
            (12.6, 11.6),
            (10.9, 13.2),
            (8.6, 14.0),
            (6.2, 13.7),
            (4.1, 12.5),
            (2.7, 10.6),
            (2.2, 8.2),
            (2.8, 5.8),
            (4.3, 3.8),
            (6.5, 2.5),
            (6.1, 4.8),
            (6.7, 7.1),
            (8.3, 8.9),
            (10.6, 9.9),
        ])],
        Icon::Pen => &[
            Closed(&[
                (3.0, 13.0),
                (3.6, 10.2),
                (10.8, 3.0),
                (13.0, 5.2),
                (5.8, 12.4),
            ]),
            Line(&[(9.3, 4.5), (11.5, 6.7)]),
        ],
        Icon::Plus => &[
            Line(&[(8.0, 3.0), (8.0, 13.0)]),
            Line(&[(3.0, 8.0), (13.0, 8.0)]),
        ],
        Icon::Prompt => &[
            Line(&[(3.0, 4.5), (6.5, 8.0), (3.0, 11.5)]),
            Line(&[(8.0, 12.0), (13.0, 12.0)]),
        ],
        Icon::Rows => &[FRAME, Line(&[(2.0, 8.0), (14.0, 8.0)])],
        Icon::Run => &[Closed(&[(5.0, 3.0), (13.0, 8.0), (5.0, 13.0)])],
        Icon::Save => &[
            Closed(&[
                (3.0, 3.0),
                (11.0, 3.0),
                (13.0, 5.0),
                (13.0, 13.0),
                (3.0, 13.0),
            ]),
            Line(&[(5.5, 3.0), (5.5, 6.5), (9.5, 6.5), (9.5, 3.0)]),
            Line(&[(5.5, 13.0), (5.5, 9.5), (10.5, 9.5), (10.5, 13.0)]),
        ],
        Icon::Search => &[Circle(7.0, 7.0, 5.0), Line(&[(11.0, 11.0), (14.0, 14.0)])],
        Icon::Sun => &[
            Circle(8.0, 8.0, 3.0),
            Line(&[(8.0, 1.5), (8.0, 2.5)]),
            Line(&[(8.0, 13.5), (8.0, 14.5)]),
            Line(&[(1.5, 8.0), (2.5, 8.0)]),
            Line(&[(13.5, 8.0), (14.5, 8.0)]),
            Line(&[(3.4, 3.4), (4.1, 4.1)]),
            Line(&[(11.9, 11.9), (12.6, 12.6)]),
            Line(&[(3.4, 12.6), (4.1, 11.9)]),
            Line(&[(11.9, 4.1), (12.6, 3.4)]),
        ],
        Icon::Trash => &[
            Line(&[(3.0, 4.5), (13.0, 4.5)]),
            Line(&[(6.0, 4.5), (6.0, 3.0), (10.0, 3.0), (10.0, 4.5)]),
            Line(&[(4.5, 4.5), (5.0, 13.5), (11.0, 13.5), (11.5, 4.5)]),
        ],
        Icon::Warning => &[
            Closed(&[(8.0, 2.5), (14.0, 13.2), (2.0, 13.2)]),
            Line(&[(8.0, 6.4), (8.0, 9.6)]),
            Dot(8.0, 11.4),
        ],
        Icon::Up => &[Line(&[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)])],
        Icon::Variables => &[
            Line(&[
                (5.5, 2.5),
                (4.4, 2.9),
                (4.0, 4.0),
                (4.0, 6.3),
                (3.6, 7.4),
                (2.5, 8.0),
                (3.6, 8.6),
                (4.0, 9.7),
                (4.0, 12.0),
                (4.4, 13.1),
                (5.5, 13.5),
            ]),
            Line(&[
                (10.5, 2.5),
                (11.6, 2.9),
                (12.0, 4.0),
                (12.0, 6.3),
                (12.4, 7.4),
                (13.5, 8.0),
                (12.4, 8.6),
                (12.0, 9.7),
                (12.0, 12.0),
                (11.6, 13.1),
                (10.5, 13.5),
            ]),
        ],
    }
}

const FRAME: Part = Closed(&[(2.0, 3.0), (14.0, 3.0), (14.0, 13.0), (2.0, 13.0)]);

/// Draw an icon around `center`; `size` is the width of its grid.
pub(crate) fn paint(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let scale = size / 16.0;
    let stroke = Stroke::new(1.45 * scale.max(0.85), color);
    let at = |&(x, y): &(f32, f32)| center + vec2(x - 8.0, y - 8.0) * scale;
    for part in parts(icon) {
        painter.add(match part {
            Line(points) => Shape::line(points.iter().map(at).collect(), stroke),
            Closed(points) => Shape::closed_line(points.iter().map(at).collect(), stroke),
            Circle(x, y, radius) => Shape::circle_stroke(at(&(*x, *y)), radius * scale, stroke),
            Dot(x, y) => Shape::circle_filled(at(&(*x, *y)), 1.1 * scale, color),
        });
    }
}

/// The app's mark: one arrow out, one back.
pub(crate) fn logo(painter: &Painter, center: Pos2, out: Color32, back: Color32) {
    let line = |points: &[(f32, f32)], color| {
        let points: Vec<_> = points
            .iter()
            .map(|(x, y)| pos2(center.x + x, center.y + y))
            .collect();
        for &end in [points.first(), points.last()].into_iter().flatten() {
            painter.circle_filled(end, 1.2, color);
        }
        painter.add(Shape::line(points, Stroke::new(2.4, color)));
    };
    line(&[(-8.0, -3.5), (7.0, -3.5)], out);
    line(&[(3.5, -7.0), (7.0, -3.5), (3.5, 0.0)], out);
    line(&[(8.0, 4.0), (-7.0, 4.0)], back);
    line(&[(-3.5, 0.5), (-7.0, 4.0), (-3.5, 7.5)], back);
}
