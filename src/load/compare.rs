//! What changed from one load test to another.
use super::{
    console::{setting, share},
    report::{Moment, Report, Request},
    summary::Tone,
};

/// Smaller changes, in percent, happen by chance.
const NOTABLE: f64 = 5.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) text: String,
    pub(crate) tone: Tone,
}

impl Change {
    fn new(text: impl Into<String>, worse: bool, better: bool) -> Self {
        let tone = match (worse, better) {
            (true, _) => Tone::Bad,
            (_, true) => Tone::Good,
            _ => Tone::Plain,
        };
        Self {
            text: text.into(),
            tone,
        }
    }

    /// Of a response time, in milliseconds.
    pub(crate) fn of_time(now: f64, before: f64) -> Self {
        let (text, percent) = relative(now, before);
        // Nobody notices less than a millisecond.
        let notable = percent.abs() >= NOTABLE && (now - before).abs() >= 1.0;
        Self::new(text, notable && percent > 0.0, notable && percent < 0.0)
    }

    /// Of requests per second.
    pub(crate) fn of_rate(now: f64, before: f64) -> Self {
        let (text, percent) = relative(now, before);
        Self::new(text, percent <= -NOTABLE, percent >= NOTABLE)
    }

    /// Of the share of failed requests.
    pub(crate) fn of_failures(now: &Request, before: &Request) -> Self {
        let (now, then) = (now.failure_rate(), before.failure_rate());
        let text = format!("was {}", share(before.failed, before.count));
        Self::new(text, now > then + 0.05, now < then - 0.05)
    }
}

/// `+12%`, and the number itself.
fn relative(now: f64, before: f64) -> (String, f64) {
    if before <= 0.0 || now <= 0.0 {
        return ("\u{2013}".into(), 0.0);
    }
    let percent = (now / before - 1.0) * 100.0;
    let text = match percent.abs().round() {
        ..1.0 => "\u{b1}0%".into(),
        1000.0.. => format!("\u{d7}{:.0}", now / before),
        number if percent < 0.0 => format!("\u{2212}{number}%"),
        number => format!("+{number}%"),
    };
    (text, percent)
}

/// The same requests in the other report, for each of this one.
pub(crate) fn pairs<'a>(now: &Report, before: &'a Report) -> Vec<Option<&'a Request>> {
    let mut left: Vec<_> = before.requests.iter().collect();
    let requests = now.requests.iter().map(|request| {
        let same = |other: &&Request| other.name == request.name && other.method == request.method;
        // Names may occur several times, in the same order.
        left.iter().position(same).map(|index| left.remove(index))
    });
    requests.collect()
}

/// The p95 of an earlier test at these times since the start.
pub(crate) fn p95_at(times: &[f64], before: &[Moment]) -> Vec<Option<f64>> {
    let mut index = 0;
    let values = times.iter().map(|time| {
        while before
            .get(index)
            .is_some_and(|moment| moment.seconds < *time)
        {
            index += 1;
        }
        let p95 = before.get(index)?.p95;
        (p95 > 0.0).then_some(p95)
    });
    values.collect()
}

/// Which settings are not the same, such as `users 20 → 50`.
pub(crate) fn differences(now: &Report, before: &Report) -> Vec<String> {
    let text = |report: &Report, name: &str| match report.settings.get(name) {
        Some(value) => setting(value).join(", "),
        None => "none".into(),
    };
    let names = now.shown_settings().chain(before.shown_settings());
    let mut names: Vec<_> = names.map(|(name, _)| name.as_str()).collect();
    // It may have moved.
    names.retain(|name| *name != "collection" || now.name != before.name);
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|name| seen.insert(*name));
    let changed = names.into_iter().filter_map(|name| {
        let (now, then) = (text(now, name), text(before, name));
        (now != then).then(|| format!("{name} {then} \u{2192} {now}"))
    });
    changed.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_changes_that_matter_have_a_color() {
        let time = |now, before| {
            let change = Change::of_time(now, before);
            (change.text, change.tone)
        };
        assert_eq!(time(112.0, 100.0), ("+12%".into(), Tone::Bad));
        assert_eq!(time(50.0, 100.0), ("\u{2212}50%".into(), Tone::Good));
        assert_eq!(time(103.0, 100.0), ("+3%".into(), Tone::Plain));
        assert_eq!(time(100.2, 100.0), ("\u{b1}0%".into(), Tone::Plain));
        assert_eq!(time(0.9, 0.6), ("+50%".into(), Tone::Plain));
        assert_eq!(time(2400.0, 100.0), ("\u{d7}24".into(), Tone::Bad));
        assert_eq!(time(5.0, 0.0), ("\u{2013}".into(), Tone::Plain));
        assert_eq!(Change::of_rate(90.0, 100.0).tone, Tone::Bad);
        assert_eq!(Change::of_rate(120.0, 100.0).tone, Tone::Good);
        let request = |failed| Request {
            count: 1000,
            failed,
            ..Request::default()
        };
        let change = Change::of_failures(&request(9), &request(2));
        assert_eq!((change.text.as_str(), change.tone), ("was 0.2%", Tone::Bad));
        assert_eq!(
            Change::of_failures(&request(0), &request(0)).tone,
            Tone::Plain
        );
    }

    #[test]
    fn requests_and_moments_find_their_counterpart() {
        let report = |names: &[&str]| Report {
            requests: names
                .iter()
                .enumerate()
                .map(|(index, name)| Request {
                    name: (*name).into(),
                    count: index as u64,
                    ..Request::default()
                })
                .collect(),
            ..Report::default()
        };
        let before = report(&["b", "a", "a"]);
        let found: Vec<_> = pairs(&report(&["a", "c", "a", "b"]), &before)
            .into_iter()
            .map(|request| request.map(|request| request.count))
            .collect();
        assert_eq!(found, [Some(1), None, Some(2), Some(0)]);

        let moment = |seconds, p95| Moment {
            seconds,
            p95,
            ..Moment::default()
        };
        let before = [moment(1.0, 10.0), moment(2.0, 0.0), moment(3.0, 30.0)];
        let found = p95_at(&[0.5, 1.5, 2.5, 3.5], &before);
        assert_eq!(found, [Some(10.0), None, Some(30.0), None]);
    }

    #[test]
    fn settings_that_changed_are_named() {
        let report = |settings: serde_json::Value| Report {
            settings: settings.as_object().unwrap().clone(),
            ..Report::default()
        };
        let before = report(json!({"collection": "a.json", "users": 20, "report": "x.json"}));
        let now = report(json!({"collection": "b.json", "users": 50, "stage": ["1m:5", "2m:0"]}));
        assert_eq!(
            differences(&now, &before),
            ["users 20 \u{2192} 50", "stage none \u{2192} 1m:5, 2m:0"]
        );
        assert!(differences(&now, &now).is_empty());
    }
}
