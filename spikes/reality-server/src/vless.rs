//! The server side of a VLESS request: version, user, addons (the flow), command, destination.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

const VERSION: u8 = 0;
const UUID_LEN: usize = 16;
const FLOW_FIELD: u8 = 0x0a;
const ADDRESS_IPV4: u8 = 1;
const ADDRESS_DOMAIN: u8 = 2;
const ADDRESS_IPV6: u8 = 3;

/// Where a TCP request goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Address(SocketAddr),
    Domain(String, u16),
}

/// What a VLESS request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Tcp(Destination),
    /// XUDP's carrier; the server half is M2.2's.
    Mux,
}

/// One decoded request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub uuid: [u8; UUID_LEN],
    pub flow: Option<String>,
    pub command: Command,
}

/// Why a request could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    Version,
    Addons,
    Command,
    Address,
}

/// Decodes the request at the front of `bytes`. `Ok(None)` when more bytes are needed;
/// otherwise the request and how many bytes it took.
///
/// # Errors
/// When the bytes cannot be a VLESS request.
pub fn parse(bytes: &[u8]) -> Result<Option<(Request, usize)>, Invalid> {
    let mut reader = Reader { bytes, at: 0 };
    let Some(version) = reader.u8() else {
        return Ok(None);
    };
    if version != VERSION {
        return Err(Invalid::Version);
    }
    let Some(uuid) = reader.take(UUID_LEN) else {
        return Ok(None);
    };
    let uuid = uuid.try_into().map_err(|_| Invalid::Version)?;
    let Some(addons_len) = reader.u8() else {
        return Ok(None);
    };
    let Some(addons) = reader.take(usize::from(addons_len)) else {
        return Ok(None);
    };
    let flow = flow(addons)?;
    let Some(command) = reader.u8() else {
        return Ok(None);
    };
    let command = match command {
        1 => match destination(&mut reader)? {
            Some(destination) => Command::Tcp(destination),
            None => return Ok(None),
        },
        3 => Command::Mux,
        _ => return Err(Invalid::Command),
    };
    Ok(Some((
        Request {
            uuid,
            flow,
            command,
        },
        reader.at,
    )))
}

/// The flow from the addons, a protobuf message whose field 1 is the flow string.
fn flow(addons: &[u8]) -> Result<Option<String>, Invalid> {
    match addons {
        [] => Ok(None),
        [FLOW_FIELD, len, rest @ ..] if usize::from(*len) == rest.len() && *len < 0x80 => {
            String::from_utf8(rest.to_vec())
                .map(Some)
                .map_err(|_| Invalid::Addons)
        }
        _ => Err(Invalid::Addons),
    }
}

fn destination(reader: &mut Reader<'_>) -> Result<Option<Destination>, Invalid> {
    let Some(port) = reader.take(2) else {
        return Ok(None);
    };
    let port = u16::from_be_bytes([port[0], port[1]]);
    let Some(kind) = reader.u8() else {
        return Ok(None);
    };
    let destination = match kind {
        ADDRESS_IPV4 => reader.take(4).map(|ip| {
            let ip = Ipv4Addr::new(ip[0], ip[1], ip[2], ip[3]);
            Destination::Address(SocketAddr::from((ip, port)))
        }),
        ADDRESS_IPV6 => reader.take(16).map(|ip| {
            let ip: [u8; 16] = ip.try_into().unwrap_or([0; 16]);
            Destination::Address(SocketAddr::from((Ipv6Addr::from(ip), port)))
        }),
        ADDRESS_DOMAIN => {
            let Some(len) = reader.u8() else {
                return Ok(None);
            };
            match reader.take(usize::from(len)) {
                Some(name) => Some(Destination::Domain(
                    String::from_utf8(name.to_vec()).map_err(|_| Invalid::Address)?,
                    port,
                )),
                None => None,
            }
        }
        _ => return Err(Invalid::Address),
    };
    Ok(destination)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let taken = self.bytes.get(self.at..self.at + len)?;
        self.at += len;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VISION: &str = "xtls-rprx-vision";

    fn request() -> Vec<u8> {
        let mut out = vec![VERSION];
        out.extend([7; UUID_LEN]);
        out.push(2 + VISION.len() as u8);
        out.extend([FLOW_FIELD, VISION.len() as u8]);
        out.extend(VISION.as_bytes());
        out.extend([1, 0x1b, 0x59, ADDRESS_IPV4, 127, 0, 0, 1]);
        out
    }

    #[test]
    fn test_parse_reads_user_flow_and_destination() {
        let mut bytes = request();
        let len = bytes.len();
        bytes.extend(b"rest");
        let (parsed, taken) = parse(&bytes).unwrap().unwrap();
        assert_eq!(taken, len);
        assert_eq!(parsed.uuid, [7; UUID_LEN]);
        assert_eq!(parsed.flow.as_deref(), Some(VISION));
        assert_eq!(
            parsed.command,
            Command::Tcp(Destination::Address(SocketAddr::from((
                [127, 0, 0, 1],
                7001
            ))))
        );
    }

    #[test]
    fn test_parse_waits_for_a_whole_request_and_refuses_another_version() {
        let bytes = request();
        for cut in 0..bytes.len() {
            assert_eq!(parse(&bytes[..cut]), Ok(None), "cut at {cut}");
        }
        assert_eq!(parse(&[1]), Err(Invalid::Version));
    }

    #[test]
    fn test_parse_reads_a_domain_destination() {
        let mut bytes = vec![VERSION];
        bytes.extend([1; UUID_LEN]);
        bytes.extend([0, 1, 0x01, 0xbb, ADDRESS_DOMAIN, 3]);
        bytes.extend(b"a.b");
        let (parsed, _) = parse(&bytes).unwrap().unwrap();
        assert_eq!(parsed.flow, None);
        assert_eq!(
            parsed.command,
            Command::Tcp(Destination::Domain("a.b".to_string(), 443))
        );
    }
}
