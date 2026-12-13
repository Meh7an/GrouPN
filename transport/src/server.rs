//! The server half of VLESS and Vision, for the hub (`groupn-hub`): the TLS stream and Vision code
//! the client runs, on a rustls server connection, and the WebSocket the CDN origin speaks. The
//! REALITY handshake itself (the hello, the auth, the target's flight) is the hub's.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use rustls::ServerConnection;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};

use crate::{error::Error, tls::TlsStream, vision::VisionStream, vless::RESPONSE_HEADER};
pub use crate::{
    vless::{Command, Invalid, Request, VISION, parse_request},
    ws::{WebSocket, accept as accept_websocket},
    xudp::{Datagram, UdpServerReader, UdpServerWriter},
};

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

    /// Runs a plain server handshake on `io`, with no REALITY and no Vision: the CDN origin's TLS.
    /// The stream reads whatever rustls has decrypted, and is [`AsyncRead`] and [`AsyncWrite`]
    /// itself. On a failure rustls's alert goes out before the error returns.
    ///
    /// # Errors
    /// [`Error::Tls`] when rustls refuses the peer, [`Error::Io`] when the socket fails or ends.
    pub async fn accept(io: IO, conn: ServerConnection) -> Result<Self, Error> {
        TlsStream::handshake_after(io, conn, false, Vec::new(), true)
            .await
            .map(Self)
    }

    /// Reads the client's VLESS request, and the bytes that came after it in the same records.
    ///
    /// # Errors
    /// When the bytes are not a request ([`io::ErrorKind::InvalidData`]) or the stream fails or
    /// ends first.
    pub async fn read_request(&mut self) -> io::Result<(Request, Vec<u8>)> {
        read_request(&mut self.0).await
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

/// Reads a VLESS request from `reader`, and the bytes that came after it in the same reads.
///
/// # Errors
/// When the bytes are not a request ([`io::ErrorKind::InvalidData`]) or the stream fails or ends
/// first.
pub async fn read_request<R>(reader: &mut R) -> io::Result<(Request, Vec<u8>)>
where
    R: AsyncRead + Unpin,
{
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
        if reader.read_buf(&mut buffer).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncRead for ServerTls<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncWrite for ServerTls<IO> {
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

/// A stream with no Vision, as the CDN origin carries VLESS: `leftover`, the bytes that followed
/// the request, is read first, and the VLESS response header goes out in front of the first write.
pub struct VlessStream<S> {
    inner: S,
    leftover: Vec<u8>,
    consumed: usize,
    header_owed: bool,
    out: Vec<u8>,
    sent: usize,
}

impl<S> std::fmt::Debug for VlessStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VlessStream").finish_non_exhaustive()
    }
}

impl<S> VlessStream<S> {
    /// Wraps `inner`, whose VLESS request has been read, with `leftover` read past it.
    pub fn new(inner: S, leftover: Vec<u8>) -> Self {
        Self {
            inner,
            leftover,
            consumed: 0,
            header_owed: true,
            out: Vec::new(),
            sent: 0,
        }
    }
}

impl<S: AsyncWrite + Unpin> VlessStream<S> {
    /// Writes out the staged header and data; `Pending` when `inner` is full.
    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.sent < self.out.len() {
            let sent = ready!(Pin::new(&mut self.inner).poll_write(cx, &self.out[self.sent..]))?;
            if sent == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.sent += sent;
        }
        self.out.clear();
        self.sent = 0;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for VlessStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.consumed < this.leftover.len() && buf.remaining() > 0 {
            let rest = &this.leftover[this.consumed..];
            let len = rest.len().min(buf.remaining());
            buf.put_slice(&rest[..len]);
            this.consumed += len;
            if this.consumed == this.leftover.len() {
                this.leftover = Vec::new();
                this.consumed = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut this.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for VlessStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        if !this.header_owed || buf.is_empty() {
            return Pin::new(&mut this.inner).poll_write(cx, buf);
        }
        // The header and the first bytes share one write, so the peer's first frame holds both.
        this.out.extend_from_slice(&RESPONSE_HEADER);
        this.out.extend_from_slice(buf);
        this.header_owed = false;
        // The bytes are accepted; what `inner` cannot take yet goes out with the next poll.
        if let Poll::Ready(Err(error)) = this.poll_drain(cx) {
            return Poll::Ready(Err(error));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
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

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;
    use crate::{target::Target, vless};

    #[tokio::test]
    async fn test_vless_stream_reads_the_leftover_first_and_headers_the_first_write() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let mut stream = VlessStream::new(near, b"left".to_vec());
        far.write_all(b"over").await.unwrap();
        let mut got = [0; 8];
        stream.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"leftover");

        stream.write_all(b"one").await.unwrap();
        stream.write_all(b"two").await.unwrap();
        stream.flush().await.unwrap();
        let mut wire = [0; 8];
        far.read_exact(&mut wire).await.unwrap();
        assert_eq!(&wire, b"\0\0onetwo");
    }

    #[tokio::test]
    async fn test_vless_stream_sends_no_header_for_an_empty_write_and_ends_with_inner() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let mut stream = VlessStream::new(near, Vec::new());
        stream.write_all(b"").await.unwrap();
        stream.shutdown().await.unwrap();
        let mut wire = Vec::new();
        far.read_to_end(&mut wire).await.unwrap();
        assert!(wire.is_empty());
    }

    #[tokio::test]
    async fn test_read_request_returns_what_follows_the_request() {
        let target = Target::from(std::net::SocketAddr::from(([127, 0, 0, 1], 7001)));
        let mut bytes = vless::request(&[7; 16], None, Command::Tcp, Some(&target)).unwrap();
        bytes.extend(b"payload");
        let (mut near, mut far) = tokio::io::duplex(1 << 16);
        far.write_all(&bytes).await.unwrap();
        let (request, rest) = read_request(&mut near).await.unwrap();
        assert_eq!((request.uuid, request.flow), ([7; 16], None));
        assert_eq!(request.target, Some(target));
        assert_eq!(rest, b"payload");
    }

    #[tokio::test]
    async fn test_read_request_refuses_garbage_and_a_closed_stream() {
        let (mut near, mut far) = tokio::io::duplex(1 << 16);
        far.write_all(&[9; 40]).await.unwrap();
        let error = read_request(&mut near).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let (mut near, far) = tokio::io::duplex(1 << 16);
        drop(far);
        let error = read_request(&mut near).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }
}
