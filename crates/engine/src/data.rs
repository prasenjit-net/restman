use crate::Scope;
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
#[error("the data file must hold a JSON list of objects or CSV with a header row")]
pub struct DataError;

/// Read an iteration data file: a JSON list of objects, or CSV whose first row
/// names the columns. As in Newman, unquoted CSV numbers become numbers, so
/// codes such as 007 need quotes.
pub fn parse_data(text: &str) -> Result<Vec<Scope>, DataError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_json::from_str(text) {
        Ok(Value::Array(rows)) => rows
            .into_iter()
            .map(|row| match row {
                Value::Object(fields) => Ok(fields.into_iter().collect()),
                _ => Err(DataError),
            })
            .collect(),
        // A single object counts as one row.
        Ok(Value::Object(fields)) => Ok(vec![fields.into_iter().collect()]),
        Ok(_) => Err(DataError),
        Err(_) if text.trim_start().starts_with(['[', '{']) => Err(DataError),
        Err(_) => csv(text),
    }
}

fn csv(text: &str) -> Result<Vec<Scope>, DataError> {
    let mut rows = records(text).into_iter();
    let names: Vec<_> = rows
        .next()
        .ok_or(DataError)?
        .into_iter()
        .map(|field| field.text)
        .collect();
    Ok(rows
        .map(|row| {
            names
                .iter()
                .cloned()
                .zip(row.into_iter().map(Field::into_value))
                .collect()
        })
        .collect())
}

#[derive(Default)]
struct Field {
    text: String,
    quoted: bool,
}

impl Field {
    fn into_value(self) -> Value {
        if self.quoted {
            return Value::String(self.text);
        }
        // Rust also reads words such as "inf" and "nan" as numbers.
        let numeric = |byte: u8| byte.is_ascii_digit() || b"+-.eE".contains(&byte);
        match self.text.parse::<f64>() {
            Ok(number) if number.is_finite() && self.text.bytes().all(numeric) => {
                if number.fract() == 0.0 && number.abs() < 9e15 {
                    Value::from(number as i64)
                } else {
                    Value::from(number)
                }
            }
            _ => Value::String(self.text),
        }
    }
}

/// Split CSV into records. Quotes may span lines; a quote in the middle of an
/// unquoted field is an ordinary character. Blank lines are skipped.
fn records(text: &str) -> Vec<Vec<Field>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = Field::default();
    let mut inside = false;
    let mut characters = text.chars().peekable();
    let finish = |field: &mut Field| {
        let mut done = std::mem::take(field);
        if !done.quoted {
            done.text = done.text.trim().to_owned();
        }
        done
    };
    while let Some(character) = characters.next() {
        match character {
            '"' if inside => {
                if characters.next_if_eq(&'"').is_some() {
                    field.text.push('"');
                } else {
                    inside = false;
                }
            }
            _ if inside => field.text.push(character),
            '"' if !field.quoted && field.text.trim().is_empty() => {
                field = Field {
                    text: String::new(),
                    quoted: true,
                };
                inside = true;
            }
            ',' => record.push(finish(&mut field)),
            '\r' if characters.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                record.push(finish(&mut field));
                records.push(std::mem::take(&mut record));
            }
            // Space between a closing quote and the delimiter.
            _ if field.quoted && character.is_whitespace() => {}
            _ => field.text.push(character),
        }
    }
    record.push(finish(&mut field));
    records.push(record);
    records.retain(|record| {
        record.len() > 1
            || record
                .iter()
                .any(|field| field.quoted || !field.text.is_empty())
    });
    records
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(text: &str) -> Vec<Value> {
        parse_data(text)
            .unwrap()
            .into_iter()
            .map(|row| Value::Object(row.into_iter().collect()))
            .collect()
    }

    #[test]
    fn csv_values_are_typed_unless_quoted() {
        assert_eq!(
            rows(
                "\u{feff}id, name ,note\r\n1, Ada ,\"5\"\r\n-2.5,\"a, \"\"b\"\"\nc\",007\r\n\r\n3,x\r\n"
            ),
            [
                json!({"id": 1, "name": "Ada", "note": "5"}),
                json!({"id": -2.5, "name": "a, \"b\"\nc", "note": 7}),
                json!({"id": 3, "name": "x"}),
            ]
        );
        assert_eq!(rows("a\n1.2.3\n1e5\ninf\n")[1], json!({"a": 100000}));
    }

    #[test]
    fn json_must_be_a_list_of_objects() {
        assert_eq!(rows(r#"[{"a": [1]}, {}]"#), [json!({"a": [1]}), json!({})]);
        for bad in ["[1]", "3", "[{", ""] {
            assert!(parse_data(bad).is_err(), "{bad}");
        }
    }
}
