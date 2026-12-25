//! Executes Postman requests: resolves variables, applies auth, sends over HTTP
//! and runs whole collections, following postman-runtime's behavior.
//!
//! Front ends only render the [`Event`]s a run reports.
mod auth;
mod behavior;
mod body;
mod client;
mod connect;
mod decode;
mod dynamic;
mod plan;
mod prepare;
mod runner;
mod variables;

pub use behavior::Behavior;
pub use client::{Client, ClientOptions, Redirect, Response, SendError, Timings};
pub use plan::{Step, UnknownFolder, plan};
pub use prepare::{PrepareError, PreparedRequest, prepare};
pub use runner::{Event, Failure, RunOptions, Summary, run};
pub use variables::{Scope, Variables};
