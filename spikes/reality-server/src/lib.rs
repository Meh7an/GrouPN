//! Spike (v0.2 M0.2): a REALITY + VLESS + Vision server on the vendored rustls fork, to learn
//! whether our own server can replace sing-box on the hub. Throwaway code.

pub mod auth;
pub mod cert;
pub mod hello;
mod record;
pub mod server;
pub mod target;
pub mod tls;
pub mod vision;
pub mod vless;

pub use server::{Accepted, Config, Error, Fallback, Frame, Server};
