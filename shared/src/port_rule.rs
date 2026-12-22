//! Port rules (v0.3 M2.2): every flow to one port, or to a range of ports, of one protocol,
//! written `tcp/443` or `udp/50000-65535`. They are for public destinations only, so a rule for a
//! port never pulls the local network into a hub.

use std::{fmt, num::NonZeroU16, str::FromStr};

use crate::{encoding::serde_via_text, error::ValidationError, service::Protocol};

/// The ports a rule names: `first` to `last` of one protocol, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PortRule {
    protocol: Protocol,
    first: NonZeroU16,
    last: NonZeroU16,
}

impl PortRule {
    /// Makes a rule for `first` to `last`, both included.
    ///
    /// # Errors
    /// [`ValidationError::Ports`] when `last` is below `first`.
    pub fn new(
        protocol: Protocol,
        first: NonZeroU16,
        last: NonZeroU16,
    ) -> Result<Self, ValidationError> {
        let rule = Self {
            protocol,
            first,
            last,
        };
        if last < first {
            return Err(ValidationError::Ports {
                input: rule.to_string(),
            });
        }
        Ok(rule)
    }

    /// Whether `input` is written as a port rule: a protocol, then `/`.
    pub(crate) fn is_written(input: &str) -> bool {
        input
            .split_once('/')
            .is_some_and(|(protocol, _)| protocol_named(protocol).is_some())
    }

    /// Returns the protocol.
    pub const fn protocol(self) -> Protocol {
        self.protocol
    }

    /// Returns the first port.
    pub const fn first(self) -> NonZeroU16 {
        self.first
    }

    /// Returns the last port, which is the first one for a single port.
    pub const fn last(self) -> NonZeroU16 {
        self.last
    }

    /// How many ports the rule names.
    pub const fn width(self) -> usize {
        (self.last.get() - self.first.get()) as usize + 1
    }

    /// Whether a flow of `protocol` to `port` is the rule's.
    pub fn holds(self, protocol: Protocol, port: u16) -> bool {
        self.protocol == protocol && (self.first.get()..=self.last.get()).contains(&port)
    }

    fn to_text(self) -> String {
        self.to_string()
    }
}

fn protocol_named(name: &str) -> Option<Protocol> {
    [Protocol::Tcp, Protocol::Udp]
        .into_iter()
        .find(|protocol| protocol.as_str().eq_ignore_ascii_case(name))
}

impl FromStr for PortRule {
    type Err = ValidationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let invalid = || ValidationError::Ports {
            input: input.to_owned(),
        };
        let (protocol, ports) = input.split_once('/').ok_or_else(invalid)?;
        let protocol = protocol_named(protocol).ok_or_else(invalid)?;
        let (first, last) = ports.split_once('-').unwrap_or((ports, ports));
        let port = |text: &str| {
            text.bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| text.parse::<NonZeroU16>().ok())
                .flatten()
                .ok_or_else(invalid)
        };
        Self::new(protocol, port(first)?, port(last)?).map_err(|_| invalid())
    }
}

impl fmt::Display for PortRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.protocol, self.first)?;
        if self.last == self.first {
            return Ok(());
        }
        write!(f, "-{}", self.last)
    }
}

serde_via_text!(PortRule, to_text);

#[cfg(test)]
mod tests {
    use super::*;

    fn ports(input: &str) -> PortRule {
        input.parse().unwrap()
    }

    #[test]
    fn test_port_rule_reads_one_port_and_a_range() {
        let one = ports("tcp/443");
        let range = ports("udp/50000-65535");

        assert_eq!((one.first().get(), one.last().get()), (443, 443));
        assert_eq!(one.width(), 1);
        assert_eq!(range.protocol(), Protocol::Udp);
        assert_eq!(range.width(), 15536);
        assert_eq!(one.to_string(), "tcp/443");
        assert_eq!(range.to_string(), "udp/50000-65535");
    }

    #[test]
    fn test_port_rule_spellings_of_one_rule_are_equal() {
        assert_eq!(ports("TCP/443"), ports("tcp/443"));
        assert_eq!(ports("tcp/443-443"), ports("tcp/443"));
        assert_eq!(ports("tcp/0443"), ports("tcp/443"));
    }

    #[test]
    fn test_port_rule_refuses_other_text() {
        for input in [
            "tcp/",
            "tcp/0",
            "tcp/65536",
            "tcp/+443",
            "tcp/443-",
            "tcp/-443",
            "tcp/500-400",
            "tcp/1-2-3",
            "tcp/ 443",
            "sctp/443",
            "443",
        ] {
            assert_eq!(
                input.parse::<PortRule>(),
                Err(ValidationError::Ports {
                    input: input.to_owned()
                }),
                "{input:?}"
            );
        }
    }

    #[test]
    fn test_port_rule_holds_its_own_protocol_and_ports_alone() {
        let range = ports("udp/100-200");

        assert!(range.holds(Protocol::Udp, 100));
        assert!(range.holds(Protocol::Udp, 200));
        assert!(!range.holds(Protocol::Udp, 99));
        assert!(!range.holds(Protocol::Udp, 201));
        assert!(!range.holds(Protocol::Tcp, 150));
    }

    #[test]
    fn test_port_rule_serde_is_its_text() {
        let json = serde_json::to_string(&ports("udp/50000-65535")).unwrap();

        assert_eq!(json, r#""udp/50000-65535""#);
        assert_eq!(
            serde_json::from_str::<PortRule>(&json).unwrap(),
            ports("udp/50000-65535")
        );
        assert!(serde_json::from_str::<PortRule>(r#""udp/2-1""#).is_err());
    }
}
