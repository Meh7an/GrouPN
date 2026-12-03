//! VLESS requests, and the response header in front of a stream with no Vision.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{error::Error, target::Target};

/// The flow that names Vision in a request's addons.
#[cfg(test)]
pub(crate) const VISION: &str = "xtls-rprx-vision";

const VERSION: u8 = 0;
const FLOW_FIELD: u8 = 0x0a;
const ADDON_HEADER: usize = 2;

/// What a VLESS request asks the server to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Tcp = 1,
    /// XUDP's carrier: the destinations are in the mux frames.
    Mux = 3,
}

/// Encodes a request; a Mux request carries no target.
pub(crate) fn request(
    uuid: &[u8; 16],
    flow: Option<&str>,
    command: Command,
    target: Option<&Target>,
) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(64);
    out.push(VERSION);
    out.extend_from_slice(uuid);
    let addons = flow.map_or(&[][..], str::as_bytes);
    if addons.is_empty() {
        out.push(0);
    } else {
        // The flow is short, so its length is a one-byte protobuf varint.
        let len = addons.len() + ADDON_HEADER;
        out.push(len as u8);
        out.push(FLOW_FIELD);
        out.push(addons.len() as u8);
        out.extend_from_slice(addons);
    }
    out.push(command as u8);
    if let Some(target) = target {
        target.encode(&mut out)?;
    }
    Ok(out)
}

/// Reads the response header: a version byte, then an addons length and that many bytes.
#[derive(Debug, Default)]
pub(crate) struct ResponseHeader {
    seen: Vec<u8>,
}

impl ResponseHeader {
    /// Takes the header from the front of `bytes`; returns the bytes after it, once it is whole.
    ///
    /// # Errors
    /// When the version is not VLESS's.
    pub(crate) fn push<'a>(&mut self, bytes: &'a [u8]) -> io::Result<Option<&'a [u8]>> {
        let mut rest = bytes;
        loop {
            let need = match self.seen.as_slice() {
                [] => 1,
                [_] => 2,
                [version, addons, ..] => {
                    if *version != VERSION {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "the server's VLESS response has another version",
                        ));
                    }
                    ADDON_HEADER + usize::from(*addons)
                }
            };
            if self.seen.len() >= ADDON_HEADER && self.seen.len() == need {
                return Ok(Some(rest));
            }
            let take = (need - self.seen.len()).min(rest.len());
            if take == 0 {
                return Ok(None);
            }
            self.seen.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
    }
}

/// A stream whose first bytes are a VLESS response header, stripped on the first read.
pub(crate) struct Response<S> {
    inner: S,
    header: Option<ResponseHeader>,
    pending: Vec<u8>,
    consumed: usize,
}

impl<S> Response<S> {
    pub(crate) fn new(inner: S) -> Self {
        Self {
            inner,
            header: Some(ResponseHeader::default()),
            pending: Vec::new(),
            consumed: 0,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Response<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if this.consumed < this.pending.len() {
            let rest = &this.pending[this.consumed..];
            let len = rest.len().min(buf.remaining());
            buf.put_slice(&rest[..len]);
            this.consumed += len;
            if this.consumed == this.pending.len() {
                this.pending = Vec::new();
                this.consumed = 0;
            }
            return Poll::Ready(Ok(()));
        }
        let Some(header) = &mut this.header else {
            return Pin::new(&mut this.inner).poll_read(cx, buf);
        };
        loop {
            let mut scratch = [0; 8192];
            let mut read = ReadBuf::new(&mut scratch);
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read))?;
            if read.filled().is_empty() {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the server closed the stream before its VLESS response",
                )));
            }
            if let Some(rest) = header.push(read.filled())? {
                this.header = None;
                let len = rest.len().min(buf.remaining());
                buf.put_slice(&rest[..len]);
                this.pending = rest[len..].to_vec();
                if len > 0 {
                    return Poll::Ready(Ok(()));
                }
                return Pin::new(this).poll_read(cx, buf);
            }
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Response<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    fn target() -> Target {
        Target::from(std::net::SocketAddr::from(([127, 0, 0, 1], 7001)))
    }

    #[test]
    fn test_request_carries_the_vision_flow_as_an_addon() {
        let request = request(&[7; 16], Some(VISION), Command::Tcp, Some(&target())).unwrap();
        assert_eq!(request[0], 0);
        assert_eq!(request[1..17], [7; 16]);
        assert_eq!(request[17], 2 + VISION.len() as u8);
        assert_eq!(request[18], 0x0a);
        assert_eq!(request[19], VISION.len() as u8);
        assert_eq!(&request[20..20 + VISION.len()], VISION.as_bytes());
        assert_eq!(request[20 + VISION.len()..][..5], [1, 0x1b, 0x59, 1, 127]);
    }

    #[test]
    fn test_request_without_flow_or_target_is_bare() {
        let request = request(&[1; 16], None, Command::Mux, None).unwrap();
        assert_eq!(request.len(), 1 + 16 + 1 + 1);
        assert_eq!(request[17..], [0, 3]);
    }

    #[test]
    fn test_response_header_is_found_in_split_reads() {
        let mut header = ResponseHeader::default();
        assert_eq!(header.push(&[0]).unwrap(), None);
        assert_eq!(header.push(&[2, 9]).unwrap(), None);
        assert_eq!(header.push(&[9, 5, 6]).unwrap(), Some(&[5, 6][..]));
    }

    #[test]
    fn test_response_header_refuses_another_version() {
        assert!(ResponseHeader::default().push(&[1, 0]).is_err());
    }

    #[tokio::test]
    async fn test_response_stream_strips_the_header_and_writes_through() {
        let (near, mut far) = tokio::io::duplex(64);
        far.write_all(&[0, 1, 9, b'h', b'i']).await.unwrap();
        let mut stream = Response::new(near);
        let mut got = [0; 2];
        stream.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hi");
        stream.write_all(b"yo").await.unwrap();
        let mut back = [0; 2];
        far.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"yo");
    }
}
