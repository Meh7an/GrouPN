//! `groupn-hub`, the hub's own REALITY + VLESS + Vision server on TCP 443 (v0.2 Phase 2), in
//! place of sing-box. The wire is sing-box's: our nodes and the phones' sing-box app connect
//! unchanged, and every connection that is not an authenticated client reaches the real target
//! unchanged. wgframe streams are served in this process; other TCP requests go out as the hub's
//! sing-box config sends them, with the hub's loopback refused.
//!
//! The CDN fallback is a second listener, sing-box's `cdn-in`: TLS with the origin certificate,
//! a WebSocket on the secret path and VLESS with no Vision, for the same users, reached through
//! Cloudflare.
//!
//! The REALITY server half runs on the vendored rustls fork (`ServerConnection::new_reality`,
//! `PreparedServerHello`, `FlightPlan`, which plain rustls lacks); VLESS, Vision and the
//! WebSocket are `transport`'s, shared with the client. The config is the companion's rendering,
//! [`shared::hub::HubConfig`].

mod auth;
mod cache;
mod cdn;
mod cert;
mod hello;
mod outbound;
mod record;
mod server;
mod target;
#[cfg(test)]
mod tests;
mod udp;

pub use auth::Rejection;
pub use outbound::Refused;
pub use server::{Error, Fallback, Server, Settings, check};
