//! Console arguments arrive in teleport-javascript's format: a flat list where
//! strings are indices into the list, and `_n` refers to special values kept in
//! its last element.
use serde_json::{Map, Value};

/// The text of one console call, or None when it is not in the expected format.
pub(crate) fn text(encoded: &str) -> Option<String> {
    let list: Vec<Value> = serde_json::from_str(encoded).ok()?;
    let arguments = list.first()?.as_array()?;
    let decoder = Decoder { list: &list };
    let texts: Vec<_> = arguments
        .iter()
        .map(|argument| match decoder.decode(argument, &mut Vec::new()) {
            Value::String(text) => text,
            other => other.to_string(),
        })
        .collect();
    Some(texts.join(" "))
}

struct Decoder<'a> {
    list: &'a [Value],
}

impl Decoder<'_> {
    fn decode(&self, value: &Value, parents: &mut Vec<usize>) -> Value {
        let Value::String(reference) = value else {
            return value.clone();
        };
        if let Some(special) = reference.strip_prefix('_') {
            let index: Option<usize> = special.parse().ok();
            let special = index.and_then(|index| self.list.last()?.get(index)?.as_str());
            return special.map_or(Value::Null, describe);
        }
        let Some((index, target)) = reference
            .parse()
            .ok()
            .and_then(|index: usize| Some((index, self.list.get(index)?)))
        else {
            return Value::Null;
        };
        if parents.contains(&index) {
            return "[Circular]".into();
        }
        parents.push(index);
        let decoded = match target {
            Value::Array(items) => items
                .iter()
                .map(|item| self.decode(item, parents))
                .collect(),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| (key.clone(), self.decode(item, parents)))
                    .collect::<Map<_, _>>(),
            ),
            other => other.clone(),
        };
        parents.pop();
        decoded
    }
}

/// Values JSON cannot express, marked by a one-letter prefix.
fn describe(special: &str) -> Value {
    let Some(kind) = special.chars().next() else {
        return Value::Null;
    };
    let rest = &special[kind.len_utf8()..];
    let nested = |name: &str| {
        format!(
            "{name} {}",
            text(&format!("[[\"1\"],{rest}]")).unwrap_or_else(|| rest.into())
        )
    };
    match kind {
        'u' => "undefined".into(),
        'n' | 'D' | 'R' => rest.into(),
        'b' => format!("{rest}n").into(),
        's' => format!("Symbol({rest})").into(),
        'M' => collection("Map", rest),
        'S' => collection("Set", rest),
        'B' => nested("Buffer").into(),
        _ => nested("TypedArray").into(),
    }
}

/// Maps and sets hold their entries as another encoded list.
fn collection(name: &str, encoded: &str) -> Value {
    let list: Vec<Value> = serde_json::from_str(encoded).unwrap_or_default();
    let entries = Decoder { list: &list }.decode(&"0".into(), &mut Vec::new());
    format!("{name} {entries}").into()
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn arguments_are_joined_and_specials_named() {
        let encoded = r#"[["1","2","_0",3,null],"hi",{"a":"3"},[1],["D1970-01-01T00:00:00.000Z"]]"#;
        assert_eq!(
            text(encoded).unwrap(),
            r#"hi {"a":[1]} 1970-01-01T00:00:00.000Z 3 null"#
        );
        assert_eq!(
            text(r#"[["_0","_1"],["u","S[[1,2]]"]]"#).unwrap(),
            "undefined Set [1,2]"
        );
    }

    #[test]
    fn cycles_and_garbage_are_survivable() {
        assert_eq!(
            text(r#"[["1"],{"me":"1"}]"#).unwrap(),
            r#"{"me":"[Circular]"}"#
        );
        assert_eq!(text(r#"[["9"]]"#).unwrap(), "null");
        assert!(text("nope").is_none());
    }
}
