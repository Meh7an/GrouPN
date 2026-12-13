//! The few ClientHello fields REALITY's server reads before rustls sees the hello.

pub(crate) const RANDOM_LEN: usize = 32;
pub(crate) const SESSION_ID_LEN: usize = 32;
const X25519_LEN: usize = 32;

const HANDSHAKE_HEADER_LEN: usize = 4;
const LEGACY_VERSION_LEN: usize = 2;
/// Where the 32-byte session id starts in an encoded ClientHello handshake message.
pub(crate) const SESSION_ID_OFFSET: usize =
    HANDSHAKE_HEADER_LEN + LEGACY_VERSION_LEN + RANDOM_LEN + 1;

const CLIENT_HELLO: u8 = 1;
const SERVER_NAME: u16 = 0x0000;
const SUPPORTED_VERSIONS: u16 = 0x002b;
const KEY_SHARE: u16 = 0x0033;
const HOST_NAME: u8 = 0;
const GROUP_X25519: u16 = 0x001d;
const TLS13: u16 = 0x0304;

/// What the server needs from one ClientHello to authenticate it.
#[derive(Debug)]
pub(crate) struct ClientHello<'a> {
    pub(crate) random: &'a [u8; RANDOM_LEN],
    pub(crate) session_id: &'a [u8; SESSION_ID_LEN],
    pub(crate) server_name: Option<&'a [u8]>,
    /// The first standalone X25519 key share, which REALITY's auth key is agreed with.
    pub(crate) x25519_share: Option<&'a [u8; X25519_LEN]>,
    pub(crate) offers_tls13: bool,
}

/// Reads an encoded ClientHello handshake message (with its 4-byte header). `None` when it is
/// not one, or has no 32-byte session id.
pub(crate) fn parse(message: &[u8]) -> Option<ClientHello<'_>> {
    let mut reader = Reader(message);
    if reader.u8()? != CLIENT_HELLO || reader.u24()? != reader.0.len() {
        return None;
    }
    reader.take(LEGACY_VERSION_LEN)?;
    let random = reader.take(RANDOM_LEN)?.try_into().ok()?;
    let session_id = reader.vec8()?.try_into().ok()?;
    reader.vec16()?;
    reader.vec8()?;
    let mut extensions = Reader(reader.vec16()?);
    if !reader.0.is_empty() {
        return None;
    }
    let mut hello = ClientHello {
        random,
        session_id,
        server_name: None,
        x25519_share: None,
        offers_tls13: false,
    };
    while !extensions.0.is_empty() {
        let kind = extensions.u16()?;
        let body = extensions.vec16()?;
        match kind {
            SERVER_NAME => hello.server_name = server_name(body),
            SUPPORTED_VERSIONS => hello.offers_tls13 = offers_tls13(body)?,
            KEY_SHARE => hello.x25519_share = x25519_share(body)?,
            _ => {}
        }
    }
    Some(hello)
}

fn server_name(body: &[u8]) -> Option<&[u8]> {
    let mut names = Reader(Reader(body).vec16()?);
    while !names.0.is_empty() {
        let kind = names.u8()?;
        let name = names.vec16()?;
        if kind == HOST_NAME {
            return Some(name);
        }
    }
    None
}

fn offers_tls13(body: &[u8]) -> Option<bool> {
    let mut versions = Reader(Reader(body).vec8()?);
    while !versions.0.is_empty() {
        if versions.u16()? == TLS13 {
            return Some(true);
        }
    }
    Some(false)
}

fn x25519_share(body: &[u8]) -> Option<Option<&[u8; X25519_LEN]>> {
    let mut shares = Reader(Reader(body).vec16()?);
    while !shares.0.is_empty() {
        let group = shares.u16()?;
        let share = shares.vec16()?;
        if group == GROUP_X25519 {
            return Some(share.try_into().ok());
        }
    }
    Some(None)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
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

    fn vec8(&mut self) -> Option<&'a [u8]> {
        let len = self.u8()?;
        self.take(usize::from(len))
    }

    fn vec16(&mut self) -> Option<&'a [u8]> {
        let len = self.u16()?;
        self.take(usize::from(len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend((body.len() as u16).to_be_bytes());
        out.extend(body);
        out
    }

    fn hello(extensions: &[u8]) -> Vec<u8> {
        let mut body = vec![3, 3];
        body.extend([0x11; RANDOM_LEN]);
        body.push(SESSION_ID_LEN as u8);
        body.extend([0x22; SESSION_ID_LEN]);
        body.extend([0, 2, 0x13, 0x01, 1, 0]);
        body.extend((extensions.len() as u16).to_be_bytes());
        body.extend(extensions);
        let mut message = vec![CLIENT_HELLO];
        message.extend(&(body.len() as u32).to_be_bytes()[1..]);
        message.extend(body);
        message
    }

    #[test]
    fn test_parse_reads_name_versions_and_first_x25519_share() {
        let name = [&[0, 14, HOST_NAME, 0, 11][..], b"example.com"].concat();
        let mut shares = vec![];
        shares.extend(extension(0x11ec, &[0x33; 8]));
        shares.extend(extension(GROUP_X25519, &[0x44; X25519_LEN]));
        shares.extend(extension(GROUP_X25519, &[0x55; X25519_LEN]));
        let shares = [&(shares.len() as u16).to_be_bytes()[..], &shares].concat();
        let extensions = [
            extension(SERVER_NAME, &name),
            extension(SUPPORTED_VERSIONS, &[4, 0x0a, 0x0a, 3, 4]),
            extension(KEY_SHARE, &shares),
        ]
        .concat();
        let message = hello(&extensions);
        let parsed = parse(&message).unwrap();
        assert_eq!(parsed.random, &[0x11; RANDOM_LEN]);
        assert_eq!(parsed.session_id, &[0x22; SESSION_ID_LEN]);
        assert_eq!(parsed.server_name, Some(&b"example.com"[..]));
        assert_eq!(parsed.x25519_share, Some(&[0x44; X25519_LEN]));
        assert!(parsed.offers_tls13);
        assert_eq!(message[SESSION_ID_OFFSET], 0x22);
    }

    #[test]
    fn test_parse_refuses_wrong_length_and_trailing_bytes() {
        let mut message = hello(&[]);
        assert!(parse(&message).is_some());
        message.push(0);
        assert!(parse(&message).is_none());
        assert!(parse(&message[..40]).is_none());
    }
}
