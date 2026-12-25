//! Between requests and code: reads cURL commands, writes cURL, JavaScript and
//! Python.
mod curl;
mod snippet;

pub use curl::{CurlError, Imported, import_curl};
pub use snippet::{Target, snippet};
