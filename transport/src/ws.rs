//! The CDN exit's WebSocket, client side only (RFC 6455 over HTTP/1.1). The writer sends one frame
//! per write up to a cap, masks whole words, and flushes only when it has nothing left to send
//! (M0.11's upload gap).

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use aws_lc_rs::digest;
use base64::{Engine, engine::general_purpose::STANDARD};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

use crate::{error::Error, random};

const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_RESPONSE: usize = 16 * 1024;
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
    let mut response = Vec::new();
    let end = loop {
        if let Some(end) = find(&response, b"\r\n\r\n") {
            break end + 4;
        }
        if response.len() >= MAX_RESPONSE {
            return Err(Error::WebSocket("the response headers are too long".into()));
        }
        let len = response.len();
        response.resize(len + 2048, 0);
        let read = io.read(&mut response[len..]).await.map_err(Error::Io)?;
        response.truncate(len + read);
        if read == 0 {
            return Err(Error::WebSocket("closed during the upgrade".into()));
        }
    };
    check_response(&response[..end], &key)?;
    let mut stream = WebSocket {
        io,
        incoming: response[end..].to_vec(),
        consumed: 0,
        frame: None,
        out: Vec::new(),
        sent: 0,
        pong: None,
        closed: false,
    };
    stream.incoming.reserve(READ_CHUNK);
    Ok(stream)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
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
    let expected = STANDARD.encode(digest::digest(
        &digest::SHA1_FOR_LEGACY_USE_ONLY,
        &[key.as_bytes(), GUID].concat(),
    ));
    if header("sec-websocket-accept") != Some(expected.as_str()) {
        return Err(Error::WebSocket("the accept key does not match".into()));
    }
    Ok(())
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
pub(crate) struct WebSocket<IO> {
    io: IO,
    incoming: Vec<u8>,
    consumed: usize,
    frame: Option<Frame>,
    out: Vec<u8>,
    sent: usize,
    pong: Option<Vec<u8>>,
    closed: bool,
}

impl<IO: AsyncRead + AsyncWrite + Unpin> WebSocket<IO> {
    fn available(&self) -> &[u8] {
        &self.incoming[self.consumed..]
    }

    /// Parses the next frame header, if it is whole.
    fn parse_header(&mut self) -> io::Result<bool> {
        let Some(header) = parse_header(self.available())? else {
            return Ok(false);
        };
        let control = header.op & 0x8 != 0;
        if control && (header.len > MAX_CONTROL as u64 || header.op & FIN == 0) {
            return Err(invalid("a control frame is too long"));
        }
        self.consumed += header.size;
        self.frame = Some(Frame {
            op: header.op & 0x0f,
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
            OP_CLOSE => self.closed = true,
            OP_PING => self.pong = Some(payload),
            _ => {}
        }
        Ok(true)
    }

    /// Writes a pong, a close or any pending frame; `Pending` when the socket is full.
    fn poll_write_control(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Some(payload) = self.pong.take() {
            let mut mask = [0; 4];
            random::fill(&mut mask);
            self.out
                .extend_from_slice(&[FIN | OP_PONG, MASKED | payload.len() as u8]);
            self.out.extend_from_slice(&mask);
            let start = self.out.len();
            self.out.extend_from_slice(&payload);
            unmask(&mut self.out[start..], Some(mask), 0);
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
            if !matches!(frame.op, OP_CONTINUATION | OP_TEXT | OP_BINARY) {
                return Poll::Ready(Err(invalid("an unknown frame type")));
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
        if this.sent < this.out.len() || this.pong.is_some() {
            ready!(this.poll_write_control(cx))?;
        }
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let len = buf.len().min(MAX_FRAME_PAYLOAD);
        encode_frame(&mut this.out, &buf[..len]);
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
        // A WebSocket has no half-close: a Close frame would end the download too, and sing-box
        // would drop what it has not dialled yet. The connection ends when the stream is dropped.
        self.poll_flush(cx)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A frame header: its op and FIN bit, payload length, mask, and the header's own length.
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

/// Encodes one masked binary frame around `payload`.
fn encode_frame(out: &mut Vec<u8>, payload: &[u8]) {
    let mut mask = [0; 4];
    random::fill(&mut mask);
    out.push(FIN | OP_BINARY);
    match payload.len() {
        len @ 0..=125 => out.push(MASKED | len as u8),
        len @ 126..=0xffff => {
            out.push(MASKED | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        }
        len => {
            out.push(MASKED | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    let start = out.len();
    out.extend_from_slice(payload);
    unmask(&mut out[start..], Some(mask), 0);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        encode_frame(&mut out, payload);
        out
    }

    fn decode(wire: &[u8]) -> (u8, Vec<u8>, usize) {
        let header = parse_header(wire).unwrap().unwrap();
        let end = header.size + header.len as usize;
        let mut payload = wire[header.size..end].to_vec();
        unmask(&mut payload, header.mask, 0);
        (header.op, payload, end)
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
        let response = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\n\
                        Connection: Upgrade\r\nSec-WebSocket-Accept: \
                        s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n";
        check_response(response.as_bytes(), "dGhlIHNhbXBsZSBub25jZQ==").unwrap();
        let refused = "HTTP/1.1 404 Not Found\r\n\r\n";
        assert!(matches!(
            check_response(refused.as_bytes(), "x"),
            Err(Error::WebSocket(text)) if text.contains("404")
        ));
        let wrong = response.replace("s3pP", "xxxx");
        assert!(check_response(wrong.as_bytes(), "dGhlIHNhbXBsZSBub25jZQ==").is_err());
    }

    #[tokio::test]
    async fn test_stream_reads_frames_pings_and_close() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let mut socket = WebSocket {
            io: near,
            incoming: Vec::new(),
            consumed: 0,
            frame: None,
            out: Vec::new(),
            sent: 0,
            pong: None,
            closed: false,
        };
        let mut wire = Vec::new();
        // A ping, an unmasked text frame, a continuation, then a close.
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
        let mut socket = WebSocket {
            io: near,
            incoming: Vec::new(),
            consumed: 0,
            frame: None,
            out: Vec::new(),
            sent: 0,
            pong: None,
            closed: false,
        };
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
        let mut socket = WebSocket {
            io: near,
            incoming: Vec::new(),
            consumed: 0,
            frame: None,
            out: Vec::new(),
            sent: 0,
            pong: None,
            closed: false,
        };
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
}
