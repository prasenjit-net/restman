//! Postman collection v2.1 and environment files, with no I/O and no UI.
//!
//! Reading a file and writing it back loses nothing: fields this crate does not
//! know are kept, and [`Document::to_json`] restores the source's key order,
//! indentation and explicit empty values such as `null` so saves give small diffs.
mod auth;
mod body;
mod document;
mod environment;
mod item;
mod lenient;
mod preserve;
mod url;
mod value;

pub use auth::Auth;
pub use body::{Body, FileBody, FileSource, FormParam};
pub use document::{Document, FormatError};
pub use environment::{Environment, EnvironmentValue};
pub use item::{
    Collection, Event, Folder, Info, Item, Request, RequestItem, RequestSpec, SCHEMA_V2_1,
    SavedResponse, Script, script_source, set_script_source,
};
pub use url::{Url, UrlParts, UrlPath, UrlSegment};
pub use value::{Description, Headers, KeyValue, TextOrLines, Variable, display_value};

/// Fields that were in the file but are not modelled.
pub type Extra = serde_json::Map<String, serde_json::Value>;
