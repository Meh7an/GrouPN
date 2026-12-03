//! UDP through the exit: one XUDP association on one VLESS Mux stream, as sing-box's clients send
//! it when a profile sets no packet encoding. Framing follows cfal/shoes v0.3.8 (MIT, see
//! THIRD-PARTY.md), which ran against sing-box 1.14.4 in M0.7.

use std::io;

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
const NETWORK_UDP: u8 = 2;
const META_LEN: usize = 2;
const META_HEADER: usize = 4;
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
    reader: R,
    buffer: Vec<u8>,
    consumed: usize,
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
            reader,
            buffer: Vec::new(),
            consumed: 0,
            ended: false,
        },
    )
}

/// Appends one frame's metadata and data for a datagram to `target`.
fn encode(out: &mut Vec<u8>, status: u8, target: &Target, payload: &[u8]) -> Result<(), Error> {
    let start = out.len();
    out.extend_from_slice(&[0; META_LEN]);
    let metadata = out.len();
    out.extend_from_slice(&[0, 0, status, OPTION_DATA, NETWORK_UDP]);
    target.encode(out)?;
    let len = (out.len() - metadata) as u16;
    out[start..start + META_LEN].copy_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

impl<W: AsyncWrite + Unpin> UdpSender<W> {
    /// Sends one datagram.
    ///
    /// # Errors
    /// When the datagram is longer than [`MAX_DATAGRAM`] or the stream fails.
    pub async fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        if payload.len() > MAX_DATAGRAM {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the datagram is too long for the exit",
            ));
        }
        let status = if self.started {
            STATUS_KEEP
        } else {
            STATUS_NEW
        };
        self.frame.clear();
        encode(&mut self.frame, status, &self.target, payload)?;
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

/// One frame of the server's: its metadata and data.
struct Frame {
    len: usize,
    data: std::ops::Range<usize>,
    end: bool,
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
                let data = self.buffer[frame.data.clone()].to_vec();
                self.consumed += frame.len;
                if frame.end {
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
            self.fill().await?;
        }
    }

    async fn fill(&mut self) -> io::Result<()> {
        if self.consumed > READ_CHUNK {
            self.buffer.drain(..self.consumed);
            self.consumed = 0;
        }
        let len = self.buffer.len();
        self.buffer.resize(len + READ_CHUNK, 0);
        let read = self.reader.read(&mut self.buffer[len..]).await;
        self.buffer
            .truncate(len + read.as_ref().copied().unwrap_or(0));
        if read? == 0 {
            self.ended = true;
        }
        Ok(())
    }

    /// Reads the next whole frame, if it is here.
    fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        let available = &self.buffer[self.consumed..];
        let Some(meta) = available.get(..META_LEN) else {
            return Ok(None);
        };
        let meta_len = usize::from(u16::from_be_bytes([meta[0], meta[1]]));
        if meta_len < META_HEADER {
            return Err(invalid("a mux frame's metadata is too short"));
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
        if option & OPTION_ERROR != 0 {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "the server reset the UDP association",
            ));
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
            data: self.consumed + data.start..self.consumed + data.end,
            end: status == STATUS_END,
        }))
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;
    use crate::target::TargetHost;

    fn dns() -> Target {
        Target {
            host: TargetHost::Domain("one.one.one.one".into()),
            port: 53,
        }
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
}
