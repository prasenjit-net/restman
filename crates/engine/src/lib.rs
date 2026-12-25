//! Executes Postman requests: resolves variables, runs scripts, applies auth,
//! sends over HTTP and runs whole collections, following postman-runtime's behavior.
//!
//! Front ends only render the [`Event`]s a run reports.
mod auth;
mod behavior;
mod body;
mod client;
mod connect;
mod cookies;
mod data;
mod decode;
mod dynamic;
mod outline;
mod plan;
mod prepare;
mod runner;
mod scripts;
mod variables;

pub use behavior::Behavior;
pub use client::{Client, ClientOptions, Redirect, Response, SendError, Timings};
pub use cookies::{CookieJar, StoredCookie};
pub use data::{DataError, parse_data};
pub use outline::{Outline, OutlineBody, OutlinePart, PartContent, outline};
pub use plan::{Step, UnknownFolder, plan, step_for};
pub use prepare::{PrepareError, PreparedRequest, prepare};
pub use restman_sandbox::{Assertion, LICENSE as SANDBOX_LICENSE, ScriptFailure};
pub use runner::{Event, Failure, RunError, RunOptions, Summary, run, send};
pub use variables::{Scope, Variables, references};
