//! The server half of VLESS and Vision, for the hub (`groupn-hub`): the TLS stream and Vision code
//! the client runs, on a rustls server connection. The REALITY handshake itself (the hello, the
//! auth, the target's flight) is the hub's.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

use rustls::ServerConnection;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};

pub use crate::vless::{Command, Invalid, Request, VISION, parse_request};
use crate::{error::Error, tls::TlsStream, vision::VisionStream};

/// Longer than any request: a UUID, a flow addon and a 255-byte domain.
const MAX_REQUEST: usize = 1024;
const READ_RESERVE: usize = 4096;

/// A server connection whose handshake is done. Records are read one at a time, so Vision can
/// take over at a record boundary.
pub struct ServerTls<IO>(TlsStream<IO, ServerConnection>);

impl<IO> std::fmt::Debug for ServerTls<IO> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerTls").finish_non_exhaustive()
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> ServerTls<IO> {
    /// Runs the server handshake on `io`, starting with `pending`, the bytes already read from it
    /// (the ClientHello). On a failure rustls's alert goes out before the error returns.
    ///
    /// # Errors
    /// [`Error::Tls`] when rustls refuses the peer, [`Error::Io`] when the socket fails or ends.
    pub async fn handshake(
        io: IO,
        conn: ServerConnection,
        pending: Vec<u8>,
    ) -> Result<Self, Error> {
        TlsStream::handshake_after(io, conn, true, pending, true)
            .await
            .map(Self)
    }

    /// Reads the client's VLESS request, and the bytes that came after it in the same records.
    ///
    /// # Errors
    /// When the bytes are not a request ([`io::ErrorKind::InvalidData`]) or the stream fails or
    /// ends first.
    pub async fn read_request(&mut self) -> io::Result<(Request, Vec<u8>)> {
        let mut buffer = Vec::new();
        loop {
            match parse_request(&buffer) {
                Ok(Some((request, used))) => return Ok((request, buffer.split_off(used))),
                Ok(None) if buffer.len() < MAX_REQUEST => {}
                Ok(None) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the VLESS request is too long",
                    ));
                }
                Err(invalid) => return Err(io::Error::new(io::ErrorKind::InvalidData, invalid)),
            }
            buffer.reserve(READ_RESERVE);
            if self.0.read_buf(&mut buffer).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
    }

    /// Starts Vision for the user `uuid`; `leftover` is what [`ServerTls::read_request`] returned
    /// after the request.
    ///
    /// # Errors
    /// When `leftover` already carries a frame that cannot be followed.
    pub fn into_vision(self, uuid: [u8; 16], leftover: &[u8]) -> io::Result<VisionServer<IO>> {
        VisionStream::server(self.0, uuid, leftover).map(VisionServer)
    }
}

/// The server's Vision stream: the inner traffic, unpadded and padded by Xray's rules, with the
/// raw switch both ways.
pub struct VisionServer<IO>(VisionStream<IO, ServerConnection>);

impl<IO> std::fmt::Debug for VisionServer<IO> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisionServer").finish_non_exhaustive()
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncRead for VisionServer<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncWrite for VisionServer<IO> {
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
