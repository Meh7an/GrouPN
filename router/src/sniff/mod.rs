//! The domain a flow is for, read from its first bytes: TLS SNI, HTTP Host, QUIC Initial SNI.

mod http;
mod quic;
mod tls;

pub use quic::QuicSniffer;

/// The most a TCP flow buffers while its first bytes are sniffed.
pub const STREAM_LIMIT: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sniff {
    Found(String),
    /// The bytes so far are a prefix of something sniffable.
    More,
    /// Not sniffable, or sniffable without a name.
    None,
}

/// Sniffs the first bytes a TCP client sent.
pub fn stream(data: &[u8]) -> Sniff {
    match tls::record_sni(data) {
        Sniff::None => http::host(data),
        found_or_more => found_or_more,
    }
}

/// A name as it is matched: lowercase, no trailing dot, and only if it looks like a host name
/// rather than an address.
fn host_name(raw: &[u8]) -> Sniff {
    let Ok(name) = std::str::from_utf8(raw) else {
        return Sniff::None;
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let valid = !name.is_empty()
        && name.parse::<std::net::IpAddr>().is_err()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'));
    if valid {
        Sniff::Found(name)
    } else {
        Sniff::None
    }
}

/// A big-endian reader that reports running out as `None`.
#[derive(Debug)]
struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        if self.data.len() < len {
            return None;
        }
        let (head, rest) = self.data.split_at(len);
        self.data = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u24(&mut self) -> Option<usize> {
        self.take(3).map(|bytes| {
            usize::from(bytes[0]) << 16 | usize::from(bytes[1]) << 8 | usize::from(bytes[2])
        })
    }

    /// A QUIC variable-length integer (RFC 9000, 16).
    fn varint(&mut self) -> Option<u64> {
        let first = self.u8()?;
        let len = 1usize << (first >> 6);
        let mut value = u64::from(first & 0x3f);
        for &byte in self.take(len - 1)? {
            value = value << 8 | u64::from(byte);
        }
        Some(value)
    }

    fn rest(&self) -> &'a [u8] {
        self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stream_plain_bytes_give_none() {
        assert_eq!(stream(b"SSH-2.0-OpenSSH_9.9\r\n"), Sniff::None);
        assert_eq!(stream(&[]), Sniff::More);
    }

    #[test]
    fn test_host_name_refuses_addresses_and_junk() {
        assert_eq!(
            host_name(b"Example.COM."),
            Sniff::Found("example.com".to_owned())
        );
        assert_eq!(host_name(b"203.0.113.7"), Sniff::None);
        assert_eq!(host_name(b"a b"), Sniff::None);
    }

    #[test]
    fn test_reader_varint_reads_all_lengths() {
        let mut reader = Reader::new(&[0x25, 0x7b, 0xbd, 0x9d, 0x7f, 0x3e, 0x7d]);

        assert_eq!(reader.varint(), Some(37));
        assert_eq!(reader.varint(), Some(15_293));
        assert_eq!(reader.varint(), Some(494_878_333));
        assert_eq!(reader.varint(), None);
    }
}
