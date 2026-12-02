use shared::Exit;

use crate::parts::BackendError;

/// Why the agent refused a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("no profile is imported yet")]
    NoProfile,
    /// This device cannot use the exit, such as the CDN before the server has it.
    #[error("the {exit} exit route is not available")]
    ExitUnavailable { exit: Exit },
    /// Another program holds a port the tunnel needs. Nothing is stopped on its behalf.
    #[error("UDP port {port} is held by {}", by.as_deref().unwrap_or("another program"))]
    PortInUse { port: u16, by: Option<String> },
    /// WireGuard or the router refused; the details are in the agent's log.
    #[error("bringing the tunnel up failed: {0}")]
    Backend(#[from] BackendError),
    /// The agent stopped while the request waited.
    #[error("the agent has stopped")]
    Stopped,
}
