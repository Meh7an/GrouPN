//! The IPC spike (M0.3, M0.4): a tonic server on a Windows named pipe and on a Linux or macOS
//! Unix socket, with peer authorization. M3.1 moves what survives into the agent and deletes
//! this crate.

mod peer;
#[cfg(windows)]
pub mod pipe;
mod service;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod uds;
#[cfg(windows)]
pub mod win_security;

/// Code generated from `proto/spike.proto`.
pub mod proto {
    tonic::include_proto!("groupn.spike.v1");
}

pub use peer::{PeerConn, PeerInfo};
pub use service::SpikeService;
