//! UDP through the exit: one XUDP association on one VLESS Mux stream, as sing-box's clients send
//! it when a profile sets no packet encoding. Framing follows cfal/shoes v0.3.8 (MIT, see
//! THIRD-PARTY.md), which ran against sing-box 1.14.4 in M0.7. With the `server` feature the hub
//! gets the other end: [`UdpServerReader`] and [`UdpServerWriter`].

#[cfg(any(test, feature = "server"))]
use std::collections::HashMap;
use std::{io, ops::Range};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{error::Error, target::Target};

/// Xray reserves 666 bytes of its 8192-byte buffer for the frame's metadata.
pub const MAX_DATAGRAM: usize = 8192 - 666;

const STATUS_NEW: u8 = 1;
const STATUS_KEEP: u8 = 2;
const STATUS_END: u8 = 3;
const STATUS_KEEP_ALIVE: u8 = 4;
const OPTION_DATA: u8 = 1;
const OPTION_ERROR: u8 = 2;
#[cfg(any(test, feature = "server"))]
const NETWORK_TCP: u8 = 1;
const NETWORK_UDP: u8 = 2;
const META_LEN: usize = 2;
/// The session id, the status and the option.
const META_HEADER: usize = 4;
/// Xray's own limit on a frame's metadata.
const META_MAX: usize = 512;
const READ_CHUNK: usize = 16 * 1024;

/// The sending half of a UDP association; every datagram goes to the same target.
pub struct UdpSender<W> {
    writer: W,
    target: Target,
    started: bool,
    frame: Vec<u8>,
}

/// The receiving half of a UDP association.
pub struct UdpReceiver<R> {
    input: Buffered<R>,
    ended: bool,
}

/// Splits a VLESS Mux stream into an association's halves.
pub(crate) fn association<R, W>(
    reader: R,
    writer: W,
    target: Target,
) -> (UdpSender<W>, UdpReceiver<R>)
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    (
        UdpSender {
            writer,
            target,
            started: false,
            frame: Vec::new(),
        },
        UdpReceiver {
            input: Buffered::new(reader),
            ended: false,
        },
    )
}

/// Appends one frame's metadata and data for a datagram to `target`.
fn encode(
    out: &mut Vec<u8>,
    session: u16,
    status: u8,
    target: &Target,
    payload: &[u8],
) -> Result<(), Error> {
    let start = out.len();
    out.extend_from_slice(&[0; META_LEN]);
    let metadata = out.len();
    out.extend_from_slice(&session.to_be_bytes());
    out.extend_from_slice(&[status, OPTION_DATA, NETWORK_UDP]);
    target.encode(out)?;
    let len = (out.len() - metadata) as u16;
    out[start..start + META_LEN].copy_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

/// Refuses a datagram the other end's buffer could not take.
fn check_len(payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_DATAGRAM {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the datagram is too long for the exit",
        ));
    }
    Ok(())
}

/// A stream's bytes read so far and not yet used as frames.
struct Buffered<R> {
    reader: R,
    buffer: Vec<u8>,
    consumed: usize,
}

impl<R: AsyncRead + Unpin> Buffered<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            buffer: Vec::new(),
            consumed: 0,
        }
    }

    fn pending(&self) -> &[u8] {
        &self.buffer[self.consumed..]
    }

    fn consume(&mut self, len: usize) {
        self.consumed += len;
    }

    /// Reads more bytes; `false` when the stream ended. Safe to cancel: a read that does not
    /// finish leaves the buffer as it was.
    async fn fill(&mut self) -> io::Result<bool> {
        if self.consumed > READ_CHUNK || self.consumed == self.buffer.len() {
            self.buffer.drain(..self.consumed);
            self.consumed = 0;
        }
        self.buffer.reserve(READ_CHUNK);
        Ok(self.reader.read_buf(&mut self.buffer).await? > 0)
    }
}

/// One whole frame at the front of the bytes read so far; the ranges are into those bytes. The
/// client side reads neither the session nor the metadata.
#[cfg_attr(not(any(test, feature = "server")), allow(dead_code))]
struct Frame {
    len: usize,
    session: u16,
    status: u8,
    option: u8,
    /// What follows the session id, status and option: a network and an address, and whatever
    /// else the peer adds (Xray's global id).
    metadata: Range<usize>,
    data: Range<usize>,
}

/// Cuts the next frame from `available`; `None` when it is not all here yet.
fn split_frame(available: &[u8]) -> io::Result<Option<Frame>> {
    let Some(meta) = available.get(..META_LEN) else {
        return Ok(None);
    };
    let meta_len = usize::from(u16::from_be_bytes([meta[0], meta[1]]));
    if !(META_HEADER..=META_MAX).contains(&meta_len) {
        return Err(invalid("a mux frame's metadata has an impossible length"));
    }
    let mut len = META_LEN + meta_len;
    let Some(metadata) = available.get(META_LEN..len) else {
        return Ok(None);
    };
    let (status, option) = (metadata[2], metadata[3]);
    if !matches!(
        status,
        STATUS_NEW | STATUS_KEEP | STATUS_END | STATUS_KEEP_ALIVE
    ) {
        return Err(invalid("an unknown mux status"));
    }
    let mut data = 0..0;
    if option & OPTION_DATA != 0 {
        let Some(size) = available.get(len..len + META_LEN) else {
            return Ok(None);
        };
        let size = usize::from(u16::from_be_bytes([size[0], size[1]]));
        let start = len + META_LEN;
        if available.len() < start + size {
            return Ok(None);
        }
        len = start + size;
        data = start..len;
    }
    Ok(Some(Frame {
        len,
        session: u16::from_be_bytes([metadata[0], metadata[1]]),
        status,
        option,
        metadata: META_LEN + META_HEADER..META_LEN + meta_len,
        data,
    }))
}

impl<W: AsyncWrite + Unpin> UdpSender<W> {
    /// Sends one datagram.
    ///
    /// # Errors
    /// When the datagram is longer than [`MAX_DATAGRAM`] or the stream fails.
    pub async fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        check_len(payload)?;
        let status = if self.started {
            STATUS_KEEP
        } else {
            STATUS_NEW
        };
        self.frame.clear();
        encode(&mut self.frame, 0, status, &self.target, payload)?;
        self.started = true;
        self.writer.write_all(&self.frame).await?;
        self.writer.flush().await
    }

    /// Ends the association.
    ///
    /// # Errors
    /// When the stream fails.
    pub async fn shutdown(&mut self) -> io::Result<()> {
        self.writer.shutdown().await
    }
}

impl<R: AsyncRead + Unpin> UdpReceiver<R> {
    /// Receives the next datagram into `out`; `None` when the association ended.
    ///
    /// # Errors
    /// When `out` is shorter than the datagram, the peer reset the association, or the stream
    /// failed.
    pub async fn recv(&mut self, out: &mut [u8]) -> io::Result<Option<usize>> {
        loop {
            if self.ended {
                return Ok(None);
            }
            if let Some(frame) = self.next_frame()? {
                let data = self.input.pending()[frame.data.clone()].to_vec();
                self.input.consume(frame.len);
                if frame.status == STATUS_END {
                    self.ended = true;
                    return Ok(None);
                }
                if data.is_empty() {
                    continue;
                }
                let Some(slot) = out.get_mut(..data.len()) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "the buffer is shorter than the datagram",
                    ));
                };
                slot.copy_from_slice(&data);
                return Ok(Some(data.len()));
            }
            if !self.input.fill().await? {
                self.ended = true;
            }
        }
    }

    /// Reads the next whole frame, if it is here.
    fn next_frame(&self) -> io::Result<Option<Frame>> {
        let Some(frame) = split_frame(self.input.pending())? else {
            return Ok(None);
        };
        if frame.option & OPTION_ERROR != 0 {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "the server reset the UDP association",
            ));
        }
        Ok(Some(frame))
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// One datagram a client sent, and the destination it names.
#[cfg(any(test, feature = "server"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datagram {
    /// The mux session the client sent it on; a reply goes back on the same one.
    pub session: u16,
    /// The destination, as the client wrote it: an address or a domain.
    pub target: Target,
    /// The datagram's bytes.
    pub payload: Vec<u8>,
}

/// What one client frame came to.
#[cfg(any(test, feature = "server"))]
enum Step {
    Datagram(Datagram),
    Skip,
    End,
}

/// The server's receiving half of a UDP association: the client's frames, as datagrams.
#[cfg(any(test, feature = "server"))]
pub struct UdpServerReader<R> {
    input: Buffered<R>,
    /// The destination each session's New frame named, for Keep frames that name none.
    sessions: HashMap<u16, Target>,
    ended: bool,
}

#[cfg(any(test, feature = "server"))]
impl<R: AsyncRead + Unpin> UdpServerReader<R> {
    /// Reads the association from `reader`, a VLESS Mux stream after its request.
    pub fn new(reader: R) -> Self {
        Self {
            input: Buffered::new(reader),
            sessions: HashMap::new(),
            ended: false,
        }
    }

    /// Receives the next datagram; `None` when the client ended the association or the stream.
    /// Keep-alives, empty frames, frames for a session never opened and datagrams longer than
    /// [`MAX_DATAGRAM`] are skipped. Safe to cancel.
    ///
    /// # Errors
    /// When the client reset the association, named a TCP flow or sent bytes that are not frames,
    /// or the stream failed.
    pub async fn recv(&mut self) -> io::Result<Option<Datagram>> {
        loop {
            if self.ended {
                return Ok(None);
            }
            match self.step()? {
                Some(Step::Datagram(datagram)) => return Ok(Some(datagram)),
                Some(Step::Skip) => {}
                Some(Step::End) => self.ended = true,
                None => {
                    if !self.input.fill().await? {
                        self.ended = true;
                    }
                }
            }
        }
    }

    /// Takes the next whole frame, if it is here.
    fn step(&mut self) -> io::Result<Option<Step>> {
        let available = self.input.pending();
        let Some(frame) = split_frame(available)? else {
            return Ok(None);
        };
        if frame.option & OPTION_ERROR != 0 {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "the client reset the UDP association",
            ));
        }
        let step = match frame.status {
            STATUS_END => Step::End,
            STATUS_NEW | STATUS_KEEP => {
                let named = destination(frame.status, &available[frame.metadata.clone()])?;
                if let (STATUS_NEW, Some(target)) = (frame.status, &named) {
                    self.sessions.insert(frame.session, target.clone());
                }
                let target = named.or_else(|| self.sessions.get(&frame.session).cloned());
                datagram_step(frame.session, target, &available[frame.data.clone()])
            }
            _ => Step::Skip,
        };
        self.input.consume(frame.len);
        Ok(Some(step))
    }
}

/// The datagram a data frame carries, or what to skip it for.
#[cfg(any(test, feature = "server"))]
fn datagram_step(session: u16, target: Option<Target>, payload: &[u8]) -> Step {
    if payload.len() > MAX_DATAGRAM {
        tracing::debug!(len = payload.len(), "a datagram for the exit is too long");
        return Step::Skip;
    }
    match target {
        Some(target) if !payload.is_empty() => Step::Datagram(Datagram {
            session,
            target,
            payload: payload.to_vec(),
        }),
        _ => Step::Skip,
    }
}

/// The destination a New or Keep frame names in its metadata, if it names one. A New frame must;
/// a Keep frame without one belongs to its session's first destination.
#[cfg(any(test, feature = "server"))]
fn destination(status: u8, metadata: &[u8]) -> io::Result<Option<Target>> {
    match (metadata.first(), status) {
        (Some(&NETWORK_UDP), _) => match Target::decode(&metadata[1..]) {
            Ok(Some((target, _))) => Ok(Some(target)),
            Ok(None) => Err(invalid("a mux frame's address is cut short")),
            Err(_) => Err(invalid("a mux frame's address is not valid")),
        },
        (Some(&NETWORK_TCP), STATUS_NEW) => Err(invalid("a TCP flow in a UDP association")),
        (_, STATUS_NEW) => Err(invalid("a new mux session names no UDP destination")),
        _ => Ok(None),
    }
}

/// The server's sending half of a UDP association: replies, each with the address it came from.
#[cfg(any(test, feature = "server"))]
pub struct UdpServerWriter<W> {
    writer: W,
    frame: Vec<u8>,
}

#[cfg(any(test, feature = "server"))]
impl<W: AsyncWrite + Unpin> UdpServerWriter<W> {
    /// Writes the association to `writer`, a VLESS Mux stream after its request.
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            frame: Vec::new(),
        }
    }

    /// Sends one reply on `session`, from `source`: the address the client sent its datagram to
    /// when the answer came from there, the address it really came from otherwise.
    ///
    /// # Errors
    /// When the datagram is longer than [`MAX_DATAGRAM`] or the stream fails.
    pub async fn send(&mut self, session: u16, source: &Target, payload: &[u8]) -> io::Result<()> {
        check_len(payload)?;
        self.frame.clear();
        encode(&mut self.frame, session, STATUS_KEEP, source, payload)?;
        self.writer.write_all(&self.frame).await?;
        self.writer.flush().await
    }

    /// Ends the stream.
    ///
    /// # Errors
    /// When the stream fails.
    pub async fn shutdown(&mut self) -> io::Result<()> {
        self.writer.shutdown().await
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

    use tokio::io::AsyncWriteExt;

    use super::*;
    use crate::target::TargetHost;

    fn dns() -> Target {
        Target {
            host: TargetHost::Domain("one.one.one.one".into()),
            port: 53,
        }
    }

    fn quic() -> Target {
        Target::from(SocketAddr::from((Ipv4Addr::new(192, 0, 2, 7), 443)))
    }

    /// A frame a server might send, with an optional status and data.
    fn server_frame(status: u8, option: u8, data: Option<&[u8]>) -> Vec<u8> {
        let mut out = vec![0, 4, 0, 0, status, option];
        if let Some(data) = data {
            out.extend((data.len() as u16).to_be_bytes());
            out.extend(data);
        }
        out
    }

    /// A frame a client sends for `session`, as sing-box writes it.
    fn data_frame(session: u16, status: u8, target: Option<&Target>, payload: &[u8]) -> Vec<u8> {
        match target {
            Some(target) => {
                let mut out = Vec::new();
                encode(&mut out, session, status, target, payload).unwrap();
                out
            }
            None => {
                let mut out = vec![0, 4];
                out.extend(session.to_be_bytes());
                out.extend([status, OPTION_DATA]);
                out.extend((payload.len() as u16).to_be_bytes());
                out.extend(payload);
                out
            }
        }
    }

    /// A server reader over `wire`, which ends after the bytes.
    fn reader(wire: Vec<u8>) -> UdpServerReader<io::Cursor<Vec<u8>>> {
        UdpServerReader::new(io::Cursor::new(wire))
    }

    fn datagram(session: u16, target: Target, payload: &[u8]) -> Datagram {
        Datagram {
            session,
            target,
            payload: payload.to_vec(),
        }
    }

    #[tokio::test]
    async fn test_first_datagram_opens_the_association_and_later_ones_keep_it() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let (mut sender, _receiver) = association(tokio::io::empty(), near, dns());
        sender.send(b"query").await.unwrap();
        sender.send(b"again").await.unwrap();
        // Per frame: a length, 24 bytes of metadata, a length and the datagram.
        let mut wire = vec![0; 2 * (2 + 24 + 2 + 5)];
        far.read_exact(&mut wire).await.unwrap();
        // session 0, NEW, data, UDP, port 53, domain, then the datagram.
        assert_eq!(wire[..9], [0, 24, 0, 0, 1, 1, 2, 0, 53]);
        assert_eq!(wire[9..11], [2, 15]);
        assert_eq!(&wire[11..26], b"one.one.one.one");
        assert_eq!(wire[26..33], [0, 5, b'q', b'u', b'e', b'r', b'y']);
        assert_eq!(wire[33..38], [0, 24, 0, 0, 2]);
    }

    #[tokio::test]
    async fn test_receiver_skips_keepalives_and_ends_on_end() {
        let (mut near, far) = tokio::io::duplex(1 << 16);
        let mut wire = server_frame(STATUS_KEEP_ALIVE, 0, None);
        wire.extend(server_frame(STATUS_KEEP, OPTION_DATA, Some(b"answer")));
        wire.extend(server_frame(STATUS_KEEP, OPTION_DATA, Some(b"")));
        wire.extend(server_frame(STATUS_KEEP, OPTION_DATA, Some(b"second")));
        wire.extend(server_frame(STATUS_END, 0, None));
        near.write_all(&wire).await.unwrap();
        let (_sender, mut receiver) = association(far, tokio::io::sink(), dns());
        let mut buffer = [0; 1500];
        assert_eq!(receiver.recv(&mut buffer).await.unwrap(), Some(6));
        assert_eq!(&buffer[..6], b"answer");
        assert_eq!(receiver.recv(&mut buffer).await.unwrap(), Some(6));
        assert_eq!(&buffer[..6], b"second");
        assert_eq!(receiver.recv(&mut buffer).await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_receiver_reports_resets_and_refuses_short_buffers() {
        let (mut near, far) = tokio::io::duplex(1 << 16);
        let mut wire = server_frame(STATUS_NEW, OPTION_DATA, Some(b"abcdef"));
        wire.extend(server_frame(STATUS_KEEP, OPTION_ERROR, None));
        near.write_all(&wire).await.unwrap();
        let (_sender, mut receiver) = association(far, tokio::io::sink(), dns());
        let mut short = [0; 3];
        assert!(receiver.recv(&mut short).await.is_err());
        let mut buffer = [0; 1500];
        assert_eq!(
            receiver.recv(&mut buffer).await.unwrap_err().kind(),
            io::ErrorKind::ConnectionReset
        );
    }

    #[tokio::test]
    async fn test_sender_refuses_datagrams_the_server_would_not_take() {
        let (mut sender, _receiver) = association(tokio::io::empty(), tokio::io::sink(), dns());
        let long = vec![0; MAX_DATAGRAM + 1];
        assert_eq!(
            sender.send(&long).await.unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[tokio::test]
    async fn test_server_reads_what_the_client_sends() {
        let (near, far) = tokio::io::duplex(1 << 16);
        let (mut sender, _receiver) = association(tokio::io::empty(), near, dns());
        sender.send(b"query").await.unwrap();
        sender.send(b"again").await.unwrap();
        sender.shutdown().await.unwrap();
        let mut server = UdpServerReader::new(far);
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, dns(), b"query"))
        );
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, dns(), b"again"))
        );
        assert_eq!(server.recv().await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_reads_a_frame_split_across_reads() {
        let mut wire = data_frame(0, STATUS_NEW, Some(&dns()), b"first");
        wire.extend(data_frame(0, STATUS_KEEP, Some(&dns()), b"second"));
        // Every cut: inside a length, the metadata, the data length and the data.
        for cut in 1..wire.len() {
            let (near, far) = tokio::io::duplex(1 << 16);
            let (head, tail) = (wire[..cut].to_vec(), wire[cut..].to_vec());
            let writing = tokio::spawn(async move {
                let mut near = near;
                near.write_all(&head).await.unwrap();
                tokio::task::yield_now().await;
                near.write_all(&tail).await.unwrap();
            });
            let mut server = UdpServerReader::new(far);
            let first = server.recv().await.unwrap();
            assert_eq!(first, Some(datagram(0, dns(), b"first")), "cut at {cut}");
            let second = server.recv().await.unwrap();
            assert_eq!(second, Some(datagram(0, dns(), b"second")), "cut at {cut}");
            assert_eq!(server.recv().await.unwrap(), None);
            writing.await.unwrap();
        }
    }

    #[tokio::test]
    async fn test_server_reads_one_byte_at_a_time() {
        let mut wire = data_frame(0, STATUS_NEW, Some(&quic()), b"hello");
        wire.extend(data_frame(0, STATUS_KEEP, Some(&quic()), &[7; 300]));
        let (near, far) = tokio::io::duplex(64);
        let writing = tokio::spawn(async move {
            let mut near = near;
            for byte in wire {
                near.write_all(&[byte]).await.unwrap();
                tokio::task::yield_now().await;
            }
        });
        let mut server = UdpServerReader::new(far);
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, quic(), b"hello"))
        );
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, quic(), &[7; 300]))
        );
        assert_eq!(server.recv().await.unwrap(), None);
        writing.await.unwrap();
    }

    #[tokio::test]
    async fn test_server_ends_on_an_end_frame_and_ignores_what_follows() {
        let mut wire = data_frame(0, STATUS_NEW, Some(&dns()), b"one");
        wire.extend(server_frame(STATUS_END, 0, None));
        wire.extend(data_frame(0, STATUS_KEEP, Some(&dns()), b"after"));
        let mut server = reader(wire);
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, dns(), b"one"))
        );
        assert_eq!(server.recv().await.unwrap(), None);
        assert_eq!(server.recv().await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_ends_when_the_stream_ends_even_inside_a_frame() {
        let wire = data_frame(0, STATUS_NEW, Some(&dns()), b"cut short");
        let mut server = reader(wire[..wire.len() - 3].to_vec());
        assert_eq!(server.recv().await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_skips_keepalives_and_empty_frames() {
        let mut wire = server_frame(STATUS_KEEP_ALIVE, 0, None);
        wire.extend(data_frame(0, STATUS_NEW, Some(&dns()), b""));
        wire.extend(server_frame(STATUS_KEEP_ALIVE, OPTION_DATA, Some(b"x")));
        wire.extend(data_frame(0, STATUS_KEEP, Some(&dns()), b"real"));
        let mut server = reader(wire);
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, dns(), b"real"))
        );
        assert_eq!(server.recv().await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_drops_datagrams_over_the_limit_and_keeps_the_association() {
        let mut wire = data_frame(0, STATUS_NEW, Some(&dns()), &vec![1; MAX_DATAGRAM + 1]);
        let exact = vec![2; MAX_DATAGRAM];
        wire.extend(data_frame(0, STATUS_KEEP, Some(&dns()), &exact));
        let mut server = reader(wire);
        let kept = server.recv().await.unwrap().unwrap();
        assert_eq!(kept.payload.len(), MAX_DATAGRAM);
        assert_eq!(kept.payload[0], 2);
        assert_eq!(server.recv().await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_gives_a_keep_frame_without_an_address_its_sessions_first_one() {
        let mut wire = data_frame(3, STATUS_NEW, Some(&dns()), b"one");
        wire.extend(data_frame(3, STATUS_KEEP, None, b"two"));
        wire.extend(data_frame(3, STATUS_KEEP, Some(&quic()), b"three"));
        wire.extend(data_frame(3, STATUS_KEEP, None, b"four"));
        wire.extend(data_frame(9, STATUS_KEEP, None, b"unknown session"));
        let mut server = reader(wire);
        for (target, payload) in [
            (dns(), &b"one"[..]),
            (dns(), b"two"),
            (quic(), b"three"),
            (dns(), b"four"),
        ] {
            assert_eq!(
                server.recv().await.unwrap(),
                Some(datagram(3, target, payload))
            );
        }
        assert_eq!(server.recv().await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_skips_the_extra_metadata_xray_adds() {
        let mut frame = Vec::new();
        encode(&mut frame, 0, STATUS_NEW, &quic(), b"payload").unwrap();
        // A global id after the address: the metadata grows by 8, the data does not move.
        let meta_len = u16::from_be_bytes([frame[0], frame[1]]) as usize;
        let data_at = META_LEN + meta_len;
        let mut wire = frame[..data_at].to_vec();
        wire.extend([9; 8]);
        wire.extend(&frame[data_at..]);
        wire[..2].copy_from_slice(&((meta_len + 8) as u16).to_be_bytes());
        let mut server = reader(wire);
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, quic(), b"payload"))
        );
    }

    #[tokio::test]
    async fn test_server_reads_ipv6_and_domain_destinations() {
        let v6 = Target::from(SocketAddr::from((Ipv6Addr::LOCALHOST, 5353)));
        let mut wire = data_frame(0, STATUS_NEW, Some(&v6), b"six");
        wire.extend(data_frame(0, STATUS_KEEP, Some(&dns()), b"name"));
        let mut server = reader(wire);
        assert_eq!(server.recv().await.unwrap(), Some(datagram(0, v6, b"six")));
        assert_eq!(
            server.recv().await.unwrap(),
            Some(datagram(0, dns(), b"name"))
        );
    }

    #[tokio::test]
    async fn test_server_refuses_what_is_not_a_udp_association() {
        let mut tcp = data_frame(0, STATUS_NEW, Some(&dns()), b"x");
        tcp[6] = NETWORK_TCP;
        let no_address = vec![0, 4, 0, 0, STATUS_NEW, OPTION_DATA, 0, 1, b'x'];
        let mut cut_address = vec![0, 9, 0, 0, STATUS_NEW, OPTION_DATA, NETWORK_UDP];
        cut_address.extend([0, 53, 2, 15, 0, 1, b'x']);
        let mut bad_address = vec![0, 8, 0, 0, STATUS_NEW, OPTION_DATA, NETWORK_UDP];
        bad_address.extend([0, 53, 9, 0, 1, b'x']);
        let mut bad_status = data_frame(0, STATUS_NEW, Some(&dns()), b"x");
        bad_status[4] = 9;
        let bad_length = vec![0, 2, 0, 0];
        let reset = vec![0, 4, 0, 0, STATUS_KEEP, OPTION_ERROR];
        for (wire, kind) in [
            (tcp, io::ErrorKind::InvalidData),
            (no_address, io::ErrorKind::InvalidData),
            (cut_address, io::ErrorKind::InvalidData),
            (bad_address, io::ErrorKind::InvalidData),
            (bad_status, io::ErrorKind::InvalidData),
            (bad_length, io::ErrorKind::InvalidData),
            (reset, io::ErrorKind::ConnectionReset),
        ] {
            let error = reader(wire).recv().await.unwrap_err();
            assert_eq!(error.kind(), kind, "{error}");
        }
    }

    #[tokio::test]
    async fn test_server_reply_reaches_the_client_with_its_session_and_source() {
        let (near, far) = tokio::io::duplex(1 << 16);
        let mut writer = UdpServerWriter::new(near);
        let (_sender, mut receiver) = association(far, tokio::io::sink(), dns());
        let v6 = Target::from(SocketAddr::from((Ipv6Addr::LOCALHOST, 53)));
        for (session, source) in [(0, dns()), (7, quic()), (0, v6)] {
            writer.send(session, &source, b"answer").await.unwrap();
        }
        writer.shutdown().await.unwrap();
        let mut buffer = [0; 64];
        for _ in 0..3 {
            assert_eq!(receiver.recv(&mut buffer).await.unwrap(), Some(6));
            assert_eq!(&buffer[..6], b"answer");
        }
        assert_eq!(receiver.recv(&mut buffer).await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_server_reply_is_a_keep_frame_that_names_its_source() {
        let (near, mut far) = tokio::io::duplex(1 << 16);
        let mut writer = UdpServerWriter::new(near);
        writer.send(5, &quic(), b"abc").await.unwrap();
        // A length, 4 bytes of header, the network, port 443, an IPv4 address; a length and data.
        let mut wire = vec![0; 2 + 4 + 1 + 2 + 5 + 2 + 3];
        far.read_exact(&mut wire).await.unwrap();
        let mut expected = vec![0, 12, 0, 5, STATUS_KEEP, OPTION_DATA];
        expected.extend([NETWORK_UDP, 1, 0xbb, 1, 192, 0, 2, 7]);
        expected.extend([0, 3]);
        expected.extend(b"abc");
        assert_eq!(wire, expected);
    }

    #[tokio::test]
    async fn test_server_reply_longer_than_the_limit_is_refused() {
        let mut writer = UdpServerWriter::new(tokio::io::sink());
        let long = vec![0; MAX_DATAGRAM + 1];
        assert_eq!(
            writer.send(0, &dns(), &long).await.unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(writer.send(0, &dns(), &long[1..]).await.is_ok());
    }
}
