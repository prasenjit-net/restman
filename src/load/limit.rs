//! What a load test must not exceed.
use super::{
    console::rounded,
    report::{Limited, Request},
    values::{duration, percent},
};
use std::{fmt, str::FromStr};

/// Such as `p95[Log in]>500ms`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Limit {
    text: String,
    metric: Metric,
    /// The name of a request, with or without its folders. None is the total.
    request: Option<String>,
    /// Too much is bad; otherwise, too little is.
    above: bool,
    value: f64,
    /// `value` is a share of all requests.
    share: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Metric {
    Average,
    Max,
    Percentile(f64),
    Failed,
    NoResponse,
    Rate,
}

impl fmt::Display for Limit {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

/// A limit taken apart, but not understood yet.
#[derive(Debug, PartialEq)]
pub(crate) struct Parts<'a> {
    pub(crate) metric: &'a str,
    pub(crate) request: Option<&'a str>,
    pub(crate) above: bool,
    pub(crate) value: &'a str,
}

pub(crate) fn split(text: &str) -> Result<Parts<'_>, String> {
    // A name may hold anything, so the operator is looked for behind it.
    let named = text.rfind(']').unwrap_or_default();
    let at = text[named..]
        .find(['<', '>'])
        .ok_or("expected a limit such as p95>500ms or failed>1%")?
        + named;
    let (left, value) = (text[..at].trim(), text[at + 1..].trim());
    let (metric, request) = match left.split_once('[') {
        Some((metric, name)) => {
            let name = name.strip_suffix(']').ok_or("a ] is missing")?;
            (metric.trim(), Some(name.trim()))
        }
        None => (left, None),
    };
    Ok(Parts {
        metric,
        request,
        above: text[at..].starts_with('>'),
        value,
    })
}

impl FromStr for Limit {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let Parts {
            metric,
            request,
            above,
            value,
        } = split(text)?;
        let metric = match metric {
            "avg" => Metric::Average,
            "max" => Metric::Max,
            "failed" => Metric::Failed,
            "no-response" => Metric::NoResponse,
            "rate" => Metric::Rate,
            other => match other.strip_prefix('p').map(percent) {
                Some(Ok(percent)) => Metric::Percentile(percent),
                _ => {
                    return Err(format!(
                        "\"{other}\" cannot be limited; use avg, max, p95 or another percentile, \
                         failed, no-response or rate"
                    ));
                }
            },
        };
        let number = |text: &str| {
            let number = text.trim().parse::<f64>();
            let number = number.ok().filter(|number| *number >= 0.0);
            number.ok_or_else(|| format!("\"{text}\" is not a number"))
        };
        let (value, share) = match metric {
            Metric::Average | Metric::Max | Metric::Percentile(_) => {
                (duration(value)?.as_secs_f64() * 1000.0, false)
            }
            Metric::Failed | Metric::NoResponse => match value.strip_suffix('%') {
                Some(percent) => (number(percent)?, true),
                None => (number(value)?, false),
            },
            Metric::Rate => (number(value.strip_suffix("/s").unwrap_or(value))?, false),
        };
        Ok(Self {
            text: text.trim().into(),
            metric,
            request: request.map(str::to_owned),
            above,
            value,
            share,
        })
    }
}

impl Limit {
    pub(crate) fn applies_to(&self, request: &Request) -> bool {
        let Some(name) = &self.request else {
            return false;
        };
        request.name == *name || request.name.rsplit(" / ").next() == Some(name)
    }

    /// Whether it names a request that does not exist.
    pub(crate) fn unknown_request(&self, requests: &[Request]) -> Option<&str> {
        let name = self.request.as_deref()?;
        let known = requests.iter().any(|request| self.applies_to(request));
        (!known).then_some(name)
    }

    /// Whether there is anything to measure yet.
    pub(crate) fn has_begun(&self, total: &Request, requests: &[Request]) -> bool {
        match self.request {
            None => total.count > 0,
            Some(_) => {
                let mut requests = requests.iter();
                requests.any(|request| self.applies_to(request) && request.count > 0)
            }
        }
    }

    pub(crate) fn check(&self, total: &Request, requests: &[Request]) -> Limited {
        let measured: Vec<_> = if self.request.is_none() {
            vec![self.measure(total)]
        } else {
            let affected = requests.iter().filter(|request| self.applies_to(request));
            affected.map(|request| self.measure(request)).collect()
        };
        // Of several requests with this name, the worst one counts.
        let worst = measured.into_iter().reduce(|worst, other| {
            let worse = match (worst.0, other.0) {
                (None, _) => false,
                (_, None) => true,
                (Some(worst), Some(other)) => (other > worst) == self.above,
            };
            if worse { other } else { worst }
        });
        let (value, text) = worst.unwrap_or((None, "not sent".into()));
        Limited {
            limit: self.text.clone(),
            measured: text,
            broken: value.is_none_or(|value| {
                if self.above {
                    value > self.value
                } else {
                    value < self.value
                }
            }),
        }
    }

    /// None without anything to measure.
    fn measure(&self, request: &Request) -> (Option<f64>, String) {
        let count = |count: u64| {
            let share = count as f64 * 100.0 / request.count.max(1) as f64;
            let value = if self.share { share } else { count as f64 };
            let text = if self.share {
                format!("{}%", rounded(share))
            } else {
                count.to_string()
            };
            (Some(value), text)
        };
        let time = |time: f64| match request.answered() {
            0 => (None, "no response".into()),
            _ => (Some(time), super::console::time(time)),
        };
        match self.metric {
            Metric::Average => time(request.average),
            Metric::Max => time(request.max),
            Metric::Percentile(percent) => time(request.percentile(percent)),
            Metric::Failed => count(request.failed),
            Metric::NoResponse => count(request.no_response),
            Metric::Rate => {
                let rate = request.per_second;
                (Some(rate), format!("{}/s", rounded(rate)))
            }
        }
    }

    /// The percentile it needs, if any.
    pub(crate) fn percentile(&self) -> Option<f64> {
        match self.metric {
            Metric::Percentile(percent) => Some(percent),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str) -> Request {
        Request {
            name: name.into(),
            count: 200,
            failed: 3,
            no_response: 1,
            per_second: 40.0,
            average: 100.0,
            max: 900.0,
            percentiles: [("p95".to_owned(), 480.0)].into(),
            ..Request::default()
        }
    }

    #[test]
    fn limits_are_checked_against_the_right_numbers() {
        let mut slow = request("Shop / Log in [v2]");
        slow.percentiles.insert("p95".into(), 700.0);
        let requests = [request("Log in"), slow];
        for (limit, broken, measured) in [
            ("p95>500ms", false, "480 ms"),
            ("p95 > 0.4s", true, "480 ms"),
            ("avg>100ms", false, "100 ms"),
            ("max>100ms", true, "900 ms"),
            ("failed>1%", true, "1.5%"),
            ("failed>3", false, "3"),
            ("no-response>0", true, "1"),
            ("rate<50/s", true, "40/s"),
            ("rate<30", false, "40/s"),
            ("p95[Log in]>500ms", false, "480 ms"),
            ("p95[Log in [v2]]>500ms", true, "700 ms"),
            ("p95[Shop / Log in [v2]]>500ms", true, "700 ms"),
        ] {
            let checked = limit.parse::<Limit>().unwrap();
            assert_eq!(checked.unknown_request(&requests), None);
            let result = checked.check(&request("Total"), &requests);
            assert_eq!(
                (result.broken, result.measured.as_str()),
                (broken, measured),
                "{limit}"
            );
        }
        let unknown: Limit = "p95[Other]>1s".parse().unwrap();
        assert_eq!(unknown.unknown_request(&requests), Some("Other"));
    }

    #[test]
    fn times_cannot_be_kept_without_a_response() {
        let mut total = request("Total");
        total.no_response = total.count;
        for limit in ["p95>1h", "avg<1ms"] {
            let result = limit.parse::<Limit>().unwrap().check(&total, &[]);
            assert!(result.broken);
            assert_eq!(result.measured, "no response");
        }
    }

    #[test]
    fn mistakes_are_explained() {
        for (limit, expected) in [
            ("p95", "expected a limit"),
            ("speed>1", "\"speed\" cannot be limited"),
            ("p95>500", "500 needs a unit"),
            ("failed>x%", "\"x\" is not a number"),
            ("p101>1s", "cannot be limited"),
            ("p95[Log in>1s", "a ] is missing"),
        ] {
            let error = limit.parse::<Limit>().unwrap_err();
            assert!(error.contains(expected), "{limit}: {error}");
        }
    }
}
