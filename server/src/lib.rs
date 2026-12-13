//! The server companion: GrouPN's control plane on the hub, reachable only inside the VPN.
//!
//! - [`db`]: its SQLite database, which replaces gen.py's `state.json`.
//! - [`import`]: the one-time import of gen.py's state; [`render`]: the database as gen.py's
//!   `out/server/` tree, checked against the installed files.
//! - [`pool`] and [`identity`]: the `10.66.0.0/24` pool, published subnets, and who a caller
//!   is (decision 5).
//! - [`peers`]: add, revoke and re-address, applied to the hub by [`apply`].
//! - [`presence`] and [`probe`]: who is online, and which services answer.
//! - [`bundle`]: what an admin hands a new device; [`admin`]: the signed challenge;
//!   [`actions`]: what a signed action checks and changes; [`settings`]: REALITY's SNI and
//!   the CDN fallback.
//! - [`engine`] and [`switch`]: which server runs the hub, sing-box or `groupn-hub`, as the
//!   marker file says, and the command that moves the hub from one to the other;
//!   [`hub_binary`] finds the hub server's binary and [`wait`] waits for it to come up.
//! - [`init`]: the first setup of a new hub from a release package.
//! - [`api`]: the HTTP API on `10.66.0.1`, which runs the rest on blocking threads.
//!
//! The logic is synchronous and reaches the hub through [`host::Host`].

pub mod actions;
pub mod admin;
pub mod api;
pub mod apply;
pub mod bundle;
pub mod db;
pub mod engine;
mod error;
pub mod host;
pub mod hub_binary;
pub mod identity;
pub mod import;
pub mod init;
pub mod peers;
pub mod pool;
pub mod presence;
pub mod probe;
pub mod render;
pub mod settings;
pub mod switch;
#[cfg(test)]
mod testing;
pub mod wait;

pub use error::Error;
