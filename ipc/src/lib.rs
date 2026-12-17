//! The local transport between the agent and its callers (M0.3, M0.4, M3.1): gRPC over a
//! Windows named pipe or a Unix socket, each caller authorized before tonic reads a byte.
//!
//! - Windows ([`pipe`]): the pipe's DACL gives SYSTEM, Administrators and the server's own
//!   account full control and INTERACTIVE read and write without creating instances; the
//!   service's pipe sits under `ProtectedPrefix\Administrators`, which only an elevated process
//!   may create.
//! - Linux and macOS ([`uds`]): the socket is 0660 root:<group> inside a 0750 root:<group>
//!   directory, and the accept loop admits only root and members of the group.
//!
//! The agent serves on what [`pipe::incoming`] or [`uds::incoming`] accepts; callers connect
//! with [`channel`]. Every request carries the caller as a [`PeerInfo`] extension.

mod endpoint;
mod peer;
#[cfg(windows)]
pub mod pipe;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod uds;
#[cfg(windows)]
pub mod win_security;

pub use endpoint::Endpoint;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use endpoint::channel;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use endpoint::{AGENT_GROUP, DEFAULT_SOCKET};
#[cfg(windows)]
pub use endpoint::{DEFAULT_PIPE, PIPE_PREFIX};
pub use peer::{PeerConn, PeerInfo};
