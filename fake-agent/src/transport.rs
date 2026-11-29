//! Where the fake agent listens: a named pipe on Windows, a Unix socket elsewhere.
//!
//! Unlike the real agent (M3.1), the fake runs as the user and checks no callers, so the pipe
//! and the socket keep the system's default security.

use std::{fmt, io, path::PathBuf};

use contract::v1::agent_server::AgentServer;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Server;

pub use self::platform::Conn;
use crate::FakeAgent;

/// The fake agent's default pipe name, and its socket's file name stem elsewhere. It is never
/// the real agent's name, so both can run on one machine.
pub const DEFAULT_NAME: &str = "groupn-fake-agent";

/// How many accepted connections wait for the server before the accept loop waits.
const INCOMING_BUFFER: usize = 16;

/// Where the fake agent listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    path: PathBuf,
}

impl Endpoint {
    /// The default endpoint: `\\.\pipe\groupn-fake-agent` on Windows, and
    /// `groupn-fake-agent.sock` in the temp folder elsewhere.
    pub fn default_for_os() -> Self {
        Self::named(DEFAULT_NAME)
    }

    /// On Windows, a pipe by its name (`groupn-fake-agent`) or full path
    /// (`\\.\pipe\groupn-fake-agent`). Elsewhere, a socket path, or a bare name for a
    /// `<name>.sock` file in the temp folder.
    pub fn named(name: &str) -> Self {
        Self {
            path: path_for(name),
        }
    }

    /// The pipe or socket path.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())
    }
}

#[cfg(windows)]
fn path_for(name: &str) -> PathBuf {
    const PIPE_PREFIX: &str = r"\\.\pipe\";
    if name.starts_with(PIPE_PREFIX) {
        PathBuf::from(name)
    } else {
        PathBuf::from(format!("{PIPE_PREFIX}{name}"))
    }
}

#[cfg(unix)]
fn path_for(name: &str) -> PathBuf {
    if name.contains('/') {
        PathBuf::from(name)
    } else {
        std::env::temp_dir().join(format!("{name}.sock"))
    }
}

/// The connections the server takes, as the accept loop hands them over.
pub type Incoming = ReceiverStream<io::Result<Conn>>;

/// Starts listening at `endpoint`. Clients can connect once this returns.
///
/// # Errors
/// When the pipe or socket cannot be created, such as when another process holds the name.
pub fn listen(endpoint: &Endpoint) -> io::Result<Incoming> {
    let (sender, receiver) = mpsc::channel(INCOMING_BUFFER);
    platform::listen(endpoint.path(), sender)?;
    Ok(ReceiverStream::new(receiver))
}

/// Serves `agent` on `incoming` until the listener fails.
///
/// # Errors
/// When the server stops on a transport error.
pub async fn serve(agent: FakeAgent, incoming: Incoming) -> io::Result<()> {
    Server::builder()
        .add_service(AgentServer::new(agent))
        .serve_with_incoming(incoming)
        .await
        .map_err(io::Error::other)
}

#[cfg(windows)]
mod platform {
    use std::{
        io,
        path::{Path, PathBuf},
        pin::Pin,
        task::{Context, Poll},
    };

    use tokio::{
        io::{AsyncRead, AsyncWrite, ReadBuf},
        net::windows::named_pipe::{NamedPipeServer, ServerOptions},
        sync::mpsc,
    };
    use tonic::transport::server::Connected;

    /// A connected pipe instance.
    #[derive(Debug)]
    pub struct Conn(NamedPipeServer);

    impl Connected for Conn {
        type ConnectInfo = ();

        fn connect_info(&self) -> Self::ConnectInfo {}
    }

    impl AsyncRead for Conn {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for Conn {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.get_mut().0).poll_flush(cx)
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
        }
    }

    pub fn listen(path: &Path, sender: mpsc::Sender<io::Result<Conn>>) -> io::Result<()> {
        // The first instance refuses a name another process already holds.
        let first = ServerOptions::new()
            .first_pipe_instance(true)
            .create(path)?;
        tokio::spawn(accept(path.to_owned(), first, sender));
        Ok(())
    }

    /// Hands each connected instance to the server, keeping one instance listening at all
    /// times so a client never finds the name missing.
    async fn accept(
        path: PathBuf,
        mut server: NamedPipeServer,
        sender: mpsc::Sender<io::Result<Conn>>,
    ) {
        loop {
            let connected = server.connect().await;
            let next = match ServerOptions::new().create(&path) {
                Ok(next) => next,
                Err(error) => {
                    // Ending the loop ends the stream, which stops the server; the error is
                    // sent first so it is traced. A send fails only once the server is gone.
                    let _ = sender.send(Err(error)).await;
                    return;
                }
            };
            let instance = std::mem::replace(&mut server, next);
            // A client that left before the connect finished leaves nothing to serve.
            if connected.is_ok() && sender.send(Ok(Conn(instance))).await.is_err() {
                return;
            }
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::{io, os::unix::fs::FileTypeExt, path::Path};

    use tokio::{
        net::{UnixListener, UnixStream},
        sync::mpsc,
    };

    /// A connected socket.
    pub type Conn = UnixStream;

    pub fn listen(path: &Path, sender: mpsc::Sender<io::Result<Conn>>) -> io::Result<()> {
        remove_stale_socket(path)?;
        let listener = UnixListener::bind(path)?;
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        if sender.send(Ok(stream)).await.is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        // Ending the loop stops the server; a send fails only once it is gone.
                        let _ = sender.send(Err(error)).await;
                        return;
                    }
                }
            }
        });
        Ok(())
    }

    /// Removes a socket file that an earlier run left behind and nobody listens on. Anything
    /// else at the path stays, and the bind then fails.
    fn remove_stale_socket(path: &Path) -> io::Result<()> {
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            return Ok(());
        };
        let refused = std::os::unix::net::UnixStream::connect(path)
            .is_err_and(|error| error.kind() == io::ErrorKind::ConnectionRefused);
        if metadata.file_type().is_socket() && refused {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
}
