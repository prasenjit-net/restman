//! Runs Postman scripts. The `pm` API and its libraries are Postman's own
//! sandbox bundle (see `vendor/`), executed by an embedded QuickJS engine.
//!
//! Scripts have no access to files, processes or the network. What they may do
//! outside the engine goes through [`Host`].
mod check;
mod console;
mod native;
mod sandbox;

pub use check::{SyntaxError, check};
pub use sandbox::{
    Assertion, Host, HostReply, Outcome, Sandbox, SandboxError, Script, ScriptFailure,
};

/// The license of Postman's sandbox, to be passed on with every binary.
pub const LICENSE: &str = concat!(
    "postman-sandbox 6.9.0, © Postdot Technologies\n\n",
    include_str!("../vendor/LICENSE.md")
);
