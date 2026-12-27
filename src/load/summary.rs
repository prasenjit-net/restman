//! What people read first in a report, in the app and on a web page.
use super::{
    compare::Change,
    console::{count, grouped, rounded, share, size, time},
    report::{Moment, Report},
};

/// Whether something is worth a color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tone {
    #[default]
    Plain,
    Good,
    Bad,
}

/// One of the most important numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tile {
    pub(crate) label: &'static str,
    pub(crate) value: String,
    pub(crate) unit: String,
    pub(crate) tone: Tone,
    pub(crate) note: String,
    pub(crate) note_tone: Tone,
}

impl Tile {
    pub(crate) fn new(label: &'static str, value: String, note: String) -> Self {
        let (value, unit) = match value.rsplit_once(' ') {
            Some((value, unit)) => (value.to_owned(), unit.to_owned()),
            None => (value, String::new()),
        };
        Self {
            label,
            value,
            unit,
            note,
            ..Self::default()
        }
    }
}

/// The numbers to see first.
pub(crate) fn tiles(report: &Report, running: bool) -> Vec<Tile> {
    let total = &report.total;
    let known = |value: f64| match total.answered() {
        0 => "–".into(),
        _ => time(value),
    };
    let last = report.timeline.last().copied().unwrap_or_default();
    let mut tiles = Vec::new();
    if running {
        let users = grouped(last.users as u64);
        tiles.push(Tile::new(
            "Users now",
            users,
            format!("of {} at most", grouped(report.users as u64)),
        ));
    }
    tiles.push(Tile::new(
        "Requests",
        grouped(total.count),
        if running {
            format!("{} received", size(total.received))
        } else {
            let iterations = count(report.iterations, "iteration");
            match report.pace {
                Some(pace) if pace.started < pace.planned => {
                    let planned = count(pace.planned, "iteration");
                    format!("in {} of {planned}", grouped(report.iterations))
                }
                _ => format!("in {iterations}"),
            }
        },
    ));
    let per_second = if running {
        last.rate()
    } else {
        total.per_second
    };
    tiles.push(Tile::new(
        "Throughput",
        format!("{} req/s", rounded(per_second)),
        if running {
            format!("{} on average", rounded(total.per_second))
        } else {
            format!("{} received", size(total.received))
        },
    ));
    tiles.push(Tile::new(
        "Response time, p95",
        known(total.percentile(95.0)),
        match total.answered() {
            0 => "no response".into(),
            _ => total.spread(),
        },
    ));
    tiles.push(Tile {
        tone: if total.failed > 0 {
            Tone::Bad
        } else {
            Tone::Plain
        },
        ..Tile::new(
            "Failed",
            share(total.failed, total.count),
            match (total.failed, total.no_response) {
                (0, _) => "every request passed".into(),
                (failed, 0) => count(failed, "request"),
                (failed, none) if failed == none => {
                    format!("{}, unanswered", count(failed, "request"))
                }
                (failed, none) => {
                    format!("{}, {} unanswered", count(failed, "request"), grouped(none))
                }
            },
        )
    });
    tiles
}

/// The same numbers, each with what it was before.
pub(crate) fn compared(now: &Report, before: &Report) -> Vec<Tile> {
    let (total, then) = (&now.total, &before.total);
    let from = |change: Change, value: String, known: bool| {
        if known {
            (format!("{} from {value}", change.text), change.tone)
        } else {
            (String::new(), Tone::Plain)
        }
    };
    let p95 = then.percentile(95.0);
    let notes = [
        (format!("{} before", grouped(then.count)), Tone::Plain),
        from(
            Change::of_rate(total.per_second, then.per_second),
            rounded(then.per_second),
            true,
        ),
        from(
            Change::of_time(total.percentile(95.0), p95),
            time(p95),
            total.answered() > 0 && then.answered() > 0,
        ),
        {
            let change = Change::of_failures(total, then);
            (change.text, change.tone)
        },
    ];
    let tiles = tiles(now, false).into_iter().zip(notes);
    let tiles = tiles.map(|(tile, (note, note_tone))| Tile {
        note,
        note_tone,
        ..tile
    });
    tiles.collect()
}

/// Failed requests per second, where there are any. A line along the axis
/// would only be in the way.
pub(crate) fn failures_over_time(timeline: &[Moment]) -> Vec<Option<f64>> {
    let failed = |index: usize| timeline.get(index).map_or(0, |moment| moment.failed);
    let values = timeline.iter().enumerate().map(|(index, moment)| {
        // The line starts and ends at the axis.
        let near = failed(index.wrapping_sub(1)) + moment.failed + failed(index + 1);
        (near > 0).then(|| moment.failed as f64 / moment.length.max(0.001))
    });
    values.collect()
}
