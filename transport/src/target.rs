use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};

use crate::error::Error;

const IPV4: u8 = 1;
const DOMAIN: u8 = 2;
const IPV6: u8 = 3;

/// Where a flow through the exit goes; the server dials it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    /// The server's side of the flow.
    pub host: TargetHost,
    /// The destination port.
    pub port: u16,
}

/// A target's host, as the server resolves or dials it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TargetHost {
    /// An IPv4 address.
    Ipv4(Ipv4Addr),
    /// An IPv6 address.
    Ipv6(Ipv6Addr),
    /// A domain the server resolves.
    Domain(String),
}

impl Target {
    /// Appends the port and address as VLESS and XUDP encode them.
    pub(crate) fn encode(&self, out: &mut Vec<u8>) -> Result<(), Error> {
        out.extend_from_slice(&self.port.to_be_bytes());
        match &self.host {
            TargetHost::Ipv4(address) => {
                out.push(IPV4);
                out.extend_from_slice(&address.octets());
            }
            TargetHost::Ipv6(address) => {
                out.push(IPV6);
                out.extend_from_slice(&address.octets());
            }
            TargetHost::Domain(name) => {
                let len = u8::try_from(name.len()).map_err(|_| Error::TargetTooLong)?;
                if len == 0 {
                    return Err(Error::TargetEmpty);
                }
                out.push(DOMAIN);
                out.push(len);
                out.extend_from_slice(name.as_bytes());
            }
        }
        Ok(())
    }
}

/// Bytes that cannot be a VLESS or XUDP address.
#[cfg(any(test, feature = "server"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BadAddress;

#[cfg(any(test, feature = "server"))]
impl Target {
    /// Reads a port and address at the front of `bytes`, as [`Target::encode`] writes them.
    /// `Ok(None)` when more bytes are needed; otherwise the target and how many bytes it took.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Option<(Self, usize)>, BadAddress> {
        let (Some(port), Some(&kind)) = (bytes.get(..2), bytes.get(2)) else {
            return Ok(None);
        };
        let port = u16::from_be_bytes([port[0], port[1]]);
        let rest = &bytes[3..];
        let (host, len) = match kind {
            IPV4 => match rest.get(..4) {
                Some(ip) => (
                    TargetHost::Ipv4(Ipv4Addr::new(ip[0], ip[1], ip[2], ip[3])),
                    4,
                ),
                None => return Ok(None),
            },
            IPV6 => match rest.get(..16).and_then(|ip| <[u8; 16]>::try_from(ip).ok()) {
                Some(ip) => (TargetHost::Ipv6(Ipv6Addr::from(ip)), 16),
                None => return Ok(None),
            },
            DOMAIN => {
                let Some(&len) = rest.first() else {
                    return Ok(None);
                };
                let Some(name) = rest.get(1..1 + usize::from(len)) else {
                    return Ok(None);
                };
                let name = std::str::from_utf8(name).map_err(|_| BadAddress)?;
                if name.is_empty() {
                    return Err(BadAddress);
                }
                (TargetHost::Domain(name.to_owned()), 1 + usize::from(len))
            }
            _ => return Err(BadAddress),
        };
        Ok(Some((Self { host, port }, 3 + len)))
    }
}

impl From<SocketAddr> for Target {
    fn from(address: SocketAddr) -> Self {
        let host = match address.ip() {
            IpAddr::V4(address) => TargetHost::Ipv4(address),
            IpAddr::V6(address) => TargetHost::Ipv6(address),
        };
        Self {
            host,
            port: address.port(),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.host {
            TargetHost::Ipv4(address) => write!(f, "{address}:{}", self.port),
            TargetHost::Ipv6(address) => write!(f, "[{address}]:{}", self.port),
            TargetHost::Domain(name) => write!(f, "{name}:{}", self.port),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(target: &Target) -> Vec<u8> {
        let mut out = Vec::new();
        target.encode(&mut out).unwrap();
        out
    }

    #[test]
    fn test_encode_writes_port_then_typed_address() {
        let v4 = Target::from(SocketAddr::from(([127, 0, 0, 1], 7001)));
        assert_eq!(encoded(&v4), [0x1b, 0x59, 1, 127, 0, 0, 1]);
        let domain = Target {
            host: TargetHost::Domain("a.b".into()),
            port: 443,
        };
        assert_eq!(encoded(&domain), [1, 0xbb, 2, 3, b'a', b'.', b'b']);
        let v6 = Target::from(SocketAddr::from((Ipv6Addr::LOCALHOST, 53)));
        assert_eq!(encoded(&v6)[..3], [0, 53, 3]);
        assert_eq!(encoded(&v6).len(), 19);
    }

    #[test]
    fn test_decode_reads_what_encode_writes_and_waits_for_the_rest() {
        let targets = [
            Target::from(SocketAddr::from(([10, 66, 0, 1], 7001))),
            Target::from(SocketAddr::from((Ipv6Addr::LOCALHOST, 53))),
            Target {
                host: TargetHost::Domain("www.example.com".into()),
                port: 443,
            },
        ];
        for target in targets {
            let mut bytes = encoded(&target);
            let len = bytes.len();
            for cut in 0..len {
                assert_eq!(
                    Target::decode(&bytes[..cut]),
                    Ok(None),
                    "{target} cut at {cut}"
                );
            }
            bytes.extend(b"next");
            assert_eq!(Target::decode(&bytes), Ok(Some((target, len))));
        }
    }

    #[test]
    fn test_decode_refuses_unknown_kinds_and_empty_domains() {
        assert_eq!(Target::decode(&[0, 80, 9, 1, 2, 3, 4]), Err(BadAddress));
        assert_eq!(Target::decode(&[0, 80, DOMAIN, 0]), Err(BadAddress));
        assert_eq!(
            Target::decode(&[0, 80, DOMAIN, 2, 0xff, 0xfe]),
            Err(BadAddress)
        );
    }

    #[test]
    fn test_encode_refuses_long_and_empty_domains() {
        let long = Target {
            host: TargetHost::Domain("a".repeat(256)),
            port: 1,
        };
        assert!(matches!(
            long.encode(&mut Vec::new()),
            Err(Error::TargetTooLong)
        ));
        let empty = Target {
            host: TargetHost::Domain(String::new()),
            port: 1,
        };
        assert!(matches!(
            empty.encode(&mut Vec::new()),
            Err(Error::TargetEmpty)
        ));
    }
}
