//! Check that collection files survive a read and write unchanged:
//! `cargo run -p restman-collection --example round_trip -- FILE...`
use restman_collection::{Collection, Document};
use serde_json::Value;

fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let outcome = match Document::<Collection>::parse(&text) {
            Err(error) => format!("UNREADABLE {error}"),
            Ok(document) => {
                let written = document.to_json().unwrap();
                let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap();
                if written == text {
                    "identical".into()
                } else if parse(text.trim_start_matches('\u{feff}')) == parse(&written) {
                    "same data".into()
                } else {
                    "DATA CHANGED".into()
                }
            }
        };
        failed |= outcome.starts_with(char::is_uppercase);
        println!("{outcome:<12} {path}");
    }
    std::process::exit(failed.into());
}
