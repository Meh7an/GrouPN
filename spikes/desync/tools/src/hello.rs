//! What the toy censor reads from a client's first bytes: the server name of a TLS ClientHello,
//! as far as the bytes it was given reach.

const RECORD_HEADER_LEN: usize = 5;
const RECORD_HANDSHAKE: u8 = 0x16;
const HANDSHAKE_CLIENT_HELLO: u8 = 0x01;
const EXTENSION_SERVER_NAME: u16 = 0x0000;
const NAME_TYPE_HOST: u8 = 0x00;

/// What a censor learns from the start of a client's stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hello {
    /// Not a TLS handshake record holding a ClientHello.
    Other,
    /// A ClientHello whose server name, if it has one, lies past the bytes given.
    Truncated,
    /// A whole ClientHello without a server name.
    NoName,
    Name(String),
}

/// The length of the TLS record starting `data`, header included, once its header is there.
pub fn record_len(data: &[u8]) -> Option<usize> {
    let header = data.get(..RECORD_HEADER_LEN)?;
    Some(RECORD_HEADER_LEN + usize::from(u16::from_be_bytes([header[3], header[4]])))
}

/// Reads the server name of the ClientHello at the start of `data`, which may be cut short.
pub fn read(data: &[u8]) -> Hello {
    let Some(header) = data.get(..RECORD_HEADER_LEN) else {
        return if data.first().is_none_or(|kind| *kind == RECORD_HANDSHAKE) {
            Hello::Truncated
        } else {
            Hello::Other
        };
    };
    if header[0] != RECORD_HANDSHAKE || header[1] != 0x03 {
        return Hello::Other;
    }
    let record_end = record_len(data).unwrap_or(RECORD_HEADER_LEN);
    let complete = data.len() >= record_end;
    let body = &data[RECORD_HEADER_LEN..data.len().min(record_end)];
    match server_name(&mut Reader(body)) {
        Ok(Some(name)) => Hello::Name(name),
        Ok(None) => Hello::NoName,
        Err(Short) if complete => Hello::Other,
        Err(Short) => Hello::Truncated,
    }
}

/// The bytes ran out, or a length pointed past them.
#[derive(Debug)]
struct Short;

#[derive(Debug)]
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], Short> {
        if self.0.len() < len {
            return Err(Short);
        }
        let (taken, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(taken)
    }

    fn u8(&mut self) -> Result<u8, Short> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Short> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn vector_u8(&mut self) -> Result<&'a [u8], Short> {
        let len = self.u8()?;
        self.take(usize::from(len))
    }

    fn vector_u16(&mut self) -> Result<&'a [u8], Short> {
        let len = self.u16()?;
        self.take(usize::from(len))
    }
}

fn server_name(body: &mut Reader<'_>) -> Result<Option<String>, Short> {
    if body.u8()? != HANDSHAKE_CLIENT_HELLO {
        return Err(Short);
    }
    body.take(3)?;
    body.take(2 + 32)?;
    body.vector_u8()?;
    body.vector_u16()?;
    body.vector_u8()?;
    let extensions_len = usize::from(body.u16()?);
    let mut extensions = Reader(&body.0[..extensions_len.min(body.0.len())]);
    let whole = body.0.len() >= extensions_len;
    while !extensions.0.is_empty() || !whole {
        let kind = extensions.u16()?;
        let data = extensions.vector_u16()?;
        if kind == EXTENSION_SERVER_NAME {
            return host_name(&mut Reader(data)).map(Some);
        }
    }
    Ok(None)
}

fn host_name(data: &mut Reader<'_>) -> Result<String, Short> {
    let mut names = Reader(data.vector_u16()?);
    while !names.0.is_empty() {
        let kind = names.u8()?;
        let name = names.vector_u16()?;
        if kind == NAME_TYPE_HOST {
            return Ok(String::from_utf8_lossy(name).into_owned());
        }
    }
    Err(Short)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(data);
        out
    }

    fn sni(name: &str) -> Vec<u8> {
        let mut entry = vec![NAME_TYPE_HOST];
        entry.extend_from_slice(&(name.len() as u16).to_be_bytes());
        entry.extend_from_slice(name.as_bytes());
        let mut list = (entry.len() as u16).to_be_bytes().to_vec();
        list.extend(entry);
        extension(EXTENSION_SERVER_NAME, &list)
    }

    fn client_hello(extensions: &[Vec<u8>]) -> Vec<u8> {
        let mut body = vec![0x03, 0x03];
        body.extend_from_slice(&[7; 32]);
        body.push(32);
        body.extend_from_slice(&[9; 32]);
        body.extend_from_slice(&[0, 2, 0x13, 0x01]);
        body.extend_from_slice(&[1, 0]);
        let all: Vec<u8> = extensions.concat();
        body.extend_from_slice(&(all.len() as u16).to_be_bytes());
        body.extend(all);
        let mut handshake = vec![HANDSHAKE_CLIENT_HELLO];
        handshake.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        handshake.extend(body);
        let mut record = vec![RECORD_HANDSHAKE, 0x03, 0x01];
        record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
        record.extend(handshake);
        record
    }

    #[test]
    fn test_read_whole_hello_finds_the_name() {
        let hello = client_hello(&[extension(0x000a, &[0, 2, 0, 29]), sni("www.lab.test")]);
        assert_eq!(read(&hello), Hello::Name("www.lab.test".to_owned()));
        assert_eq!(record_len(&hello), Some(hello.len()));
    }

    #[test]
    fn test_read_name_before_the_cut_is_found() {
        let hello = client_hello(&[sni("www.lab.test"), extension(0x0015, &[0; 600])]);
        assert_eq!(read(&hello[..120]), Hello::Name("www.lab.test".to_owned()));
    }

    #[test]
    fn test_read_name_after_the_cut_is_truncated() {
        let hello = client_hello(&[extension(0x0015, &[0; 600]), sni("www.lab.test")]);
        assert_eq!(read(&hello[..300]), Hello::Truncated);
    }

    #[test]
    fn test_read_hello_without_name_is_no_name() {
        let hello = client_hello(&[extension(0x000a, &[0, 2, 0, 29])]);
        assert_eq!(read(&hello), Hello::NoName);
    }

    #[test]
    fn test_read_other_bytes_are_not_a_hello() {
        assert_eq!(read(b"GET / HTTP/1.1\r\n"), Hello::Other);
        assert_eq!(read(&[0x17, 0x03, 0x03, 0, 1, 0]), Hello::Other);
    }
}
