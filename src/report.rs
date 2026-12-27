//! Machine-readable results of a run.
use restman_engine::{Event, Summary};
use serde_json::{Value, json};

/// What happened to one request in one iteration.
struct Execution {
    iteration: usize,
    /// Folders and request name, joined with ` / `.
    name: String,
    id: Option<String>,
    request: Option<Value>,
    response: Option<Value>,
    seconds: f64,
    skipped: bool,
    tests: Vec<Test>,
    /// Failed requests and uncaught script errors.
    errors: Vec<(String, String)>,
}

struct Test {
    name: String,
    skipped: bool,
    failure: Option<(String, String)>,
}

pub(crate) struct Report {
    collection: String,
    started: jiff::Timestamp,
    iteration: usize,
    executions: Vec<Execution>,
}

impl Report {
    pub(crate) fn new(collection: &str) -> Self {
        Self {
            collection: collection.into(),
            started: jiff::Timestamp::now(),
            iteration: 0,
            executions: Vec::new(),
        }
    }

    pub(crate) fn event(&mut self, event: &Event) {
        match event {
            Event::IterationStarted { number, .. } => self.iteration = *number,
            Event::RequestStarted { step } => {
                let mut path = step.folders.clone();
                path.push(step.name());
                self.executions.push(Execution {
                    iteration: self.iteration,
                    name: path.join(" / "),
                    id: step.item.id.clone(),
                    request: None,
                    response: None,
                    seconds: 0.0,
                    skipped: false,
                    tests: Vec::new(),
                    errors: Vec::new(),
                });
            }
            _ => {
                if let Some(execution) = self.executions.last_mut() {
                    execution.event(event);
                }
            }
        }
    }

    pub(crate) fn json(&self, summary: &Summary) -> String {
        let answered = summary.requests - summary.requests_failed;
        let average = summary.response_time.as_millis() as f64 / answered.max(1) as f64;
        let failures: Vec<_> = self
            .executions
            .iter()
            .flat_map(|execution| execution.failures_json())
            .collect();
        let executions: Vec<_> = self.executions.iter().map(Execution::json).collect();
        let report = json!({
            "collection": {"info": {"name": self.collection}},
            "run": {
                "stats": {
                    "iterations": {"total": summary.iterations},
                    "requests": {"total": summary.requests, "failed": summary.requests_failed},
                    "assertions": {
                        "total": summary.tests,
                        "failed": summary.tests_failed,
                        "pending": summary.tests_skipped,
                    },
                    "scripts": {"failed": summary.scripts_failed},
                },
                "timings": {
                    "started": self.started.as_millisecond(),
                    "completed": self.started.as_millisecond() + summary.duration.as_millis() as i64,
                    "responseAverage": average,
                },
                "transfers": {"responseTotal": summary.received},
                "executions": executions,
                "failures": failures,
            },
        });
        format!("{report:#}\n")
    }

    /// One test suite per request and iteration.
    pub(crate) fn junit(&self, summary: &Summary) -> String {
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        xml.push_str(&format!(
            "<testsuites name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"{}\" time=\"{:.3}\">\n",
            escape(&self.collection),
            summary.tests,
            summary.tests_failed,
            summary.requests_failed + summary.scripts_failed,
            summary.tests_skipped,
            summary.duration.as_secs_f64(),
        ));
        for execution in self
            .executions
            .iter()
            .filter(|execution| !execution.skipped)
        {
            execution.junit(&mut xml, summary.iterations > 1, self.started);
        }
        xml.push_str("</testsuites>\n");
        xml
    }
}

impl Execution {
    fn event(&mut self, event: &Event) {
        match event {
            Event::Sending { request } | Event::Answering { request, .. } => {
                self.request = Some(json!({"method": request.method, "url": request.url.as_str()}));
            }
            Event::Received { response } => {
                self.seconds = response.timings.total.as_secs_f64();
                self.response = Some(json!({
                    "code": response.status,
                    "status": response.reason,
                    "responseTime": response.timings.total.as_millis() as u64,
                    "responseSize": response.body.len(),
                }));
            }
            Event::Failed { failure } => {
                self.errors
                    .push(("RequestError".into(), failure.to_string()));
            }
            Event::ScriptRequest {
                request,
                outcome: Err(error),
            } => {
                let message = format!("{} {}: {error}", request.method, request.url);
                self.errors.push(("RequestError".into(), message));
            }
            Event::ScriptFailed { listen, failure } => {
                let message = format!("{listen} script: {}", failure.message);
                self.errors.push((failure.kind.clone(), message));
            }
            Event::Skipped => self.skipped = true,
            Event::Test { assertion } => self.tests.push(Test {
                name: assertion.name.clone(),
                skipped: assertion.skipped,
                failure: assertion
                    .failure
                    .as_ref()
                    .map(|failure| (failure.kind.clone(), failure.message.clone())),
            }),
            _ => {}
        }
    }

    fn json(&self) -> Value {
        let tests: Vec<_> = self
            .tests
            .iter()
            .map(|test| {
                let mut json = json!({"assertion": test.name, "skipped": test.skipped});
                if let Some((kind, message)) = &test.failure {
                    json["error"] = json!({"name": kind, "message": message, "test": test.name});
                }
                json
            })
            .collect();
        let errors: Vec<_> = self
            .errors
            .iter()
            .map(|(kind, message)| json!({"name": kind, "message": message}))
            .collect();
        json!({
            "cursor": {"iteration": self.iteration - 1},
            "item": {"id": self.id, "name": self.name},
            "skipped": self.skipped,
            "request": self.request,
            "response": self.response,
            "assertions": tests,
            "errors": errors,
        })
    }

    fn failures_json(&self) -> Vec<Value> {
        let failure = |kind: &str, message: &str, test: Option<&str>| {
            json!({
                "error": {"name": kind, "message": message, "test": test},
                "source": {"id": self.id, "name": self.name},
                "cursor": {"iteration": self.iteration - 1},
            })
        };
        let errors = self
            .errors
            .iter()
            .map(|(kind, message)| failure(kind, message, None));
        let tests = self.tests.iter().filter_map(|test| {
            let (kind, message) = test.failure.as_ref()?;
            Some(failure(kind, message, Some(&test.name)))
        });
        errors.chain(tests).collect()
    }

    fn junit(&self, xml: &mut String, numbered: bool, started: jiff::Timestamp) {
        let name = if numbered {
            format!("{} (iteration {})", self.name, self.iteration)
        } else {
            self.name.clone()
        };
        let name = escape(&name);
        let count =
            |wanted: &dyn Fn(&Test) -> bool| self.tests.iter().filter(|test| wanted(test)).count();
        // Errors outside a test get a test case of their own, or CI systems
        // would not show them.
        xml.push_str(&format!(
            "  <testsuite name=\"{name}\" timestamp=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"{}\" time=\"{:.3}\">\n",
            started.strftime("%Y-%m-%dT%H:%M:%S"),
            self.tests.len() + self.errors.len(),
            count(&|test| test.failure.is_some()),
            self.errors.len(),
            count(&|test| test.skipped),
            self.seconds,
        ));
        for (kind, message) in &self.errors {
            let (kind, message) = (escape(kind), escape(message));
            xml.push_str(&format!(
                "    <testcase name=\"{kind}\" classname=\"{name}\">\n      <error type=\"{kind}\" message=\"{message}\"/>\n    </testcase>\n"
            ));
        }
        for test in &self.tests {
            xml.push_str(&format!(
                "    <testcase name=\"{}\" classname=\"{name}\" time=\"{:.3}\"",
                escape(&test.name),
                self.seconds
            ));
            let detail = match &test.failure {
                Some((kind, message)) => format!(
                    "<failure type=\"{}\" message=\"{}\"/>",
                    escape(kind),
                    escape(message)
                ),
                None if test.skipped => "<skipped/>".into(),
                None => {
                    xml.push_str("/>\n");
                    continue;
                }
            };
            xml.push_str(&format!(">\n      {detail}\n    </testcase>\n"));
        }
        xml.push_str("  </testsuite>\n");
    }
}

/// Text for an XML attribute. Control characters have no representation in
/// XML 1.0 at all.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            control if control.is_control() || matches!(control, '\u{fffe}' | '\u{ffff}') => {
                out.push('\u{fffd}');
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn attributes_stay_well_formed() {
        assert_eq!(
            escape("a<b> & \"c\"\n\u{1b}é"),
            "a&lt;b&gt; &amp; &quot;c&quot;&#10;\u{fffd}é"
        );
    }
}
