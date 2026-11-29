use std::{error::Error, fmt};

const CONTENT_TYPE_HANDSHAKE: u8 = 22;
const HANDSHAKE_CLIENT_HELLO: u8 = 1;
const RANDOM_LEN: usize = 32;

pub const EXT_SERVER_NAME: u16 = 0x0000;
pub const EXT_SUPPORTED_GROUPS: u16 = 0x000a;
pub const EXT_SIGNATURE_ALGORITHMS: u16 = 0x000d;
pub const EXT_ALPN: u16 = 0x0010;
pub const EXT_SUPPORTED_VERSIONS: u16 = 0x002b;
pub const EXT_KEY_SHARE: u16 = 0x0033;

/// Why a saved record is not a ClientHello this tool can read.
#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Truncated,
    NotHandshake(u8),
    NotClientHello(u8),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "the record ends early"),
            Self::NotHandshake(kind) => write!(f, "content type {kind} is not a handshake"),
            Self::NotClientHello(kind) => write!(f, "handshake type {kind} is not a ClientHello"),
        }
    }
}

impl Error for ParseError {}

/// One extension, in the order the client sent it.
#[derive(Debug)]
pub struct Extension {
    pub kind: u16,
    pub data: Vec<u8>,
}

/// The fields of a TLS ClientHello that a fingerprint compares.
#[derive(Debug)]
pub struct ClientHello {
    pub legacy_version: u16,
    pub session_id_len: usize,
    pub cipher_suites: Vec<u16>,
    pub extensions: Vec<Extension>,
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], ParseError> {
        if self.bytes.len() < len {
            return Err(ParseError::Truncated);
        }
        let (head, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, ParseError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ParseError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u24(&mut self) -> Result<usize, ParseError> {
        let bytes = self.take(3)?;
        Ok(usize::from(bytes[0]) << 16 | usize::from(bytes[1]) << 8 | usize::from(bytes[2]))
    }

    fn vec8(&mut self) -> Result<&'a [u8], ParseError> {
        let len = self.u8()?;
        self.take(usize::from(len))
    }

    fn vec16(&mut self) -> Result<&'a [u8], ParseError> {
        let len = self.u16()?;
        self.take(usize::from(len))
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

fn u16_list(bytes: &[u8]) -> Vec<u16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect()
}

/// Reads the first TLS record a client sent: the record header, then one ClientHello.
///
/// # Errors
///
/// Returns a [`ParseError`] when the bytes are not a whole handshake record holding a
/// ClientHello.
pub fn parse_record(record: &[u8]) -> Result<ClientHello, ParseError> {
    let mut outer = Reader { bytes: record };
    let content_type = outer.u8()?;
    if content_type != CONTENT_TYPE_HANDSHAKE {
        return Err(ParseError::NotHandshake(content_type));
    }
    outer.u16()?;
    let mut handshake = Reader {
        bytes: outer.vec16()?,
    };
    let handshake_type = handshake.u8()?;
    if handshake_type != HANDSHAKE_CLIENT_HELLO {
        return Err(ParseError::NotClientHello(handshake_type));
    }
    let body_len = handshake.u24()?;
    let mut body = Reader {
        bytes: handshake.take(body_len)?,
    };
    let legacy_version = body.u16()?;
    body.take(RANDOM_LEN)?;
    let session_id_len = body.vec8()?.len();
    let cipher_suites = u16_list(body.vec16()?);
    body.vec8()?;
    let mut extensions = Vec::new();
    if !body.is_empty() {
        let mut list = Reader {
            bytes: body.vec16()?,
        };
        while !list.is_empty() {
            let kind = list.u16()?;
            let data = list.vec16()?.to_vec();
            extensions.push(Extension { kind, data });
        }
    }
    Ok(ClientHello {
        legacy_version,
        session_id_len,
        cipher_suites,
        extensions,
    })
}

impl ClientHello {
    fn extension(&self, kind: u16) -> Option<&[u8]> {
        self.extensions
            .iter()
            .find(|ext| ext.kind == kind)
            .map(|ext| ext.data.as_slice())
    }

    /// The first host name in the server_name extension.
    pub fn server_name(&self) -> Option<String> {
        let mut list = Reader {
            bytes: self.extension(EXT_SERVER_NAME)?,
        };
        let mut names = Reader {
            bytes: list.vec16().ok()?,
        };
        names.u8().ok()?;
        Some(String::from_utf8_lossy(names.vec16().ok()?).into_owned())
    }

    /// The ALPN protocol names, in the client's order.
    pub fn alpn(&self) -> Vec<String> {
        let Some(data) = self.extension(EXT_ALPN) else {
            return Vec::new();
        };
        let mut outer = Reader { bytes: data };
        let Ok(list) = outer.vec16() else {
            return Vec::new();
        };
        let mut names = Reader { bytes: list };
        let mut result = Vec::new();
        while let Ok(name) = names.vec8() {
            result.push(String::from_utf8_lossy(name).into_owned());
        }
        result
    }

    /// The versions in supported_versions, in the client's order.
    pub fn supported_versions(&self) -> Vec<u16> {
        self.extension(EXT_SUPPORTED_VERSIONS)
            .and_then(|data| Reader { bytes: data }.vec8().ok())
            .map(u16_list)
            .unwrap_or_default()
    }

    /// The named groups in supported_groups, in the client's order.
    pub fn supported_groups(&self) -> Vec<u16> {
        self.u16_vec_extension(EXT_SUPPORTED_GROUPS)
    }

    /// The signature algorithms, in the client's order.
    pub fn signature_algorithms(&self) -> Vec<u16> {
        self.u16_vec_extension(EXT_SIGNATURE_ALGORITHMS)
    }

    /// The group of each key share, with the length of its public key.
    pub fn key_shares(&self) -> Vec<(u16, usize)> {
        let Some(data) = self.extension(EXT_KEY_SHARE) else {
            return Vec::new();
        };
        let mut outer = Reader { bytes: data };
        let Ok(list) = outer.vec16() else {
            return Vec::new();
        };
        let mut entries = Reader { bytes: list };
        let mut result = Vec::new();
        while let (Ok(group), Ok(key)) = (entries.u16(), entries.vec16()) {
            result.push((group, key.len()));
        }
        result
    }

    fn u16_vec_extension(&self, kind: u16) -> Vec<u16> {
        self.extension(kind)
            .and_then(|data| Reader { bytes: data }.vec16().ok())
            .map(u16_list)
            .unwrap_or_default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn with_len16(body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u16).to_be_bytes().to_vec();
        out.extend_from_slice(body);
        out
    }

    fn extension(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend(with_len16(data));
        out
    }

    /// A ClientHello shaped like a browser's: GREASE values, SNI, ALPN, TLS 1.3, one key share.
    pub(crate) fn sample_record() -> Vec<u8> {
        let mut sni = vec![0];
        sni.extend(with_len16(b"www.microsoft.com"));
        let alpn = with_len16(&[
            2, b'h', b'2', 8, b'h', b't', b't', b'p', b'/', b'1', b'.', b'1',
        ]);
        let mut key_share = 0x001d_u16.to_be_bytes().to_vec();
        key_share.extend(with_len16(&[7; 32]));
        let extensions = [
            extension(0x1a1a, &[]),
            extension(EXT_SERVER_NAME, &with_len16(&sni)),
            extension(EXT_ALPN, &alpn),
            extension(
                EXT_SUPPORTED_GROUPS,
                &with_len16(&[0x2a, 0x2a, 0x00, 0x1d, 0x00, 0x17]),
            ),
            extension(
                EXT_SIGNATURE_ALGORITHMS,
                &with_len16(&[0x04, 0x03, 0x08, 0x04]),
            ),
            extension(EXT_SUPPORTED_VERSIONS, &[4, 0x3a, 0x3a, 0x03, 0x04]),
            extension(EXT_KEY_SHARE, &with_len16(&key_share)),
        ]
        .concat();
        let mut body = vec![0x03, 0x03];
        body.extend([0; RANDOM_LEN]);
        body.push(32);
        body.extend([1; 32]);
        body.extend(with_len16(&[
            0x0a, 0x0a, 0x13, 0x01, 0x13, 0x02, 0xc0, 0x2b,
        ]));
        body.extend([1, 0]);
        body.extend(with_len16(&extensions));
        let mut handshake = vec![HANDSHAKE_CLIENT_HELLO];
        handshake.extend(&(body.len() as u32).to_be_bytes()[1..]);
        handshake.extend(body);
        let mut record = vec![CONTENT_TYPE_HANDSHAKE, 0x03, 0x01];
        record.extend(with_len16(&handshake));
        record
    }

    #[test]
    fn test_parse_record_browser_shape_reads_every_field() {
        let hello = parse_record(&sample_record()).unwrap();

        assert_eq!(hello.legacy_version, 0x0303);
        assert_eq!(hello.session_id_len, 32);
        assert_eq!(hello.cipher_suites, [0x0a0a, 0x1301, 0x1302, 0xc02b]);
        assert_eq!(hello.extensions.len(), 7);
        assert_eq!(hello.server_name().as_deref(), Some("www.microsoft.com"));
        assert_eq!(hello.alpn(), ["h2", "http/1.1"]);
        assert_eq!(hello.supported_versions(), [0x3a3a, 0x0304]);
        assert_eq!(hello.supported_groups(), [0x2a2a, 0x001d, 0x0017]);
        assert_eq!(hello.signature_algorithms(), [0x0403, 0x0804]);
        assert_eq!(hello.key_shares(), [(0x001d, 32)]);
    }

    #[test]
    fn test_parse_record_cut_short_is_truncated() {
        let record = sample_record();

        assert_eq!(
            parse_record(&record[..40]).unwrap_err(),
            ParseError::Truncated
        );
    }

    #[test]
    fn test_parse_record_application_data_is_refused() {
        let mut record = sample_record();
        record[0] = 23;

        assert_eq!(
            parse_record(&record).unwrap_err(),
            ParseError::NotHandshake(23)
        );
    }
}
