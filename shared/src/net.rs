//! Overlay host numbers, IPv4 networks, domain names and hosts.

use std::{fmt, net::Ipv4Addr, str::FromStr};

use ipnet::Ipv4Net;
use serde::{Deserialize, Serialize};

use crate::{
    encoding::serde_via_text,
    error::{DomainProblem, LabelProblem, ValidationError},
};

/// The longest DNS label.
pub(crate) const MAX_LABEL_LEN: usize = 63;
/// The longest domain name, without its final dot.
const MAX_DOMAIN_LEN: usize = 253;

/// A hub's overlay network: a private /24 whose `.1` is the hub and its companion and whose `.2`
/// to `.254` are the peers. Every 0.2.x hub has [`Overlay::DEFAULT`]; a hub set up by v0.3 gets
/// its own, so that one device can join several hubs (v0.3 M0.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct Overlay([u8; 3]);

impl Overlay {
    /// `10.66.0.0/24`, gen.py's `LAN` and every 0.2.x hub's overlay.
    pub const DEFAULT: Self = Self([10, 66, 0]);

    /// The prefix length of every overlay.
    pub const PREFIX_LEN: u8 = 24;

    /// Checks an overlay: a /24 in the private ranges (10/8, 172.16/12, 192.168/16).
    ///
    /// # Errors
    /// [`ValidationError::Overlay`] for any other network.
    pub fn new(network: Ipv4Network) -> Result<Self, ValidationError> {
        let [a, b, c, _] = network.network().octets();
        let private = a == 10 || (a == 172 && (16..32).contains(&b)) || (a == 192 && b == 168);
        if network.prefix_len() == Self::PREFIX_LEN && private {
            Ok(Self([a, b, c]))
        } else {
            Err(ValidationError::Overlay(network))
        }
    }

    /// Returns the /24 that holds `address`, such as a device's own overlay address.
    pub const fn containing(address: Ipv4Addr) -> Self {
        let [a, b, c, _] = address.octets();
        Self([a, b, c])
    }

    /// Returns the overlay address `<prefix>.<host>`.
    pub const fn address(self, host: u8) -> Ipv4Addr {
        let [a, b, c] = self.0;
        Ipv4Addr::new(a, b, c, host)
    }

    /// Returns the hub's own address, `.1`, where the companion also listens.
    pub const fn server_address(self) -> Ipv4Addr {
        self.address(1)
    }

    /// Returns the overlay as a network.
    pub fn network(self) -> Ipv4Network {
        Ipv4Network::from_canonical_parts(self.address(0), Self::PREFIX_LEN)
    }

    /// Whether `address` lies in the overlay.
    pub fn contains(self, address: Ipv4Addr) -> bool {
        address.octets()[..3] == self.0
    }
}

impl Default for Overlay {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl FromStr for Overlay {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::new(text.parse()?)
    }
}

impl fmt::Display for Overlay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.network().fmt(f)
    }
}

serde_via_text!(Overlay, to_string);

/// The host part of an overlay address `<overlay>.<n>`, from 2 to 254. `.1` is the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Integer)
)]
pub struct HostNumber(u8);

impl HostNumber {
    /// The lowest host number a peer can have.
    pub const MIN: u8 = 2;
    /// The highest host number a peer can have.
    pub const MAX: u8 = 254;

    /// Checks a host number.
    ///
    /// # Errors
    /// [`ValidationError::HostNumber`] outside 2-254.
    pub fn new(value: u8) -> Result<Self, ValidationError> {
        if (Self::MIN..=Self::MAX).contains(&value) {
            Ok(Self(value))
        } else {
            Err(ValidationError::HostNumber(value))
        }
    }

    /// Returns the number.
    pub const fn get(self) -> u8 {
        self.0
    }

    /// Returns the address in `overlay`, `<overlay>.<n>`.
    pub const fn address(self, overlay: Overlay) -> Ipv4Addr {
        overlay.address(self.0)
    }

    /// Finds the host number of an address in `overlay`.
    ///
    /// # Errors
    /// [`ValidationError::NotInOverlay`] outside `overlay`, and
    /// [`ValidationError::HostNumber`] for `.0`, `.1` and `.255`.
    pub fn from_address(overlay: Overlay, address: Ipv4Addr) -> Result<Self, ValidationError> {
        if overlay.contains(address) {
            Self::new(address.octets()[3])
        } else {
            Err(ValidationError::NotInOverlay(address))
        }
    }
}

impl TryFrom<u8> for HostNumber {
    type Error = ValidationError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<HostNumber> for u8 {
    fn from(host: HostNumber) -> Self {
        host.0
    }
}

impl fmt::Display for HostNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// An IPv4 network in canonical form, with the host bits clear, as in `192.168.10.0/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct Ipv4Network(Ipv4Net);

impl Ipv4Network {
    /// Builds a network from its first address and prefix length.
    ///
    /// # Errors
    /// [`ValidationError::Address`] for a prefix length over 32, and
    /// [`ValidationError::HostBitsSet`] when `network` has host bits set.
    pub fn new(network: Ipv4Addr, prefix_len: u8) -> Result<Self, ValidationError> {
        let input = format!("{network}/{prefix_len}");
        match Ipv4Net::new(network, prefix_len) {
            Ok(net) => Self::canonical(net, input),
            Err(_) => Err(ValidationError::Address { input }),
        }
    }

    /// Builds a network from constants known to be canonical.
    pub(crate) fn from_canonical_parts(network: Ipv4Addr, prefix_len: u8) -> Self {
        // Only constants of at most 32 reach here, and that is the only way `new` can fail.
        Self(
            Ipv4Net::new(network, prefix_len)
                .expect("prefix length is at most 32")
                .trunc(),
        )
    }

    fn canonical(net: Ipv4Net, input: String) -> Result<Self, ValidationError> {
        let truncated = net.trunc();
        if truncated == net {
            Ok(Self(net))
        } else {
            Err(ValidationError::HostBitsSet {
                input,
                network: Self(truncated),
            })
        }
    }

    /// Returns the network's first address.
    pub fn network(&self) -> Ipv4Addr {
        self.0.network()
    }

    /// Returns the prefix length, 0 to 32.
    pub fn prefix_len(&self) -> u8 {
        self.0.prefix_len()
    }

    /// Whether `address` lies in this network.
    pub fn contains(&self, address: Ipv4Addr) -> bool {
        self.0.contains(&address)
    }

    /// Whether the two networks share any address.
    pub fn overlaps(&self, other: &Self) -> bool {
        self.0.contains(&other.0) || other.0.contains(&self.0)
    }
}

impl FromStr for Ipv4Network {
    type Err = ValidationError;

    /// Parses `a.b.c.d/n`. The address is parsed as the standard library does (no leading
    /// zeros), and the prefix length is plain decimal.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match parse_network(text) {
            Some(net) => Self::canonical(net, text.to_owned()),
            None => Err(ValidationError::Address {
                input: text.to_owned(),
            }),
        }
    }
}

fn parse_network(text: &str) -> Option<Ipv4Net> {
    let (address, prefix) = text.split_once('/')?;
    let address: Ipv4Addr = address.parse().ok()?;
    let plain_decimal = (1..=2).contains(&prefix.len())
        && prefix.bytes().all(|b| b.is_ascii_digit())
        && (prefix == "0" || !prefix.starts_with('0'));
    if !plain_decimal {
        return None;
    }
    Ipv4Net::new(address, prefix.parse().ok()?).ok()
}

impl fmt::Display for Ipv4Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

serde_via_text!(Ipv4Network, to_string);

/// A DNS name: lowercase ASCII labels of letters, digits and inner hyphens, without a final dot.
///
/// Parsing lowercases the name and drops one final dot. Unicode names must be given in their
/// `xn--` form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub struct DomainName(String);

impl DomainName {
    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for DomainName {
    type Err = ValidationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let refuse = |problem| ValidationError::Domain {
            input: input.to_owned(),
            problem,
        };
        if !input.is_ascii() {
            return Err(refuse(DomainProblem::NotAscii));
        }
        let name = input
            .strip_suffix('.')
            .unwrap_or(input)
            .to_ascii_lowercase();
        if name.is_empty() {
            return Err(refuse(DomainProblem::Empty));
        }
        if name.len() > MAX_DOMAIN_LEN {
            return Err(refuse(DomainProblem::TooLong));
        }
        for label in name.split('.') {
            check_label(label).map_err(|problem| refuse(DomainProblem::Label(problem)))?;
        }
        if name
            .rsplit('.')
            .next()
            .is_some_and(|last| last.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(refuse(DomainProblem::NumericLastLabel));
        }
        Ok(Self(name))
    }
}

impl fmt::Display for DomainName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

serde_via_text!(DomainName, as_str);

/// A host to dial: an IPv4 address or a domain name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum Host {
    Ip(Ipv4Addr),
    Domain(DomainName),
}

impl FromStr for Host {
    type Err = ValidationError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if looks_like_ipv4(input) {
            input
                .parse()
                .map(Self::Ip)
                .map_err(|_| ValidationError::Address {
                    input: input.to_owned(),
                })
        } else {
            input.parse().map(Self::Domain)
        }
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ip(address) => write!(f, "{address}"),
            Self::Domain(name) => write!(f, "{name}"),
        }
    }
}

serde_via_text!(Host, to_string);

/// Whether `text` is made only of digits and dots, so it can only mean an IPv4 address: a
/// domain's last label is never all digits.
pub(crate) fn looks_like_ipv4(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// Checks one DNS label: 1 to 63 lowercase letters, digits and hyphens, with no hyphen at
/// either end (RFC 1123).
pub(crate) fn check_label(label: &str) -> Result<(), LabelProblem> {
    if label.is_empty() {
        Err(LabelProblem::Empty)
    } else if label.len() > MAX_LABEL_LEN {
        Err(LabelProblem::TooLong)
    } else if label.bytes().any(|b| b.is_ascii_uppercase()) {
        Err(LabelProblem::Uppercase)
    } else if !label
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        Err(LabelProblem::BadCharacter)
    } else if label.starts_with('-') || label.ends_with('-') {
        Err(LabelProblem::HyphenAtEdge)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_host_number_range_is_2_to_254() {
        assert!(HostNumber::new(1).is_err());
        assert_eq!(HostNumber::new(2).unwrap().get(), 2);
        assert_eq!(HostNumber::new(254).unwrap().get(), 254);
        assert!(matches!(
            HostNumber::new(255),
            Err(ValidationError::HostNumber(255))
        ));
    }

    #[test]
    fn test_host_number_address_round_trips() {
        let host = HostNumber::new(11).unwrap();
        let overlay = Overlay::DEFAULT;
        assert_eq!(host.address(overlay), Ipv4Addr::new(10, 66, 0, 11));
        assert_eq!(
            HostNumber::from_address(overlay, host.address(overlay)).unwrap(),
            host
        );
        assert!(matches!(
            HostNumber::from_address(overlay, Ipv4Addr::new(10, 66, 1, 11)),
            Err(ValidationError::NotInOverlay(_))
        ));
        let own: Overlay = "10.67.0.0/24".parse().unwrap();
        assert_eq!(host.address(own), Ipv4Addr::new(10, 67, 0, 11));
    }

    #[test]
    fn test_overlay_private_slash_24_only() {
        let overlay: Overlay = "10.67.0.0/24".parse().unwrap();
        assert_eq!(overlay.to_string(), "10.67.0.0/24");
        assert_eq!(overlay.server_address(), Ipv4Addr::new(10, 67, 0, 1));
        assert!(overlay.contains(Ipv4Addr::new(10, 67, 0, 200)));
        assert!(!overlay.contains(Ipv4Addr::new(10, 66, 0, 200)));
        assert_eq!(Overlay::containing(Ipv4Addr::new(10, 67, 0, 9)), overlay);
        assert_eq!(serde_json::to_string(&overlay).unwrap(), "\"10.67.0.0/24\"");
        for good in ["172.16.4.0/24", "172.31.255.0/24", "192.168.77.0/24"] {
            assert!(good.parse::<Overlay>().is_ok(), "{good}");
        }
        for bad in [
            "10.67.0.0/16",
            "10.67.0.0/25",
            "100.64.0.0/24",
            "172.32.0.0/24",
            "203.0.113.0/24",
        ] {
            assert!(
                matches!(bad.parse::<Overlay>(), Err(ValidationError::Overlay(_))),
                "{bad}"
            );
        }
        assert!("10.67.0.1/24".parse::<Overlay>().is_err());
    }

    #[test]
    fn test_host_number_serde_refuses_out_of_range() {
        assert_eq!(
            serde_json::to_string(&HostNumber::new(16).unwrap()).unwrap(),
            "16"
        );
        assert!(serde_json::from_str::<HostNumber>("1").is_err());
        assert!(serde_json::from_str::<HostNumber>("300").is_err());
    }

    #[test]
    fn test_ipv4_network_parses_canonical_and_round_trips() {
        let network: Ipv4Network = "192.168.10.0/24".parse().unwrap();
        assert_eq!(network.to_string(), "192.168.10.0/24");
        assert_eq!(network.prefix_len(), 24);
        assert_eq!(
            serde_json::to_string(&network).unwrap(),
            "\"192.168.10.0/24\""
        );
    }

    #[test]
    fn test_ipv4_network_host_bits_set_names_the_network() {
        let error = "203.0.113.7/24".parse::<Ipv4Network>().unwrap_err();
        let ValidationError::HostBitsSet { network, .. } = error else {
            panic!("expected HostBitsSet, got {error:?}");
        };
        assert_eq!(network.to_string(), "203.0.113.0/24");
    }

    #[test]
    fn test_ipv4_network_odd_forms_are_refused() {
        for text in [
            "10.0.0.0",
            "10.0.0.0/33",
            "10.0.0.0/024",
            "10.0.0.0/+8",
            "010.0.0.0/8",
            "/8",
        ] {
            assert!(
                matches!(
                    text.parse::<Ipv4Network>(),
                    Err(ValidationError::Address { .. })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn test_ipv4_network_overlaps() {
        let wide: Ipv4Network = "10.0.0.0/8".parse().unwrap();
        let narrow: Ipv4Network = "10.66.0.0/24".parse().unwrap();
        let apart: Ipv4Network = "192.168.0.0/16".parse().unwrap();
        assert!(wide.overlaps(&narrow) && narrow.overlaps(&wide));
        assert!(!wide.overlaps(&apart));
        assert_eq!(Overlay::DEFAULT.network(), narrow);
    }

    #[test]
    fn test_domain_name_is_lowercased_without_final_dot() {
        let name: DomainName = "Media.Example.COM.".parse().unwrap();
        assert_eq!(name.as_str(), "media.example.com");
        assert_eq!(
            serde_json::to_string(&name).unwrap(),
            "\"media.example.com\""
        );
    }

    #[test]
    fn test_domain_name_bad_forms_are_refused() {
        let cases = [
            ("", DomainProblem::Empty),
            ("caf\u{e9}.example", DomainProblem::NotAscii),
            ("example..com", DomainProblem::Label(LabelProblem::Empty)),
            (
                "-a.example.com",
                DomainProblem::Label(LabelProblem::HyphenAtEdge),
            ),
            (
                "a_b.example.com",
                DomainProblem::Label(LabelProblem::BadCharacter),
            ),
            ("300.1.1.1", DomainProblem::NumericLastLabel),
        ];
        for (input, expected) in cases {
            assert!(
                matches!(
                    input.parse::<DomainName>(),
                    Err(ValidationError::Domain { problem, .. }) if problem == expected
                ),
                "{input:?}"
            );
        }
        let long_label = format!("{}.com", "a".repeat(64));
        assert!(long_label.parse::<DomainName>().is_err());
        let long_name = format!("{}com", "abcdefghi.".repeat(26));
        assert!(matches!(
            long_name.parse::<DomainName>(),
            Err(ValidationError::Domain {
                problem: DomainProblem::TooLong,
                ..
            })
        ));
    }

    #[test]
    fn test_host_parses_address_or_domain() {
        assert_eq!(
            "104.16.1.1".parse::<Host>().unwrap(),
            Host::Ip(Ipv4Addr::new(104, 16, 1, 1))
        );
        assert!(matches!(
            "cdn.example.com".parse::<Host>().unwrap(),
            Host::Domain(_)
        ));
        assert!(matches!(
            "300.1.1.1".parse::<Host>(),
            Err(ValidationError::Address { .. })
        ));
    }
}
