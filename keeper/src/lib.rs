//! The GrouPN keeper (M1.2). Windows removes a WireGuardNT or Wintun adapter when the process
//! that created it exits, so an agent that restarts for an upgrade would take the overlay
//! address, and every TCP session on it, down with it. The keeper is a small service that the
//! upgrade does not restart: it creates the adapters when the agent asks and holds them, and the
//! agent opens them by name and configures them. The agent that stops for an upgrade asks the
//! keeper to keep them; the next one claims them.
//!
//! The protocol and the hold rules build everywhere and are tested everywhere; the service, the
//! pipe and the DLL calls are Windows only.

pub mod hold;
pub mod protocol;

#[cfg(windows)]
mod client;
#[cfg(windows)]
mod dll;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
pub mod service;

#[cfg(windows)]
pub use client::{Client, Made};
pub use protocol::Adapter;
