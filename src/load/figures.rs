//! The arithmetic of charts, in the app and on a web page.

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
pub(crate) fn time_step(end: f64, most: usize) -> f64 {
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
pub(crate) fn scale(highest: f64, count: usize) -> (f64, f64) {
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
pub(crate) fn scale_up(highest: f64) -> (f64, f64) {
    // Some room, so that the line does not stick to the frame.
    scale(highest * 1.05, 4)
}

pub(crate) fn ticks(top: f64, step: f64) -> impl Iterator<Item = f64> {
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

/// Bars of a histogram: where each ends, and what it counts.
#[derive(Debug, PartialEq)]
pub(crate) struct Bars {
    pub(crate) width: f64,
    /// Ranges that reach into several bars are divided among them.
    pub(crate) counts: Vec<f64>,
}

/// Bars of equal width up to where nearly all values are.
pub(crate) fn bars(counts: &[(f64, u64)], most: usize) -> Bars {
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
