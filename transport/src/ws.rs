//! The CDN exit's WebSocket (RFC 6455 over HTTP/1.1): the client side, and with the `server`
//! feature the hub's origin side. Both share one frame reader and writer. The client's writer
//! sends one frame per write up to a cap, masks whole words, and flushes only when it has nothing
//! left to send (M0.11's upload gap).

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use aws_lc_rs::digest;
use base64::{Engine, engine::general_purpose::STANDARD};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

use crate::{error::Error, random};

#[cfg(any(test, feature = "server"))]
pub use origin::accept;

const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// The longest HTTP head either side reads.
const MAX_HEAD: usize = 16 * 1024;
/// Frames up to one TLS-record-sized payload each: large enough that a frame header costs
/// nothing, small enough that a flush never waits long.
const MAX_FRAME_PAYLOAD: usize = 64 * 1024;
const READ_CHUNK: usize = 64 * 1024;
const MAX_CONTROL: usize = 125;

const OP_CONTINUATION: u8 = 0;
const OP_TEXT: u8 = 1;
const OP_BINARY: u8 = 2;
const OP_CLOSE: u8 = 8;
const OP_PING: u8 = 9;
const OP_PONG: u8 = 10;
const FIN: u8 = 0x80;
const MASKED: u8 = 0x80;
/// Close status 1000, a normal closure.
const CLOSE_NORMAL: [u8; 2] = 1000_u16.to_be_bytes();

/// Opens a WebSocket on `io`: sends the HTTP/1.1 Upgrade for `host` and `path` and checks the
/// server's answer.
pub(crate) async fn connect<IO>(mut io: IO, host: &str, path: &str) -> Result<WebSocket<IO>, Error>
where
    IO: AsyncRead + AsyncWrite + Unpin,
{
    let mut nonce = [0; 16];
    random::fill(&mut nonce);
    let key = STANDARD.encode(nonce);
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n"
    );
    io.write_all(request.as_bytes()).await.map_err(Error::Io)?;
    io.flush().await.map_err(Error::Io)?;
    let (response, end) = read_head(&mut io).await?;
    check_response(&response[..end], &key)?;
    Ok(WebSocket::new(io, Role::Client, response[end..].to_vec()))
}

/// Reads until the blank line that ends an HTTP head. Returns every byte read, which may run past
/// the head, and the head's length.
async fn read_head<IO>(io: &mut IO) -> Result<(Vec<u8>, usize), Error>
where
    IO: AsyncRead + Unpin,
{
    let mut buffer = Vec::new();
    loop {
        if let Some(end) = find(&buffer, b"\r\n\r\n") {
            if end + 4 > MAX_HEAD {
                return Err(Error::WebSocket("the headers are too long".into()));
            }
            return Ok((buffer, end + 4));
        }
        if buffer.len() >= MAX_HEAD {
            return Err(Error::WebSocket("the headers are too long".into()));
        }
        let len = buffer.len();
        buffer.resize(len + 2048, 0);
        let read = io.read(&mut buffer[len..]).await.map_err(Error::Io)?;
        buffer.truncate(len + read);
        if read == 0 {
            return Err(Error::WebSocket("closed during the upgrade".into()));
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The `Sec-WebSocket-Accept` value for a client's key: the hash of the key and the GUID.
fn accept_key(key: &str) -> String {
    STANDARD.encode(digest::digest(
        &digest::SHA1_FOR_LEGACY_USE_ONLY,
        &[key.as_bytes(), GUID].concat(),
    ))
}

/// The status must be 101, the upgrade to websocket, and the accept key the hash of ours.
fn check_response(response: &[u8], key: &str) -> Result<(), Error> {
    let text = std::str::from_utf8(response).map_err(|_| Error::WebSocket("not HTTP".into()))?;
    let mut lines = text.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let mut parts = status.split(' ');
    if !matches!(parts.next(), Some("HTTP/1.1" | "HTTP/1.0")) || parts.next() != Some("101") {
        return Err(Error::WebSocket(status.to_owned()));
    }
    let header = |name: &str| {
        lines
            .clone()
            .filter_map(|line| line.split_once(':'))
            .find(|(found, _)| found.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
    };
    let upgrade = header("upgrade").unwrap_or_default();
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return Err(Error::WebSocket("the server did not upgrade".into()));
    }
    if header("sec-websocket-accept") != Some(accept_key(key).as_str()) {
        return Err(Error::WebSocket("the accept key does not match".into()));
    }
    Ok(())
}

/// Which end of the connection this is: a client masks what it sends and a server requires it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(test, feature = "server")), allow(dead_code))]
enum Role {
    Client,
    Server,
}

/// The frame being read: what is left of its payload, and how it was masked.
#[derive(Debug)]
struct Frame {
    op: u8,
    left: u64,
    mask: Option<[u8; 4]>,
    at: usize,
}

/// A WebSocket carrying bytes: every data frame's payload, in order.
///
/// Reading never writes, so a pong or a Close reply owed to the peer goes out with the next write,
/// flush or shutdown.
pub struct WebSocket<IO> {
    io: IO,
    role: Role,
    incoming: Vec<u8>,
    consumed: usize,
    frame: Option<Frame>,
    /// A fragmented message is open: its last frame has not come yet.
    fragmented: bool,
    out: Vec<u8>,
    sent: usize,
    pong: Option<Vec<u8>>,
    /// A Close frame owed to the peer, with its payload.
    close: Option<Vec<u8>>,
    /// A Close frame is queued or sent: no data frame may follow it.
    closing: bool,
    /// The peer's Close frame came: the stream has ended.
    closed: bool,
}

impl<IO> std::fmt::Debug for WebSocket<IO> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSocket")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl<IO> WebSocket<IO> {
    /// A WebSocket whose upgrade is done; `incoming` is what was read past it.
    fn new(io: IO, role: Role, mut incoming: Vec<u8>) -> Self {
        incoming.reserve(READ_CHUNK);
        Self {
            io,
            role,
            incoming,
            consumed: 0,
            frame: None,
            fragmented: false,
            out: Vec::new(),
            sent: 0,
            pong: None,
            close: None,
            closing: false,
            closed: false,
        }
    }

    fn masks(&self) -> bool {
        self.role == Role::Client
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> WebSocket<IO> {
    fn available(&self) -> &[u8] {
        &self.incoming[self.consumed..]
    }

    /// Parses the next frame header, if it is whole, and checks it against the protocol: control
    /// frames short and whole, a server's input masked and binary, fragments in order.
    fn parse_header(&mut self) -> io::Result<bool> {
        let Some(header) = parse_header(self.available())? else {
            return Ok(false);
        };
        let op = header.op & 0x0f;
        let fin = header.op & FIN != 0;
        if self.role == Role::Server && header.mask.is_none() {
            return Err(invalid("a client frame is not masked"));
        }
        if op >= OP_CLOSE {
            if header.len > MAX_CONTROL as u64 || !fin {
                return Err(invalid("a control frame is too long"));
            }
        } else {
            match op {
                OP_CONTINUATION if !self.fragmented => {
                    return Err(invalid("a continuation with nothing to continue"));
                }
                OP_TEXT | OP_BINARY if self.fragmented => {
                    return Err(invalid("a new message inside a fragmented one"));
                }
                OP_TEXT if self.role == Role::Server => {
                    return Err(invalid("a text frame"));
                }
                OP_CONTINUATION | OP_TEXT | OP_BINARY => self.fragmented = !fin,
                _ => return Err(invalid("an unknown frame type")),
            }
        }
        self.consumed += header.size;
        self.frame = Some(Frame {
            op,
            left: header.len,
            mask: header.mask,
            at: 0,
        });
        Ok(true)
    }

    /// Handles a whole control frame; `false` when its payload is not all here yet.
    fn take_control(&mut self, frame: Frame) -> io::Result<bool> {
        let len = frame.left as usize;
        if self.available().len() < len {
            self.frame = Some(frame);
            return Ok(false);
        }
        let mut payload = self.available()[..len].to_vec();
        self.consumed += len;
        unmask(&mut payload, frame.mask, 0);
        match frame.op {
            OP_CLOSE => {
                self.closed = true;
                if self.role == Role::Server && !self.closing && self.close.is_none() {
                    // The reply echoes the status code, not the reason.
                    self.close = Some(payload.get(..2).unwrap_or_default().to_vec());
                }
            }
            OP_PING => self.pong = Some(payload),
            OP_PONG => {}
            _ => return Err(invalid("an unknown control frame")),
        }
        Ok(true)
    }

    /// Writes a pong, a close or any pending frame; `Pending` when the socket is full.
    fn poll_write_control(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let masked = self.masks();
        if let Some(payload) = self.pong.take()
            && !self.closing
        {
            encode_frame(&mut self.out, OP_PONG, &payload, masked);
        }
        if let Some(payload) = self.close.take() {
            encode_frame(&mut self.out, OP_CLOSE, &payload, masked);
            self.closing = true;
        }
        while self.sent < self.out.len() {
            let sent = ready!(Pin::new(&mut self.io).poll_write(cx, &self.out[self.sent..]))?;
            if sent == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.sent += sent;
        }
        self.out.clear();
        self.sent = 0;
        Poll::Ready(Ok(()))
    }

    fn poll_fill(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<bool>> {
        if self.consumed > READ_CHUNK {
            self.incoming.drain(..self.consumed);
            self.consumed = 0;
        }
        let len = self.incoming.len();
        self.incoming.resize(len + READ_CHUNK, 0);
        let mut buf = ReadBuf::new(&mut self.incoming[len..]);
        let polled = Pin::new(&mut self.io).poll_read(cx, &mut buf);
        let read = buf.filled().len();
        self.incoming.truncate(len + read);
        ready!(polled)?;
        Poll::Ready(Ok(read != 0))
    }

    fn pending_control(&self) -> bool {
        self.sent < self.out.len() || self.pong.is_some() || self.close.is_some()
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncRead for WebSocket<IO> {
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
            if this.closed {
                return Poll::Ready(Ok(()));
            }
            if this.frame.is_none() && !this.parse_header()? {
                if !ready!(this.poll_fill(cx))? {
                    return Poll::Ready(Ok(()));
                }
                continue;
            }
            let Some(frame) = this.frame.take() else {
                continue;
            };
            if frame.op >= OP_CLOSE {
                if !this.take_control(frame)? && !ready!(this.poll_fill(cx))? {
                    return Poll::Ready(Ok(()));
                }
                // Reading never writes: the pong goes out with the next write or flush, or the
                // socket's write wakeup would be taken from a blocked writer.
                continue;
            }
            if frame.left == 0 {
                continue;
            }
            if this.available().is_empty() {
                this.frame = Some(frame);
                if !ready!(this.poll_fill(cx))? {
                    return Poll::Ready(Ok(()));
                }
                continue;
            }
            let len = (frame.left as usize)
                .min(this.available().len())
                .min(buf.remaining());
            let consumed = this.consumed;
            let start = buf.filled().len();
            buf.put_slice(&this.incoming[consumed..consumed + len]);
            unmask(&mut buf.filled_mut()[start..], frame.mask, frame.at);
            this.consumed += len;
            let left = frame.left - len as u64;
            this.frame = (left > 0).then_some(Frame {
                left,
                at: frame.at + len,
                ..frame
            });
            return Poll::Ready(Ok(()));
        }
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> AsyncWrite for WebSocket<IO> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // The previous frame (or a pong) goes out before the next one is taken.
        if this.pending_control() {
            ready!(this.poll_write_control(cx))?;
        }
        if this.closing {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let len = buf.len().min(MAX_FRAME_PAYLOAD);
        let masked = this.masks();
        encode_frame(&mut this.out, OP_BINARY, &buf[..len], masked);
        match this.poll_write_control(cx) {
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) | Poll::Pending => Poll::Ready(Ok(len)),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_write_control(cx))?;
        Pin::new(&mut this.io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.role == Role::Client {
            // A WebSocket has no half-close: a Close frame would end the download too, and
            // sing-box would drop what it has not dialled yet. The connection ends when the
            // stream is dropped.
            ready!(this.poll_write_control(cx))?;
            return Pin::new(&mut this.io).poll_flush(cx);
        }
        // The server is done with its side: Close, then the transport's own end.
        if !this.closing && this.close.is_none() {
            this.close = Some(CLOSE_NORMAL.to_vec());
        }
        ready!(this.poll_write_control(cx))?;
        ready!(Pin::new(&mut this.io).poll_flush(cx))?;
        Pin::new(&mut this.io).poll_shutdown(cx)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A frame header: its first byte (op and FIN bit), payload length, mask, and the header's own
/// length.
struct Header {
    op: u8,
    len: u64,
    mask: Option<[u8; 4]>,
    size: usize,
}

/// Reads a frame header, when all of it is there.
fn parse_header(bytes: &[u8]) -> io::Result<Option<Header>> {
    let [first, second, rest @ ..] = bytes else {
        return Ok(None);
    };
    let (op, masked) = (*first, second & MASKED != 0);
    if op & 0x70 != 0 {
        return Err(invalid("a frame uses a reserved bit"));
    }
    let (len, len_bytes) = match second & 0x7f {
        126 => match rest {
            [a, b, ..] => (u64::from(u16::from_be_bytes([*a, *b])), 2),
            _ => return Ok(None),
        },
        127 => match rest.first_chunk::<8>() {
            Some(bytes) => {
                let len = u64::from_be_bytes(*bytes);
                if len > i64::MAX as u64 {
                    return Err(invalid("a frame is too long"));
                }
                (len, 8)
            }
            None => return Ok(None),
        },
        len => (u64::from(len), 0),
    };
    let mut at = 2 + len_bytes;
    let mask = if masked {
        let Some(mask) = bytes.get(at..at + 4) else {
            return Ok(None);
        };
        at += 4;
        Some([mask[0], mask[1], mask[2], mask[3]])
    } else {
        None
    };
    Ok(Some(Header {
        op,
        len,
        mask,
        size: at,
    }))
}

/// Encodes one frame of type `op` around `payload`, masked as a client's are.
fn encode_frame(out: &mut Vec<u8>, op: u8, payload: &[u8], masked: bool) {
    let mask = masked.then(|| {
        let mut mask = [0; 4];
        random::fill(&mut mask);
        mask
    });
    let flag = if masked { MASKED } else { 0 };
    out.push(FIN | op);
    match payload.len() {
        len @ 0..=125 => out.push(flag | len as u8),
        len @ 126..=0xffff => {
            out.push(flag | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        }
        len => {
            out.push(flag | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    if let Some(mask) = mask {
        out.extend_from_slice(&mask);
    }
    let start = out.len();
    out.extend_from_slice(payload);
    unmask(&mut out[start..], mask, 0);
}

/// XORs `bytes` with a mask, whole words at a time; `at` is where `bytes` starts in the payload.
fn unmask(bytes: &mut [u8], mask: Option<[u8; 4]>, at: usize) {
    let Some(mask) = mask else {
        return;
    };
    let mut rotated = mask;
    rotated.rotate_left(at % 4);
    let word = u64::from_ne_bytes([
        rotated[0], rotated[1], rotated[2], rotated[3], rotated[0], rotated[1], rotated[2],
        rotated[3],
    ]);
    let (words, rest) = bytes.as_chunks_mut::<8>();
    for chunk in words {
        *chunk = (u64::from_ne_bytes(*chunk) ^ word).to_ne_bytes();
    }
    for (index, byte) in rest.iter_mut().enumerate() {
        *byte ^= rotated[index % 4];
    }
}

/// The server half of the upgrade.
#[cfg(any(test, feature = "server"))]
mod origin {
    use super::*;

    /// Why a request did not get its upgrade, and the HTTP answer it gets instead.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Refusal {
        /// Another path than the secret one.
        Path,
        /// A method other than GET.
        Method,
        /// Not a WebSocket upgrade, or a malformed request.
        Request(&'static str),
    }

    impl Refusal {
        fn status(self) -> &'static str {
            match self {
                Self::Path => "404 Not Found",
                Self::Method => "405 Method Not Allowed",
                Self::Request(_) => "400 Bad Request",
            }
        }

        fn reason(self) -> &'static str {
            match self {
                Self::Path => "another path",
                Self::Method => "not a GET",
                Self::Request(reason) => reason,
            }
        }
    }

    /// Accepts a client's WebSocket upgrade on `io`, once it asks for `path` (the query is
    /// ignored, as sing-box ignores it): reads the HTTP/1.1 request and answers 101. Any other
    /// request gets the plain HTTP answer sing-box gives, 404 for another path, 405 for another
    /// method and 400 for the rest, with no body, and the connection ends. A head longer than 16
    /// KiB ends the connection unanswered.
    ///
    /// # Errors
    /// [`Error::WebSocket`] for a request that is not the upgrade (its text never holds the path
    /// or any header), [`Error::Io`] when the stream fails or ends first.
    pub async fn accept<IO>(mut io: IO, path: &str) -> Result<WebSocket<IO>, Error>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        let (request, end) = read_head(&mut io).await?;
        let key = match check_request(&request[..end], path) {
            Ok(key) => key,
            Err(refusal) => {
                let answer = format!(
                    "HTTP/1.1 {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    refusal.status()
                );
                // The refusal stands whether or not the peer takes the answer.
                let _ = io.write_all(answer.as_bytes()).await;
                let _ = io.shutdown().await;
                return Err(Error::WebSocket(format!("refused: {}", refusal.reason())));
            }
        };
        let answer = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\n\r\n",
            accept_key(&key)
        );
        io.write_all(answer.as_bytes()).await.map_err(Error::Io)?;
        io.flush().await.map_err(Error::Io)?;
        Ok(WebSocket::new(io, Role::Server, request[end..].to_vec()))
    }

    /// The values of every header called `name`, whatever its case.
    fn values<'a>(
        headers: &'a [(&'a str, &'a str)],
        name: &'a str,
    ) -> impl Iterator<Item = &'a str> {
        headers
            .iter()
            .filter(move |(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| *value)
    }

    /// Whether a header holds `token` in its comma-separated list.
    fn has_token(headers: &[(&str, &str)], name: &str, token: &str) -> bool {
        values(headers, name).any(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    }

    /// Checks a request head for `path`; returns its `Sec-WebSocket-Key`.
    fn check_request(head: &[u8], path: &str) -> Result<String, Refusal> {
        let text = std::str::from_utf8(head).map_err(|_| Refusal::Request("not text"))?;
        let mut lines = text.split("\r\n");
        let mut parts = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some("HTTP/1.1"), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Refusal::Request("not an HTTP/1.1 request line"));
        };
        if target.split('?').next() != Some(path) {
            return Err(Refusal::Path);
        }
        if method != "GET" {
            return Err(Refusal::Method);
        }
        let headers = lines
            .filter(|line| !line.is_empty())
            .map(|line| {
                line.split_once(':')
                    .map(|(name, value)| (name.trim(), value.trim()))
                    .ok_or(Refusal::Request("a header without a colon"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !has_token(&headers, "upgrade", "websocket")
            || !has_token(&headers, "connection", "upgrade")
        {
            return Err(Refusal::Request("not an upgrade"));
        }
        if !values(&headers, "sec-websocket-version").any(|version| version == "13") {
            return Err(Refusal::Request("not WebSocket version 13"));
        }
        let mut keys = values(&headers, "sec-websocket-key");
        let (Some(key), None) = (keys.next(), keys.next()) else {
            return Err(Refusal::Request("not one Sec-WebSocket-Key"));
        };
        match STANDARD.decode(key) {
            Ok(nonce) if nonce.len() == 16 => Ok(key.to_owned()),
            _ => Err(Refusal::Request("a Sec-WebSocket-Key that is not 16 bytes")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
    const PATH: &str = "/fedcba9876543210";

    fn frame(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        encode_frame(&mut out, OP_BINARY, payload, true);
        out
    }

    fn decode(wire: &[u8]) -> (u8, Vec<u8>, usize) {
        let header = parse_header(wire).unwrap().unwrap();
        let end = header.size + header.len as usize;
        let mut payload = wire[header.size..end].to_vec();
        unmask(&mut payload, header.mask, 0);
        (header.op, payload, end)
    }

    fn socket<IO>(io: IO, role: Role) -> WebSocket<IO> {
        WebSocket::new(io, role, Vec::new())
    }

    fn upgrade(path: &str, extra: &str) -> String {
        format!(
            "GET {path} HTTP/1.1\r\nHost: cdn.example.com\r\nConnection: Upgrade\r\n\
             Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n\
             {extra}\r\n"
        )
    }

    /// Sends `request` to `accept` on a pipe and returns its result and what it answered.
    async fn answer(request: &str) -> (Result<WebSocket<tokio::io::DuplexStream>, Error>, String) {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        far.write_all(request.as_bytes()).await.unwrap();
        far.shutdown().await.unwrap();
        let accepted = accept(near, PATH).await;
        let mut text = Vec::new();
        if accepted.is_err() {
            far.read_to_end(&mut text).await.unwrap();
        } else {
            let mut head = vec![0; 1024];
            let read = far.read(&mut head).await.unwrap();
            text = head[..read].to_vec();
        }
        (accepted, String::from_utf8(text).unwrap())
    }

    /// A server socket on a pipe, and the pipe's far end.
    async fn served() -> (WebSocket<tokio::io::DuplexStream>, tokio::io::DuplexStream) {
        let (near, mut far) = tokio::io::duplex(1 << 20);
        far.write_all(upgrade(PATH, "").as_bytes()).await.unwrap();
        let server = accept(near, PATH).await.unwrap();
        let mut head = vec![0; 1024];
        let read = far.read(&mut head).await.unwrap();
        assert!(head[..read].starts_with(b"HTTP/1.1 101"));
        (server, far)
    }

    #[test]
    fn test_frames_round_trip_at_every_length_class() {
        for len in [0, 1, 125, 126, 1000, 65_535, 65_536, 70_000] {
            let payload: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
            let wire = frame(&payload);
            let (op, decoded, end) = decode(&wire);
            assert_eq!(op, FIN | OP_BINARY);
            assert_eq!(decoded, payload, "length {len}");
            assert_eq!(end, wire.len());
        }
    }

    #[test]
    fn test_unmasked_frames_carry_no_mask() {
        let mut out = Vec::new();
        encode_frame(&mut out, OP_BINARY, b"abc", false);
        assert_eq!(out, [FIN | OP_BINARY, 3, b'a', b'b', b'c']);
    }

    #[test]
    fn test_masking_at_an_offset_matches_the_whole_payload() {
        let payload: Vec<u8> = (0..100).collect();
        let mask = [1, 2, 3, 4];
        let mut whole = payload.clone();
        unmask(&mut whole, Some(mask), 0);
        for at in 0..13 {
            let mut part = payload[at..].to_vec();
            unmask(&mut part, Some(mask), at);
            assert_eq!(part, whole[at..], "offset {at}");
        }
    }

    #[test]
    fn test_header_waits_for_all_of_its_bytes() {
        let wire = frame(&[9; 300]);
        for cut in 0..8 {
            assert!(parse_header(&wire[..cut]).unwrap().is_none());
        }
        assert!(parse_header(&wire[..8]).unwrap().is_some());
    }

    #[test]
    fn test_header_refuses_reserved_bits() {
        assert!(parse_header(&[0xc2, 0x80, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn test_accept_key_follows_rfc_6455() {
        // RFC 6455's example key and answer.
        assert_eq!(accept_key(KEY), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let response = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\n\
                        Connection: Upgrade\r\nSec-WebSocket-Accept: \
                        s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n";
        check_response(response.as_bytes(), KEY).unwrap();
        let refused = "HTTP/1.1 404 Not Found\r\n\r\n";
        assert!(matches!(
            check_response(refused.as_bytes(), "x"),
            Err(Error::WebSocket(text)) if text.contains("404")
        ));
        let wrong = response.replace("s3pP", "xxxx");
        assert!(check_response(wrong.as_bytes(), KEY).is_err());
    }

    #[tokio::test]
    async fn test_stream_reads_frames_pings_and_close() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let mut socket = socket(near, Role::Client);
        let mut wire = Vec::new();
        // A ping, an unmasked binary frame, a continuation, then a close.
        wire.extend([FIN | OP_PING, 2, b'h', b'i']);
        wire.extend([OP_BINARY, 3, b'a', b'b', b'c']);
        wire.extend([FIN | OP_CONTINUATION, 1, b'd']);
        wire.extend([FIN | OP_CLOSE, 0]);
        far.write_all(&wire).await.unwrap();
        let mut got = Vec::new();
        socket.read_to_end(&mut got).await.unwrap();
        assert_eq!(got, b"abcd");
        socket.flush().await.unwrap();
        let mut pong = vec![0; 8];
        far.read_exact(&mut pong).await.unwrap();
        let (op, payload, _) = decode(&pong);
        assert_eq!((op, payload), (FIN | OP_PONG, b"hi".to_vec()));
    }

    #[tokio::test]
    async fn test_shutdown_keeps_the_download_open() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let mut socket = socket(near, Role::Client);
        socket.write_all(b"x").await.unwrap();
        socket.shutdown().await.unwrap();
        let mut sent = vec![0; frame(b"x").len()];
        far.read_exact(&mut sent).await.unwrap();
        assert_eq!(decode(&sent).1, b"x");
        far.write_all(&[FIN | OP_BINARY, 2, b'o', b'k'])
            .await
            .unwrap();
        let mut got = [0; 2];
        socket.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ok");
    }

    #[tokio::test]
    async fn test_stream_writes_masked_frames_the_peer_can_read() {
        let (near, mut far) = tokio::io::duplex(1 << 20);
        let mut socket = socket(near, Role::Client);
        let payload = vec![0x41; 200_000];
        socket.write_all(&payload).await.unwrap();
        socket.flush().await.unwrap();
        // Three full frames and a short one.
        let mut wire = vec![0; 200_000 + 3 * 14 + 8];
        far.read_exact(&mut wire).await.unwrap();
        let mut got = Vec::new();
        let mut at = 0;
        while got.len() < payload.len() {
            let (op, part, used) = decode(&wire[at..]);
            assert_eq!(op, FIN | OP_BINARY);
            assert!(part.len() <= MAX_FRAME_PAYLOAD);
            got.extend(part);
            at += used;
        }
        assert_eq!(got, payload);
    }

    #[tokio::test]
    async fn test_accept_answers_101_with_the_rfc_accept_key() {
        let (accepted, text) = answer(&upgrade(PATH, "")).await;
        assert!(accepted.is_ok());
        assert!(
            text.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
            "{text}"
        );
        assert!(text.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
    }

    #[tokio::test]
    async fn test_accept_ignores_the_query_header_case_and_connection_lists() {
        let request = format!(
            "GET {PATH}?ed=2048 HTTP/1.1\r\nhost: x\r\nconnection: keep-alive, Upgrade\r\n\
             UPGRADE: WebSocket\r\nsec-websocket-version: 13\r\nSEC-WEBSOCKET-KEY: {KEY}\r\n\r\n"
        );
        assert!(answer(&request).await.0.is_ok());
    }

    #[tokio::test]
    async fn test_accept_answers_other_requests_plainly_and_ends_the_connection() {
        let cases = [
            (upgrade("/", ""), "404 Not Found"),
            (upgrade("/fedcba9876543211", ""), "404 Not Found"),
            (upgrade(&format!("{PATH}/"), ""), "404 Not Found"),
            (
                upgrade(PATH, "").replacen("GET", "POST", 1),
                "405 Method Not Allowed",
            ),
            (
                format!("GET {PATH} HTTP/1.1\r\nHost: x\r\n\r\n"),
                "400 Bad Request",
            ),
            (format!("GET {PATH} HTTP/1.0\r\n\r\n"), "400 Bad Request"),
            ("hello\r\n\r\n".to_owned(), "400 Bad Request"),
            (
                upgrade(PATH, "").replace("Version: 13", "Version: 8"),
                "400 Bad Request",
            ),
            (
                upgrade(PATH, "").replace(KEY, "c2hvcnQ="),
                "400 Bad Request",
            ),
            (
                upgrade(PATH, &format!("Sec-WebSocket-Key: {KEY}\r\n")),
                "400 Bad Request",
            ),
            (upgrade(PATH, "no colon here\r\n"), "400 Bad Request"),
        ];
        for (request, status) in cases {
            let (accepted, text) = answer(&request).await;
            let Err(Error::WebSocket(why)) = accepted else {
                panic!("{request:?} was accepted");
            };
            assert_eq!(
                text,
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            );
            assert!(!why.contains(PATH) && !why.contains(KEY), "{why}");
        }
    }

    #[tokio::test]
    async fn test_accept_caps_the_head_and_fails_on_a_closed_stream() {
        let long = upgrade(PATH, &format!("X-Long: {}\r\n", "a".repeat(MAX_HEAD)));
        let (accepted, text) = answer(&long).await;
        assert!(matches!(accepted, Err(Error::WebSocket(why)) if why.contains("too long")));
        assert!(text.is_empty());
        let (accepted, _) = answer("GET / HTTP/1.1\r\n").await;
        assert!(matches!(accepted, Err(Error::WebSocket(why)) if why.contains("closed")));
    }

    #[tokio::test]
    async fn test_accept_keeps_the_bytes_that_follow_the_request() {
        let mut request = upgrade(PATH, "").into_bytes();
        request.extend(frame(b"first"));
        let (near, mut far) = tokio::io::duplex(1 << 16);
        far.write_all(&request).await.unwrap();
        let mut server = accept(near, PATH).await.unwrap();
        let mut got = [0; 5];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"first");
    }

    #[tokio::test]
    async fn test_server_reads_masked_frames_split_across_reads() {
        let (mut server, mut far) = served().await;
        let wire = [frame(b"hello, "), frame(&[7; 300]), frame(b"world")].concat();
        let writing = tokio::spawn(async move {
            // Three bytes at a time: headers, masks and payloads are all cut.
            for chunk in wire.chunks(3) {
                far.write_all(chunk).await.unwrap();
                far.flush().await.unwrap();
                tokio::task::yield_now().await;
            }
            far
        });
        let mut got = vec![0; 7 + 300 + 5];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got[..7], b"hello, ");
        assert_eq!(got[7..307], [7; 300]);
        assert_eq!(&got[307..], b"world");
        let _far = writing.await.unwrap();
    }

    #[tokio::test]
    async fn test_server_carries_large_payloads_both_ways() {
        let (server, far) = served().await;
        let client = socket(far, Role::Client);
        let payload: Vec<u8> = (0..300_000).map(|i| (i * 13 + i / 5) as u8).collect();
        let (mut server_read, mut server_write) = tokio::io::split(server);
        let (mut client_read, mut client_write) = tokio::io::split(client);
        let (up, down) = (payload.clone(), payload.clone());
        let uploading = tokio::spawn(async move {
            client_write.write_all(&up).await.unwrap();
            client_write.flush().await.unwrap();
            client_write
        });
        let downloading = tokio::spawn(async move {
            server_write.write_all(&down).await.unwrap();
            server_write.flush().await.unwrap();
            server_write
        });
        let mut got_up = vec![0; payload.len()];
        server_read.read_exact(&mut got_up).await.unwrap();
        let mut got_down = vec![0; payload.len()];
        client_read.read_exact(&mut got_down).await.unwrap();
        assert!(got_up == payload && got_down == payload);
        let _ = tokio::join!(uploading, downloading);
    }

    #[tokio::test]
    async fn test_server_writes_unmasked_binary_frames() {
        let (mut server, mut far) = served().await;
        server.write_all(b"abc").await.unwrap();
        server.flush().await.unwrap();
        let mut wire = [0; 5];
        far.read_exact(&mut wire).await.unwrap();
        assert_eq!(wire, [FIN | OP_BINARY, 3, b'a', b'b', b'c']);
    }

    #[tokio::test]
    async fn test_server_answers_a_ping_with_an_unmasked_pong() {
        let (mut server, mut far) = served().await;
        let mut ping = Vec::new();
        encode_frame(&mut ping, OP_PING, b"are you there", true);
        far.write_all(&ping).await.unwrap();
        far.write_all(&frame(b"x")).await.unwrap();
        let mut got = [0; 1];
        server.read_exact(&mut got).await.unwrap();
        server.flush().await.unwrap();
        let mut pong = vec![0; 2 + 13];
        far.read_exact(&mut pong).await.unwrap();
        assert_eq!(&pong[..2], [FIN | OP_PONG, 13]);
        assert_eq!(&pong[2..], b"are you there");
    }

    #[tokio::test]
    async fn test_server_echoes_a_close_ends_the_read_and_refuses_more_data() {
        let (mut server, mut far) = served().await;
        let mut close = Vec::new();
        encode_frame(&mut close, OP_CLOSE, &[0x03, 0xe9, b'b', b'y', b'e'], true);
        far.write_all(&frame(b"data")).await.unwrap();
        far.write_all(&close).await.unwrap();
        let mut got = Vec::new();
        server.read_to_end(&mut got).await.unwrap();
        assert_eq!(got, b"data");
        server.flush().await.unwrap();
        let mut reply = [0; 4];
        far.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, [FIN | OP_CLOSE, 2, 0x03, 0xe9]);
        let error = server.write_all(b"late").await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }

    #[tokio::test]
    async fn test_server_shutdown_sends_close_and_ends_the_transport() {
        let (mut server, mut far) = served().await;
        server.write_all(b"bye").await.unwrap();
        server.shutdown().await.unwrap();
        let mut wire = Vec::new();
        far.read_to_end(&mut wire).await.unwrap();
        let (_, payload, used) = decode(&wire);
        assert_eq!(payload, b"bye");
        assert_eq!(&wire[used..], [FIN | OP_CLOSE, 2, 0x03, 0xe8]);
    }

    /// Reads from a server fed `wire` until it fails; the failure's text.
    async fn refused(wire: Vec<u8>) -> String {
        let (mut server, mut far) = served().await;
        far.write_all(&wire).await.unwrap();
        let mut got = Vec::new();
        server.read_to_end(&mut got).await.unwrap_err().to_string()
    }

    #[tokio::test]
    async fn test_server_refuses_text_unmasked_and_misordered_frames() {
        let mut text = Vec::new();
        encode_frame(&mut text, OP_TEXT, b"hi", true);
        assert!(refused(text).await.contains("text"));
        assert!(
            refused([FIN | OP_BINARY, 1, b'x'].to_vec())
                .await
                .contains("not masked")
        );
        let mut orphan = Vec::new();
        encode_frame(&mut orphan, OP_CONTINUATION, b"x", true);
        assert!(refused(orphan).await.contains("nothing to continue"));
        let mut first = Vec::new();
        encode_frame(&mut first, OP_BINARY, b"a", true);
        first[0] &= !FIN;
        first.extend(frame(b"b"));
        assert!(refused(first).await.contains("inside a fragmented"));
        assert!(
            refused(vec![0x83, 0x80, 0, 0, 0, 0])
                .await
                .contains("unknown")
        );
    }

    #[tokio::test]
    async fn test_server_refuses_oversize_and_fragmented_control_frames() {
        let mut ping = Vec::new();
        encode_frame(&mut ping, OP_PING, &[0; 126], true);
        assert!(refused(ping).await.contains("control frame"));
        let mut split = Vec::new();
        encode_frame(&mut split, OP_PING, b"x", true);
        split[0] &= !FIN;
        assert!(refused(split).await.contains("control frame"));
        let mut reserved = Vec::new();
        encode_frame(&mut reserved, 0xb, b"", true);
        assert!(refused(reserved).await.contains("unknown control"));
    }

    #[tokio::test]
    async fn test_server_joins_a_fragmented_message_with_a_ping_inside() {
        let (mut server, mut far) = served().await;
        let mut wire = Vec::new();
        encode_frame(&mut wire, OP_BINARY, b"one ", true);
        wire[0] &= !FIN;
        encode_frame(&mut wire, OP_PING, b"", true);
        encode_frame(&mut wire, OP_CONTINUATION, b"two", true);
        far.write_all(&wire).await.unwrap();
        let mut got = [0; 7];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"one two");
    }

    #[tokio::test]
    async fn test_client_connects_to_the_server_and_both_carry_bytes() {
        let (near, far) = tokio::io::duplex(1 << 16);
        let (client, server) =
            tokio::join!(connect(near, "cdn.example.com", PATH), accept(far, PATH));
        let (mut client, mut server) = (client.unwrap(), server.unwrap());
        client.write_all(b"request").await.unwrap();
        client.flush().await.unwrap();
        let mut got = [0; 7];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"request");
        server.write_all(b"response").await.unwrap();
        server.flush().await.unwrap();
        let mut got = [0; 8];
        client.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"response");
    }

    #[tokio::test]
    async fn test_client_is_refused_another_path_with_the_answer_in_the_error() {
        let (near, far) = tokio::io::duplex(1 << 16);
        let (client, server) = tokio::join!(connect(near, "x", "/other"), accept(far, PATH));
        assert!(server.is_err());
        assert!(matches!(client, Err(Error::WebSocket(why)) if why.contains("404")));
    }
}
