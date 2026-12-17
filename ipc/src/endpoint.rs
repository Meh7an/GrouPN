#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use std::fmt;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::{Path, PathBuf};

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use tonic::transport::Channel;

/// The namespace every Windows pipe path starts with.
#[cfg(windows)]
pub const PIPE_PREFIX: &str = r"\\.\pipe\";

/// The agent service's pipe. Only an elevated process can create a pipe under
/// `ProtectedPrefix\Administrators`, so no user program can take the name first.
#[cfg(windows)]
pub const DEFAULT_PIPE: &str = r"ProtectedPrefix\Administrators\GrouPN\agent";

/// The agent service's socket, in a directory only root and [`AGENT_GROUP`] may enter.
#[cfg(target_os = "linux")]
pub const DEFAULT_SOCKET: &str = "/run/groupn/agent.sock";
#[cfg(target_os = "macos")]
pub const DEFAULT_SOCKET: &str = "/var/run/groupn/agent.sock";

/// The group whose members may call the agent.
#[cfg(target_os = "linux")]
pub const AGENT_GROUP: &str = "groupn";
/// The group whose members may call the agent; macOS keeps an underscore for system groups.
#[cfg(target_os = "macos")]
pub const AGENT_GROUP: &str = "_groupn";

/// Where the agent listens: a named pipe on Windows, a Unix socket on Linux and macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    #[cfg(windows)]
    pipe: String,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    socket: PathBuf,
}

impl Endpoint {
    /// The agent service's endpoint.
    #[cfg(windows)]
    pub fn agent() -> Self {
        Self::named(DEFAULT_PIPE)
    }

    /// The agent service's endpoint.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn agent() -> Self {
        Self::named(DEFAULT_SOCKET)
    }

    /// A pipe by its name (`groupn-fake-agent`) or its full path
    /// (`\\.\pipe\groupn-fake-agent`).
    #[cfg(windows)]
    pub fn named(name: &str) -> Self {
        let pipe = if name.starts_with(PIPE_PREFIX) {
            name.to_owned()
        } else {
            format!("{PIPE_PREFIX}{name}")
        };
        Self { pipe }
    }

    /// A socket by its path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn named(path: impl Into<PathBuf>) -> Self {
        Self {
            socket: path.into(),
        }
    }

    /// The pipe's full path, `\\.\pipe\...`.
    #[cfg(windows)]
    pub fn pipe(&self) -> &str {
        &self.pipe
    }

    /// The socket's path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

#[cfg(windows)]
impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.pipe)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.socket.display())
    }
}

/// Connects a tonic channel to the agent at `endpoint`.
///
/// # Errors
/// Fails when the pipe cannot be opened (missing, or refused to this caller) or the HTTP/2
/// handshake fails.
#[cfg(windows)]
pub async fn channel(endpoint: &Endpoint) -> Result<Channel, tonic::transport::Error> {
    crate::pipe::channel(endpoint.pipe()).await
}

/// Connects a tonic channel to the agent at `endpoint`.
///
/// # Errors
/// Fails when the socket cannot be reached (the kernel refuses callers outside the group) or
/// the HTTP/2 handshake fails.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub async fn channel(endpoint: &Endpoint) -> Result<Channel, tonic::transport::Error> {
    crate::uds::channel(endpoint.socket()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn test_named_pipe_bare_or_full_gives_full_path() {
        assert_eq!(Endpoint::named("x").pipe(), r"\\.\pipe\x");
        assert_eq!(Endpoint::named(r"\\.\pipe\x").pipe(), r"\\.\pipe\x");
        assert_eq!(
            Endpoint::agent().to_string(),
            r"\\.\pipe\ProtectedPrefix\Administrators\GrouPN\agent"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn test_agent_socket_is_inside_groupn_run_directory() {
        let agent = Endpoint::agent();
        assert!(agent.socket().ends_with("groupn/agent.sock"));
        assert_eq!(agent.to_string(), DEFAULT_SOCKET);
    }
}
