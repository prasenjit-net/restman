//! Things that are written often.
//!
//! In what is written, `|` is where the cursor goes; the text between two of
//! them is selected. A tab is one level of indentation.
use crate::code::Edit;
use std::ops::Range;

pub(super) struct Snippet {
    pub(super) name: &'static str,
    pub(super) about: &'static str,
    text: &'static str,
    /// Whether it is for tests; None for all scripts.
    after: Option<bool>,
}

const fn snippet(
    name: &'static str,
    after: Option<bool>,
    about: &'static str,
    text: &'static str,
) -> Snippet {
    Snippet {
        name,
        about,
        text,
        after,
    }
}

const TEST: Option<bool> = Some(true);
const BEFORE: Option<bool> = Some(false);

const SNIPPETS: &[Snippet] = &[
    snippet(
        "test status",
        TEST,
        "Checks the status code",
        "pm.test(\"Status is 200\", () => {\n\tpm.response.to.have.status(|200|);\n});",
    ),
    snippet(
        "test success",
        TEST,
        "Checks that the status is one from 200 to 299",
        "pm.test(\"Succeeds\", () => {\n\tpm.response.to.be.success;\n});|",
    ),
    snippet(
        "test value in JSON",
        TEST,
        "Checks a value in the body",
        "pm.test(\"Has the right value\", () => {\n\tconst json = pm.response.json();\n\tpm.expect(json.|).to.eql(1);\n});",
    ),
    snippet(
        "test JSON schema",
        TEST,
        "Checks that the body fits a JSON Schema",
        "pm.test(\"Fits the schema\", () => {\n\tpm.response.to.have.jsonSchema({\n\t\ttype: \"object\",\n\t\trequired: [\"|id|\"],\n\t});\n});",
    ),
    snippet(
        "test header",
        TEST,
        "Checks that there is a header",
        "pm.test(\"Has the header\", () => {\n\tpm.response.to.have.header(\"|Content-Type|\");\n});",
    ),
    snippet(
        "test response time",
        TEST,
        "Checks how long the response took",
        "pm.test(\"Is fast\", () => {\n\tpm.expect(pm.response.responseTime).to.be.below(|500|);\n});",
    ),
    snippet(
        "save value from JSON",
        TEST,
        "Keeps a value of the body in a variable, for the requests that follow",
        "pm.environment.set(\"|token|\", pm.response.json().token);",
    ),
    snippet(
        "sign with HMAC",
        BEFORE,
        "Signs the body and adds the signature as a header",
        "const crypto = require(\"crypto-js\");\nconst signature = crypto.HmacSHA256(pm.request.body.toString(), pm.environment.get(\"|secret|\"));\npm.request.headers.upsert({ key: \"X-Signature\", value: signature.toString() });",
    ),
    snippet(
        "skip request",
        BEFORE,
        "Does not send the request unless there is a variable",
        "if (!pm.variables.has(\"|token|\")) {\n\tpm.execution.skipRequest();\n}",
    ),
    snippet(
        "send another request",
        None,
        "Sends a request and waits for its response",
        "const response = await pm.sendRequest(\"|https://example.com|\");\nconsole.log(response.code, response.json());",
    ),
];

/// The snippets for a script with a word that starts with what was typed.
pub(super) fn fitting(typed: &str, after: bool) -> impl Iterator<Item = &'static Snippet> {
    let typed = typed.to_lowercase();
    SNIPPETS.iter().filter(move |snippet| {
        let mut words = snippet.name.split(' ');
        let here = snippet.after.is_none_or(|needed| needed == after);
        here && words.any(|word| word.to_lowercase().starts_with(&typed))
    })
}

impl Snippet {
    pub(super) fn edit(&self, replace: Range<usize>, unit: &str, indentation: &str) -> Edit {
        written(self.text, replace, unit, indentation)
    }
}

/// Write a text with marks for the cursor and tabs for indentation.
pub(super) fn written(text: &str, replace: Range<usize>, unit: &str, indentation: &str) -> Edit {
    let text = text.replace('\n', &format!("\n{indentation}"));
    let mut parts = text.split('|').map(|part| part.replace('\t', unit));
    let mut with = parts.next().unwrap_or_default();
    let start = replace.start + with.len();
    let (second, third) = (parts.next(), parts.next());
    with.extend(second.clone());
    let end = match third {
        Some(third) => {
            let end = replace.start + with.len();
            with.push_str(&third);
            end
        }
        None => start,
    };
    Edit {
        replace,
        with,
        selection: start..end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_have_no_mistakes() {
        for snippet in SNIPPETS {
            let edit = snippet.edit(0..0, "  ", "");
            // The one that has to be completed.
            let code = edit.with.replace("(json.)", "(json.id)");
            assert_eq!(restman_engine::check_script(&code), None, "{code}");
            assert!(!edit.with.contains(['|', '\t']), "{}", edit.with);
        }
    }

    #[test]
    fn marks_and_tabs_are_replaced() {
        let edit = written("f(|a|, {\n\tb\n})", 3..5, "    ", "  ");
        assert_eq!(edit.apply("é xx y"), "é f(a, {\n      b\n  }) y");
        assert_eq!(edit.selection, 5..6);
        assert_eq!(written("f(|)", 0..0, "", "").selection, 2..2);
        assert_eq!(written("f()", 0..0, "", "").selection, 3..3);
    }
}
