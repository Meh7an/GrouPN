//! A fake GrouPN agent for the app shells (M4.2 to M4.4) and their UI tests.
//!
//! It serves the M1.2 contract on the transport the real agent uses, a named pipe on Windows and
//! a Unix socket elsewhere, and plays scripted states instead of running a tunnel. Its statuses
//! are `shared` values sent through `contract`'s mapping, as the real agent's will be. Its
//! health ([`health`]) can show a crash loop or a stale stream, and it answers the diagnostics
//! export with a sample report.
//!
//! It never touches WireGuard, sing-box or any real config, and its bundles hold no keys: a fake
//! bundle is a small JSON file that names a device ([`bundle`]).

mod admin;
pub mod agent;
pub mod bundle;
pub mod console;
pub mod health;
pub mod lan;
pub mod scenario;
pub mod transport;

use std::fmt;

pub use agent::{FakeAgent, Fault, Options, Phase, Timings, exceptions::ExceptionFault};
pub use console::Command;
pub use health::HealthMode;
pub use scenario::Scenario;

/// A scenario name or console command that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(String);

impl ParseError {
    fn new(message: String) -> Self {
        Self(message)
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}
