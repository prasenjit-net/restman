//! What `restman load` prints.
use super::{
    control::{Message, send},
    report::{Moment, Progress, Report, Request, percentile_name},
    values::duration_text,
};
use crate::{
    cli::{LoadArgs, ProgressArg},
    runner::{BOLD, DIM, GREEN, RED, YELLOW, bytes},
};
use std::{
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};

/// Between lines where a single one cannot be rewritten.
const PAUSE: Duration = Duration::from_secs(10);
/// Kinds of failures listed after a test.
const REASONS: usize = 10;

pub(crate) struct Console {
    output: Output,
    color: bool,
    percentiles: Vec<f64>,
    printed: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    /// One line that is written again and again, on stderr.
    Live,
    Lines,
    Json,
    Result,
}

impl Console {
    pub(crate) fn new(args: &LoadArgs) -> Self {
        let output = match args.progress {
            _ if args.controlled => Output::Json,
            ProgressArg::Json => Output::Json,
            ProgressArg::None => Output::Result,
            ProgressArg::Auto if io::stderr().is_terminal() => Output::Live,
            ProgressArg::Auto | ProgressArg::Lines => Output::Lines,
        };
        Self {
            output,
            color: io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
            percentiles: args.percentiles.clone(),
            printed: None,
        }
    }

    /// A closed pipe must not end the test in a panic.
    fn line(&self, text: &str) {
        let _ = writeln!(io::stdout(), "{}", text.trim_end());
    }

    fn paint(&self, style: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{style}m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    fn heading(&self, text: &str) {
        self.line(&format!("\n{}", self.paint(BOLD, text)));
    }

    fn title(&self, report: &Report) {
        let hosts = match report.hosts.as_slice() {
            [] => "unknown host".into(),
            hosts => hosts.join(", "),
        };
        self.line(&format!(
            "{} · {} · {hosts}",
            self.paint(BOLD, &report.name),
            report.outline()
        ));
    }

    /// For `--dry-run`.
    pub(crate) fn plan(&self, report: &Report) {
        self.title(report);
        self.heading("Settings");
        let width = report.settings.keys().map(|key| key.len()).max();
        for (key, value) in &report.settings {
            let text = setting(value).join(", ");
            self.line(&format!("  {key:<0$}  {text}", width.unwrap_or_default()));
        }
        self.heading("Requests");
        for request in &report.requests {
            self.line(&format!("  {} {}", request.method, request.name));
        }
        self.line("\nThis was a dry run. Nothing was sent.");
    }

    pub(crate) fn start(&mut self, report: &Report) {
        match self.output {
            Output::Json => send(&Message::Started {
                report: Box::new(report.clone()),
            }),
            Output::Live | Output::Lines => {
                self.title(report);
                self.line("");
            }
            Output::Result => self.title(report),
        }
    }

    pub(crate) fn progress(&mut self, progress: Progress) {
        match self.output {
            Output::Json => send(&Message::Progress(Box::new(progress))),
            Output::Live => {
                let _ = write!(io::stderr(), "\r\x1b[2K{}", now(&progress));
                let _ = io::stderr().flush();
            }
            Output::Lines => {
                if self
                    .printed
                    .is_none_or(|at| at.elapsed() >= PAUSE - Duration::from_millis(500))
                {
                    self.printed = Some(Instant::now());
                    self.line(&now(&progress));
                }
            }
            Output::Result => {}
        }
    }

    pub(crate) fn finish(&mut self, report: &Report) {
        match self.output {
            Output::Json => {
                return send(&Message::Finished {
                    report: Box::new(report.clone()),
                });
            }
            Output::Live => {
                let _ = write!(io::stderr(), "\r\x1b[2K");
            }
            Output::Lines | Output::Result => {}
        }
        if self.output != Output::Live {
            self.line("");
        }
        self.table(report);
        let total = &report.total;
        let statuses: Vec<_> = total
            .statuses
            .iter()
            .map(|(status, count)| format!("{status} × {}", grouped(*count)))
            .collect();
        self.line("");
        if !statuses.is_empty() {
            self.line(&format!("Status codes   {}", statuses.join("   ")));
        }
        self.line(&format!(
            "Throughput     {} requests/s, {} received in {}",
            rounded(total.per_second),
            size(total.received),
            duration_text(Duration::from_millis((report.seconds * 1000.0) as u64)),
        ));
        let mut excluded = Vec::new();
        if let Some(pace) = &report.pace {
            let late = match pace.late {
                0 => "on time".to_owned(),
                late => format!("{} late by up to {}", grouped(late), time(pace.max)),
            };
            let (started, planned) = (grouped(pace.started), grouped(pace.planned));
            self.line(&format!(
                "Iterations     {started} of {planned} started, {late}"
            ));
        }
        if total.scripts > 0.0 {
            excluded.push(format!("{} average for scripts", time(total.scripts)));
        }
        if total.connections > 0 {
            let connections = count(total.connections, "new connection");
            excluded.push(format!(
                "{} for each of {connections}",
                time(total.connecting)
            ));
        }
        if !excluded.is_empty() {
            self.line(&format!("Not in times   {}", excluded.join(", ")));
        }
        if let Some(sent) = &report.by_scripts {
            self.line(&format!(
                "By scripts     {}, {} average, {} failed",
                count(sent.count, "request"),
                time(sent.average),
                sent.failed
            ));
        }
        self.failures(report);
        if !report.limits.is_empty() {
            self.heading("Limits");
            let width = report
                .limits
                .iter()
                .map(|limit| limit.limit.chars().count());
            let width = width.max().unwrap_or_default();
            for limit in &report.limits {
                let mark = if limit.broken {
                    self.paint(RED, "broken")
                } else {
                    self.paint(GREEN, "ok    ")
                };
                self.line(&format!(
                    "  {mark}  {:<width$}  {}",
                    limit.limit, limit.measured
                ));
            }
        }
        if !report.warnings.is_empty() {
            self.heading("Note");
            for warning in &report.warnings {
                self.line(&format!("  {}", self.paint(YELLOW, warning)));
            }
        }
        let verdict = if report.passed {
            self.paint(GREEN, &report.verdict())
        } else {
            self.paint(RED, &report.verdict())
        };
        self.line(&format!("\n{verdict}"));
    }

    fn table(&self, report: &Report) {
        let mut headings = vec!["Request".to_owned(), "Count".into(), "Failed".into()];
        headings.extend(
            self.percentiles
                .iter()
                .map(|&percent| percentile_name(percent)),
        );
        headings.push("max".into());
        let row = |request: &Request| {
            let times = self
                .percentiles
                .iter()
                .map(|&percent| request.percentile(percent));
            let times = times
                .chain([request.max])
                .map(|value| match request.answered() {
                    0 => "–".into(),
                    _ => time(value),
                });
            let mut cells = vec![
                shortened(&request.name, 50),
                grouped(request.count),
                format!("{:.1}%", request.failure_rate()),
            ];
            cells.extend(times);
            cells
        };
        let rows: Vec<_> = report.requests.iter().map(row).collect();
        let total = row(&report.total);
        let widths: Vec<_> = (0..headings.len())
            .map(|column| {
                let all = rows.iter().chain([&headings, &total]);
                all.map(|row| row[column].chars().count())
                    .max()
                    .unwrap_or_default()
            })
            .collect();
        let text = |cells: &[String]| {
            let cells = cells.iter().zip(&widths).enumerate();
            let cells = cells.map(|(column, (cell, &width))| match column {
                0 => format!("{cell:<width$}"),
                _ => format!("{cell:>width$}"),
            });
            cells.collect::<Vec<_>>().join("   ")
        };
        self.line(&self.paint(DIM, &text(&headings)));
        for (request, cells) in report.requests.iter().zip(&rows) {
            let line = text(cells);
            let line = if request.failed > 0 {
                self.paint(RED, &line)
            } else {
                line
            };
            self.line(&line);
        }
        self.line(&self.paint(BOLD, &text(&total)));
    }

    fn failures(&self, report: &Report) {
        let mut reasons: Vec<_> = report
            .requests
            .iter()
            .flat_map(|request| request.reasons.iter().map(move |reason| (request, reason)))
            .collect();
        if reasons.is_empty() {
            return;
        }
        reasons.sort_by_key(|(_, reason)| std::cmp::Reverse(reason.count));
        self.heading("Failures");
        for (request, reason) in reasons.iter().take(REASONS) {
            let test = reason.test.iter().map(|test| format!("{test}: "));
            let text = format!("{}{}", test.collect::<String>(), reason.message);
            let text = text.lines().next().unwrap_or_default();
            self.line(&format!(
                "  {} × {} · {}",
                grouped(reason.count),
                request.name,
                shortened(text, 200)
            ));
        }
        if reasons.len() > REASONS {
            self.line(&format!("  and {} other kinds", reasons.len() - REASONS));
        }
    }
}

/// The value of a setting, or several of them.
pub(crate) fn setting(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => vec![text.clone()],
        serde_json::Value::Bool(true) => vec!["yes".into()],
        serde_json::Value::Array(items) => items.iter().flat_map(setting).collect(),
        other => vec![other.to_string()],
    }
}

/// One line about the last second.
fn now(progress: &Progress) -> String {
    let Moment {
        count: sent,
        length,
        p50,
        p95,
        ..
    } = progress.moment;
    let seconds = progress.seconds.round() as u64;
    format!(
        "{:>3}:{:02}   {}   {} requests/s   p50 {}   p95 {}   {:.1}% failed",
        seconds / 60,
        seconds % 60,
        count(progress.users as u64, "user"),
        rounded(sent as f64 / length.max(0.001)),
        time(p50),
        time(p95),
        progress.total.failure_rate(),
    )
}

pub(crate) fn count(count: u64, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{} {noun}{plural}", grouped(count))
}

/// `12,345`
pub(crate) fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Three digits, or all before the point.
pub(crate) fn rounded(number: f64) -> String {
    if number >= 100.0 {
        return grouped(number.round() as u64);
    }
    let text = format!("{number:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

/// Milliseconds for people.
pub(crate) fn time(millis: f64) -> String {
    if millis < 9.95 {
        format!("{} ms", rounded(millis))
    } else if millis < 999.5 {
        format!("{millis:.0} ms")
    } else if millis < 99_950.0 {
        format!("{:.1} s", millis / 1000.0)
    } else {
        format!("{:.0} s", millis / 1000.0)
    }
}

/// `0.3%`; never 0% if there are some.
pub(crate) fn share(part: u64, whole: u64) -> String {
    let percent = part as f64 * 100.0 / whole.max(1) as f64;
    match percent {
        _ if part == 0 => "0%".into(),
        ..0.05 => "<0.1%".into(),
        99.95.. if part < whole => ">99.9%".into(),
        _ => format!("{}%", rounded(percent)),
    }
}

pub(crate) fn size(received: u64) -> String {
    let received = usize::try_from(received).unwrap_or(usize::MAX);
    if received >= 1_000_000_000 {
        format!("{:.2} GB", received as f64 / 1e9)
    } else {
        bytes(received)
    }
}

pub(crate) fn shortened(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let start: String = text.chars().take(most - 1).collect();
    format!("{start}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_never_rounded_away() {
        assert_eq!(share(0, 100), "0%");
        assert_eq!(share(1, 100_000), "<0.1%");
        assert_eq!(share(3, 1000), "0.3%");
        assert_eq!(share(99_999, 100_000), ">99.9%");
        assert_eq!(share(5, 5), "100%");
    }

    #[test]
    fn numbers_are_easy_to_read() {
        let texts = [0, 999, 1000, 1_234_567].map(grouped);
        assert_eq!(texts, ["0", "999", "1,000", "1,234,567"]);
        let texts = [0.0, 0.26, 40.0, 99.94, 4321.6].map(rounded);
        assert_eq!(texts, ["0", "0.3", "40", "99.9", "4,322"]);
        let texts = [0.4, 9.96, 88.2, 999.6, 1234.0, 120_000.0].map(time);
        assert_eq!(
            texts,
            ["0.4 ms", "10 ms", "88 ms", "1.0 s", "1.2 s", "120 s"]
        );
        assert_eq!(count(1, "user"), "1 user");
        assert_eq!(count(2000, "user"), "2,000 users");
        assert_eq!(shortened("Größe", 4), "Grö…");
    }
}
