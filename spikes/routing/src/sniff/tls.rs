use super::{Reader, Sniff, host_name};

const HANDSHAKE_RECORD: u8 = 22;
const CLIENT_HELLO: u8 = 1;
const SERVER_NAME: u16 = 0;
const HOST_NAME: u8 = 0;

/// The SNI of a ClientHello carried in TLS records, which may span several records.
pub fn record_sni(data: &[u8]) -> Sniff {
    let mut handshake = Vec::new();
    let mut reader = Reader::new(data);
    loop {
        let Some(header) = reader.take(5) else {
            return if reader
                .rest()
                .first()
                .is_none_or(|&kind| kind == HANDSHAKE_RECORD)
            {
                Sniff::More
            } else {
                Sniff::None
            };
        };
        if header[0] != HANDSHAKE_RECORD || header[1] != 3 {
            return Sniff::None;
        }
        let len = usize::from(u16::from_be_bytes([header[3], header[4]]));
        let Some(fragment) = reader.take(len) else {
            handshake.extend_from_slice(reader.rest());
            return match hello_sni(&handshake) {
                Sniff::None if handshake.first().is_none_or(|&kind| kind == CLIENT_HELLO) => {
                    Sniff::More
                }
                result => result,
            };
        };
        handshake.extend_from_slice(fragment);
        match hello_sni(&handshake) {
            Sniff::More => {}
            result => return result,
        }
    }
}

/// The SNI of a ClientHello handshake message (type, 24-bit length, body), as TLS records and
/// QUIC CRYPTO frames both carry it.
pub fn hello_sni(handshake: &[u8]) -> Sniff {
    let mut reader = Reader::new(handshake);
    match reader.u8() {
        None => return Sniff::More,
        Some(CLIENT_HELLO) => {}
        Some(_) => return Sniff::None,
    }
    let Some(len) = reader.u24() else {
        return Sniff::More;
    };
    let Some(body) = reader.take(len) else {
        return Sniff::More;
    };
    client_hello_sni(body).unwrap_or(Sniff::None)
}

fn client_hello_sni(body: &[u8]) -> Option<Sniff> {
    let mut reader = Reader::new(body);
    reader.take(2 + 32)?;
    let session_id = reader.u8()?;
    reader.take(usize::from(session_id))?;
    let suites = reader.u16()?;
    reader.take(usize::from(suites))?;
    let compression = reader.u8()?;
    reader.take(usize::from(compression))?;
    if reader.rest().is_empty() {
        return Some(Sniff::None);
    }
    let extensions_len = reader.u16()?;
    let mut extensions = Reader::new(reader.take(usize::from(extensions_len))?);
    while !extensions.rest().is_empty() {
        let kind = extensions.u16()?;
        let len = extensions.u16()?;
        let data = extensions.take(usize::from(len))?;
        if kind == SERVER_NAME {
            return Some(server_name(data));
        }
    }
    Some(Sniff::None)
}

fn server_name(data: &[u8]) -> Sniff {
    let mut reader = Reader::new(data);
    let Some(list_len) = reader.u16() else {
        return Sniff::None;
    };
    let Some(list) = reader.take(usize::from(list_len)) else {
        return Sniff::None;
    };
    let mut list = Reader::new(list);
    while let (Some(kind), Some(len)) = (list.u8(), list.u16()) {
        let Some(name) = list.take(usize::from(len)) else {
            break;
        };
        if kind == HOST_NAME {
            return host_name(name);
        }
    }
    Sniff::None
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A ClientHello handshake message with `sni` (if any) between two other extensions.
    pub fn client_hello(sni: Option<&str>) -> Vec<u8> {
        let mut extensions = Vec::new();
        extensions.extend_from_slice(&[0x00, 0x0b, 0x00, 0x02, 0x01, 0x00]);
        if let Some(name) = sni {
            let name = name.as_bytes();
            let entry_len = 3 + name.len();
            extensions.extend_from_slice(&SERVER_NAME.to_be_bytes());
            extensions.extend_from_slice(&((entry_len + 2) as u16).to_be_bytes());
            extensions.extend_from_slice(&(entry_len as u16).to_be_bytes());
            extensions.push(HOST_NAME);
            extensions.extend_from_slice(&(name.len() as u16).to_be_bytes());
            extensions.extend_from_slice(name);
        }
        extensions.extend_from_slice(&[0x00, 0x2b, 0x00, 0x03, 0x02, 0x03, 0x04]);
        let mut body = vec![3, 3];
        body.extend_from_slice(&[7; 32]);
        body.push(32);
        body.extend_from_slice(&[9; 32]);
        body.extend_from_slice(&[0, 4, 0x13, 0x01, 0x13, 0x02]);
        body.extend_from_slice(&[1, 0]);
        body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
        body.extend_from_slice(&extensions);
        let mut message = vec![CLIENT_HELLO];
        message.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        message.extend_from_slice(&body);
        message
    }

    /// `message` cut into TLS records of at most `fragment` bytes each.
    fn records(message: &[u8], fragment: usize) -> Vec<u8> {
        message
            .chunks(fragment)
            .flat_map(|chunk| {
                let mut record = vec![HANDSHAKE_RECORD, 3, 1];
                record.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
                record.extend_from_slice(chunk);
                record
            })
            .collect()
    }

    #[test]
    fn test_record_sni_one_record_finds_name() {
        let data = records(&client_hello(Some("www.IfConfig.me")), 16 * 1024);

        assert_eq!(
            record_sni(&data),
            Sniff::Found("www.ifconfig.me".to_owned())
        );
    }

    #[test]
    fn test_record_sni_split_records_find_name() {
        let data = records(&client_hello(Some("ifconfig.me")), 40);

        assert_eq!(record_sni(&data), Sniff::Found("ifconfig.me".to_owned()));
    }

    #[test]
    fn test_record_sni_every_prefix_asks_for_more() {
        let data = records(&client_hello(Some("ifconfig.me")), 16 * 1024);

        for end in 0..data.len() {
            assert_eq!(
                record_sni(&data[..end]),
                Sniff::More,
                "prefix of {end} bytes"
            );
        }
    }

    #[test]
    fn test_record_sni_without_extension_gives_none() {
        let data = records(&client_hello(None), 16 * 1024);

        assert_eq!(record_sni(&data), Sniff::None);
    }

    #[test]
    fn test_record_sni_other_record_gives_none() {
        assert_eq!(record_sni(&[23, 3, 3, 0, 1, 0]), Sniff::None);
        assert_eq!(record_sni(b"GET / HTTP/1.1\r\n"), Sniff::None);
    }
}
