//! What one WireGuard link of this device is made of (v0.3 M2.1): the slot that names it and
//! gives it its wgframe port, and the [`LinkSpec`] a platform brings it up from. A hub's link has
//! the hub as its one peer; Phase 3's direct link to LAN peers is a link of the same shape.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddrV4},
    num::NonZeroU16,
};

use serde::{Deserialize, Serialize};

use crate::{
    ClientProfile, Ipv4Network, Overlay, ValidationError, WgPrivateKey, WgPublicKey,
    method::LOCAL_FRAME_UDP_PORT,
};

/// Seconds between keepalives to the hub, as gen.py's confs have it.
pub const HUB_KEEPALIVE_SECS: u16 = 25;

/// The UDP port of the first slot's LAN direct link (v0.3 M0.2); slot n listens n ports above it.
pub const LAN_DIRECT_PORT: NonZeroU16 = NonZeroU16::new(51830).unwrap();

/// The MTU of a LAN direct link: what fits a 1500-byte Ethernet frame with WireGuard's headers.
/// The hub's link can be far larger, since its packets travel in a stream.
pub const LAN_DIRECT_MTU: u16 = 1420;

/// Which of this device's hub links a profile uses: its link name, its wgframe port and, on
/// Windows, its adapter. Slot 0 is the one 0.2.x used, so an upgraded device keeps its link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot(u8);

impl Slot {
    /// The slot 0.2.x used for its one profile.
    pub const FIRST: Self = Self(0);
    /// How many hub links a device holds at once: wgframe ports 51821-51828, clear of the LAN
    /// direct port (51830, v0.3 M0.2).
    pub const COUNT: u8 = 8;

    /// The slot numbered `index`.
    ///
    /// # Errors
    /// [`ValidationError::Slot`] past [`Self::COUNT`].
    pub const fn new(index: u8) -> Result<Self, ValidationError> {
        if index < Self::COUNT {
            Ok(Self(index))
        } else {
            Err(ValidationError::Slot(index))
        }
    }

    /// Every slot, the first first.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).map(Self)
    }

    /// The slot's number.
    pub const fn index(self) -> u8 {
        self.0
    }

    /// The loopback UDP port of the slot's wgframe, its link's peer endpoint.
    pub const fn frame_port(self) -> u16 {
        LOCAL_FRAME_UDP_PORT + self.0 as u16
    }

    /// The slot's wgframe endpoint on loopback.
    pub const fn frame_endpoint(self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.frame_port())
    }

    /// The UDP port of the slot's LAN direct link: each hub knows this device by another key, so
    /// each has a link of its own.
    pub const fn direct_port(self) -> NonZeroU16 {
        LAN_DIRECT_PORT.saturating_add(self.0 as u16)
    }

    /// Whether `port` is some slot's [`Self::direct_port`]. A device sends to the port a peer
    /// announced, so any other port could aim it at another service on the LAN.
    pub fn is_direct_port(port: NonZeroU16) -> bool {
        Self::all().any(|slot| slot.direct_port() == port)
    }

    /// The first slot not in `taken`; `None` when every slot is.
    pub fn first_free(taken: impl IntoIterator<Item = Self>) -> Option<Self> {
        let taken: Vec<Self> = taken.into_iter().collect();
        Self::all().find(|slot| !taken.contains(slot))
    }
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for Slot {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0)
    }
}

impl<'de> Deserialize<'de> for Slot {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let index = u8::deserialize(deserializer)?;
        Self::new(index).map_err(serde::de::Error::custom)
    }
}

/// One WireGuard peer of a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSpec {
    pub public_key: WgPublicKey,
    pub endpoint: SocketAddrV4,
    /// The addresses the peer may send from, and that are sent to it.
    pub allowed: Vec<Ipv4Network>,
    pub keepalive_secs: Option<u16>,
}

impl PeerSpec {
    /// A LAN peer of a direct link (v0.3 M3.2): reached at `endpoint` and allowed its own overlay
    /// address and nothing else. It has no keepalive, since the agent's probes do its work.
    pub fn direct(public_key: WgPublicKey, endpoint: SocketAddrV4, address: Ipv4Addr) -> Self {
        Self {
            public_key,
            endpoint,
            allowed: vec![Ipv4Network::from_canonical_parts(address, 32)],
            keepalive_secs: None,
        }
    }
}

/// Everything a platform needs to bring one WireGuard link up. It holds the private key, which
/// `Debug` redacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpec {
    pub private_key: WgPrivateKey,
    /// This device's address on the link, in `overlay`.
    pub address: Ipv4Addr,
    pub overlay: Overlay,
    pub mtu: u16,
    pub peers: Vec<PeerSpec>,
    /// The networks routed into the link besides the overlay, which the address' own prefix
    /// covers: the subnets other nodes publish.
    pub subnets: Vec<Ipv4Network>,
    /// The hosts whose routes are capped at `capped_mtu`: the phones on the overlay.
    pub capped: Vec<Ipv4Addr>,
    pub capped_mtu: u16,
    /// Whether this device publishes subnets of its own, so the OS must forward for it.
    pub forwards: bool,
}

impl LinkSpec {
    /// The link to `profile`'s hub in `slot`: the hub as the one peer, at the slot's wgframe
    /// port, allowed the overlay and every published subnet.
    pub fn hub(profile: &ClientProfile, slot: Slot) -> Self {
        let overlay = profile.overlay;
        Self {
            private_key: profile.wg_private_key.clone(),
            address: profile.address(),
            overlay,
            mtu: profile.node_mtu,
            peers: vec![PeerSpec {
                public_key: profile.server.wg_public_key,
                endpoint: slot.frame_endpoint(),
                allowed: profile.lan_routes.clone(),
                keepalive_secs: Some(HUB_KEEPALIVE_SECS),
            }],
            subnets: profile
                .lan_routes
                .iter()
                .copied()
                .filter(|network| *network != overlay.network())
                .collect(),
            capped: profile
                .app_hosts
                .iter()
                .map(|host| host.address(overlay))
                .collect(),
            capped_mtu: profile.app_mtu,
            forwards: !profile.peer.subnets().is_empty(),
        }
    }

    /// The direct link to LAN `peers` of `profile`'s hub (v0.3 M3.2): this device's own key and
    /// address, and no route of its own, since a peer's traffic goes through it only while the
    /// peer answers there.
    pub fn direct(profile: &ClientProfile, peers: Vec<PeerSpec>) -> Self {
        Self {
            private_key: profile.wg_private_key.clone(),
            address: profile.address(),
            overlay: profile.overlay,
            mtu: LAN_DIRECT_MTU,
            peers,
            subnets: Vec::new(),
            capped: profile
                .app_hosts
                .iter()
                .map(|host| host.address(profile.overlay))
                .collect(),
            capped_mtu: profile.app_mtu,
            forwards: false,
        }
    }

    /// The same link without the subnets `taken` by a link already up, so two hubs never route
    /// one network.
    #[must_use]
    pub fn without_subnets(mut self, taken: &[Ipv4Network]) -> Self {
        self.subnets
            .retain(|network| !taken.iter().any(|other| other.overlaps(network)));
        self
    }

    /// The link's first peer, which is the hub on a hub's link.
    pub fn first_peer(&self) -> Option<&PeerSpec> {
        self.peers.first()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DeviceKind, HostNumber, Peer, RealityPublicKey, ServerEndpoint, ShortId, VlessUuid,
    };

    fn profile(overlay: Overlay, subnets: &[&str]) -> ClientProfile {
        let mut lan_routes = vec![overlay.network()];
        lan_routes.extend(
            subnets
                .iter()
                .map(|subnet| subnet.parse::<Ipv4Network>().unwrap()),
        );
        ClientProfile {
            peer: Peer::new(
                "desk-01".parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(22).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            wg_private_key: WgPrivateKey::from_bytes([1; 32]),
            vless_uuid: VlessUuid::from_bytes([2; 16]),
            server: ServerEndpoint {
                address: Ipv4Addr::new(198, 51, 100, 10),
                reality_sni: "www.example.com".parse().unwrap(),
                reality_public_key: RealityPublicKey::from_bytes([3; 32]),
                short_id: "0123456789abcdef".parse::<ShortId>().unwrap(),
                wg_public_key: WgPublicKey::from_bytes([4; 32]),
                reality_port: 443,
            },
            cdn: None,
            lan_routes,
            app_hosts: vec![HostNumber::new(23).unwrap()],
            node_mtu: 60000,
            app_mtu: 9000,
            overlay,
        }
    }

    #[test]
    fn test_slot_ports_follow_the_first_and_stop_before_the_lan_direct_port() {
        assert_eq!(Slot::FIRST.frame_port(), LOCAL_FRAME_UDP_PORT);
        assert_eq!(Slot::new(7).unwrap().frame_port(), 51828);
        assert_eq!(Slot::FIRST.direct_port().get(), 51830);
        assert_eq!(Slot::new(7).unwrap().direct_port().get(), 51837);
        assert_eq!(Slot::new(8), Err(ValidationError::Slot(8)));
        assert_eq!(Slot::all().count(), 8);
    }

    #[test]
    fn test_only_the_slots_own_ports_are_direct_ports() {
        let is_direct = |port| Slot::is_direct_port(NonZeroU16::new(port).unwrap());
        assert!(is_direct(51830) && is_direct(51837));
        assert!(!is_direct(51829) && !is_direct(51838) && !is_direct(53));
    }

    #[test]
    fn test_first_free_skips_taken_slots_and_runs_out() {
        let taken = [Slot::FIRST, Slot::new(2).unwrap()];
        assert_eq!(Slot::first_free(taken), Some(Slot::new(1).unwrap()));
        assert_eq!(Slot::first_free(Slot::all()), None);
    }

    #[test]
    fn test_slot_reads_back_as_its_number_and_refuses_one_past_the_last() {
        let slot: Slot = serde_json::from_str("3").unwrap();
        assert_eq!(slot.index(), 3);
        assert_eq!(serde_json::to_string(&slot).unwrap(), "3");
        assert!(serde_json::from_str::<Slot>("8").is_err());
    }

    #[test]
    fn test_hub_link_has_the_hub_at_the_slots_port_and_the_profiles_routes() {
        let overlay = Overlay::new("10.67.0.0/24".parse().unwrap()).unwrap();
        let profile = profile(overlay, &["192.168.50.0/24"]);
        let link = LinkSpec::hub(&profile, Slot::new(1).unwrap());

        assert_eq!(link.address, Ipv4Addr::new(10, 67, 0, 22));
        assert_eq!(link.subnets, vec!["192.168.50.0/24".parse().unwrap()]);
        assert_eq!(link.capped, vec![Ipv4Addr::new(10, 67, 0, 23)]);
        let hub = link.first_peer().unwrap();
        assert_eq!(hub.endpoint, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 51822));
        assert_eq!(hub.allowed, profile.lan_routes);
        assert_eq!(hub.public_key, profile.server.wg_public_key);
        assert!(!link.forwards);
    }

    #[test]
    fn test_direct_link_routes_nothing_and_allows_a_peer_its_own_address_only() {
        let profile = profile(Overlay::DEFAULT, &["192.168.50.0/24"]);
        let lan = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 30), 51830);
        let address = Ipv4Addr::new(10, 66, 0, 12);
        let peer = PeerSpec::direct(WgPublicKey::from_bytes([7; 32]), lan, address);

        let link = LinkSpec::direct(&profile, vec![peer]);

        assert_eq!(link.private_key, profile.wg_private_key);
        assert_eq!(link.address, profile.address());
        assert_eq!(link.mtu, 1420);
        assert!(link.subnets.is_empty() && !link.forwards);
        let peer = link.first_peer().unwrap();
        assert_eq!(peer.allowed, vec!["10.66.0.12/32".parse().unwrap()]);
        assert_eq!((peer.endpoint, peer.keepalive_secs), (lan, None));
    }

    #[test]
    fn test_subnets_another_link_routes_are_left_out() {
        let profile = profile(Overlay::DEFAULT, &["192.168.50.0/24", "172.20.0.0/16"]);
        let taken = ["192.168.0.0/16".parse().unwrap()];

        let link = LinkSpec::hub(&profile, Slot::FIRST).without_subnets(&taken);

        assert_eq!(link.subnets, vec!["172.20.0.0/16".parse().unwrap()]);
    }
}
