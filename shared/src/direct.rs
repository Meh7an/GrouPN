//! The LAN direct path's messages (v0.3 M3.1): what a device announces to a hub's companion, and
//! which peers the companion names back to try.
//!
//! A shared subnet is a hint and never a proof, since many homes use the same private range. The
//! proof is the WireGuard handshake with the key the companion names. Everything here belongs to
//! one hub: a peer known through two hubs is two peers, with a key and a port for each.

use std::{fmt, net::Ipv4Addr, num::NonZeroU16, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    HostNumber, Ipv4Network, PeerName, WgPublicKey, api::ApiError, encoding::serde_via_text,
    secret::REDACTED, tunnel::Slot,
};

/// The most LAN addresses one device announces.
pub const MAX_LAN_ADDRESSES: usize = 4;

/// The prefix lengths a LAN can have: 10/8 is the widest private range, and a /30 is the smallest
/// subnet with room for two devices.
const PREFIX_LENS: std::ops::RangeInclusive<u8> = 8..=30;

/// Why a [`LanAddress`] was refused. It leaves the text out, since the address is private.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a device's private IPv4 address with its prefix length")]
pub struct LanAddressError;

/// A device's address on a LAN, with the subnet's prefix length: `192.168.1.20/24`.
///
/// Only private addresses (10/8, 172.16/12, 192.168/16) are taken. `Debug` prints
/// [`REDACTED`], so an address never reaches a log by accident.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LanAddress {
    address: Ipv4Addr,
    prefix_len: u8,
}

impl LanAddress {
    /// Checks an address and its prefix length.
    ///
    /// # Errors
    /// [`LanAddressError`] for an address outside the private ranges, a prefix length outside 8
    /// to 30, and a subnet's first (network) or last (broadcast) address.
    pub fn new(address: Ipv4Addr, prefix_len: u8) -> Result<Self, LanAddressError> {
        if !address.is_private() || !PREFIX_LENS.contains(&prefix_len) {
            return Err(LanAddressError);
        }
        let host_mask = u32::MAX >> prefix_len;
        let host = u32::from(address) & host_mask;
        if host == 0 || host == host_mask {
            return Err(LanAddressError);
        }
        Ok(Self {
            address,
            prefix_len,
        })
    }

    /// Returns the device's address.
    pub const fn address(&self) -> Ipv4Addr {
        self.address
    }

    /// Returns the subnet the address is on.
    pub fn subnet(&self) -> Ipv4Network {
        Ipv4Network::from_canonical_parts(self.address, self.prefix_len)
    }

    /// Whether the two devices could be on one LAN: each is inside the other's subnet, and they
    /// are not at the same address. The answer is the same from either side.
    pub fn may_share_lan(&self, other: &Self) -> bool {
        self.address != other.address
            && self.subnet().contains(other.address)
            && other.subnet().contains(self.address)
    }

    /// Returns the text form, `192.168.1.20/24`.
    pub fn to_text(&self) -> String {
        format!("{}/{}", self.address, self.prefix_len)
    }
}

impl fmt::Debug for LanAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl FromStr for LanAddress {
    type Err = LanAddressError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (address, prefix_len) = text.split_once('/').ok_or(LanAddressError)?;
        Self::new(
            address.parse().map_err(|_| LanAddressError)?,
            prefix_len.parse().map_err(|_| LanAddressError)?,
        )
    }
}

serde_via_text!(LanAddress, to_text);

/// Where the caller can be reached on its LANs. It replaces what the caller announced before; no
/// addresses withdraw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectAnnouncement {
    pub addresses: Vec<LanAddress>,
    /// The UDP port of the caller's direct link for this hub.
    pub port: NonZeroU16,
}

impl DirectAnnouncement {
    /// Refuses more than [`MAX_LAN_ADDRESSES`] addresses, and a port no direct link listens on.
    ///
    /// # Errors
    /// [`ApiError::Invalid`], as the companion answers it.
    pub fn check(&self) -> Result<(), ApiError> {
        if self.addresses.len() > MAX_LAN_ADDRESSES {
            return Err(ApiError::Invalid {
                message: format!("at most {MAX_LAN_ADDRESSES} LAN addresses can be announced"),
            });
        }
        if !Slot::is_direct_port(self.port) {
            return Err(ApiError::Invalid {
                message: "the port is not one a direct link uses".to_owned(),
            });
        }
        Ok(())
    }
}

/// What the hub lets two devices send each other, which a direct path between them must keep to
/// (v0.3 Decision 4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairAccess {
    /// Everything between the two devices' own overlay addresses: the only rule hubs have today.
    All,
    /// A rule this build does not know, or none given. The pair must stay on the hub path, so a
    /// newer hub's stricter rule is never widened by an older agent.
    #[default]
    #[serde(other)]
    Unknown,
}

/// A peer that may be on the caller's LAN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectPeer {
    pub name: PeerName,
    pub host: HostNumber,
    /// The key that must answer the handshake.
    pub wg_public_key: WgPublicKey,
    #[serde(default)]
    pub access: PairAccess,
    /// The peer's addresses that may share a LAN with one of the caller's; no others are named.
    pub addresses: Vec<LanAddress>,
    pub port: NonZeroU16,
}

/// The peers the caller may try directly, all of them: a peer that is left out must go back to
/// the hub path at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectPeers {
    pub peers: Vec<DirectPeer>,
    /// Whether the hub offers this at all: `false` while its switch is off or it forwards nothing
    /// between devices, which an empty list alone does not tell from having no neighbours.
    #[serde(default = "offered_unless_said")]
    pub offered: bool,
}

const fn offered_unless_said() -> bool {
    true
}

/// Whether a hub takes part in LAN direct, by its last answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanDirectOffer {
    /// It names the peers that may share a LAN with this device.
    Offered,
    /// It is turned off there, or the hub forwards nothing between its devices.
    TurnedOff,
    /// The hub is older than the feature.
    TooOld,
}

/// Why this device cannot open its direct link, as far as its user can do something about it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LinkProblem {
    /// Linux has no `nft`, which limits what the link takes.
    NoNftables,
    /// Windows takes packets for more than this device's own address on the hub's adapter.
    ForwardsPackets,
    /// Anything else; the agent's log has the details.
    #[default]
    Other,
}

impl LinkProblem {
    /// What the apps show under "This device can't use the local network".
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::NoNftables => {
                "Install the nftables package. GrouPN tries again within 5 minutes."
            }
            Self::ForwardsPackets => {
                "Windows is set to pass on traffic that isn't for this device. Traffic between \
                 devices goes through the hub."
            }
            Self::Other => "The link couldn't be opened. GrouPN tries again within 5 minutes.",
        }
    }
}

/// LAN direct on one hub as the status shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubLanDirect {
    /// `None` while the hub was not asked: LAN direct is off on this device, the hub is not
    /// connected or did not answer yet, or this device is on no LAN.
    #[serde(default)]
    pub offer: Option<LanDirectOffer>,
    /// Why this device cannot open its direct link for this hub, as [`LinkProblem::sentence`]
    /// says it; `None` while nothing is wrong.
    #[serde(default)]
    pub problem: Option<String>,
    /// The overlay addresses of the peers whose traffic goes over the LAN now.
    #[serde(default)]
    pub peers: Vec<Ipv4Addr>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan(text: &str) -> LanAddress {
        text.parse().unwrap()
    }

    #[test]
    fn test_lan_address_takes_private_device_addresses_only() {
        for good in ["10.1.2.3/8", "172.16.0.1/12", "192.168.1.20/24"] {
            assert_eq!(lan(good).to_text(), good);
        }
        for bad in [
            "192.168.1.20",
            "192.168.1.0/24",
            "192.168.1.255/24",
            "192.168.1.20/31",
            "10.1.2.3/7",
            "203.0.113.7/24",
            "100.64.0.5/10",
            "169.254.1.2/16",
            "127.0.0.1/8",
            "fe80::1/64",
        ] {
            assert_eq!(bad.parse::<LanAddress>(), Err(LanAddressError), "{bad}");
        }
    }

    #[test]
    fn test_lan_address_stays_out_of_debug_and_errors() {
        let announcement = DirectAnnouncement {
            addresses: vec![lan("192.168.1.20/24")],
            port: NonZeroU16::new(51830).unwrap(),
        };
        assert!(!format!("{announcement:?}").contains("192.168"));
        let refused = serde_json::from_str::<LanAddress>("\"203.0.113.7/24\"").unwrap_err();
        assert!(!refused.to_string().contains("203.0"), "{refused}");
    }

    #[test]
    fn test_may_share_lan_is_the_same_from_either_side() {
        let cases = [
            ("192.168.1.20/24", "192.168.1.30/24", true),
            ("192.168.1.20/24", "192.168.2.30/24", false),
            ("192.168.1.20/16", "192.168.2.30/24", false),
            ("192.168.1.20/24", "192.168.1.20/24", false),
        ];
        for (one, other, expected) in cases {
            assert_eq!(lan(one).may_share_lan(&lan(other)), expected, "{one}");
            assert_eq!(lan(other).may_share_lan(&lan(one)), expected, "{other}");
        }
    }

    #[test]
    fn test_access_this_build_does_not_know_reads_as_unknown() {
        let peer = |access: &str| {
            let text = format!(
                r#"{{"name":"desk-01","host":11,"wg_public_key":"{}",{access}
                    "addresses":["192.168.1.20/24"],"port":51830,"added_later":1}}"#,
                WgPublicKey::from_bytes([7; 32])
            );
            serde_json::from_str::<DirectPeer>(&text).unwrap().access
        };
        assert_eq!(peer(r#""access":"all","#), PairAccess::All);
        assert_eq!(peer(r#""access":"tcp_only","#), PairAccess::Unknown);
        assert_eq!(peer(""), PairAccess::Unknown);
    }

    #[test]
    fn test_an_answer_that_does_not_say_whether_it_is_offered_reads_as_offered() {
        let read = |text| serde_json::from_str::<DirectPeers>(text).unwrap().offered;
        assert!(read(r#"{"peers":[]}"#));
        assert!(!read(r#"{"peers":[],"offered":false}"#));
    }

    #[test]
    fn test_check_refuses_too_many_addresses() {
        let announcement = |count: u8| DirectAnnouncement {
            addresses: (1..=count)
                .map(|host| LanAddress::new(Ipv4Addr::new(192, 168, 1, host), 24).unwrap())
                .collect(),
            port: NonZeroU16::new(51830).unwrap(),
        };
        assert_eq!(announcement(4).check(), Ok(()));
        assert!(matches!(
            announcement(5).check(),
            Err(ApiError::Invalid { .. })
        ));
    }

    #[test]
    fn test_check_refuses_a_port_no_direct_link_uses() {
        let announcement = |port| DirectAnnouncement {
            addresses: vec!["192.168.1.20/24".parse().unwrap()],
            port: NonZeroU16::new(port).unwrap(),
        };
        assert_eq!(announcement(51830).check(), Ok(()));
        assert_eq!(announcement(51837).check(), Ok(()));
        for port in [53, 51829, 51838] {
            assert!(matches!(
                announcement(port).check(),
                Err(ApiError::Invalid { .. })
            ));
        }
    }
}
