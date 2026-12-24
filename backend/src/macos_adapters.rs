//! The machine's network adapters as macOS lists them: each interface from `getifaddrs` (flags,
//! link address, IPv4 addresses) with the type SystemConfiguration gives it, and each active
//! network service's IPv4 state (its interface and router) in the service order, in; one
//! [`Found`] per interface out, with the id, the kind and the way out the agent's adapter rules
//! work from (v0.2 M3.3).
//!
//! macOS is read in `macos::adapters`; what only computes lives here, so its tests run on every
//! OS.
//!
//! - The id is the MAC address, unless the interface has none or another has the same one, when
//!   it is the name, as on Linux. macOS hides the hardware address from some processes behind
//!   `02:00:00:00:00:00`, which counts as none. Wi-Fi and cellular are named by their name: a
//!   private Wi-Fi address changes per network.
//! - The kind: loopback by its flag; Wi-Fi and cellular by their SystemConfiguration type;
//!   `utun`, `ipsec`, `ppp`, `gif`, `stf` and the PPP, IPSec and L2TP types are tunnels; bridges
//!   (VMs' shared networks), VLANs and Apple's peer-to-peer links (`awdl`, `llw`, `anpi`, `ap`,
//!   `vmenet`) are virtual; other Ethernet-like interfaces are wired.
//! - macOS ranks ways out by the service order, not by a route metric, so an interface's metric
//!   is its active service's place in that order, and its gateway that service's router. An
//!   interface with no active service, or one whose service has no router (a scoped default
//!   onto the link, which black-holes a bound connect), has no way out.

use std::{collections::HashSet, net::Ipv4Addr};

use shared::{AdapterId, AdapterKind};

use crate::found::{Found, lans};

/// Where a service missing from the order (a VPN's, say) is placed: after every ordered one.
const UNORDERED: u32 = 1000;
/// What macOS gives a process in place of a hardware address it hides from it: no address.
const HIDDEN_MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0];

const TUNNEL_PREFIXES: [&str; 6] = ["utun", "ipsec", "ppp", "gif", "stf", "tun"];
const VIRTUAL_PREFIXES: [&str; 7] = ["bridge", "vmenet", "vnic", "awdl", "llw", "anpi", "ap"];
const TUNNEL_TYPES: [&str; 4] = ["PPP", "IPSec", "L2TP", "PPTP"];
const MOBILE_DATA_TYPE: &str = "WWAN";
const WIRELESS_TYPES: [&str; 2] = ["IEEE80211", MOBILE_DATA_TYPE];
const VIRTUAL_TYPES: [&str; 2] = ["Bridge", "VLAN"];

/// One interface, as `getifaddrs` and SystemConfiguration list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRecord {
    pub index: u32,
    pub name: String,
    pub mac: Option<[u8; 6]>,
    pub loopback: bool,
    /// `IFF_UP` and `IFF_RUNNING`.
    pub up: bool,
    /// Each address with its prefix length.
    pub ipv4: Vec<(Ipv4Addr, u8)>,
    /// SystemConfiguration's type for the interface (`IEEE80211`, `Ethernet`, `Bridge`), when it
    /// knows the interface.
    pub sc_type: Option<String>,
}

/// One active network service's IPv4 state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRecord {
    /// Its `InterfaceName`.
    pub interface: String,
    pub router: Option<Ipv4Addr>,
    /// Its place in the service order, from 0; `None` when the order does not list it.
    pub order: Option<u32>,
}

/// Turns what macOS listed into adapters, in the order of their interface indexes.
pub fn assemble(mut links: Vec<LinkRecord>, services: &[ServiceRecord]) -> Vec<Found> {
    links.sort_by_key(|link| link.index);
    let shared = shared_macs(&links);
    links
        .into_iter()
        .filter_map(|link| {
            let kind = kind_of(&link);
            let id = adapter_id(&link, kind, &shared)?;
            let service = services
                .iter()
                .filter(|service| service.interface == link.name && service.router.is_some())
                .min_by_key(|service| service.order.unwrap_or(UNORDERED));
            Some(Found {
                index: link.index,
                id,
                kind,
                up: link.up,
                ipv4: link.ipv4.iter().map(|&(address, _)| address).collect(),
                lans: lans(
                    &link.ipv4,
                    link.sc_type.as_deref() == Some(MOBILE_DATA_TYPE),
                ),
                gateway: service.and_then(|service| service.router),
                metric: service.map(|service| service.order.unwrap_or(UNORDERED)),
                name: link.name,
            })
        })
        .collect()
}

fn usable_mac(link: &LinkRecord) -> Option<[u8; 6]> {
    link.mac
        .filter(|mac| *mac != HIDDEN_MAC && mac.iter().any(|&byte| byte != 0))
}

fn shared_macs(links: &[LinkRecord]) -> HashSet<[u8; 6]> {
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    for mac in links.iter().filter_map(usable_mac) {
        if !seen.insert(mac) {
            shared.insert(mac);
        }
    }
    shared
}

fn adapter_id(
    link: &LinkRecord,
    kind: AdapterKind,
    shared: &HashSet<[u8; 6]>,
) -> Option<AdapterId> {
    let own_mac = usable_mac(link).filter(|mac| !shared.contains(mac));
    let text = match own_mac.filter(|_| kind != AdapterKind::Wireless) {
        Some(mac) => mac.map(|byte| format!("{byte:02x}")).join(":"),
        None => link.name.clone(),
    };
    text.parse().ok()
}

fn kind_of(link: &LinkRecord) -> AdapterKind {
    let sc_type = link.sc_type.as_deref().unwrap_or_default();
    let prefixed = |prefixes: &[&str]| {
        let stem = link.name.trim_end_matches(|c: char| c.is_ascii_digit());
        prefixes.contains(&stem)
    };
    if link.loopback {
        AdapterKind::Loopback
    } else if WIRELESS_TYPES.contains(&sc_type) {
        AdapterKind::Wireless
    } else if TUNNEL_TYPES.contains(&sc_type) || prefixed(&TUNNEL_PREFIXES) {
        AdapterKind::Tunnel
    } else if VIRTUAL_TYPES.contains(&sc_type) || prefixed(&VIRTUAL_PREFIXES) {
        AdapterKind::Virtual
    } else {
        AdapterKind::Wired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIFI_MAC: [u8; 6] = [0x60, 0x3e, 0x5f, 0x5b, 0x8e, 0xe7];
    const DOCK_MAC: [u8; 6] = [0x60, 0x3e, 0x5f, 0x00, 0x00, 0x02];

    fn link(index: u32, name: &str, mac: Option<[u8; 6]>, sc_type: Option<&str>) -> LinkRecord {
        LinkRecord {
            index,
            name: name.to_owned(),
            mac,
            loopback: false,
            up: true,
            ipv4: vec![(Ipv4Addr::new(192, 168, 1, 10), 24)],
            sc_type: sc_type.map(str::to_owned),
        }
    }

    fn service(interface: &str, router: Option<[u8; 4]>, order: Option<u32>) -> ServiceRecord {
        ServiceRecord {
            interface: interface.to_owned(),
            router: router.map(Ipv4Addr::from),
            order,
        }
    }

    fn kind(name: &str, sc_type: Option<&str>) -> AdapterKind {
        kind_of(&link(1, name, None, sc_type))
    }

    #[test]
    fn test_the_mac_is_the_id_and_a_shared_or_missing_mac_falls_back_to_the_name() {
        let found = assemble(
            vec![
                link(7, "en7", Some(WIFI_MAC), Some("Ethernet")),
                link(9, "en5", Some(DOCK_MAC), Some("Ethernet")),
                link(10, "vlan0", Some(DOCK_MAC), Some("VLAN")),
                link(20, "utun3", None, None),
            ],
            &[],
        );

        assert_eq!(found[0].id.as_str(), "60:3e:5f:5b:8e:e7");
        assert_eq!(found[1].id.as_str(), "en5");
        assert_eq!(found[2].id.as_str(), "vlan0");
        assert_eq!(found[3].id.as_str(), "utun3");
    }

    #[test]
    fn test_wifi_and_cellular_are_named_by_their_name_whatever_their_mac() {
        let wifi_with = |mac| link(4, "en0", Some(mac), Some("IEEE80211"));
        let home = assemble(
            vec![
                wifi_with(WIFI_MAC),
                link(6, "pdp_ip0", Some(DOCK_MAC), Some("WWAN")),
            ],
            &[],
        );
        let elsewhere = assemble(vec![wifi_with([0x0e, 0x96, 0x27, 0, 0, 1])], &[]);

        assert_eq!(home[0].id.as_str(), "en0");
        assert_eq!(elsewhere[0].id, home[0].id);
        assert_eq!(home[1].id.as_str(), "pdp_ip0");
        assert_eq!(home[0].lans, ["192.168.1.10/24".parse().unwrap()]);
        assert!(home[1].lans.is_empty(), "mobile data is no LAN");
    }

    #[test]
    fn test_a_hidden_hardware_address_counts_as_none_and_is_not_shared() {
        let found = assemble(
            vec![
                link(4, "en0", Some(HIDDEN_MAC), Some("IEEE80211")),
                link(9, "en5", Some(HIDDEN_MAC), Some("Ethernet")),
                link(11, "en7", Some(DOCK_MAC), Some("Ethernet")),
            ],
            &[],
        );

        assert_eq!(found[0].id.as_str(), "en0");
        assert_eq!(found[1].id.as_str(), "en5");
        assert_eq!(found[2].id.as_str(), "60:3e:5f:00:00:02");
    }

    #[test]
    fn test_kinds_come_from_the_type_and_the_name() {
        assert_eq!(kind("en0", Some("IEEE80211")), AdapterKind::Wireless);
        assert_eq!(kind("en7", Some("Ethernet")), AdapterKind::Wired);
        assert_eq!(kind("en12", None), AdapterKind::Wired);
        assert_eq!(kind("pdp_ip0", Some("WWAN")), AdapterKind::Wireless);
        assert_eq!(kind("utun4", None), AdapterKind::Tunnel);
        assert_eq!(kind("ipsec0", None), AdapterKind::Tunnel);
        assert_eq!(kind("ppp0", Some("PPP")), AdapterKind::Tunnel);
        assert_eq!(kind("bridge100", Some("Bridge")), AdapterKind::Virtual);
        assert_eq!(kind("vmenet0", None), AdapterKind::Virtual);
        assert_eq!(kind("awdl0", None), AdapterKind::Virtual);
        assert_eq!(kind("llw0", None), AdapterKind::Virtual);
        assert_eq!(kind("anpi1", None), AdapterKind::Virtual);
    }

    #[test]
    fn test_the_loopback_is_found_by_its_flag() {
        let mut lo = link(1, "lo0", None, None);
        lo.loopback = true;

        assert_eq!(kind_of(&lo), AdapterKind::Loopback);
    }

    #[test]
    fn test_the_way_out_is_the_active_services_router_and_its_place_in_the_order() {
        let found = assemble(
            vec![
                link(4, "en0", Some(WIFI_MAC), Some("IEEE80211")),
                link(9, "en5", Some(DOCK_MAC), Some("Ethernet")),
            ],
            &[
                service("en0", Some([10, 151, 128, 1]), Some(2)),
                service("en5", Some([192, 168, 1, 1]), Some(0)),
            ],
        );

        assert_eq!(found[0].gateway, Some(Ipv4Addr::new(10, 151, 128, 1)));
        assert_eq!(found[0].metric, Some(2));
        assert_eq!(found[1].gateway, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(found[1].metric, Some(0));
    }

    #[test]
    fn test_no_active_service_or_one_without_a_router_is_no_way_out() {
        let found = assemble(
            vec![
                link(4, "en0", Some(WIFI_MAC), Some("IEEE80211")),
                link(30, "bridge100", None, Some("Bridge")),
            ],
            &[service("en0", None, Some(0))],
        );

        assert_eq!(found[0].gateway, None);
        assert_eq!(found[0].metric, None);
        assert_eq!(found[1].gateway, None);
    }

    #[test]
    fn test_a_service_outside_the_order_comes_after_every_ordered_one() {
        let found = assemble(
            vec![link(20, "utun4", None, None)],
            &[service("utun4", Some([100, 100, 100, 100]), None)],
        );

        assert_eq!(found[0].metric, Some(UNORDERED));
    }

    #[test]
    fn test_interfaces_come_out_in_index_order_with_their_state() {
        let mut down = link(9, "en5", Some(DOCK_MAC), Some("Ethernet"));
        down.up = false;

        let found = assemble(vec![down, link(4, "en0", Some(WIFI_MAC), None)], &[]);

        assert_eq!(found[0].name, "en0");
        assert!(!found[1].up);
    }
}
