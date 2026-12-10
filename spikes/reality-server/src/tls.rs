//! An async stream over a rustls server connection, adapted from `transport`'s client stream
//! without Vision's raw switch: the server never hands a connection over to raw TCP.

use std::{
    io::{self, Read, Write},
    pin::Pin,
    task::{Context, Poll, ready},
};

use rustls::ServerConnection;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

const READ_CHUNK: usize = 64 * 1024;
/// Once this much of the buffer has been consumed, the rest moves to its front.
const COMPACT_AT: usize = 32 * 1024;

/// A TLS server connection over `io`.
pub struct TlsStream<IO> {
    io: IO,
    conn: ServerConnection,
    /// Ciphertext read from `io` and not yet given to rustls, from `consumed` on.
    incoming: Vec<u8>,
    consumed: usize,
    eof: bool,
    sent_close: bool,
}

impl<IO> std::fmt::Debug for TlsStream<IO> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsStream").finish_non_exhaustive()
    }
}

/// Why a handshake failed.
#[derive(Debug)]
pub enum HandshakeError {
    Io(io::Error),
    Tls(rustls::Error),
}

impl<IO: AsyncRead + AsyncWrite + Unpin> TlsStream<IO> {
    /// Runs the handshake on `io`, starting with `pending`, bytes already read from it.
    ///
    /// # Errors
    /// When the socket fails or ends, or rustls refuses the peer; rustls's alert is sent first.
    pub async fn handshake(
        io: IO,
        conn: ServerConnection,
        pending: Vec<u8>,
    ) -> Result<Self, HandshakeError> {
        let mut stream = Self {
            io,
            conn,
            incoming: pending,
            consumed: 0,
            eof: false,
            sent_close: false,
        };
        std::future::poll_fn(|cx| stream.poll_handshake(cx)).await?;
        Ok(stream)
    }

    fn poll_handshake(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), HandshakeError>> {
        loop {
            if self.conn.wants_write() {
                ready!(self.poll_write_tls(cx)).map_err(HandshakeError::Io)?;
                continue;
            }
            if !self.conn.is_handshaking() {
                return Poll::Ready(Ok(()));
            }
            match self.feed() {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    // The alert is a courtesy: the error stands whether it goes out or not.
                    let _ = self.poll_write_tls(cx);
                    return Poll::Ready(Err(error));
                }
            }
            if self.eof {
                let error = io::Error::new(io::ErrorKind::UnexpectedEof, "closed in the handshake");
                return Poll::Ready(Err(HandshakeError::Io(error)));
            }
            ready!(self.poll_fill(cx)).map_err(HandshakeError::Io)?;
        }
    }

    /// Gives rustls every available byte it takes. `false` when there is nothing to give.
    fn feed(&mut self) -> Result<bool, HandshakeError> {
        if !self.conn.wants_read() {
            return Ok(false);
        }
        let available = &self.incoming[self.consumed..];
        if available.is_empty() {
            return Ok(false);
        }
        let mut rest = available;
        while !rest.is_empty() {
            let read = self.conn.read_tls(&mut rest).map_err(HandshakeError::Io)?;
            self.conn
                .process_new_packets()
                .map_err(HandshakeError::Tls)?;
            if read == 0 || !self.conn.wants_read() {
                break;
            }
        }
        self.consumed = self.incoming.len() - rest.len();
        if self.consumed >= COMPACT_AT || self.consumed == self.incoming.len() {
            self.incoming.drain(..self.consumed);
            self.consumed = 0;
        }
        Ok(true)
    }

    fn poll_fill(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let len = self.incoming.len();
        self.incoming.resize(len + READ_CHUNK, 0);
        let mut buf = ReadBuf::new(&mut self.incoming[len..]);
        let polled = Pin::new(&mut self.io).poll_read(cx, &mut buf);
        let read = buf.filled().len();
        self.incoming.truncate(len + read);
        match polled {
            Poll::Ready(Ok(())) => {
                self.eof = read == 0;
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_write_tls(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.conn.wants_write() {
            let mut writer = PollWriter {
                io: &mut self.io,
                cx,
            };
            match self.conn.write_tls(&mut writer) {
                Ok(0) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Poll::Pending,
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl From<HandshakeError> for io::Error {
    fn from(error: HandshakeError) -> Self {
        match error {
            HandshakeError::Io(error) => error,
            HandshakeError::Tls(error) => io::Error::new(io::ErrorKind::InvalidData, error),
        }
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncRead for TlsStream<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            let unfilled = buf.initialize_unfilled();
            match this.conn.reader().read(unfilled) {
                Ok(read) => {
                    buf.advance(read);
                    return Poll::Ready(Ok(()));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    return Poll::Ready(Ok(()));
                }
                Err(error) => return Poll::Ready(Err(error)),
            }
            if this.feed().map_err(io::Error::from)? {
                continue;
            }
            if this.eof {
                return Poll::Ready(Ok(()));
            }
            ready!(this.poll_fill(cx))?;
        }
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncWrite for TlsStream<IO> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let mut written = 0;
        while written < buf.len() {
            written += this.conn.writer().write(&buf[written..])?;
            let mut blocked = false;
            while this.conn.wants_write() {
                match this.poll_write_tls(cx) {
                    Poll::Ready(result) => result?,
                    Poll::Pending => {
                        blocked = true;
                        break;
                    }
                }
            }
            match (written, blocked) {
                (0, true) => return Poll::Pending,
                (written, true) => return Poll::Ready(Ok(written)),
                (_, false) => {}
            }
        }
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_write_tls(cx))?;
        Pin::new(&mut this.io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.sent_close {
            this.conn.send_close_notify();
            this.sent_close = true;
        }
        ready!(this.poll_write_tls(cx))?;
        Pin::new(&mut this.io).poll_shutdown(cx)
    }
}

/// Lets rustls's synchronous `write_tls` write to an async stream.
struct PollWriter<'a, 'b, IO> {
    io: &'a mut IO,
    cx: &'a mut Context<'b>,
}

impl<IO: AsyncWrite + Unpin> io::Write for PollWriter<'_, '_, IO> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match Pin::new(&mut *self.io).poll_write(self.cx, buf) {
            Poll::Ready(result) => result,
            Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
