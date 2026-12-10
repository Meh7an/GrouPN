//! XTLS Vision, server side: the padded frames both ends exchange, by Xray's rules
//! (`proxy/proxy.go`). The framing is `transport`'s client code; the server never hands a stream
//! over to raw TCP, so where the client would switch it ends padding and stays on TLS.

use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

const UUID_LEN: usize = 16;
const HEADER_LEN: usize = 5;
/// The most content one padded frame holds: Xray's 8192-byte buffer less the frame overhead.
const MAX_CONTENT: usize = 8192 - 21;
const LONG_PADDING_MIN: u16 = 900;
const LONG_PADDING_RANDOM: u16 = 500;
const SHORT_PADDING_RANDOM: u16 = 256;
const FILTERED_PACKETS: u32 = 8;
const READ_CHUNK: usize = 16 * 1024;
/// VLESS's response: version 0 and no addons.
const RESPONSE_HEADER: [u8; 2] = [0, 0];

const TLS_APP_DATA: &[u8] = &[0x17, 0x03, 0x03];
const TLS_HANDSHAKE: &[u8] = &[0x16, 0x03];
const TLS_SERVER_HELLO: u8 = 2;
const TLS_CLIENT_HELLO: u8 = 1;
const TLS13_VERSIONS: &[u8] = &[0x00, 0x2b, 0x00, 0x02, 0x03, 0x04];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Continue = 0,
    End = 1,
    Direct = 2,
}

impl Command {
    fn from_byte(byte: u8) -> io::Result<Self> {
        match byte {
            0 => Ok(Self::Continue),
            1 => Ok(Self::End),
            2 => Ok(Self::Direct),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "an unknown Vision command",
            )),
        }
    }
}

/// What the inner traffic looked like so far, shared by both directions as in Xray.
#[derive(Debug)]
struct Filter {
    packets: u32,
    is_tls: bool,
    tls12_or_above: bool,
    server_hello_left: i32,
}

impl Filter {
    fn new() -> Self {
        Self {
            packets: FILTERED_PACKETS,
            is_tls: false,
            tls12_or_above: false,
            server_hello_left: 0,
        }
    }

    fn inspect(&mut self, bytes: &[u8]) {
        if self.packets == 0 {
            return;
        }
        self.packets -= 1;
        if bytes.len() >= 6 {
            if bytes.starts_with(TLS_HANDSHAKE) && bytes[5] == TLS_SERVER_HELLO {
                self.tls12_or_above = true;
                self.is_tls = true;
                self.server_hello_left =
                    i32::from(u16::from_be_bytes([bytes[3], bytes[4]])) + HEADER_LEN as i32;
            } else if bytes.starts_with(TLS_HANDSHAKE) && bytes[5] == TLS_CLIENT_HELLO {
                self.is_tls = true;
            }
        }
        if self.server_hello_left > 0 {
            let seen = bytes.len().min(self.server_hello_left as usize);
            self.server_hello_left -= bytes.len() as i32;
            let tls13 = bytes[..seen]
                .windows(TLS13_VERSIONS.len())
                .any(|window| window == TLS13_VERSIONS);
            if tls13 || self.server_hello_left <= 0 {
                self.packets = 0;
            }
        }
    }
}

fn fill_random(out: &mut [u8]) {
    aws_lc_rs::rand::fill(out).expect("aws-lc's random generator does not fail");
}

fn below(bound: u16) -> u16 {
    let mut bytes = [0; 2];
    fill_random(&mut bytes);
    u16::from_be_bytes(bytes) % bound
}

fn pad(
    out: &mut Vec<u8>,
    content: &[u8],
    uuid: Option<&[u8; UUID_LEN]>,
    command: Command,
    long: bool,
) {
    let padding = padding_len(content.len(), long);
    out.reserve(UUID_LEN + HEADER_LEN + content.len() + padding);
    if let Some(uuid) = uuid {
        out.extend_from_slice(uuid);
    }
    out.push(command as u8);
    out.extend_from_slice(&(content.len() as u16).to_be_bytes());
    out.extend_from_slice(&(padding as u16).to_be_bytes());
    out.extend_from_slice(content);
    let start = out.len();
    out.resize(start + padding, 0);
    fill_random(&mut out[start..]);
}

fn padding_len(content: usize, long: bool) -> usize {
    let limit = MAX_CONTENT - content.min(MAX_CONTENT);
    let wanted = if long && content < usize::from(LONG_PADDING_MIN) {
        usize::from(LONG_PADDING_MIN - content as u16) + usize::from(below(LONG_PADDING_RANDOM))
    } else {
        usize::from(below(SHORT_PADDING_RANDOM))
    };
    wanted.min(limit)
}

/// Takes padded frames apart; the first starts with the user's UUID.
#[derive(Debug)]
struct Unpadder {
    uuid: [u8; UUID_LEN],
    first: Vec<u8>,
    header: Vec<u8>,
    content_left: usize,
    padding_left: usize,
    command: Command,
    seen_uuid: bool,
}

impl Unpadder {
    fn new(uuid: [u8; UUID_LEN]) -> Self {
        Self {
            uuid,
            first: Vec::new(),
            header: Vec::new(),
            content_left: 0,
            padding_left: 0,
            command: Command::Continue,
            seen_uuid: false,
        }
    }

    fn push(&mut self, mut bytes: &[u8], out: &mut Vec<u8>) -> io::Result<Option<Command>> {
        if !self.seen_uuid {
            if self.first.len() + bytes.len() < UUID_LEN {
                self.first.extend_from_slice(bytes);
                return Ok(None);
            }
            let mut first = std::mem::take(&mut self.first);
            let missing = UUID_LEN - first.len();
            first.extend_from_slice(&bytes[..missing]);
            if first[..] != self.uuid {
                out.extend_from_slice(&first);
                out.extend_from_slice(&bytes[missing..]);
                return Ok(Some(Command::End));
            }
            self.seen_uuid = true;
            bytes = &bytes[missing..];
        }
        loop {
            if self.content_left > 0 {
                let len = self.content_left.min(bytes.len());
                out.extend_from_slice(&bytes[..len]);
                bytes = &bytes[len..];
                self.content_left -= len;
                if self.content_left > 0 {
                    return Ok(None);
                }
            } else if self.padding_left > 0 {
                let len = self.padding_left.min(bytes.len());
                bytes = &bytes[len..];
                self.padding_left -= len;
                if self.padding_left > 0 {
                    return Ok(None);
                }
            } else if self.header.len() == HEADER_LEN {
                self.header.clear();
                if self.command != Command::Continue {
                    out.extend_from_slice(bytes);
                    return Ok(Some(self.command));
                }
            } else {
                let len = (HEADER_LEN - self.header.len()).min(bytes.len());
                self.header.extend_from_slice(&bytes[..len]);
                bytes = &bytes[len..];
                if self.header.len() < HEADER_LEN {
                    return Ok(None);
                }
                self.command = Command::from_byte(self.header[0])?;
                self.content_left =
                    usize::from(u16::from_be_bytes([self.header[1], self.header[2]]));
                self.padding_left =
                    usize::from(u16::from_be_bytes([self.header[3], self.header[4]]));
            }
        }
    }
}

/// A Vision stream as the server speaks it, over any stream of plaintext from the client.
pub struct VisionServer<S> {
    inner: S,
    uuid: [u8; UUID_LEN],
    filter: Filter,
    read_padded: bool,
    write_padded: bool,
    unpadder: Unpadder,
    pending: Vec<u8>,
    taken: usize,
    scratch: Box<[u8; READ_CHUNK]>,
    out: Vec<u8>,
    sent: usize,
    end_after_drain: bool,
    first_write: bool,
}

impl<S> std::fmt::Debug for VisionServer<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisionServer").finish_non_exhaustive()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> VisionServer<S> {
    /// Wraps `inner`, whose request has been read; `leftover` is what followed the request.
    ///
    /// # Errors
    /// When `leftover` already carries a frame the server cannot follow.
    pub fn new(inner: S, uuid: [u8; UUID_LEN], leftover: &[u8]) -> io::Result<Self> {
        let mut stream = Self {
            inner,
            uuid,
            filter: Filter::new(),
            read_padded: true,
            write_padded: true,
            unpadder: Unpadder::new(uuid),
            pending: Vec::new(),
            taken: 0,
            scratch: Box::new([0; READ_CHUNK]),
            out: Vec::new(),
            sent: 0,
            end_after_drain: false,
            first_write: true,
        };
        if !leftover.is_empty() {
            stream.on_decrypted(leftover)?;
        }
        Ok(stream)
    }

    fn take_pending(&mut self, buf: &mut ReadBuf<'_>) -> bool {
        let rest = &self.pending[self.taken..];
        if rest.is_empty() {
            return false;
        }
        let len = rest.len().min(buf.remaining());
        buf.put_slice(&rest[..len]);
        self.taken += len;
        if self.taken == self.pending.len() {
            self.pending.clear();
            self.taken = 0;
        }
        true
    }

    fn on_decrypted(&mut self, bytes: &[u8]) -> io::Result<()> {
        let start = self.pending.len();
        let command = self.unpadder.push(bytes, &mut self.pending)?;
        if self.filter.packets > 0 && self.pending.len() > start {
            let content = self.pending[start..].to_vec();
            self.filter.inspect(&content);
        }
        match command {
            Some(Command::End) => self.read_padded = false,
            Some(Command::Direct) => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "the spike server does not follow Vision's raw switch",
                ));
            }
            Some(Command::Continue) | None => {}
        }
        Ok(())
    }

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
        if self.end_after_drain {
            self.write_padded = false;
            self.end_after_drain = false;
        }
        Poll::Ready(Ok(()))
    }

    fn pad_next(&mut self, data: &[u8]) {
        if self.filter.packets > 0 {
            self.filter.inspect(data);
        }
        let is_app_data = self.filter.is_tls && data.len() >= 6 && data.starts_with(TLS_APP_DATA);
        let (command, long) = if is_app_data {
            (Command::End, true)
        } else if !self.filter.tls12_or_above && self.filter.packets <= 1 {
            (Command::End, self.filter.is_tls)
        } else {
            (Command::Continue, self.filter.is_tls)
        };
        if self.first_write {
            self.out.extend_from_slice(&RESPONSE_HEADER);
        }
        let uuid = self.first_write.then_some(&self.uuid);
        pad(&mut self.out, data, uuid, command, long);
        self.first_write = false;
        self.end_after_drain = command == Command::End;
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for VisionServer<S> {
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
            if this.take_pending(buf) {
                return Poll::Ready(Ok(()));
            }
            if !this.read_padded {
                return Pin::new(&mut this.inner).poll_read(cx, buf);
            }
            let mut read = ReadBuf::new(&mut this.scratch[..]);
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read))?;
            let len = read.filled().len();
            if len == 0 {
                return Poll::Ready(Ok(()));
            }
            let decrypted = this.scratch[..len].to_vec();
            this.on_decrypted(&decrypted)?;
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for VisionServer<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        if !this.write_padded {
            return Pin::new(&mut this.inner).poll_write(cx, buf);
        }
        let len = buf.len().min(MAX_CONTENT);
        this.pad_next(&buf[..len]);
        if let Poll::Ready(Err(error)) = this.poll_drain(cx) {
            return Poll::Ready(Err(error));
        }
        Poll::Ready(Ok(len))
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

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    use super::*;

    const UUID: [u8; 16] = [0x5a; 16];

    #[tokio::test]
    async fn test_server_unpads_reads_and_pads_writes_behind_the_response_header() {
        let (near, mut far) = duplex(64 * 1024);
        let mut wire = Vec::new();
        pad(&mut wire, b"first", Some(&UUID), Command::Continue, false);
        pad(&mut wire, b" second", None, Command::End, false);
        wire.extend(b" plain");
        let (leftover, rest) = wire.split_at(10);
        far.write_all(rest).await.unwrap();
        let mut server = VisionServer::new(near, UUID, leftover).unwrap();
        let mut got = vec![0; 18];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(got, b"first second plain");

        server.write_all(b"answer").await.unwrap();
        server.flush().await.unwrap();
        let mut back = vec![0; 2 + UUID_LEN + HEADER_LEN];
        far.read_exact(&mut back).await.unwrap();
        assert_eq!(&back[..2], &RESPONSE_HEADER);
        assert_eq!(&back[2..2 + UUID_LEN], &UUID);
        let header = &back[2 + UUID_LEN..];
        assert_eq!(u16::from_be_bytes([header[1], header[2]]), 6);
    }
}
