//! VLESS requests, and the response header in front of a stream with no Vision. The client
//! writes requests; the hub's server reads them.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{error::Error, target::Target};

/// The flow that names Vision in a request's addons.
#[cfg(any(test, feature = "server"))]
pub const VISION: &str = "xtls-rprx-vision";

/// The server's response header: the version and no addons.
#[cfg(feature = "server")]
pub(crate) const RESPONSE_HEADER: [u8; 2] = [VERSION, 0];

const VERSION: u8 = 0;
const FLOW_FIELD: u8 = 0x0a;
const ADDON_HEADER: usize = 2;
#[cfg(any(test, feature = "server"))]
const UUID_LEN: usize = 16;

/// What a VLESS request asks the server to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Command {
    /// One TCP stream to the request's target.
    Tcp = 1,
    /// XUDP's carrier: the destinations are in the mux frames.
    Mux = 3,
}

/// One request as the server reads it.
#[cfg(any(test, feature = "server"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The user's UUID, a secret: never logged.
    pub uuid: [u8; UUID_LEN],
    /// The flow from the addons, [`VISION`] for our clients.
    pub flow: Option<String>,
    pub command: Command,
    /// Where a TCP request goes; a Mux request carries none.
    pub target: Option<Target>,
}

/// Why bytes are not a VLESS request.
#[cfg(any(test, feature = "server"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Invalid {
    #[error("another VLESS version")]
    Version,
    #[error("addons other than a flow")]
    Addons,
    #[error("a command other than TCP or Mux")]
    Command,
    #[error("an address that cannot be read")]
    Address,
}

/// Reads the request at the front of `bytes`. `Ok(None)` when more bytes are needed; otherwise
/// the request and how many bytes it took.
///
/// # Errors
/// When the bytes cannot be a VLESS request.
#[cfg(any(test, feature = "server"))]
pub fn parse_request(bytes: &[u8]) -> Result<Option<(Request, usize)>, Invalid> {
    let Some(&version) = bytes.first() else {
        return Ok(None);
    };
    if version != VERSION {
        return Err(Invalid::Version);
    }
    let Some(uuid) = bytes.get(1..1 + UUID_LEN) else {
        return Ok(None);
    };
    let mut at = 1 + UUID_LEN;
    let Some(&addons_len) = bytes.get(at) else {
        return Ok(None);
    };
    let Some(addons) = bytes.get(at + 1..at + 1 + usize::from(addons_len)) else {
        return Ok(None);
    };
    let flow = flow(addons)?;
    at += 1 + usize::from(addons_len);
    let Some(&command) = bytes.get(at) else {
        return Ok(None);
    };
    at += 1;
    let (command, target) = match command {
        1 => match Target::decode(&bytes[at..]).map_err(|_| Invalid::Address)? {
            Some((target, len)) => {
                at += len;
                (Command::Tcp, Some(target))
            }
            None => return Ok(None),
        },
        3 => (Command::Mux, None),
        _ => return Err(Invalid::Command),
    };
    let mut user = [0; UUID_LEN];
    user.copy_from_slice(uuid);
    let request = Request {
        uuid: user,
        flow,
        command,
        target,
    };
    Ok(Some((request, at)))
}

/// The flow from the addons, a protobuf message whose field 1 is the flow string.
#[cfg(any(test, feature = "server"))]
fn flow(addons: &[u8]) -> Result<Option<String>, Invalid> {
    match addons {
        [] => Ok(None),
        [FLOW_FIELD, len, rest @ ..] if usize::from(*len) == rest.len() && *len < 0x80 => {
            String::from_utf8(rest.to_vec())
                .map(Some)
                .map_err(|_| Invalid::Addons)
        }
        _ => Err(Invalid::Addons),
    }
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
    fn test_parse_request_reads_what_request_writes_and_waits_for_the_rest() {
        let mut bytes = request(&[7; 16], Some(VISION), Command::Tcp, Some(&target())).unwrap();
        let len = bytes.len();
        for cut in 0..len {
            assert_eq!(parse_request(&bytes[..cut]), Ok(None), "cut at {cut}");
        }
        bytes.extend(b"rest");
        let (parsed, taken) = parse_request(&bytes).unwrap().unwrap();
        assert_eq!(taken, len);
        assert_eq!(parsed.uuid, [7; 16]);
        assert_eq!(parsed.flow.as_deref(), Some(VISION));
        assert_eq!(parsed.command, Command::Tcp);
        assert_eq!(parsed.target, Some(target()));
        let mux = request(&[1; 16], None, Command::Mux, None).unwrap();
        let (parsed, taken) = parse_request(&mux).unwrap().unwrap();
        assert_eq!(
            (parsed.command, parsed.target, parsed.flow, taken),
            (Command::Mux, None, None, mux.len())
        );
    }

    #[test]
    fn test_parse_request_refuses_bad_version_addons_command_and_address() {
        assert_eq!(parse_request(&[1]), Err(Invalid::Version));
        let mut bad_addons = vec![0];
        bad_addons.extend([7; 16]);
        bad_addons.extend([2, 0x12, 0]);
        assert_eq!(parse_request(&bad_addons), Err(Invalid::Addons));
        let mut udp = vec![0];
        udp.extend([7; 16]);
        udp.extend([0, 2]);
        assert_eq!(parse_request(&udp), Err(Invalid::Command));
        let mut address = vec![0];
        address.extend([7; 16]);
        address.extend([0, 1, 0, 80, 9]);
        assert_eq!(parse_request(&address), Err(Invalid::Address));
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
