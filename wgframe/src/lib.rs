//! Carries WireGuard's UDP datagrams as one length-prefixed TCP stream, so a TCP proxy
//! (VLESS+REALITY) moves them on its bulk-stream path instead of relaying them one by one.
//!
//! The wire format and the command line match the Go wgframe: each datagram is a 2-byte
//! big-endian length followed by the datagram, back to back on one TCP stream.
//!
//! - [`Client`] runs on a node. It listens on WireGuard's UDP endpoint and keeps one stream to
//!   its [`Upstream`] (a local proxy's TCP port, or the agent's transport), replacing it when it
//!   closes or stalls.
//! - [`Server`] runs next to the WireGuard hub. Each TCP stream gets its own connected UDP socket
//!   to WireGuard, and the whole stream closes when either direction ends.

mod client;
mod error;
mod frame;
mod pump;
mod server;
mod socket;
mod stall;
mod task;
mod upstream;

pub use client::{Client, ClientConfig, StreamStatus};
pub use error::Error;
pub use frame::MAX_DATAGRAM;
pub use server::{Server, ServerConfig, serve_stream};
pub use upstream::Upstream;
