//! The node's in-process transport (M2.7): VLESS with Vision over REALITY, carrying Chrome 158's
//! ClientHello, and VLESS over a WebSocket and TLS for the CDN exit. The agent implements its
//! `Transport` trait over [`Client`]. With the `server` feature, [`server`] gives the hub the
//! same VLESS and Vision code.
//!
//! TLS runs on the vendored rustls fork, with aws-lc-rs. A few small pieces follow cfal/shoes
//! (MIT, THIRD-PARTY.md).

mod client;
mod der;
mod error;
mod guard;
mod hello;
#[cfg(test)]
mod interop;
mod kx;
mod random;
mod reality;
#[cfg(feature = "server")]
pub mod server;
mod target;
mod tls;
mod vision;
mod vless;
mod ws;
mod xudp;

pub use client::{
    Bind, Client, DIAL_TIMEOUT, Event, Resolve, Route, SecureStream, Stream, WebRoots,
};
pub use error::Error;
pub use target::{Target, TargetHost};
pub use xudp::{MAX_DATAGRAM, UdpReceiver, UdpSender};
