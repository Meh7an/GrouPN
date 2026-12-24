//! One network adapter as an OS source reports it, and what can be told from that alone: whether
//! it can carry traffic, and whether it is one the agent must not choose by itself.

use std::net::Ipv4Addr;

use shared::{AdapterId, AdapterKind, AdapterSkip, Overlay, direct::LanAddress};

/// The router's TUN and FakeIP ranges, inside `198.18.0.0/15`.
const ROUTER_NETWORK: (Ipv4Addr, u8) = (Ipv4Addr::new(198, 18, 0, 0), 15);
/// Tailscale's addresses come from the shared address space, `100.64.0.0/10`.
const SHARED_SPACE: (Ipv4Addr, u8) = (Ipv4Addr::new(100, 64, 0, 0), 10);

/// Whose tunnel an adapter is, when it is GrouPN's own or Tailscale's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Groupn,
    Tailscale,
}

/// An adapter at one moment: what the OS shows, nothing the rules say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// What survives a reboot and a rename: the GUID on Windows, else the MAC, else the name.
    pub id: AdapterId,
    /// What a socket is bound by: the interface index.
    pub index: u32,
    pub name: String,
    pub kind: AdapterKind,
    /// Up with a link: a cable, or an association.
    pub up: bool,
    pub ipv4: Vec<Ipv4Addr>,
    /// The private addresses among them with their subnets; none on mobile data.
    pub lans: Vec<LanAddress>,
    /// The gateway of this adapter's IPv4 default route.
    pub gateway: Option<Ipv4Addr>,
    /// The default route's metric as the OS ranks it; lower is preferred.
    pub metric: Option<u32>,
}

impl Adapter {
    /// Whose tunnel or virtual adapter this is. A name that says so settles it; otherwise a
    /// tunnel or virtual adapter holding an address of the hub's `overlay`, the router's ranges
    /// or the shared space (Tailscale's) is. A wired adapter in the shared space, such as a
    /// carrier's NAT, is no Tailscale.
    pub fn owner(&self, overlay: Overlay) -> Option<Owner> {
        let name = self.name.to_ascii_lowercase();
        let virtual_adapter = matches!(self.kind, AdapterKind::Tunnel | AdapterKind::Virtual);
        let holds =
            |network| virtual_adapter && self.ipv4.iter().any(|&address| inside(address, network));
        if name.contains("groupn")
            || (virtual_adapter && self.ipv4.iter().any(|&address| overlay.contains(address)))
            || holds(ROUTER_NETWORK)
        {
            Some(Owner::Groupn)
        } else if name.contains("tailscale") || holds(SHARED_SPACE) {
            Some(Owner::Tailscale)
        } else {
            None
        }
    }

    /// Whether the adapter can carry traffic as it is, and if not, why: no loopback, a link, an
    /// IPv4 address and a default route. A macOS scoped default, which has no gateway, does not
    /// count: a connect bound to it is black-holed instead of failing.
    pub fn readiness(&self) -> Result<(), AdapterSkip> {
        if self.kind == AdapterKind::Loopback {
            Err(AdapterSkip::Loopback)
        } else if !self.up {
            Err(AdapterSkip::LinkDown)
        } else if self.ipv4.is_empty() {
            Err(AdapterSkip::NoAddress)
        } else if self.gateway.is_none() {
            Err(AdapterSkip::NoDefaultRoute)
        } else {
            Ok(())
        }
    }

    /// Why the agent must not choose this adapter by itself even when it is ready: a tunnel or a
    /// virtual adapter could loop the outer socket back into a tunnel, or carry it to a VM.
    pub fn protection(&self, overlay: Overlay) -> Option<AdapterSkip> {
        match (self.owner(overlay), self.kind) {
            (Some(Owner::Groupn), _) => Some(AdapterSkip::GroupnTunnel),
            (Some(Owner::Tailscale), _) => Some(AdapterSkip::Tailscale),
            (None, AdapterKind::Tunnel) => Some(AdapterSkip::Vpn),
            (None, AdapterKind::Virtual) => Some(AdapterSkip::Virtual),
            (None, AdapterKind::Wired | AdapterKind::Wireless | AdapterKind::Loopback) => None,
        }
    }
}

fn inside(address: Ipv4Addr, (network, prefix): (Ipv4Addr, u8)) -> bool {
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
    u32::from(address) & mask == u32::from(network) & mask
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::testing::adapter;

    #[test]
    fn test_a_plain_wired_adapter_is_ready_and_unowned() {
        let wired = adapter("eth0", AdapterKind::Wired);

        assert_eq!(wired.readiness(), Ok(()));
        assert_eq!(wired.owner(Overlay::DEFAULT), None);
        assert_eq!(wired.protection(Overlay::DEFAULT), None);
    }

    #[test]
    fn test_readiness_says_what_is_missing_in_order() {
        let mut eth = adapter("eth0", AdapterKind::Wired);
        eth.gateway = None;
        assert_eq!(eth.readiness(), Err(AdapterSkip::NoDefaultRoute));
        eth.ipv4.clear();
        assert_eq!(eth.readiness(), Err(AdapterSkip::NoAddress));
        eth.up = false;
        assert_eq!(eth.readiness(), Err(AdapterSkip::LinkDown));
        eth.kind = AdapterKind::Loopback;
        assert_eq!(eth.readiness(), Err(AdapterSkip::Loopback));
    }

    #[test]
    fn test_tailscale_is_known_by_name_or_by_the_shared_space_on_a_tunnel() {
        let mut named = adapter("Tailscale", AdapterKind::Tunnel);
        named.ipv4.clear();
        let mut by_address = adapter("utun4", AdapterKind::Tunnel);
        by_address.ipv4 = vec![Ipv4Addr::new(100, 100, 7, 1)];

        assert_eq!(named.owner(Overlay::DEFAULT), Some(Owner::Tailscale));
        assert_eq!(by_address.owner(Overlay::DEFAULT), Some(Owner::Tailscale));
        assert_eq!(
            by_address.protection(Overlay::DEFAULT),
            Some(AdapterSkip::Tailscale)
        );
    }

    #[test]
    fn test_a_wired_adapter_in_the_shared_space_is_no_tailscale() {
        let mut carrier = adapter("eth0", AdapterKind::Wired);
        carrier.ipv4 = vec![Ipv4Addr::new(100, 72, 3, 9)];

        assert_eq!(carrier.owner(Overlay::DEFAULT), None);
        assert_eq!(carrier.protection(Overlay::DEFAULT), None);
    }

    #[test]
    fn test_groupns_own_tun_is_known_by_name_or_by_the_overlay_and_router_ranges() {
        let mut named = adapter("GrouPN Router", AdapterKind::Virtual);
        named.ipv4 = vec![Ipv4Addr::new(192, 168, 9, 1)];
        let mut router = adapter("utun5", AdapterKind::Tunnel);
        router.ipv4 = vec![Ipv4Addr::new(198, 19, 0, 1)];
        let mut overlay = adapter("wg0", AdapterKind::Tunnel);
        overlay.ipv4 = vec![Ipv4Addr::new(10, 66, 0, 21)];

        for own in [named, router, overlay] {
            assert_eq!(
                own.owner(Overlay::DEFAULT),
                Some(Owner::Groupn),
                "{}",
                own.name
            );
            assert_eq!(
                own.protection(Overlay::DEFAULT),
                Some(AdapterSkip::GroupnTunnel)
            );
        }
    }

    #[test]
    fn test_a_hubs_own_overlay_marks_its_tunnel_as_groupns() {
        let own: Overlay = "10.67.0.0/24".parse().unwrap();
        let mut utun = adapter("utun6", AdapterKind::Tunnel);
        utun.ipv4 = vec![Ipv4Addr::new(10, 67, 0, 21)];

        assert_eq!(utun.owner(own), Some(Owner::Groupn));
        assert_eq!(utun.owner(Overlay::DEFAULT), None);
        assert_eq!(utun.protection(Overlay::DEFAULT), Some(AdapterSkip::Vpn));
    }

    #[test]
    fn test_other_tunnels_and_virtual_adapters_are_protected_by_their_kind() {
        let mut wireguard = adapter("wg-other", AdapterKind::Tunnel);
        wireguard.ipv4 = vec![Ipv4Addr::new(10, 9, 0, 2)];
        let docker = adapter("docker0", AdapterKind::Virtual);

        assert_eq!(wireguard.owner(Overlay::DEFAULT), None);
        assert_eq!(
            wireguard.protection(Overlay::DEFAULT),
            Some(AdapterSkip::Vpn)
        );
        assert_eq!(
            docker.protection(Overlay::DEFAULT),
            Some(AdapterSkip::Virtual)
        );
    }
}
