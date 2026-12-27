//! How times and stages are written.
use restman_engine::Stage;
use std::{ops::RangeInclusive, time::Duration};

/// More would test this computer rather than the server, and may harm both.
pub(crate) const MOST_USERS: usize = 1000;
/// Iterations that start in a second.
pub(crate) const MOST_RATE: f64 = 1000.0;

/// A length of time such as `500ms`, `45s`, `1.5m` or `1h30m`.
pub(crate) fn duration(text: &str) -> Result<Duration, String> {
    let mut total = Duration::ZERO;
    let mut rest = text.trim();
    if rest.is_empty() {
        return Err("expected a time such as 45s or 5m".into());
    }
    while !rest.is_empty() {
        let digits = |character: char| character.is_ascii_digit() || character == '.';
        let end = rest.find(|character| !digits(character));
        let (number, unit) = rest.split_at(end.unwrap_or(rest.len()));
        let end = unit.find(digits).unwrap_or(unit.len());
        let (unit, after) = unit.split_at(end);
        let seconds = match unit.trim() {
            "ms" => 0.001,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            "" => return Err(format!("{number} needs a unit: ms, s, m or h")),
            other => return Err(format!("\"{other}\" is not a unit; use ms, s, m or h")),
        };
        let number: f64 = number
            .parse()
            .map_err(|_| "expected a time such as 45s or 5m".to_owned())?;
        total += Duration::try_from_secs_f64(number * seconds)
            .map_err(|_| "this is too long".to_owned())?;
        rest = after;
    }
    Ok(total)
}

/// Written the way [`duration`] reads it.
pub(crate) fn duration_text(duration: Duration) -> String {
    let (seconds, millis) = (duration.as_secs(), duration.subsec_millis());
    let mut text = String::new();
    for (count, unit) in [
        (seconds / 3600, "h"),
        (seconds / 60 % 60, "m"),
        (seconds % 60, "s"),
        (millis.into(), "ms"),
    ] {
        if count > 0 {
            text.push_str(&format!("{count}{unit}"));
        }
    }
    if text.is_empty() { "0s".into() } else { text }
}

/// `TIME:USERS`
pub(crate) fn stage(text: &str) -> Result<Stage, String> {
    let expected = || "expected TIME:USERS, such as 1m:50".to_owned();
    let (time, users) = text.split_once(':').ok_or_else(expected)?;
    Ok(Stage {
        duration: duration(time)?,
        users: match users.trim().parse() {
            Ok(users @ 0..=MOST_USERS) => users,
            Ok(_) => return Err(format!("there can be at most {MOST_USERS} users")),
            Err(_) => return Err(expected()),
        },
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pause(pub(crate) RangeInclusive<Duration>);

/// One time, or two with a dash between them.
pub(crate) fn pause(text: &str) -> Result<Pause, String> {
    let (from, to) = match text.split_once('-') {
        Some((from, to)) => (duration(from)?, duration(to)?),
        None => (duration(text)?, duration(text)?),
    };
    if from > to {
        return Err("the first time must be the shorter one".into());
    }
    Ok(Pause(from..=to))
}

/// How many iterations start in a second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rate(pub(crate) f64);

/// `200/s`, `90/m`, `1000/h`, or a number of iterations per second.
pub(crate) fn rate(text: &str) -> Result<Rate, String> {
    let (number, seconds) = match text.trim().split_once('/') {
        Some((number, "s")) => (number, 1.0),
        Some((number, "m")) => (number, 60.0),
        Some((number, "h")) => (number, 3600.0),
        Some((_, other)) => return Err(format!("\"/{other}\" is not a unit; use /s, /m or /h")),
        None => (text, 1.0),
    };
    let number = number.trim().parse::<f64>();
    let number = number.map_err(|_| "expected a rate such as 200/s or 90/m".to_owned())?;
    match number / seconds {
        rate if rate > MOST_RATE => Err(format!(
            "there can be at most {MOST_RATE} iterations a second"
        )),
        rate if rate > 0.0 => Ok(Rate(rate)),
        _ => Err("the rate has to be more than 0".into()),
    }
}

pub(crate) fn percent(text: &str) -> Result<f64, String> {
    let text = text.trim();
    match text.strip_prefix('p').unwrap_or(text).parse() {
        Ok(percent) if (0.0..=100.0).contains(&percent) => Ok(percent),
        _ => Err("expected a number from 0 to 100".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_and_written() {
        for (text, millis) in [
            ("500ms", 500),
            ("45s", 45_000),
            ("1.5m", 90_000),
            ("1h30m", 5_400_000),
            ("0s", 0),
        ] {
            assert_eq!(duration(text), Ok(Duration::from_millis(millis)), "{text}");
            let written = duration_text(Duration::from_millis(millis));
            assert_eq!(duration(&written), Ok(Duration::from_millis(millis)));
        }
        assert_eq!(duration_text(Duration::from_millis(3_661_005)), "1h1m1s5ms");
        assert_eq!(duration("30"), Err("30 needs a unit: ms, s, m or h".into()));
        for bad in ["", "s", "5 days", "-1s", "1..2s", "99999999999999999999h"] {
            assert!(duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn stages_and_pauses_are_read() {
        let expected = Stage {
            duration: Duration::from_secs(60),
            users: 50,
        };
        assert_eq!(stage("1m:50"), Ok(expected));
        assert_eq!(stage("1m: 50"), Ok(expected));
        assert!(stage("50").is_err() && stage("1m:").is_err() && stage("1m:1001").is_err());
        let seconds = Duration::from_secs;
        assert_eq!(pause("1s-5s"), Ok(Pause(seconds(1)..=seconds(5))));
        assert_eq!(pause("2s"), Ok(Pause(seconds(2)..=seconds(2))));
        assert!(pause("5s-1s").is_err());
        assert_eq!(rate("200/s"), Ok(Rate(200.0)));
        assert_eq!((rate("90/m"), rate("0.5")), (Ok(Rate(1.5)), Ok(Rate(0.5))));
        for bad in ["", "0/s", "-1/s", "5/d", "x/s", "1001", "60001/m", "NaN"] {
            assert!(rate(bad).is_err(), "{bad}");
        }
        assert_eq!(percent("p99.9"), Ok(99.9));
        assert!(percent("101").is_err());
    }
}
