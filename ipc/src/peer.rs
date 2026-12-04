use std::{
    fmt, io,
    pin::Pin,
    task::{Context, Poll},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tonic::transport::server::Connected;

/// The caller on the other end of a local IPC connection, as the server saw it at accept time.
///
/// tonic puts it into every request's extensions, so handlers read it with
/// `request.extensions().get::<PeerInfo>()` on every transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    /// A SID string on Windows, a uid on Unix.
    pub user: String,
    /// The caller's process id; 0 when the OS did not say.
    pub pid: u32,
    /// An elevated administrator on Windows, uid 0 on Unix.
    pub admin: bool,
    /// The logon session on Windows; the gid and supplementary groups on Unix.
    pub detail: String,
}

impl fmt::Display for PeerInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "user {}, pid {}, {}", self.user, self.pid, self.detail)?;
        if self.admin {
            f.write_str(", admin")?;
        }
        Ok(())
    }
}

/// A server-side stream that carries its caller's identity.
///
/// tonic 0.14 implements `Connected` only for its own stream types. This wrapper gives any
/// accepted stream (a named pipe, a Unix socket) the [`PeerInfo`] that the accept loop
/// established before handing the stream to tonic.
#[derive(Debug)]
pub struct PeerConn<T> {
    io: T,
    peer: PeerInfo,
}

impl<T> PeerConn<T> {
    /// Wraps an accepted stream with the identity of the caller behind it.
    pub fn new(io: T, peer: PeerInfo) -> Self {
        Self { io, peer }
    }

    /// The caller behind this connection.
    pub fn peer(&self) -> &PeerInfo {
        &self.peer
    }
}

impl<T> Connected for PeerConn<T> {
    type ConnectInfo = PeerInfo;

    fn connect_info(&self) -> PeerInfo {
        self.peer.clone()
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for PeerConn<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for PeerConn<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().io).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }
}
