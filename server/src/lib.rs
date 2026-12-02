//! The server companion: GrouPN's control plane on the hub, reachable only inside the VPN.
//!
//! [`db`] is its SQLite database, which replaces gen.py's `state.json`.

pub mod db;
