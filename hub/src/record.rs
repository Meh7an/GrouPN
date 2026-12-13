//! Reads the first TLS handshake message off a socket, keeping every raw byte read so a relay can
//! pass them on unchanged, and the target's first flight for its record lengths.

use std::io;

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const HEADER_LEN: usize = 5;
const HANDSHAKE: u8 = 22;
const APPLICATION_DATA: u8 = 23;
const HANDSHAKE_HEADER_LEN: usize = 4;
/// Longer than an EncryptedExtensions record with ALPN and the few other extensions a server
/// sends there, and shorter than any record that also holds a Finished, a CertificateVerify and
/// a certificate, compressed or not.
const COMBINED_MIN: usize = 128;
const MAX_FRAGMENT: usize = 16_384;
const MAX_READ: usize = 65_536;

enum Parsed {
    Complete(Vec<u8>),
    Incomplete,
    NotHandshake,
}

/// How a client's first bytes turned out.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Hello {
    /// A whole ClientHello handshake message, without record headers.
    Message(Vec<u8>),
    /// Bytes that are not TLS handshake records, or a client that ended first.
    NotTls,
    /// The target sent something (or closed) before the hello was whole.
    TargetSpoke,
}

/// Reads until `raw` holds the client's first handshake message, writing each read to `target`
/// as it arrives, as Xray's server does: the target's own timers see a slow or cut hello exactly
/// as they would see it directly. `raw` keeps every byte read either way.
///
/// # Errors
/// When the client's socket fails or a write to the target fails.
pub(crate) async fn read_hello_forwarding<R: AsyncRead + Unpin>(
    client: &mut R,
    target: &mut TcpStream,
    raw: &mut Vec<u8>,
) -> io::Result<Hello> {
    loop {
        match first_message(raw) {
            Parsed::Complete(message) => return Ok(Hello::Message(message)),
            Parsed::NotHandshake => return Ok(Hello::NotTls),
            Parsed::Incomplete if raw.len() >= MAX_READ => return Ok(Hello::NotTls),
            Parsed::Incomplete => {}
        }
        let before = raw.len();
        raw.reserve(MAX_FRAGMENT);
        tokio::select! {
            read = client.read_buf(raw) => {
                if read? == 0 {
                    return Ok(Hello::NotTls);
                }
            }
            ready = target.readable() => {
                ready?;
                return Ok(Hello::TargetSpoke);
            }
        }
        target.write_all(&raw[before..]).await?;
    }
}

/// Reads until `raw` holds a whole first handshake message and returns that message without
/// record headers. `None` when the bytes are not TLS handshake records or the stream ends first;
/// `raw` keeps what was read either way.
///
/// # Errors
/// When the socket fails.
pub(crate) async fn read_handshake_message<R: AsyncRead + Unpin>(
    reader: &mut R,
    raw: &mut Vec<u8>,
) -> io::Result<Option<Vec<u8>>> {
    loop {
        match first_message(raw) {
            Parsed::Complete(message) => return Ok(Some(message)),
            Parsed::NotHandshake => return Ok(None),
            Parsed::Incomplete if raw.len() >= MAX_READ => return Ok(None),
            Parsed::Incomplete => {}
        }
        raw.reserve(MAX_FRAGMENT);
        if reader.read_buf(raw).await? == 0 {
            return Ok(None);
        }
    }
}

/// Reads on until `raw` shows the target's encrypted first flight, and returns its records'
/// wire lengths: one record when the first is too long to be EncryptedExtensions alone,
/// otherwise the first four (EncryptedExtensions, Certificate, CertificateVerify, Finished).
/// `None` when the stream ends first.
///
/// # Errors
/// When the socket fails.
pub(crate) async fn read_flight<R: AsyncRead + Unpin>(
    reader: &mut R,
    raw: &mut Vec<u8>,
) -> io::Result<Option<Vec<usize>>> {
    loop {
        let encrypted: Vec<usize> = complete_records(raw)
            .into_iter()
            .filter(|(kind, _)| *kind == APPLICATION_DATA)
            .map(|(_, len)| len)
            .collect();
        match encrypted.as_slice() {
            [first, ..] if *first > COMBINED_MIN => return Ok(Some(vec![*first])),
            [first, second, third, fourth, ..] => {
                return Ok(Some(vec![*first, *second, *third, *fourth]));
            }
            _ => {}
        }
        if raw.len() >= MAX_READ {
            return Ok(None);
        }
        raw.reserve(MAX_FRAGMENT);
        if reader.read_buf(raw).await? == 0 {
            return Ok(None);
        }
    }
}

/// Every whole record at the front of `raw`, as content type and wire length.
fn complete_records(raw: &[u8]) -> Vec<(u8, usize)> {
    let mut records = Vec::new();
    let mut rest = raw;
    while let Some(header) = rest.get(..HEADER_LEN) {
        let len = HEADER_LEN + usize::from(u16::from_be_bytes([header[3], header[4]]));
        if rest.len() < len {
            break;
        }
        records.push((header[0], len));
        rest = &rest[len..];
    }
    records
}

fn first_message(raw: &[u8]) -> Parsed {
    let mut message = Vec::new();
    let mut rest = raw;
    loop {
        if let Some(len) = message_len(&message)
            && message.len() >= len
        {
            message.truncate(len);
            return Parsed::Complete(message);
        }
        let Some(header) = rest.get(..HEADER_LEN) else {
            return Parsed::Incomplete;
        };
        let len = usize::from(u16::from_be_bytes([header[3], header[4]]));
        if header[0] != HANDSHAKE || header[1] != 3 || len == 0 || len > MAX_FRAGMENT {
            return Parsed::NotHandshake;
        }
        let Some(fragment) = rest.get(HEADER_LEN..HEADER_LEN + len) else {
            return Parsed::Incomplete;
        };
        message.extend_from_slice(fragment);
        rest = &rest[HEADER_LEN + len..];
    }
}

fn message_len(message: &[u8]) -> Option<usize> {
    let header = message.get(..HANDSHAKE_HEADER_LEN)?;
    let body = usize::from(header[1]) << 16 | usize::from(header[2]) << 8 | usize::from(header[3]);
    Some(HANDSHAKE_HEADER_LEN + body)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::net::TcpListener;

    use super::*;

    fn record(fragment: &[u8]) -> Vec<u8> {
        let mut out = vec![HANDSHAKE, 3, 1];
        out.extend((fragment.len() as u16).to_be_bytes());
        out.extend(fragment);
        out
    }

    #[tokio::test]
    async fn test_read_handshake_message_joins_records_and_keeps_raw_bytes() {
        let message = [1, 0, 0, 3, 7, 8, 9];
        let wire = [record(&message[..2]), record(&message[2..]), vec![23, 3, 3]].concat();
        let mut raw = Vec::new();
        let read = read_handshake_message(&mut &wire[..], &mut raw)
            .await
            .unwrap();
        assert_eq!(read.as_deref(), Some(&message[..]));
        assert_eq!(raw, wire);
    }

    fn encrypted(len: usize) -> Vec<u8> {
        let mut out = vec![APPLICATION_DATA, 3, 3];
        out.extend(((len - HEADER_LEN) as u16).to_be_bytes());
        out.resize(len, 0xaa);
        out
    }

    #[tokio::test]
    async fn test_read_flight_finds_one_combined_or_four_separate_records() {
        let hello = record(&[2, 0, 0, 0]);
        let ccs = vec![20, 3, 3, 0, 1, 1];
        let combined = [hello.clone(), ccs.clone(), encrypted(4_000)].concat();
        let read = read_flight(&mut &combined[..], &mut Vec::new())
            .await
            .unwrap();
        assert_eq!(read, Some(vec![4_000]));
        let four = [28, 3_000, 286, 58].map(encrypted).concat();
        let separate = [hello, ccs, four].concat();
        let read = read_flight(&mut &separate[..], &mut Vec::new())
            .await
            .unwrap();
        assert_eq!(read, Some(vec![28, 3_000, 286, 58]));
        let cut = &separate[..separate.len() - 1];
        assert_eq!(
            read_flight(&mut &cut[..], &mut Vec::new()).await.unwrap(),
            None
        );
    }

    async fn target_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (far, _) = listener.accept().await.unwrap();
        (near, far)
    }

    #[tokio::test]
    async fn test_hello_reaches_the_target_piece_by_piece_before_it_is_whole() {
        let (mut target, mut far) = target_pair().await;
        let (mut client, mut writer) = tokio::io::duplex(1024);
        let message = [1, 0, 0, 3, 7, 8, 9];
        let wire = record(&message);
        let reading = tokio::spawn(async move {
            let mut raw = Vec::new();
            let hello = read_hello_forwarding(&mut client, &mut target, &mut raw).await;
            (hello.unwrap(), raw)
        });
        writer.write_all(&wire[..4]).await.unwrap();
        let mut first = [0; 4];
        tokio::time::timeout(Duration::from_secs(2), far.read_exact(&mut first))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first, wire[..4]);
        writer.write_all(&wire[4..]).await.unwrap();
        let (hello, raw) = reading.await.unwrap();
        assert_eq!(hello, Hello::Message(message.to_vec()));
        assert_eq!(raw, wire);
        let mut rest = vec![0; wire.len() - 4];
        far.read_exact(&mut rest).await.unwrap();
        assert_eq!(rest, wire[4..]);
    }

    #[tokio::test]
    async fn test_hello_stops_when_the_target_speaks_or_the_bytes_are_not_tls() {
        let (mut target, mut far) = target_pair().await;
        let (mut client, _writer) = tokio::io::duplex(1024);
        far.write_all(b"220 hello\r\n").await.unwrap();
        let mut raw = Vec::new();
        let hello = read_hello_forwarding(&mut client, &mut target, &mut raw)
            .await
            .unwrap();
        assert_eq!(hello, Hello::TargetSpoke);

        let (mut target, _far) = target_pair().await;
        let wire = b"GET / HTTP/1.1\r\n\r\n";
        let mut raw = Vec::new();
        let hello = read_hello_forwarding(&mut &wire[..], &mut target, &mut raw)
            .await
            .unwrap();
        assert_eq!(hello, Hello::NotTls);
        assert_eq!(raw, wire);
    }
}
