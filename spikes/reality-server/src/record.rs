//! Reads the first TLS handshake message off a socket, keeping every raw byte read so a relay
//! can pass them on unchanged.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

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

/// Reads until `raw` holds a whole first handshake message and returns that message without
/// record headers. `None` when the bytes are not TLS handshake records or the stream ends first;
/// `raw` keeps what was read either way.
pub async fn read_handshake_message<R: AsyncRead + Unpin>(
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
pub async fn read_flight<R: AsyncRead + Unpin>(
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

    #[tokio::test]
    async fn test_read_handshake_message_refuses_plain_http() {
        let wire = b"GET / HTTP/1.1\r\n\r\n";
        let mut raw = Vec::new();
        let read = read_handshake_message(&mut &wire[..], &mut raw)
            .await
            .unwrap();
        assert_eq!(read, None);
        assert_eq!(raw, wire);
    }
}
