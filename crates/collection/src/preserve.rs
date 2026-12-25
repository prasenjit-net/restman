//! Lay out rewritten JSON like the file it came from.
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Give `new` the key order of `old`, and put back values the model treats as
/// absent (such as `null` or `[]`) where the source spelled them out.
pub(crate) fn align(old: &Value, new: Value) -> Value {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => Value::Object(align_object(old, new)),
        (Value::Array(old), Value::Array(new)) => Value::Array(align_array(old, new)),
        (_, new) => new,
    }
}

fn align_object(old: &Map<String, Value>, new: Map<String, Value>) -> Map<String, Value> {
    let mut new: Vec<(String, Option<Value>)> = new
        .into_iter()
        .map(|(key, value)| (key, Some(value)))
        .collect();
    let positions: HashMap<String, usize> = new
        .iter()
        .enumerate()
        .map(|(index, (key, _))| (key.clone(), index))
        .collect();
    let mut out = Map::new();
    for (key, before) in old {
        let after = positions.get(key).and_then(|&index| new[index].1.take());
        match after {
            Some(after) => {
                out.insert(key.clone(), align(before, after));
            }
            None if means_absent(key, before) => {
                out.insert(key.clone(), before.clone());
            }
            None => {}
        }
    }
    for (key, value) in new {
        if let Some(value) = value {
            out.insert(key, value);
        }
    }
    out
}

/// Whether leaving the field out says the same thing. `false` only qualifies
/// for `disabled`: a missing `enabled`, for one, means true.
fn means_absent(key: &str, value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(false) => key == "disabled",
        Value::Array(items) => items.is_empty(),
        Value::String(text) => text.is_empty() && matches!(key, "urlencoded" | "formdata"),
        _ => false,
    }
}

/// Pair elements by identity so inserting or moving one does not reshuffle the
/// layout of its neighbours. In equal-length lists, what is left (renamed or
/// anonymous elements) pairs up by position.
fn align_array(old: &[Value], new: Vec<Value>) -> Vec<Value> {
    let mut by_identity: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (index, value) in old.iter().enumerate().rev() {
        if let Some(identity) = identity(value) {
            by_identity.entry(identity).or_default().push(index);
        }
    }
    let mut taken = vec![false; old.len()];
    let mut partners = Vec::with_capacity(new.len());
    for value in &new {
        let partner = identity(value)
            .and_then(|identity| by_identity.get(&identity))
            .and_then(|indices| indices.iter().rev().find(|&&index| !taken[index]).copied());
        if let Some(partner) = partner {
            taken[partner] = true;
        }
        partners.push(partner);
    }
    let same_length = old.len() == new.len();
    new.into_iter()
        .zip(partners)
        .enumerate()
        .map(|(index, (value, partner))| {
            match partner.or((same_length && !taken[index]).then_some(index)) {
                Some(partner) => align(&old[partner], value),
                None => value,
            }
        })
        .collect()
}

fn identity(value: &Value) -> Option<(&str, &str)> {
    ["id", "_postman_id", "key", "name", "listen"]
        .into_iter()
        .find_map(|field| Some((field, value.get(field)?.as_str()?)))
}
