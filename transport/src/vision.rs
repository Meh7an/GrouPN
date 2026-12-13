//! XTLS Vision: the padded frames both ends exchange while they work out whether the inner
//! traffic is TLS 1.3, and the raw switch when it is. The rules are Xray's (`proxy/proxy.go`),
//! as sing-box's server also follows them; the client and the hub's server run the same code.

use std::{
    io,
    ops::{Deref, DerefMut},
    pin::Pin,
    task::{Context, Poll, ready},
};

use rustls::{ClientConnection, ConnectionCommon, SideData};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};

#[cfg(feature = "server")]
use crate::vless::RESPONSE_HEADER;
use crate::{random, tls::TlsStream, vless::ResponseHeader};

const UUID_LEN: usize = 16;
const HEADER_LEN: usize = 5;
/// The most content one padded frame holds: Xray's 8192-byte buffer less the frame overhead.
const MAX_CONTENT: usize = 8192 - 21;
const LONG_PADDING_MIN: u16 = 900;
const LONG_PADDING_RANDOM: u16 = 500;
const SHORT_PADDING_RANDOM: u16 = 256;
const FILTERED_PACKETS: u32 = 8;
const READ_CHUNK: usize = 16 * 1024;

const TLS_APP_DATA: &[u8] = &[0x17, 0x03, 0x03];
const TLS_HANDSHAKE: &[u8] = &[0x16, 0x03];
const TLS_SERVER_HELLO: u8 = 2;
const TLS_CLIENT_HELLO: u8 = 1;
/// The `supported_versions` extension of a TLS 1.3 ServerHello, as bytes.
const TLS13_VERSIONS: &[u8] = &[0x00, 0x2b, 0x00, 0x02, 0x03, 0x04];
/// The TLS 1.3 suites Vision hands over raw; `TLS_AES_128_CCM_8_SHA256` is not one.
const RAW_SUITES: [u16; 4] = [0x1301, 0x1302, 0x1303, 0x1304];

/// What a frame tells the reader to do after its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Continue = 0,
    /// Padding ends; plain TLS follows.
    End = 1,
    /// Padding ends; raw TCP follows.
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
    cipher: u16,
    raw_allowed: bool,
}

impl Filter {
    fn new() -> Self {
        Self {
            packets: FILTERED_PACKETS,
            is_tls: false,
            tls12_or_above: false,
            server_hello_left: 0,
            cipher: 0,
            raw_allowed: false,
        }
    }

    /// Looks at one buffer of inner bytes, as it was read or is about to be written.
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
                self.cipher = server_hello_cipher(bytes).unwrap_or(0);
            } else if bytes.starts_with(TLS_HANDSHAKE) && bytes[5] == TLS_CLIENT_HELLO {
                self.is_tls = true;
            }
        }
        if self.server_hello_left > 0 {
            let seen = bytes.len().min(self.server_hello_left as usize);
            let hello = &bytes[..seen];
            self.server_hello_left -= bytes.len() as i32;
            if hello
                .windows(TLS13_VERSIONS.len())
                .any(|window| window == TLS13_VERSIONS)
            {
                self.raw_allowed = RAW_SUITES.contains(&self.cipher);
                self.packets = 0;
            } else if self.server_hello_left <= 0 {
                self.packets = 0;
            }
        }
    }
}

/// The cipher suite of a ServerHello record whose session id is whole in `record`.
fn server_hello_cipher(record: &[u8]) -> Option<u16> {
    let session = usize::from(*record.get(43)?);
    let at = 44 + session;
    let suite = record.get(at..at + 2)?;
    Some(u16::from_be_bytes([suite[0], suite[1]]))
}

/// How one side of the stream works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Padded,
    Tls,
    Raw,
}

/// Wraps one padded frame around `content`. `uuid` goes first on the first frame only.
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
    random::fill(&mut out[start..]);
}

/// Xray pads a TLS handshake buffer up past 900 bytes and everything else with up to 255 bytes.
fn padding_len(content: usize, long: bool) -> usize {
    let limit = MAX_CONTENT - content.min(MAX_CONTENT);
    let wanted = if long && content < usize::from(LONG_PADDING_MIN) {
        usize::from(LONG_PADDING_MIN - content as u16)
            + usize::from(random::below(LONG_PADDING_RANDOM))
    } else {
        usize::from(random::below(SHORT_PADDING_RANDOM))
    };
    wanted.min(limit)
}

/// Takes padded frames apart; the first starts with the user's UUID, which the server sends too.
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

    /// Appends the content of `bytes` to `out`. Returns the command once a frame that ends
    /// padding is complete, with everything after it in the buffer left as content.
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
                // Not Vision: the rest of the stream is plain, as Xray treats it.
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
            } else if !self.header.is_empty() && self.header.len() == HEADER_LEN {
                // A header was read and its content and padding are done.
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
                let (command, rest) = (self.header[0], &self.header[1..]);
                self.command = Command::from_byte(command)?;
                self.content_left = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
                self.padding_left = usize::from(u16::from_be_bytes([rest[2], rest[3]]));
            }
        }
    }
}

/// How often streams switched to raw bytes, for the interop test.
#[cfg(test)]
pub(crate) mod switches {
    use std::sync::atomic::AtomicUsize;

    pub(crate) static RAW_READS: AtomicUsize = AtomicUsize::new(0);
    pub(crate) static RAW_WRITES: AtomicUsize = AtomicUsize::new(0);
}

/// A Vision stream over TLS: a client's by default, or the server's half.
pub(crate) struct VisionStream<IO, C = ClientConnection> {
    tls: TlsStream<IO, C>,
    uuid: [u8; UUID_LEN],
    filter: Filter,
    read_mode: Mode,
    write_mode: Mode,
    /// The server's VLESS response header, read in front of the first frame (client only).
    header: Option<ResponseHeader>,
    /// Whether the VLESS response header goes out in front of the first frame (server only).
    #[cfg(feature = "server")]
    response_owed: bool,
    unpadder: Unpadder,
    /// Content unpadded and not read yet.
    pending: Vec<u8>,
    taken: usize,
    scratch: Box<[u8; READ_CHUNK]>,
    /// Padded bytes rustls has not taken yet, and the switch they end with.
    out: Vec<u8>,
    sent: usize,
    switch: Option<Mode>,
    uuid_sent: bool,
}

impl<IO, C, S> VisionStream<IO, C>
where
    IO: AsyncRead + AsyncWrite + Unpin,
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    /// The client's stream, before its VLESS request is written.
    pub(crate) fn new(tls: TlsStream<IO, C>, uuid: [u8; UUID_LEN]) -> Self {
        Self {
            tls,
            uuid,
            filter: Filter::new(),
            read_mode: Mode::Padded,
            write_mode: Mode::Padded,
            header: Some(ResponseHeader::default()),
            #[cfg(feature = "server")]
            response_owed: false,
            unpadder: Unpadder::new(uuid),
            pending: Vec::new(),
            taken: 0,
            scratch: Box::new([0; READ_CHUNK]),
            out: Vec::new(),
            sent: 0,
            switch: None,
            uuid_sent: false,
        }
    }

    /// The server's stream once the client's request is read; `leftover` is what followed the
    /// request in the same reads.
    ///
    /// # Errors
    /// When `leftover` already carries a frame that cannot be followed.
    #[cfg(feature = "server")]
    pub(crate) fn server(
        tls: TlsStream<IO, C>,
        uuid: [u8; UUID_LEN],
        leftover: &[u8],
    ) -> io::Result<Self> {
        let mut stream = Self::new(tls, uuid);
        stream.header = None;
        stream.response_owed = true;
        if !leftover.is_empty() {
            stream.on_decrypted(leftover)?;
        }
        Ok(stream)
    }

    /// Writes the VLESS request, which goes out before padding starts.
    pub(crate) async fn write_plain(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.tls.write_all(bytes).await?;
        self.tls.flush().await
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

    /// Takes apart one chunk of decrypted bytes and follows the command that ends it.
    fn on_decrypted(&mut self, decrypted: &[u8]) -> io::Result<()> {
        let mut bytes = decrypted;
        if let Some(header) = &mut self.header {
            let Some(rest) = header.push(bytes)? else {
                return Ok(());
            };
            self.header = None;
            bytes = rest;
        }
        let start = self.pending.len();
        let command = self.unpadder.push(bytes, &mut self.pending)?;
        if self.filter.packets > 0 && self.pending.len() > start {
            let content = self.pending[start..].to_vec();
            self.filter.inspect(&content);
        }
        match command {
            Some(Command::End) => {
                self.read_mode = Mode::Tls;
                self.tls.allow_streaming_reads();
            }
            Some(Command::Direct) => {
                self.tls.start_raw_read()?;
                self.read_mode = Mode::Raw;
                #[cfg(test)]
                switches::RAW_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            Some(Command::Continue) | None => {}
        }
        Ok(())
    }

    fn poll_read_padded(
        &mut self,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if self.take_pending(buf) {
                return Poll::Ready(Ok(()));
            }
            if self.read_mode != Mode::Padded {
                return Pin::new(&mut self.tls).poll_read(cx, buf);
            }
            let mut read = ReadBuf::new(&mut self.scratch[..]);
            ready!(Pin::new(&mut self.tls).poll_read(cx, &mut read))?;
            let len = read.filled().len();
            if len == 0 {
                return Poll::Ready(Ok(()));
            }
            let decrypted = self.scratch[..len].to_vec();
            self.on_decrypted(&decrypted)?;
        }
    }

    /// Sends padded bytes rustls has not taken yet, then applies the switch they end with.
    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.sent < self.out.len() {
            let sent = ready!(Pin::new(&mut self.tls).poll_write(cx, &self.out[self.sent..]))?;
            if sent == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.sent += sent;
        }
        self.out.clear();
        self.sent = 0;
        if let Some(mode) = self.switch {
            ready!(self.tls.poll_drain_tls(cx))?;
            if mode == Mode::Raw {
                self.tls.start_raw_write();
                #[cfg(test)]
                switches::RAW_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            self.write_mode = mode;
            self.switch = None;
        }
        Poll::Ready(Ok(()))
    }

    /// Pads one buffer of at most [`MAX_CONTENT`] bytes, as Xray pads one.
    fn pad_next(&mut self, data: &[u8]) {
        if self.filter.packets > 0 {
            self.filter.inspect(data);
        }
        let is_app_data = self.filter.is_tls && data.len() >= 6 && data.starts_with(TLS_APP_DATA);
        let (command, long, switch) = if is_app_data {
            let direct = self.filter.raw_allowed;
            let switch = if direct { Mode::Raw } else { Mode::Tls };
            let command = if direct {
                Command::Direct
            } else {
                Command::End
            };
            (command, true, Some(switch))
        } else if !self.filter.tls12_or_above && self.filter.packets <= 1 {
            (Command::End, self.filter.is_tls, Some(Mode::Tls))
        } else {
            (Command::Continue, self.filter.is_tls, None)
        };
        #[cfg(feature = "server")]
        if self.response_owed {
            self.out.extend_from_slice(&RESPONSE_HEADER);
            self.response_owed = false;
        }
        let uuid = (!self.uuid_sent).then_some(&self.uuid);
        pad(&mut self.out, data, uuid, command, long);
        self.uuid_sent = true;
        self.switch = switch;
    }
}

impl<IO, C, S> AsyncRead for VisionStream<IO, C>
where
    IO: AsyncRead + AsyncWrite + Unpin,
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        match this.read_mode {
            Mode::Padded => this.poll_read_padded(cx, buf),
            Mode::Tls | Mode::Raw => {
                if this.take_pending(buf) {
                    return Poll::Ready(Ok(()));
                }
                Pin::new(&mut this.tls).poll_read(cx, buf)
            }
        }
    }
}

impl<IO, C, S> AsyncWrite for VisionStream<IO, C>
where
    IO: AsyncRead + AsyncWrite + Unpin,
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        if this.write_mode != Mode::Padded {
            return Pin::new(&mut this.tls).poll_write(cx, buf);
        }
        let len = buf.len().min(MAX_CONTENT);
        this.pad_next(&buf[..len]);
        // The bytes are accepted; a pending write goes out with the next poll.
        if let Poll::Ready(Err(error)) = this.poll_drain(cx) {
            return Poll::Ready(Err(error));
        }
        Poll::Ready(Ok(len))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.tls).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.tls).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: [u8; 16] = [0x5a; 16];

    fn frame(content: &[u8], command: Command, uuid: bool) -> Vec<u8> {
        let mut out = Vec::new();
        pad(&mut out, content, uuid.then_some(&UUID), command, false);
        out
    }

    fn unpad(pieces: &[&[u8]]) -> (Vec<u8>, Option<Command>) {
        let mut unpadder = Unpadder::new(UUID);
        let mut out = Vec::new();
        let mut command = None;
        for piece in pieces {
            if let Some(found) = unpadder.push(piece, &mut out).unwrap() {
                command = Some(found);
            }
        }
        (out, command)
    }

    #[test]
    fn test_pad_then_unpad_round_trips_across_split_reads() {
        let wire = [
            frame(b"hello ", Command::Continue, true),
            frame(&[7; 900], Command::Continue, false),
            frame(b"last", Command::End, false),
            b"plain".to_vec(),
        ]
        .concat();
        for split in [1, 5, 16, 20, 33, 400, wire.len()] {
            let (left, right) = wire.split_at(split.min(wire.len()));
            let (content, command) = unpad(&[left, right]);
            assert_eq!(command, Some(Command::End), "split at {split}");
            let mut expected = b"hello ".to_vec();
            expected.extend([7; 900]);
            expected.extend(b"lastplain");
            assert_eq!(content, expected, "split at {split}");
        }
    }

    #[test]
    fn test_unpad_direct_returns_the_bytes_after_the_frame_as_content() {
        let wire = [
            frame(b"tls data", Command::Direct, true),
            b"\x17\x03\x03raw".to_vec(),
        ]
        .concat();
        let (content, command) = unpad(&[&wire]);
        assert_eq!(command, Some(Command::Direct));
        assert_eq!(content, b"tls data\x17\x03\x03raw");
    }

    #[test]
    fn test_unpad_without_the_uuid_is_plain() {
        let (content, command) = unpad(&[b"HTTP/1.1 400 Bad Request\r\n"]);
        assert_eq!(command, Some(Command::End));
        assert_eq!(content, b"HTTP/1.1 400 Bad Request\r\n");
    }

    #[test]
    fn test_unpad_unknown_command_is_an_error() {
        let mut bad = frame(b"x", Command::Continue, true);
        bad[16] = 9;
        assert!(Unpadder::new(UUID).push(&bad, &mut Vec::new()).is_err());
    }

    #[test]
    fn test_padding_length_is_bounded_and_long_for_tls() {
        for _ in 0..200 {
            assert!(padding_len(100, true) >= 800);
            assert!(padding_len(100, false) < 256);
            assert_eq!(padding_len(MAX_CONTENT, true), 0);
        }
    }

    fn server_hello(suite: u16, versions: bool) -> Vec<u8> {
        let mut hello = vec![0x16, 0x03, 0x03, 0, 0];
        hello.extend([2, 0, 0, 0]);
        hello.extend([0x03, 0x03]);
        hello.extend([0; 32]);
        hello.push(32);
        hello.extend([0xee; 32]);
        hello.extend(suite.to_be_bytes());
        hello.push(0);
        if versions {
            hello.extend([0x00, 0x2b, 0x00, 0x02, 0x03, 0x04]);
        }
        let body = (hello.len() - 5) as u16;
        hello[3..5].copy_from_slice(&body.to_be_bytes());
        hello
    }

    #[test]
    fn test_filter_allows_raw_only_for_tls13_suites() {
        let client = [0x16, 0x03, 0x01, 0, 8, 1, 0, 0, 0];
        for (suite, versions, allowed) in [
            (0x1301, true, true),
            (0x1303, true, true),
            (0x1305, true, false),
            (0x1301, false, false),
            (0xc02f, false, false),
        ] {
            let mut filter = Filter::new();
            filter.inspect(&client);
            assert!(filter.is_tls && !filter.tls12_or_above);
            filter.inspect(&server_hello(suite, versions));
            assert!(filter.tls12_or_above);
            assert_eq!(filter.raw_allowed, allowed, "{suite:04x}");
        }
    }

    #[test]
    fn test_filter_stops_after_the_first_packets_of_plain_traffic() {
        let mut filter = Filter::new();
        for _ in 0..FILTERED_PACKETS + 3 {
            filter.inspect(b"\x01\x00\x00\x00plain wireguard frame");
        }
        assert!(!filter.is_tls);
        assert_eq!(filter.packets, 0);
    }
}
