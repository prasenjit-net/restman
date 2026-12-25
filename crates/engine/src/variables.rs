use crate::dynamic;
use restman_collection::{Environment, Variable, display_value};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

pub type Scope = HashMap<String, Value>;

/// How often a value may itself expand to more variables, as in Postman.
const MAX_PASSES: usize = 19;

/// The variable scopes, strongest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variables {
    pub local: Scope,
    pub data: Scope,
    pub environment: Scope,
    /// Shown to scripts as `pm.environment.name`.
    pub environment_name: Option<String>,
    pub collection: Scope,
    pub globals: Scope,
    /// Names whose values are secret; only for showing, never for sending.
    pub secret: BTreeSet<String>,
}

impl Variables {
    pub fn environment_scope(environment: &Environment) -> Scope {
        environment
            .values
            .iter()
            .filter(|value| value.is_enabled())
            .map(|value| (value.key.clone(), value.value.clone().unwrap_or_default()))
            .collect()
    }

    pub fn collection_scope(variables: &[Variable]) -> Scope {
        variables
            .iter()
            .filter(|variable| !variable.disabled)
            .map(|variable| {
                let value = variable.value.clone().unwrap_or_default();
                (variable.name().to_owned(), value)
            })
            .collect()
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        [
            &self.local,
            &self.data,
            &self.environment,
            &self.collection,
            &self.globals,
        ]
        .into_iter()
        .find_map(|scope| scope.get(name))
    }

    /// Replace every `{{name}}`. Names that are not defined stay as written.
    pub fn resolve(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for _ in 0..MAX_PASSES {
            match self.replace_once(&text) {
                Some(replaced) => text = replaced,
                None => break,
            }
        }
        text
    }

    /// One pass over the text; None when nothing could be replaced.
    fn replace_once(&self, text: &str) -> Option<String> {
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        let mut replaced = false;
        for (start, end) in references(text) {
            let name = &text[start + 2..end - 2];
            let value = match self.get(name) {
                Some(value) => Some(display_value(value)),
                None => name.strip_prefix('$').and_then(dynamic::generate),
            };
            if let Some(value) = value {
                out.push_str(&text[copied..start]);
                out.push_str(&value);
                copied = end;
                replaced = true;
            }
        }
        out.push_str(&text[copied..]);
        replaced.then_some(out)
    }
}

/// Names still written as `{{name}}` in resolved text.
pub(crate) fn unresolved(text: &str, names: &mut BTreeSet<String>) {
    for (start, end) in references(text) {
        names.insert(text[start + 2..end - 2].to_owned());
    }
}

/// Byte ranges of the `{{references}}` in a text, braces included; the same as
/// Postman's `{{([^{}]*?)}}`.
pub fn references(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find("{{") {
        let name = from + offset + 2;
        match text[name..].find(['{', '}']) {
            Some(length) if text[name + length..].starts_with("}}") => {
                let end = name + length + 2;
                found.push((name - 2, end));
                from = end;
            }
            // `{{{name}}`: the reference may start one brace later.
            Some(_) => from = name - 1,
            None => break,
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn variables() -> Variables {
        let scope = |pairs: &[(&str, Value)]| {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect()
        };
        Variables {
            local: scope(&[("a", json!("local"))]),
            data: scope(&[("a", json!("data")), ("b", json!("data"))]),
            environment: scope(&[("b", json!("env")), ("host", json!("{{sub}}.test"))]),
            environment_name: None,
            secret: Default::default(),
            collection: scope(&[
                ("sub", json!("api")),
                ("n", json!(3)),
                ("loop", json!("{{loop}}")),
            ]),
            globals: scope(&[("n", json!(9)), ("g", json!("global"))]),
        }
    }

    #[test]
    fn stronger_scopes_win_and_values_may_nest() {
        let variables = variables();
        assert_eq!(
            variables.resolve("{{a}} {{b}} {{n}} {{g}}"),
            "local data 3 global"
        );
        assert_eq!(
            variables.resolve("https://{{host}}/x"),
            "https://api.test/x"
        );
    }

    #[test]
    fn undefined_and_malformed_references_stay_as_written() {
        let variables = variables();
        for text in ["{{missing}}", "{{", "{{a", "{a}", "{{ a }}", "{{$nope}}"] {
            assert_eq!(variables.resolve(text), text);
        }
        assert_eq!(variables.resolve("{{{a}}}"), "{local}");
        assert_eq!(variables.resolve("é{{a}}é"), "élocalé");
        let mut names = BTreeSet::new();
        unresolved("{{x}} {{{y}}} {{x}}", &mut names);
        assert_eq!(names.into_iter().collect::<Vec<_>>(), ["x", "y"]);
    }

    #[test]
    fn self_references_end() {
        assert_eq!(variables().resolve("{{loop}}"), "{{loop}}");
    }

    #[test]
    fn dynamic_variables_differ_per_use_unless_overridden() {
        let mut variables = variables();
        let pair = variables.resolve("{{$guid}} {{$guid}}");
        let (first, second) = pair.split_once(' ').unwrap();
        assert!(first.len() == 36 && first != second);
        variables.local.insert("$guid".into(), json!("fixed"));
        assert_eq!(variables.resolve("{{$guid}}"), "fixed");
    }
}
