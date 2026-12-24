//! The server companion: GrouPN's control plane on the hub, reachable only inside the VPN.
//!
//! - [`db`]: its SQLite database, which replaces gen.py's `state.json`.
//! - [`import`]: the one-time import of gen.py's state; [`render`]: the database as gen.py's
//!   `out/server/` tree, checked against the installed files.
//! - [`pool`] and [`identity`]: the hub's overlay pool (`10.66.0.0/24` on every 0.2.x hub),
//!   published subnets, and who a caller is (decision 5); [`link`]: the hub's WireGuard
//!   interface and overlay.
//! - [`peers`]: add, revoke and re-address, applied to the hub by [`apply`].
//! - [`presence`] and [`probe`]: who is online, and which services answer.
//! - [`bundle`]: what an admin hands a new device; [`admin`]: the signed challenge;
//!   [`actions`]: what a signed action checks and changes; [`settings`]: REALITY's SNI and
//!   the CDN fallback.
//! - [`engine`] and [`switch`]: which server runs the hub, sing-box or `groupn-hub`, as the
//!   marker file says, and the command that moves the hub from one to the other;
//!   [`hub_binary`] finds the hub server's binary and [`wait`] waits for it to come up.
//! - [`init`]: the first setup of a new hub from a release package; [`setup`]: a plan made over
//!   SSH applied on the host, with its backup and rollback.
//! - [`api`]: the HTTP API on the hub's overlay address, which runs the rest on blocking
//!   threads.
//!
//! The logic is synchronous and reaches the hub through [`host::Host`].

pub mod actions;
pub mod admin;
pub mod api;
pub mod apply;
pub mod bundle;
pub mod db;
pub mod direct;
pub mod engine;
mod error;
pub mod forwarding;
pub mod front;
pub mod host;
pub mod hub_binary;
pub mod identity;
pub mod import;
pub mod init;
pub mod link;
pub mod peers;
pub mod pool;
pub mod presence;
pub mod probe;
pub mod render;
pub mod settings;
pub mod setup;
pub mod switch;
#[cfg(test)]
mod testing;
pub mod wait;

pub use error::Error;
