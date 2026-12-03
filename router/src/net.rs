use std::{fmt, net::IpAddr, str::FromStr};

use crate::error::Error;

/// A network a route covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Network {
    /// The network's address.
    pub address: IpAddr,
    /// How many leading bits of it are fixed.
    pub prefix_len: u8,
}

impl FromStr for Network {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let parse = || {
            let (address, prefix) = text.split_once('/')?;
            let address: IpAddr = address.parse().ok()?;
            let prefix_len: u8 = prefix.parse().ok()?;
            let bits = if address.is_ipv4() { 32 } else { 128 };
            (prefix_len <= bits).then_some(Self {
                address,
                prefix_len,
            })
        };
        parse().ok_or_else(|| Error::Plan(format!("{text:?} is not a network")))
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix_len)
    }
}

/// Where a flow through the exit goes: an address, or a name the server resolves.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    /// An IPv4 address and port.
    Address(std::net::SocketAddrV4),
    /// A name, 1 to 253 bytes of host-name characters, and a port.
    Name(String, u16),
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address(address) => write!(f, "{address}"),
            Self::Name(name, port) => write!(f, "{name}:{port}"),
        }
    }
}

/// Whether `name` is one the exit can be asked for: a dial refused for its target would look like
/// the exit's own failure.
pub fn is_host_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_network_parses_both_families() {
        let v4: Network = "128.0.0.0/1".parse().unwrap();
        let v6: Network = "8000::/1".parse().unwrap();

        assert_eq!((v4.prefix_len, v4.address.is_ipv4()), (1, true));
        assert_eq!(v6.to_string(), "8000::/1");
        for bad in ["1.2.3.4", "1.2.3.4/33", "::/129", "x/1", "1.2.3.4/-1"] {
            assert!(bad.parse::<Network>().is_err(), "{bad}");
        }
    }

    #[test]
    fn test_is_host_name_refuses_what_a_request_cannot_carry() {
        assert!(is_host_name("a-b._tcp.example.com"));
        assert!(!is_host_name(""));
        assert!(!is_host_name("a b"));
        assert!(!is_host_name("caf\u{e9}.example"));
        assert!(!is_host_name(&"a".repeat(254)));
    }
}
