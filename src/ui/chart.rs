//! Charts for load tests: values over time, and how response times spread.
use super::{
    theme::{self, colors},
    widgets,
};
use eframe::egui::{
    self, Align2, Color32, Mesh, Pos2, Rangef, Rect, RectAlign, Response, Sense, Shape, Stroke,
    Tooltip, Ui, WidgetInfo, pos2, vec2,
};

/// Values that belong together, one for each point in time.
pub(crate) struct Series {
    pub(crate) name: &'static str,
    pub(crate) color: Color32,
    pub(crate) look: Look,
    /// None where there is nothing to show.
    pub(crate) values: Vec<Option<f64>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// A line over a tinted area.
    Area,
    Line,
    /// Thinner, for what is less important.
    Thin,
    /// Dashed, and measured on a scale of its own to the right.
    Aside,
}

pub(crate) struct Chart<'a> {
    pub(crate) name: &'a str,
    pub(crate) height: f32,
    /// In seconds, ascending. As many as there are values in each series.
    pub(crate) times: &'a [f64],
    /// Where the time axis ends.
    pub(crate) end: f64,
    pub(crate) series: &'a [Series],
    /// How to write a value on the left scale, which ends at the second one.
    pub(crate) label: fn(f64, f64) -> String,
    /// The least space at both sides, so that charts below each other line up.
    pub(crate) sides: (f32, f32),
}

const SMALL: f32 = 11.0;
/// Below the plot, for the times.
const FOOT: f32 = 20.0;

impl Chart<'_> {
    /// `moment` is the time under the pointer, which charts of the same test
    /// share. `details` fills the tooltip for a point.
    pub(crate) fn show(
        &self,
        ui: &mut Ui,
        moment: &mut Option<f64>,
        details: impl FnOnce(&mut Ui, usize),
    ) {
        let size = vec2(ui.available_width(), self.height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, self.summary()));
        let (scale, labels) = self.scale();
        let aside = self.aside();
        let font = theme::sans(SMALL);
        let (left, right) = self.sides(ui);
        let (left, right) = (left.max(self.sides.0), right.max(self.sides.1));
        let plot = Rect::from_min_max(
            pos2(rect.left() + left, rect.top() + 7.0),
            pos2(rect.right() - right, rect.bottom() - FOOT),
        );
        let end = self.end.max(1.0);
        let x = |time: f64| egui::remap(time as f32, 0.0..=end as f32, plot.x_range());
        let y = |value: f64, top: f64| {
            let share = (value / top).clamp(0.0, 1.0) as f32;
            plot.bottom() - plot.height() * share
        };

        let painter = ui.painter_at(rect);
        let grid = Stroke::new(1.0, colors().line.gamma_multiply(0.6));
        for (value, text) in &labels {
            let y = y(*value, scale);
            let stroke = if *value == 0.0 {
                Stroke::new(1.0, colors().line)
            } else {
                grid
            };
            painter.hline(plot.x_range(), y.round() - 0.5, stroke);
            let at = pos2(plot.left() - 8.0, y);
            let color = colors().faint;
            painter.text(at, Align2::RIGHT_CENTER, text, font.clone(), color);
        }
        if let Some(aside) = aside {
            for value in [0.0, aside] {
                let at = pos2(plot.right() + 8.0, y(value, aside));
                let text = amount(value);
                painter.text(at, Align2::LEFT_CENTER, text, font.clone(), colors().faint);
            }
        }
        time_axis(&painter, plot, end, x);

        let top = |series: &Series| match series.look {
            Look::Aside => aside.unwrap_or(1.0),
            _ => scale,
        };
        let columns = self.columns(plot.width());
        for series in self.series {
            let top = top(series);
            let mut run = Vec::new();
            for (index, column) in columns.iter().enumerate() {
                match series.at(column.clone()) {
                    Some(value) => {
                        let at = pos2(x(self.time(column.clone())), y(value, top));
                        // The first value holds from the start on.
                        if index == 0 {
                            run.push(pos2(plot.left(), at.y));
                        }
                        run.push(at);
                    }
                    None => draw(&painter, &std::mem::take(&mut run), series, plot),
                }
            }
            draw(&painter, &run, series, plot);
        }

        if let Some(pointer) = response.hover_pos()
            && !self.times.is_empty()
        {
            let time = egui::remap_clamp(pointer.x, plot.x_range(), 0.0..=end as f32);
            *moment = Some(f64::from(time));
        }
        let Some(index) = moment.and_then(|moment| self.nearest(moment)) else {
            return;
        };
        let at = x(self.times[index]);
        let line = Stroke::new(1.0, colors().faint);
        painter.vline(at, plot.y_range(), line);
        for series in self.series {
            if let Some(value) = series.values[index] {
                let center = pos2(at, y(value, top(series)));
                painter.circle_filled(center, 4.5, colors().editor);
                painter.circle_filled(center, 3.0, series.color);
            }
        }
        if let Some(pointer) = response.hover_pos() {
            beside(&response, pos2(at, pointer.y), |ui| details(ui, index));
        }
    }

    /// The space that the scales need at the left and the right.
    pub(crate) fn sides(&self, ui: &Ui) -> (f32, f32) {
        let width = |text: &str| widgets::text_width(ui, text, theme::sans(SMALL));
        let (_, labels) = self.scale();
        let left = labels.iter().map(|(_, text)| width(text));
        let left = left.fold(0.0, f32::max).max(26.0) + 8.0;
        let right = self
            .aside()
            .map_or(4.0, |aside| width(&amount(aside)).max(14.0) + 8.0);
        (left, right)
    }

    fn highest(&self, aside: bool) -> f64 {
        let series = self.series.iter();
        let series = series.filter(|series| (series.look == Look::Aside) == aside);
        let values = series.flat_map(|series| series.values.iter().flatten());
        values.copied().fold(0.0, f64::max)
    }

    /// Where the left scale ends, and what is written at it.
    fn scale(&self) -> (f64, Vec<(f64, String)>) {
        let (top, step) = scale(self.highest(false), 5);
        let labels = ticks(top, step).map(|value| (value, (self.label)(value, top)));
        (top, labels.collect())
    }

    /// Where the right scale ends, if there is one.
    fn aside(&self) -> Option<f64> {
        let highest = self.highest(true);
        (highest > 0.0).then(|| scale_up(highest).0)
    }

    /// The point closest to a time.
    fn nearest(&self, moment: f64) -> Option<usize> {
        let distance = |time: f64| (time - moment).abs();
        let times = self.times.iter().enumerate();
        let nearest = times.min_by(|a, b| distance(*a.1).total_cmp(&distance(*b.1)));
        nearest.map(|(index, _)| index)
    }

    /// Points that share a pixel or so, for tests of many hours.
    fn columns(&self, width: f32) -> Vec<std::ops::Range<usize>> {
        let count = self.times.len();
        let size = count.div_ceil(width.max(1.0) as usize).max(1);
        let starts = (0..count).step_by(size);
        starts
            .map(|start| start..(start + size).min(count))
            .collect()
    }

    fn time(&self, column: std::ops::Range<usize>) -> f64 {
        let times = &self.times[column];
        times.iter().sum::<f64>() / times.len().max(1) as f64
    }

    /// The chart in words.
    fn summary(&self) -> String {
        let series = self.series.iter().map(|series| {
            let highest = series.values.iter().flatten().copied().fold(0.0, f64::max);
            let highest = match series.look {
                Look::Aside => amount(highest),
                _ => (self.label)(highest, highest),
            };
            format!("{} up to {highest}", series.name)
        });
        format!("{}: {}", self.name, series.collect::<Vec<_>>().join(", "))
    }
}

impl Series {
    /// The highest value counts, so that no peak disappears.
    fn at(&self, column: std::ops::Range<usize>) -> Option<f64> {
        let values = self.values[column].iter().flatten().copied();
        values.reduce(f64::max)
    }
}

/// A tooltip next to a point, which covers neither it nor what is above and
/// below. It comes at once: people move along a chart to read it.
fn beside(response: &Response, at: Pos2, content: impl FnOnce(&mut Ui)) {
    let mut tooltip = Tooltip::for_widget(response);
    tooltip.popup = tooltip
        .popup
        .at_position(at)
        .align(RectAlign::RIGHT)
        .align_alternatives(&[RectAlign::LEFT])
        .gap(14.0);
    tooltip.show(content);
}

/// What the lines mean, for the end of a heading.
pub(crate) fn legend(ui: &mut Ui, series: &[Series]) {
    ui.spacing_mut().item_spacing.x = 14.0;
    for series in series.iter().rev() {
        let font = theme::sans(12.0);
        let width = widgets::text_width(ui, series.name, font.clone());
        let (rect, response) = ui.allocate_exact_size(vec2(width + 20.0, 20.0), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, series.name));
        let center = rect.center().y;
        let ends = [pos2(rect.left(), center), pos2(rect.left() + 13.0, center)];
        stroke(ui.painter(), &ends, series);
        let at = pos2(rect.left() + 20.0, center);
        let color = colors().dim;
        ui.painter()
            .text(at, Align2::LEFT_CENTER, series.name, font, color);
    }
}

fn stroke(painter: &egui::Painter, points: &[Pos2], series: &Series) {
    let width = match series.look {
        Look::Area | Look::Line => 2.0,
        Look::Thin => 1.5,
        Look::Aside => 1.3,
    };
    let stroke = Stroke::new(width, series.color);
    if series.look == Look::Aside {
        painter.extend(Shape::dashed_line(points, stroke, 3.0, 3.0));
    } else {
        painter.add(Shape::line(points.to_vec(), stroke));
    }
}

/// Draw values that follow each other without a gap.
fn draw(painter: &egui::Painter, points: &[Pos2], series: &Series, plot: Rect) {
    match points {
        [] => return,
        [single] => {
            painter.circle_filled(*single, 2.0, series.color);
            return;
        }
        _ => {}
    }
    if series.look == Look::Area {
        let (top, foot) = (
            series.color.gamma_multiply(0.26),
            series.color.gamma_multiply(0.03),
        );
        let mut mesh = Mesh::default();
        for (index, point) in points.iter().enumerate() {
            mesh.colored_vertex(*point, top);
            mesh.colored_vertex(pos2(point.x, plot.bottom()), foot);
            if index > 0 {
                let last = 2 * index as u32;
                mesh.add_triangle(last - 2, last - 1, last);
                mesh.add_triangle(last - 1, last, last + 1);
            }
        }
        painter.add(Shape::mesh(mesh));
    }
    stroke(painter, points, series);
}

fn time_axis(painter: &egui::Painter, plot: Rect, end: f64, x: impl Fn(f64) -> f32) {
    let most = (plot.width() / 74.0).clamp(1.0, 10.0) as usize;
    let step = time_step(end, most);
    let mut time = 0.0;
    while time <= end {
        let (at, text) = (x(time), clock(time));
        painter.vline(
            at,
            Rangef::new(plot.bottom(), plot.bottom() + 4.0),
            Stroke::new(1.0, colors().line),
        );
        let align = if time == 0.0 {
            Align2::LEFT_TOP
        } else if at > plot.right() - 14.0 {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        let at = pos2(at, plot.bottom() + 5.0);
        painter.text(at, align, text, theme::sans(SMALL), colors().faint);
        time += step;
    }
}

/// `2:05`, `1:00:00`
pub(crate) fn clock(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A distance between times that people count in.
fn time_step(end: f64, most: usize) -> f64 {
    const STEPS: [f64; 15] = [
        1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0,
        21600.0,
    ];
    let fits = |step: &&f64| end / **step <= most as f64;
    let step = STEPS.iter().find(fits).copied();
    step.unwrap_or_else(|| (end / most as f64 / 86_400.0).ceil() * 86_400.0)
}

/// A round number that is not below `highest`, and the distance of about
/// `count` lines up to there.
fn scale(highest: f64, count: usize) -> (f64, f64) {
    if highest <= 0.0 {
        return (1.0, 1.0);
    }
    let rough = highest / count as f64;
    let magnitude = 10_f64.powf(rough.log10().floor());
    let steps = [1.0, 2.0, 2.5, 5.0, 10.0].map(|step| step * magnitude);
    let step = steps.into_iter().find(|step| *step >= rough * 0.999);
    let step = step.unwrap_or(rough);
    ((highest / step - 0.001).ceil() * step, step)
}

/// The same for a scale of which only the ends are shown.
fn scale_up(highest: f64) -> (f64, f64) {
    // Some room, so that the line does not stick to the frame.
    scale(highest * 1.05, 4)
}

fn ticks(top: f64, step: f64) -> impl Iterator<Item = f64> {
    let count = (top / step).round() as usize;
    (0..=count).map(move |index| index as f64 * step)
}

/// A plain number.
pub(crate) fn amount(value: f64) -> String {
    if value >= 10_000.0 {
        let text = format!("{:.1}", value / 1000.0);
        return format!("{}k", text.strip_suffix(".0").unwrap_or(&text));
    }
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    text.to_owned()
}

/// A time in milliseconds, in the unit that suits the end of its scale.
pub(crate) fn millis(value: f64, top: f64) -> String {
    match top {
        _ if value == 0.0 => "0".into(),
        ..1000.0 => format!("{} ms", amount(value)),
        _ => format!("{} s", amount(value / 1000.0)),
    }
}

/// How many values lie in each part of a range.
pub(crate) struct Histogram<'a> {
    pub(crate) name: &'a str,
    pub(crate) height: f32,
    /// Up to which value, and how many since the one before; ascending.
    pub(crate) counts: &'a [(f64, u64)],
    /// Values to point out, by name.
    pub(crate) marks: &'a [(String, f64)],
    /// How to write a value on the scale, which ends at the second one.
    pub(crate) label: fn(f64, f64) -> String,
}

/// Bars of a [`Histogram`]: where each ends, and what it counts.
#[derive(Debug, PartialEq)]
struct Bars {
    width: f64,
    /// Ranges that reach into several bars are divided among them.
    counts: Vec<f64>,
}

impl Histogram<'_> {
    pub(crate) fn show(&self, ui: &mut Ui) {
        let size = vec2(ui.available_width(), self.height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let total: u64 = self.counts.iter().map(|(_, count)| count).sum();
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, self.name));
        let plot = Rect::from_min_max(
            pos2(rect.left() + 1.0, rect.top() + 20.0),
            pos2(rect.right() - 1.0, rect.bottom() - FOOT),
        );
        let bars = bars(self.counts, (plot.width() / 9.0).clamp(8.0, 60.0) as usize);
        let highest = bars.counts.iter().copied().fold(0.0, f64::max);
        if highest <= 0.0 {
            return;
        }
        let end = bars.width * bars.counts.len() as f64;
        let x = |value: f64| egui::remap(value as f32, 0.0..=end as f32, plot.x_range());
        let painter = ui.painter_at(rect);
        let pointer = response.hover_pos();
        let mut under = None;
        for (index, count) in bars.counts.iter().enumerate() {
            let from = index as f64 * bars.width;
            let column = Rangef::new(x(from), x(from + bars.width));
            let lit = pointer.is_some_and(|pointer| column.contains(pointer.x));
            if lit {
                under = Some((from, *count));
                let back = Rect::from_x_y_ranges(column, plot.y_range());
                painter.rect_filled(back, 0.0, colors().hover);
            }
            if *count <= 0.0 {
                continue;
            }
            // A single request is still to be seen.
            let height = (plot.height() * (count / highest) as f32).max(1.5);
            let bar = Rect::from_x_y_ranges(
                column.min + 0.5..=column.max - 0.5,
                plot.bottom() - height..=plot.bottom(),
            );
            let color = colors().key.gamma_multiply(if lit { 1.0 } else { 0.8 });
            let corners = egui::CornerRadius {
                nw: 2,
                ne: 2,
                ..Default::default()
            };
            painter.rect_filled(bar, corners, color);
        }
        let line = Stroke::new(1.0, colors().line);
        painter.hline(plot.x_range(), plot.bottom() + 0.5, line);
        let (font, faint) = (theme::sans(SMALL), colors().faint);
        let (top, step) = scale(end, (plot.width() / 90.0).max(1.0) as usize);
        for value in ticks(top, step).filter(|value| *value <= end) {
            let align = if value == 0.0 {
                Align2::LEFT_TOP
            } else if x(value) > plot.right() - 16.0 {
                Align2::RIGHT_TOP
            } else {
                Align2::CENTER_TOP
            };
            let at = pos2(x(value), plot.bottom() + 5.0);
            let text = (self.label)(value, top);
            painter.text(at, align, text, font.clone(), faint);
        }
        let mut free = f32::NEG_INFINITY;
        for (name, value) in self.marks.iter().filter(|(_, value)| *value <= end) {
            let at = x(*value);
            let stroke = Stroke::new(1.0, colors().accent_text);
            let ends = [pos2(at, plot.top() - 2.0), pos2(at, plot.bottom())];
            painter.extend(Shape::dashed_line(&ends, stroke, 3.0, 3.0));
            let width = widgets::text_width(ui, name, font.clone());
            let left = (at - width / 2.0).clamp(plot.left(), plot.right() - width);
            if left > free {
                let at = pos2(left, plot.top() - 4.0);
                let color = colors().accent_text;
                painter.text(at, Align2::LEFT_BOTTOM, name, font.clone(), color);
                free = left + width + 6.0;
            }
        }
        if let (Some((from, count)), Some(pointer)) = (under, pointer) {
            let to = from + bars.width;
            beside(&response, pos2(x(to), pointer.y), |ui| {
                let range = format!("{} to {}", (self.label)(from, to), (self.label)(to, to));
                ui.label(range);
                let share = count * 100.0 / total.max(1) as f64;
                ui.weak(format!("{share:.1}% of the responses"));
            });
        }
    }
}

/// Bars of equal width up to where nearly all values are.
fn bars(counts: &[(f64, u64)], most: usize) -> Bars {
    let total: u64 = counts.iter().map(|(_, count)| count).sum();
    // A few slow ones would squeeze all others into one bar.
    let wanted = (total as f64 * 0.995).ceil() as u64;
    let mut seen = 0;
    let end = counts.iter().find(|(_, count)| {
        seen += count;
        seen >= wanted
    });
    let end = end.map_or(1.0, |(end, _)| *end).max(0.001);
    let (_, width) = scale(end, most);
    let number = ((end / width).ceil() as usize).max(1);
    let mut bars = Bars {
        width,
        counts: vec![0.0; number],
    };
    let mut start = counts.first().map_or(0.0, |(end, _)| end * 0.95);
    for (end, count) in counts {
        let range = (end - start).max(f64::MIN_POSITIVE);
        let first = (start / width) as usize;
        for (index, bar) in bars.counts.iter_mut().enumerate().skip(first) {
            let (from, to) = (index as f64 * width, (index + 1) as f64 * width);
            if from >= *end {
                break;
            }
            let within = to.min(*end) - from.max(start);
            *bar += *count as f64 * within.max(0.0) / range;
        }
        start = *end;
    }
    bars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_end_at_round_numbers() {
        for (highest, expected) in [
            (0.0, (1.0, 1.0)),
            (0.7, (0.8, 0.2)),
            (87.0, (100.0, 20.0)),
            (100.0, (100.0, 20.0)),
            (412.0, (500.0, 100.0)),
            (4321.0, (5000.0, 1000.0)),
        ] {
            let (top, step) = scale(highest, 5);
            let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
            assert!(
                close(top, expected.0) && close(step, expected.1),
                "{highest}: {top} {step}"
            );
        }
        assert_eq!(
            ticks(100.0, 25.0).collect::<Vec<_>>(),
            [0.0, 25.0, 50.0, 75.0, 100.0]
        );
        let texts = [0.0, 0.25, 2.5, 100.0, 9_999.0, 12_500.0].map(amount);
        assert_eq!(texts, ["0", "0.25", "2.5", "100", "9999", "12.5k"]);
        // All values of a scale have the same unit.
        assert_eq!(
            [0.0, 200.0, 800.0].map(|time| millis(time, 800.0)),
            ["0", "200 ms", "800 ms"]
        );
        assert_eq!(
            [500.0, 1500.0].map(|time| millis(time, 1500.0)),
            ["0.5 s", "1.5 s"]
        );
    }

    #[test]
    fn times_are_counted_like_a_clock() {
        assert_eq!([0.0, 65.4, 3600.0].map(clock), ["0:00", "1:05", "1:00:00"]);
        assert_eq!(time_step(30.0, 6), 5.0);
        assert_eq!(time_step(390.0, 8), 60.0);
        assert_eq!(time_step(12.0 * 3600.0, 6), 7200.0);
        assert_eq!(time_step(20.0 * 86_400.0, 5), 4.0 * 86_400.0);
    }

    #[test]
    fn many_points_keep_their_peaks() {
        let times: Vec<_> = (0..1000).map(f64::from).collect();
        let mut values = vec![Some(1.0); 1000];
        values[501] = Some(9.0);
        values[0] = None;
        let series = Series {
            name: "p95",
            color: Color32::WHITE,
            look: Look::Line,
            values,
        };
        let chart = Chart {
            name: "Response time",
            height: 100.0,
            times: &times,
            end: 1000.0,
            series: std::slice::from_ref(&series),
            label: |value, _| amount(value),
            sides: (0.0, 0.0),
        };
        let columns = chart.columns(100.0);
        assert_eq!((columns.len(), columns[99].clone()), (100, 990..1000));
        let drawn = columns.iter().map(|column| series.at(column.clone()));
        assert_eq!(drawn.flatten().fold(0.0, f64::max), 9.0);
        assert_eq!(chart.summary(), "Response time: p95 up to 9");
        assert_eq!(chart.nearest(501.3), Some(501));
    }

    #[test]
    fn a_few_slow_responses_do_not_hide_the_others() {
        let counts = [(10.0, 400), (20.0, 598), (5000.0, 2)];
        let bars = bars(&counts, 10);
        assert_eq!((bars.width, bars.counts.len()), (2.0, 10));
        assert_eq!(bars.counts[3], 0.0);
        assert!((bars.counts[4] - 400.0).abs() < 1e-6, "{bars:?}");
        // A wide range is spread over its bars.
        for bar in &bars.counts[5..] {
            assert!((bar - 598.0 / 5.0).abs() < 1e-6, "{bars:?}");
        }
        assert!(super::bars(&[], 10).counts.iter().all(|bar| *bar == 0.0));
    }
}
