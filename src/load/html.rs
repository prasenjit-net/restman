//! A result as a web page that needs nothing else: no scripts, no other files.
use super::{
    console::{count, grouped, rounded, setting, share, time},
    figures::{amount, bars, clock, millis, scale, scale_up, ticks, time_step},
    report::{Failure, Kind, Moment, Report, Request},
    summary::{self, Tone},
    values::duration_text,
};
use crate::ui::theme::{Palette, palette};
use std::{
    fmt::{self, Display, Write},
    ops::Range,
    time::Duration,
};

const STYLE: &str = include_str!("page.css");

/// Charts are drawn at this size and grow with the page.
const WIDTH: f64 = 1040.0;
const LEFT: f64 = 54.0;
const RIGHT: f64 = WIDTH - 42.0;
/// More points than this cannot be told apart.
const POINTS: usize = 360;

pub(crate) fn page(report: &Report) -> String {
    let started = report.started.to_zoned(jiff::tz::TimeZone::system());
    let mut page = Page(format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta http-equiv=\"Content-Security-Policy\" \
         content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
         <title>{}: load test of {}</title>\n\
         <style>\n:root {{ color-scheme: light dark; {} }}\n\
         @media (prefers-color-scheme: dark) {{ :root {{ {} }} }}\n{STYLE}</style>\n\
         </head>\n<body>\n<main>\n",
        Text(&report.name),
        started.strftime("%-d %b %Y"),
        variables(palette(true)),
        variables(palette(false)),
    ));
    page.head(report, &started);
    page.tiles(report);
    for warning in &report.warnings {
        page.add(format_args!(
            "<p class=\"remark warn\">{}</p>\n",
            Text(warning)
        ));
    }
    page.limits(report);
    page.charts(report);
    page.requests(report);
    page.failures(report);
    page.tests(report);
    page.statuses(&report.total);
    page.times(&report.total);
    page.settings(report);
    page.add(format_args!(
        "<footer>Made by Restman {}.</footer>\n</main>\n</body>\n</html>\n",
        Text(&report.restman)
    ));
    page.0
}

/// Text that comes from anywhere, safe between tags and in attributes.
struct Text<'a>(&'a str);

impl Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.chars().try_for_each(|letter| match letter {
            '&' => f.write_str("&amp;"),
            '<' => f.write_str("&lt;"),
            '>' => f.write_str("&gt;"),
            '"' => f.write_str("&quot;"),
            '\'' => f.write_str("&#39;"),
            // Not allowed in a page.
            '\0' => f.write_char('\u{fffd}'),
            letter => f.write_char(letter),
        })
    }
}

/// The app's colors.
fn variables(colors: &Palette) -> String {
    let colors = [
        ("page", colors.editor),
        ("side", colors.side),
        ("line", colors.line),
        ("ink", colors.ink),
        ("dim", colors.dim),
        ("faint", colors.faint),
        ("accent", colors.accent),
        ("key", colors.key),
        ("ok", colors.ok),
        ("bad", colors.bad),
        ("warn", colors.number),
    ];
    let colors = colors.map(|(name, color)| {
        let (red, green, blue) = (color.r(), color.g(), color.b());
        format!("--{name}: #{red:02x}{green:02x}{blue:02x};")
    });
    colors.join(" ")
}

fn class(tone: Tone) -> &'static str {
    match tone {
        Tone::Plain => "",
        Tone::Good => "good",
        Tone::Bad => "bad",
    }
}

struct Cell {
    text: String,
    class: &'static str,
}

fn cell(text: impl Into<String>) -> Cell {
    marked(text, "")
}

fn marked(text: impl Into<String>, class: &'static str) -> Cell {
    Cell {
        text: text.into(),
        class,
    }
}

/// One line of a chart.
struct Line {
    name: &'static str,
    /// Its color and look.
    class: &'static str,
    /// Measured on the right scale.
    aside: bool,
    filled: bool,
    values: Vec<Option<f64>>,
}

struct Page(String);

impl Page {
    fn add(&mut self, text: fmt::Arguments) {
        // Writing to a string cannot fail.
        let _ = self.0.write_fmt(text);
    }

    fn heading(&mut self, text: &str) {
        self.add(format_args!("<h2>{}</h2>\n", Text(text)));
    }

    /// The first column is text, the others are numbers.
    fn table(&mut self, heads: &[&str], rows: impl Iterator<Item = Vec<Cell>>) {
        self.0.push_str("<div class=\"wide\"><table>\n<thead><tr>");
        for head in heads {
            self.add(format_args!("<th scope=\"col\">{}</th>", Text(head)));
        }
        self.0.push_str("</tr></thead>\n<tbody>\n");
        for row in rows {
            self.0.push_str("<tr>");
            for cell in row {
                self.add(format_args!(
                    "<td class=\"{}\">{}</td>",
                    cell.class,
                    Text(&cell.text)
                ));
            }
            self.0.push_str("</tr>\n");
        }
        self.0.push_str("</tbody>\n</table></div>\n");
    }

    fn head(&mut self, report: &Report, started: &jiff::Zoned) {
        let (outcome, tone) = match report.passed {
            true => ("Passed", "good"),
            false => ("Failed", "bad"),
        };
        let took = Duration::from_secs(report.seconds.round() as u64);
        let mut facts = vec![report.hosts.join(", "), report.outline()];
        facts.push(started.strftime("%Y-%m-%d %H:%M %Z").to_string());
        facts.push(format!("took {}", duration_text(took)));
        if report.stopped {
            facts.push("stopped early".into());
        }
        facts.retain(|fact| !fact.is_empty());
        self.add(format_args!(
            "<header>\n<h1>{} <span class=\"badge {tone}\">{outcome}</span></h1>\n<p>{}</p>\n\
             </header>\n<p class=\"remark {tone}\">{}</p>\n",
            Text(&report.name),
            Text(&facts.join("  ·  ")),
            Text(&report.explanation()),
        ));
    }

    fn tiles(&mut self, report: &Report) {
        self.0.push_str("<ul class=\"tiles\">\n");
        for tile in summary::tiles(report, false) {
            self.add(format_args!(
                "<li><span>{}</span><strong class=\"{}\">{} <small>{}</small></strong>\
                 <span>{}</span></li>\n",
                Text(tile.label),
                class(tile.tone),
                Text(&tile.value),
                Text(&tile.unit),
                Text(&tile.note),
            ));
        }
        self.0.push_str("</ul>\n");
    }

    fn limits(&mut self, report: &Report) {
        if report.limits.is_empty() {
            return;
        }
        self.heading("Limits");
        let rows = report.limits.iter().map(|limit| {
            let outcome = match limit.broken {
                true => marked("broken", "bad"),
                false => marked("kept", "good"),
            };
            vec![marked(&limit.limit, "code"), cell(&limit.measured), outcome]
        });
        self.table(&["Fails if", "Measured", "Result"], rows);
    }

    fn charts(&mut self, report: &Report) {
        let timeline = &report.timeline;
        // One second is a point and not yet a line.
        if timeline.len() < 2 {
            return;
        }
        let line = |name, class, value: &dyn Fn(&Moment) -> f64| {
            let values = timeline.iter().map(value);
            Line {
                name,
                class,
                aside: false,
                filled: false,
                values: values.map(|value| (value > 0.0).then_some(value)).collect(),
            }
        };
        let all = |value: &dyn Fn(&Moment) -> f64| timeline.iter().map(value).map(Some).collect();
        let mut throughput = vec![
            Line {
                aside: true,
                values: all(&|moment| moment.users as f64),
                ..line("Users", "users", &|_| 0.0)
            },
            Line {
                filled: true,
                values: all(&Moment::rate),
                ..line("Requests", "key", &|_| 0.0)
            },
        ];
        if report.total.failed > 0 {
            throughput.push(Line {
                values: summary::failures_over_time(timeline),
                ..line("Failed", "bad", &|_| 0.0)
            });
        }
        let latency = [
            line("p50", "key thin", &|moment| moment.p50),
            line("p95", "accent", &|moment| moment.p95),
        ];
        let end = report.planned_seconds.filter(|_| !report.is_cut());
        let end = end.unwrap_or_default().max(report.seconds);
        let name = "Requests per second";
        self.chart(name, timeline, end, &throughput, |value, _| amount(value));
        self.chart("Response time", timeline, end, &latency, millis);
    }

    fn chart(
        &mut self,
        name: &str,
        timeline: &[Moment],
        end: f64,
        lines: &[Line],
        label: fn(f64, f64) -> String,
    ) {
        const TOP: f64 = 8.0;
        const BOTTOM: f64 = 178.0;
        self.add(format_args!("<figure>\n<figcaption><h2>{name}</h2><span>"));
        for line in lines.iter().rev() {
            self.add(format_args!(
                "<i class=\"{}\"></i>{}",
                line.class, line.name
            ));
        }
        self.add(format_args!(
            "</span></figcaption>\n<div class=\"wide\"><svg viewBox=\"0 0 {WIDTH} 200\" \
             role=\"img\" aria-label=\"{name}\">\n"
        ));
        let highest = |aside| {
            let lines = lines.iter().filter(|line| line.aside == aside);
            let values = lines.flat_map(|line| line.values.iter().flatten());
            values.copied().fold(0.0, f64::max)
        };
        let end = end.max(1.0);
        let x = |time: f64| LEFT + (RIGHT - LEFT) * (time / end).clamp(0.0, 1.0);
        let y = |value: f64, top: f64| BOTTOM - (BOTTOM - TOP) * (value / top).clamp(0.0, 1.0);
        let (top, step) = scale(highest(false), 4);
        for value in ticks(top, step) {
            let (at, text) = (y(value, top), label(value, top));
            self.add(format_args!(
                "<path class=\"grid\" d=\"M{LEFT} {at:.1}H{RIGHT}\"/>\
                 <text class=\"end\" x=\"{}\" y=\"{:.1}\">{text}</text>\n",
                LEFT - 8.0,
                at + 4.0,
            ));
        }
        let (aside, _) = scale_up(highest(true));
        if highest(true) > 0.0 {
            for value in [0.0, aside] {
                self.add(format_args!(
                    "<text x=\"{}\" y=\"{:.1}\">{}</text>\n",
                    RIGHT + 8.0,
                    y(value, aside) + 4.0,
                    amount(value)
                ));
            }
        }
        self.time_axis(end, BOTTOM, x);
        let groups = groups(timeline.len());
        for line in lines {
            let top = if line.aside { aside } else { top };
            let mut runs = vec![Vec::new()];
            for group in &groups {
                let value = line.values[group.clone()].iter().flatten().copied();
                match value.reduce(f64::max) {
                    Some(value) => {
                        let at = x(middle(&timeline[group.clone()]));
                        let run = runs.last_mut().expect("there is always one");
                        // The first value holds from the start on.
                        if group.start == 0 {
                            run.push((LEFT, y(value, top)));
                        }
                        run.push((at, y(value, top)));
                    }
                    None => runs.push(Vec::new()),
                }
            }
            for run in runs.iter().filter(|run| !run.is_empty()) {
                self.run(run, line, BOTTOM);
            }
        }
        // What the pointer finds.
        for group in &groups {
            let moments = &timeline[group.clone()];
            let (from, to) = (start(moments), moments[moments.len() - 1].seconds);
            self.add(format_args!(
                "<rect x=\"{:.1}\" y=\"{TOP}\" width=\"{:.1}\" height=\"{}\"><title>{}</title>\
                 </rect>\n",
                x(from),
                (x(to) - x(from)).max(0.5),
                BOTTOM - TOP,
                about(moments),
            ));
        }
        self.0.push_str("</svg></div>\n</figure>\n");
    }

    fn time_axis(&mut self, end: f64, bottom: f64, x: impl Fn(f64) -> f64) {
        let step = time_step(end, 10);
        let mut at = 0.0;
        while at <= end {
            let class = match x(at) {
                left if left < LEFT + 14.0 => "",
                right if right > RIGHT - 14.0 => "end",
                _ => "middle",
            };
            self.add(format_args!(
                "<text class=\"{class}\" x=\"{:.1}\" y=\"{}\">{}</text>\n",
                x(at),
                bottom + 17.0,
                clock(at)
            ));
            at += step;
        }
    }

    /// Values that follow each other without a gap.
    fn run(&mut self, points: &[(f64, f64)], line: &Line, bottom: f64) {
        let path = points.iter().enumerate().map(|(index, (x, y))| {
            let letter = if index == 0 { 'M' } else { 'L' };
            format!("{letter}{x:.1} {y:.1}")
        });
        let path: String = path.collect();
        let (first, last) = (points[0].0, points[points.len() - 1].0);
        if line.filled {
            self.add(format_args!(
                "<path class=\"area {}\" d=\"{path}L{last:.1} {bottom}L{first:.1} {bottom}Z\"/>\n",
                line.class
            ));
        }
        self.add(format_args!(
            "<path class=\"line {}\" d=\"{path}\"/>\n",
            line.class
        ));
    }

    fn requests(&mut self, report: &Report) {
        self.heading("Requests");
        let row = |request: &Request, class: &'static str| {
            let known = |value: f64| match request.answered() {
                0 => cell("–"),
                _ => cell(time(value)),
            };
            let name = format!("{} {}", request.method, request.name);
            vec![
                marked(name.trim(), class),
                cell(grouped(request.count)),
                cell(rounded(request.per_second)),
                marked(
                    share(request.failed, request.count),
                    if request.failed > 0 { "bad" } else { "" },
                ),
                known(request.average),
                known(request.percentile(50.0)),
                known(request.percentile(95.0)),
                known(request.percentile(99.0)),
                known(request.max),
            ]
        };
        let rows = report.requests.iter().map(|request| row(request, ""));
        let total = (report.requests.len() > 1).then(|| {
            let total = Request {
                name: "All requests".into(),
                ..report.total.clone()
            };
            row(&total, "total")
        });
        let heads = [
            "Request",
            "Count",
            "Per second",
            "Failed",
            "Average",
            "p50",
            "p95",
            "p99",
            "Longest",
        ];
        self.table(&heads, rows.chain(total));
        self.0.push_str(
            "<p class=\"note\">Times are HTTP only: without scripts, and without connecting to \
             the server.</p>\n",
        );
        if let Some(sent) = &report.by_scripts {
            self.add(format_args!(
                "<p class=\"note\">Scripts sent {} of their own: {} on average, {} failed. No \
                 other number includes them.</p>\n",
                count(sent.count, "request"),
                time(sent.average),
                grouped(sent.failed)
            ));
        }
    }

    fn failures(&mut self, report: &Report) {
        let reasons = report.requests.iter().flat_map(|request| {
            let reasons = request.reasons.iter();
            reasons.map(|reason| (request.name.as_str(), reason))
        });
        let mut reasons: Vec<_> = reasons.collect();
        if reasons.is_empty() {
            return;
        }
        reasons.sort_by_key(|(_, reason)| std::cmp::Reverse(reason.count));
        self.heading("Failures");
        let rows = reasons.into_iter().map(|(request, reason)| {
            let kind = match reason.kind {
                Kind::NoResponse => "no response",
                Kind::Test => "test",
                Kind::Script => "script error",
            };
            vec![
                cell(format!("{request}: {}", reason.text())),
                marked(kind, "dim"),
                marked(grouped(reason.count), "bad"),
            ]
        });
        self.table(&["Reason", "Kind", "Requests"], rows);
        let failures = report.requests.iter().flat_map(|request| &request.failures);
        let mut failures: Vec<_> = failures.collect();
        failures.sort_by(|a, b| a.at_seconds.total_cmp(&b.at_seconds));
        if !failures.is_empty() {
            self.0.push_str("<h3>Examples</h3>\n");
        }
        for failure in failures {
            self.example(failure);
        }
    }

    fn example(&mut self, failure: &Failure) {
        let status = match failure.status {
            Some(status) => status.to_string(),
            None => "no response".into(),
        };
        self.add(format_args!(
            "<details><summary><b>{} {}</b><span class=\"bad\">{status}</span>\
             <span>{}</span></summary>\n",
            Text(&failure.method),
            Text(&failure.url),
            clock(failure.at_seconds),
        ));
        for reason in &failure.reasons {
            self.add(format_args!("<p class=\"bad\">{}</p>\n", Text(reason)));
        }
        let answered = failure
            .time
            .map(|millis| format!(", answered in {}", time(millis)));
        self.add(format_args!(
            "<p class=\"note\">Iteration {}{}</p>\n",
            grouped(failure.iteration as u64),
            answered.unwrap_or_default()
        ));
        if let Some(body) = failure.body.as_ref().filter(|body| !body.is_empty()) {
            self.add(format_args!("<pre>{}</pre>\n", Text(body)));
        }
        self.0.push_str("</details>\n");
    }

    fn tests(&mut self, report: &Report) {
        let tests = report.requests.iter().flat_map(|request| {
            let tests = request.tests.iter();
            tests.map(|test| (request.name.as_str(), test))
        });
        let mut tests = tests.peekable();
        if tests.peek().is_none() {
            return;
        }
        self.heading("Tests");
        let rows = tests.map(|(request, test)| {
            vec![
                cell(format!("{request}: {}", test.name)),
                cell(grouped(test.passed)),
                marked(
                    grouped(test.failed),
                    if test.failed > 0 { "bad" } else { "" },
                ),
                cell(grouped(test.skipped)),
            ]
        });
        self.table(&["Test", "Passed", "Failed", "Skipped"], rows);
    }

    fn statuses(&mut self, total: &Request) {
        if total.count == 0 {
            return;
        }
        self.heading("Status codes");
        let part = |count: u64| [cell(grouped(count)), cell(share(count, total.count))];
        let statuses = total.statuses.iter().map(|(status, count)| {
            let class = match status {
                200..300 => "good",
                400.. => "bad",
                _ => "",
            };
            let [number, part] = part(*count);
            vec![marked(status.to_string(), class), number, part]
        });
        let unanswered = (total.no_response > 0).then(|| {
            let [number, part] = part(total.no_response);
            vec![marked("No response", "bad"), number, part]
        });
        let heads = ["Status", "Requests", "Share"];
        self.table(&heads, statuses.chain(unanswered));
    }

    fn times(&mut self, total: &Request) {
        if total.answered() == 0 {
            return;
        }
        self.heading("Response times");
        let mut percentiles: Vec<_> = total
            .percentiles
            .iter()
            .filter_map(|(name, time)| {
                let percent: f64 = name.strip_prefix('p')?.parse().ok()?;
                Some((percent, name.as_str(), *time))
            })
            .collect();
        percentiles.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.histogram(&total.distribution, &percentiles);
        let mut facts = vec![("Average", total.average)];
        facts.extend(percentiles.iter().map(|(_, name, time)| (*name, *time)));
        facts.push(("Longest", total.max));
        self.0.push_str("<dl class=\"facts\">\n");
        for (name, value) in facts {
            self.add(format_args!(
                "<div><dt>{}</dt><dd>{}</dd></div>\n",
                Text(name),
                time(value)
            ));
        }
        self.0.push_str("</dl>\n");
    }

    fn histogram(&mut self, counts: &[(f64, u64)], percentiles: &[(f64, &str, f64)]) {
        const TOP: f64 = 30.0;
        const BOTTOM: f64 = 150.0;
        let bars = bars(counts, 60);
        let highest = bars.counts.iter().copied().fold(0.0, f64::max);
        if highest <= 0.0 {
            return;
        }
        let end = bars.width * bars.counts.len() as f64;
        let x = |value: f64| WIDTH * (value / end).min(1.0);
        self.add(format_args!(
            "<div class=\"wide\"><svg viewBox=\"0 0 {WIDTH} 172\" role=\"img\" \
             aria-label=\"How many responses took how long\">\n"
        ));
        for (index, count) in bars.counts.iter().enumerate() {
            let from = index as f64 * bars.width;
            let height = match *count {
                0.0 => 0.0,
                count => ((BOTTOM - TOP) * count / highest).max(1.5),
            };
            let (left, width) = (x(from) + 0.5, x(bars.width) - 1.0);
            self.add(format_args!(
                "<rect class=\"bar\" x=\"{left:.1}\" y=\"{:.1}\" width=\"{width:.1}\" \
                 height=\"{height:.1}\"><title>{} to {}: {}</title></rect>\n",
                BOTTOM - height,
                time(from),
                time(from + bars.width),
                self::count(count.round() as u64, "response"),
            ));
        }
        self.add(format_args!(
            "<path class=\"grid\" d=\"M0 {BOTTOM}H{WIDTH}\"/>\n"
        ));
        let (top, step) = scale(end, 10);
        for value in ticks(top, step).filter(|value| *value <= end) {
            let class = match x(value) {
                left if left < 1.0 => "",
                right if right > WIDTH - 20.0 => "end",
                _ => "middle",
            };
            self.add(format_args!(
                "<text class=\"{class}\" x=\"{:.1}\" y=\"{}\">{}</text>\n",
                x(value),
                BOTTOM + 17.0,
                millis(value, end)
            ));
        }
        let marks = percentiles.iter().filter(|(percent, ..)| {
            let shown = [50.0, 95.0, 99.0];
            shown.contains(percent)
        });
        let mut free = 0.0;
        for (_, name, value) in marks.filter(|(.., value)| *value <= end) {
            let (at, text) = (x(*value), format!("{name} {}", time(*value)));
            let width = text.len() as f64 * 6.6 + 8.0;
            // Beside the line, where there is still room.
            let left = (at + 5.0).max(free);
            if left + width > WIDTH {
                continue;
            }
            free = left + width;
            self.add(format_args!(
                "<path class=\"mark\" d=\"M{at:.1} 6V{BOTTOM}\"/>\
                 <text x=\"{left:.1}\" y=\"16\">{}</text>\n",
                Text(&text)
            ));
        }
        self.0.push_str("</svg></div>\n");
    }

    fn settings(&mut self, report: &Report) {
        self.heading("Settings");
        let rows = report.shown_settings().map(|(name, value)| {
            let values = setting(value);
            vec![cell(name), marked(values.join("\n"), "code")]
        });
        let rows: Vec<_> = rows.collect();
        self.0.push_str("<div class=\"settings\">\n");
        self.table(&["Name", "Value"], rows.into_iter());
        self.0.push_str("</div>\n");
    }
}

/// Moments that share a point.
fn groups(count: usize) -> Vec<Range<usize>> {
    let size = count.div_ceil(POINTS).max(1);
    let starts = (0..count).step_by(size);
    starts
        .map(|start| start..(start + size).min(count))
        .collect()
}

fn start(moments: &[Moment]) -> f64 {
    (moments[0].seconds - moments[0].length).max(0.0)
}

fn middle(moments: &[Moment]) -> f64 {
    f64::midpoint(start(moments), moments[moments.len() - 1].seconds)
}

/// All values of these moments, one below the other.
fn about(moments: &[Moment]) -> String {
    let highest = |value: fn(&Moment) -> f64| moments.iter().map(value).fold(0.0, f64::max);
    let sum = |value: fn(&Moment) -> u64| moments.iter().map(value).sum::<u64>();
    let length: f64 = moments.iter().map(|moment| moment.length).sum();
    let rate = sum(|moment| moment.count) as f64 / length.max(0.001);
    format!(
        "{} – {}\n{}\n{} requests/s\n{} failed\np50 {}\np95 {}",
        clock(start(moments)),
        clock(moments[moments.len() - 1].seconds),
        count(highest(|moment| moment.users as f64) as u64, "user"),
        rounded(rate),
        grouped(sum(|moment| moment.failed)),
        time(highest(|moment| moment.p50)),
        time(highest(|moment| moment.p95)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::report::{Limited, Reason, Test};

    fn moment(seconds: f64) -> Moment {
        Moment {
            seconds,
            length: 1.0,
            users: 5,
            count: 20,
            failed: 1,
            p50: 40.0,
            p95: 90.0,
        }
    }

    #[test]
    fn nothing_in_a_report_can_do_harm() {
        let evil = "<img src=x onerror=\"alert('1')\">&";
        let request = Request {
            name: evil.into(),
            method: evil.into(),
            count: 40,
            failed: 2,
            statuses: [(200, 38), (503, 2)].into(),
            distribution: vec![(40.0, 30), (90.0, 10)],
            percentiles: [("p50".to_owned(), 40.0), (evil.into(), 90.0)].into(),
            tests: vec![Test {
                name: evil.into(),
                failed: 2,
                ..Test::default()
            }],
            reasons: vec![Reason {
                kind: Kind::Test,
                test: Some(evil.into()),
                message: evil.into(),
                count: 2,
            }],
            failures: vec![Failure {
                method: evil.into(),
                url: evil.into(),
                reasons: vec![evil.into()],
                body: Some(evil.into()),
                ..Failure::default()
            }],
            ..Request::default()
        };
        let report = Report {
            name: evil.into(),
            restman: evil.into(),
            hosts: vec![evil.into()],
            settings: [(evil.to_owned(), evil.into())].into_iter().collect(),
            limits: vec![Limited {
                limit: evil.into(),
                measured: evil.into(),
                broken: true,
            }],
            warnings: vec![evil.into()],
            total: request.clone(),
            requests: vec![request.clone(), request],
            timeline: (1..4).map(f64::from).map(moment).collect(),
            ..Report::default()
        };
        let page = page(&report);
        assert!(!page.contains("<img") && !page.contains("onerror=\""));
        let safe = "&lt;img src=x onerror=&quot;alert(&#39;1&#39;)&quot;&gt;&amp;";
        assert!(page.matches(safe).count() > 15);
        // It is complete by itself.
        for outside in ["href", "url(", "<script", "@import", "<link"] {
            assert!(!page.contains(outside), "{outside}");
        }
        for part in [
            "Limits",
            "Response time",
            "Requests",
            "Failures",
            "Tests",
            "Settings",
        ] {
            assert!(page.contains(&format!("<h2>{part}</h2>")), "{part}");
        }
        assert!(page.contains("5 users\n20 requests/s\n1 failed\np50 40 ms\np95 90 ms"));
    }

    #[test]
    fn a_test_without_results_has_a_page() {
        let page = page(&Report::default());
        assert!(page.contains("No request was completed.") && !page.contains("NaN"));
        assert!(!page.contains("<svg"));
    }

    #[test]
    fn long_tests_do_not_make_huge_pages() {
        let report = Report {
            seconds: 50_000.0,
            timeline: (1..50_000).map(f64::from).map(moment).collect(),
            ..Report::default()
        };
        let page = page(&report);
        assert!(page.len() < 300_000, "{}", page.len());
        assert!(!page.contains("NaN"));
        let groups = groups(1001);
        assert_eq!(
            (groups.len(), groups.last().cloned()),
            (334, Some(999..1001))
        );
    }
}
