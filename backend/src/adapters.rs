//! The machine's network adapters as the Linux kernel lists them: links, IPv4 addresses and
//! IPv4 default routes in, one [`Found`] per link out, with the id, the kind and the default
//! route the agent's adapter rules work from (v0.2 M3.3).
//!
//! The kernel is read in `linux::adapters`; what only computes lives here, so its tests run on
//! every OS.
//!
//! - The id is the MAC address, unless the link has none or another link has the same one (a
//!   VLAN, a bridge over its port, a bond and its slaves share MACs), when it is the name. A
//!   wireless link is named by its name: its MAC is often a private one per network.
//! - The kind comes from the link's `IFLA_INFO_KIND`, then from what is behind it in sysfs: a
//!   wireless link is wireless, one with a device is wired, Ethernet framing with no device
//!   (a veth, a macvlan) is virtual, and any other framing is a tunnel.
//! - A link's default route is its lowest-metric unicast `0.0.0.0/0` route in the main table.
//!   GrouPN's own policy tables (4750-4753) hold default routes too, and none of them is the
//!   machine's way out.

use std::{collections::HashSet, net::Ipv4Addr};

use shared::{AdapterId, AdapterKind};

pub use crate::found::Found;
use crate::found::lans;

/// The main routing table.
pub const MAIN_TABLE: u32 = 254;
const ARPHRD_ETHER: u16 = 1;
const ARPHRD_LOOPBACK: u16 = 772;

/// Link kinds whose traffic enters a tunnel, whatever framing they have.
const TUNNEL_KINDS: [&str; 14] = [
    "wireguard",
    "tun",
    "ipip",
    "sit",
    "gre",
    "gretap",
    "ip6gre",
    "ip6gretap",
    "ip6tnl",
    "vti",
    "vti6",
    "geneve",
    "vxlan",
    "xfrm",
];
/// Link kinds that are software only: a container's or a VM's network, a split of another link.
const VIRTUAL_KINDS: [&str; 14] = [
    "veth", "bridge", "vlan", "macvlan", "macvtap", "ipvlan", "ipvtap", "dummy", "ifb", "vrf",
    "macsec", "netkit", "vcan", "nlmon",
];
/// Link kinds that join real links into the machine's uplink.
const AGGREGATE_KINDS: [&str; 2] = ["bond", "team"];

/// One link, as the kernel reports it plus what sysfs says is behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRecord {
    pub index: u32,
    pub name: String,
    /// The hardware address when it is six bytes long.
    pub mac: Option<[u8; 6]>,
    /// The `ARPHRD_*` type.
    pub link_type: u16,
    /// `IFLA_INFO_KIND`: `veth`, `bridge`, `tun`, `wireguard`; none for a physical link.
    pub info_kind: Option<String>,
    /// `IFF_UP` and `IFF_RUNNING`: administratively up with a carrier (operstate up or unknown).
    pub up: bool,
    /// `/sys/class/net/<name>/device` exists: a PCI, USB or virtio device is behind the link.
    pub has_device: bool,
    /// `/sys/class/net/<name>/wireless` or `phy80211` exists.
    pub wireless: bool,
    /// `/sys/class/net/<name>/uevent` says `DEVTYPE=wwan`: a mobile data modem.
    pub mobile_data: bool,
}

/// One IPv4 address a link holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressRecord {
    pub index: u32,
    pub address: Ipv4Addr,
    pub prefix_len: u8,
}

/// One IPv4 route, whichever table it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRecord {
    pub table: u32,
    pub destination_len: u8,
    pub unicast: bool,
    /// The outgoing link.
    pub index: u32,
    pub gateway: Option<Ipv4Addr>,
    pub metric: u32,
}

/// What one read of the kernel gives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Records {
    pub links: Vec<LinkRecord>,
    pub addresses: Vec<AddressRecord>,
    pub routes: Vec<RouteRecord>,
}

/// Turns what the kernel listed into adapters, in the order of their link indexes.
pub fn assemble(records: Records) -> Vec<Found> {
    let Records {
        mut links,
        addresses,
        routes,
    } = records;
    links.sort_by_key(|link| link.index);
    let shared = shared_macs(&links);
    links
        .into_iter()
        .filter_map(|link| {
            let kind = kind_of(&link);
            let id = adapter_id(&link, kind, &shared)?;
            let default = default_route(&routes, link.index);
            let own: Vec<(Ipv4Addr, u8)> = addresses
                .iter()
                .filter(|record| record.index == link.index)
                .map(|record| (record.address, record.prefix_len))
                .collect();
            Some(Found {
                index: link.index,
                id,
                kind,
                up: link.up,
                ipv4: own.iter().map(|&(address, _)| address).collect(),
                lans: lans(&own, link.mobile_data),
                gateway: default.map(|route| route.gateway.unwrap_or(Ipv4Addr::UNSPECIFIED)),
                metric: default.map(|route| route.metric),
                name: link.name,
            })
        })
        .collect()
}

fn usable_mac(link: &LinkRecord) -> Option<[u8; 6]> {
    link.mac.filter(|mac| mac.iter().any(|&byte| byte != 0))
}

/// The hardware addresses that more than one link has.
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

/// The link's MAC as text when it is its own, else its name. A wireless link's MAC often changes
/// per network, so its name is its id. `None` for a name that is no valid id, which the kernel
/// never gives.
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
    if link.link_type == ARPHRD_LOOPBACK {
        return AdapterKind::Loopback;
    }
    if let Some(kind) = link.info_kind.as_deref() {
        if TUNNEL_KINDS.contains(&kind) {
            return AdapterKind::Tunnel;
        }
        if VIRTUAL_KINDS.contains(&kind) {
            return AdapterKind::Virtual;
        }
        if AGGREGATE_KINDS.contains(&kind) {
            return AdapterKind::Wired;
        }
    }
    if link.wireless {
        AdapterKind::Wireless
    } else if link.has_device {
        AdapterKind::Wired
    } else if link.link_type == ARPHRD_ETHER {
        AdapterKind::Virtual
    } else {
        AdapterKind::Tunnel
    }
}

/// The link's lowest-metric default route in the main table; of two at one metric, the one the
/// kernel listed first, which is the older.
fn default_route(routes: &[RouteRecord], index: u32) -> Option<&RouteRecord> {
    routes
        .iter()
        .filter(|route| {
            route.index == index
                && route.table == MAIN_TABLE
                && route.destination_len == 0
                && route.unicast
        })
        .min_by_key(|route| route.metric)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ETH_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0xab, 0xcd, 0x01];
    const WIFI_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0xab, 0xcd, 0x02];

    fn link(index: u32, name: &str, mac: Option<[u8; 6]>) -> LinkRecord {
        LinkRecord {
            index,
            name: name.to_owned(),
            mac,
            link_type: ARPHRD_ETHER,
            info_kind: None,
            up: true,
            has_device: true,
            wireless: false,
            mobile_data: false,
        }
    }

    fn address(index: u32, last: u8) -> AddressRecord {
        AddressRecord {
            index,
            address: Ipv4Addr::new(192, 168, 1, last),
            prefix_len: 24,
        }
    }

    fn default(index: u32, metric: u32) -> RouteRecord {
        RouteRecord {
            table: MAIN_TABLE,
            destination_len: 0,
            unicast: true,
            index,
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
            metric,
        }
    }

    fn one(link: LinkRecord) -> Found {
        let records = Records {
            links: vec![link],
            ..Records::default()
        };
        assemble(records).remove(0)
    }

    fn kind(link: LinkRecord) -> AdapterKind {
        one(link).kind
    }

    #[test]
    fn test_a_links_own_mac_is_its_id_in_lower_case_hex() {
        let found = one(link(
            2,
            "enp0s5",
            Some([0xAA, 0xBB, 0x0C, 0xDD, 0xEE, 0x0F]),
        ));

        assert_eq!(found.id.as_str(), "aa:bb:0c:dd:ee:0f");
        assert_eq!(found.name, "enp0s5");
    }

    #[test]
    fn test_a_link_with_no_mac_or_a_zero_mac_is_named_by_its_name() {
        let none = one(link(3, "tun0", None));
        let zero = one(link(4, "dummy0", Some([0; 6])));

        assert_eq!(none.id.as_str(), "tun0");
        assert_eq!(zero.id.as_str(), "dummy0");
    }

    #[test]
    fn test_links_that_share_a_mac_all_fall_back_to_their_names() {
        let records = Records {
            links: vec![
                link(2, "eth0", Some(ETH_MAC)),
                link(5, "eth0.100", Some(ETH_MAC)),
                link(6, "br0", Some(ETH_MAC)),
                link(3, "wlan0", Some(WIFI_MAC)),
            ],
            ..Records::default()
        };

        let ids: Vec<String> = assemble(records)
            .into_iter()
            .map(|found| found.id.to_string())
            .collect();

        assert_eq!(ids, ["eth0", "52:54:00:ab:cd:02", "eth0.100", "br0"]);
    }

    #[test]
    fn test_a_mac_that_stops_being_shared_is_the_id_again() {
        let shared = Records {
            links: vec![
                link(2, "eth0", Some(ETH_MAC)),
                link(5, "eth0.100", Some(ETH_MAC)),
            ],
            ..Records::default()
        };
        let alone = Records {
            links: vec![link(2, "eth0", Some(ETH_MAC))],
            ..Records::default()
        };

        assert_eq!(assemble(shared)[0].id.as_str(), "eth0");
        assert_eq!(assemble(alone)[0].id.as_str(), "52:54:00:ab:cd:01");
    }

    #[test]
    fn test_adapters_come_out_in_the_order_of_their_indexes() {
        let records = Records {
            links: vec![link(7, "c", None), link(2, "a", None), link(4, "b", None)],
            ..Records::default()
        };

        let found: Vec<(u32, String)> = assemble(records)
            .into_iter()
            .map(|found| (found.index, found.name))
            .collect();

        let expected = [(2, "a"), (4, "b"), (7, "c")];
        assert_eq!(
            found,
            expected.map(|(index, name)| (index, name.to_owned()))
        );
    }

    #[test]
    fn test_a_physical_link_is_wired_and_a_wireless_one_is_wireless() {
        let wireless = LinkRecord {
            wireless: true,
            ..link(3, "wlan0", Some(WIFI_MAC))
        };

        assert_eq!(kind(link(2, "enp0s5", Some(ETH_MAC))), AdapterKind::Wired);
        assert_eq!(kind(wireless), AdapterKind::Wireless);
    }

    #[test]
    fn test_a_wireless_link_is_named_by_its_name_whatever_its_mac() {
        let wireless = |mac| LinkRecord {
            wireless: true,
            ..link(3, "wlp2s0", Some(mac))
        };

        let home = one(wireless(WIFI_MAC));
        let elsewhere = one(wireless([0x3a, 0x11, 0x22, 0x33, 0x44, 0x55]));

        assert_eq!(home.id.as_str(), "wlp2s0");
        assert_eq!(elsewhere.id, home.id);
        assert_eq!(
            one(link(2, "enp0s5", Some(ETH_MAC))).id.as_str(),
            "52:54:00:ab:cd:01"
        );
    }

    #[test]
    fn test_ethernet_framing_with_no_device_is_virtual() {
        let veth = LinkRecord {
            has_device: false,
            info_kind: Some("veth".to_owned()),
            ..link(8, "veth1a2b", Some(WIFI_MAC))
        };
        let plain = LinkRecord {
            has_device: false,
            ..link(9, "mystery0", None)
        };

        assert_eq!(kind(veth), AdapterKind::Virtual);
        assert_eq!(kind(plain), AdapterKind::Virtual);
    }

    #[test]
    fn test_a_vlan_a_bridge_and_a_macvlan_are_virtual_even_over_a_wired_port() {
        for name in ["vlan", "bridge", "macvlan", "dummy"] {
            let record = LinkRecord {
                info_kind: Some(name.to_owned()),
                ..link(5, "x0", None)
            };
            assert_eq!(kind(record), AdapterKind::Virtual, "{name}");
        }
    }

    #[test]
    fn test_a_bond_is_the_machines_uplink_and_wired() {
        let bond = LinkRecord {
            has_device: false,
            info_kind: Some("bond".to_owned()),
            ..link(6, "bond0", Some(ETH_MAC))
        };

        assert_eq!(kind(bond), AdapterKind::Wired);
    }

    #[test]
    fn test_tunnels_are_found_by_kind_even_when_they_have_ethernet_framing() {
        let wireguard = LinkRecord {
            link_type: 65534,
            has_device: false,
            info_kind: Some("wireguard".to_owned()),
            ..link(10, "groupn", None)
        };
        let tap = LinkRecord {
            has_device: false,
            info_kind: Some("tun".to_owned()),
            ..link(11, "tap0", Some(WIFI_MAC))
        };
        let ppp = LinkRecord {
            link_type: 512,
            has_device: false,
            ..link(12, "ppp0", None)
        };

        assert_eq!(kind(wireguard), AdapterKind::Tunnel);
        assert_eq!(kind(tap), AdapterKind::Tunnel);
        assert_eq!(kind(ppp), AdapterKind::Tunnel);
    }

    #[test]
    fn test_a_raw_ip_modem_with_a_device_is_wired() {
        let modem = LinkRecord {
            link_type: 65534,
            ..link(13, "wwan0", None)
        };

        assert_eq!(kind(modem), AdapterKind::Wired);
    }

    #[test]
    fn test_loopback_is_found_by_its_type() {
        let lo = LinkRecord {
            link_type: ARPHRD_LOOPBACK,
            has_device: false,
            ..link(1, "lo", Some([0; 6]))
        };

        assert_eq!(kind(lo), AdapterKind::Loopback);
    }

    #[test]
    fn test_a_link_is_up_only_with_a_carrier() {
        let unplugged = LinkRecord {
            up: false,
            ..link(2, "eth0", Some(ETH_MAC))
        };

        assert!(!one(unplugged).up);
        assert!(one(link(2, "eth0", Some(ETH_MAC))).up);
    }

    #[test]
    fn test_addresses_and_the_default_route_land_on_their_link() {
        let records = Records {
            links: vec![link(2, "eth0", None), link(3, "wlan0", None)],
            addresses: vec![address(2, 10), address(3, 20), address(2, 11)],
            routes: vec![default(3, 600), default(2, 100)],
        };

        let found = assemble(records);

        assert_eq!(found[0].ipv4.len(), 2);
        assert_eq!(found[0].ipv4[1], Ipv4Addr::new(192, 168, 1, 11));
        assert_eq!(found[0].metric, Some(100));
        assert_eq!(found[1].metric, Some(600));
        assert_eq!(found[1].gateway, Some(Ipv4Addr::new(192, 168, 1, 1)));
    }

    #[test]
    fn test_a_modems_private_address_is_no_lan() {
        let modem = LinkRecord {
            mobile_data: true,
            ..link(3, "wwan0", None)
        };
        let records = Records {
            links: vec![link(2, "eth0", None), modem],
            addresses: vec![address(2, 10), address(3, 20)],
            ..Records::default()
        };

        let found = assemble(records);

        assert_eq!(found[0].lans, ["192.168.1.10/24".parse().unwrap()]);
        assert_eq!(found[1].ipv4.len(), 1);
        assert!(found[1].lans.is_empty());
    }

    #[test]
    fn test_a_link_with_two_defaults_takes_the_lower_metric_and_a_tie_the_older() {
        let first = RouteRecord {
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
            ..default(2, 100)
        };
        let tie = RouteRecord {
            gateway: Some(Ipv4Addr::new(192, 168, 1, 2)),
            ..default(2, 100)
        };
        let worse = RouteRecord {
            gateway: Some(Ipv4Addr::new(192, 168, 1, 3)),
            ..default(2, 50_000)
        };
        let records = |routes| Records {
            links: vec![link(2, "eth0", None)],
            routes,
            ..Records::default()
        };

        let tied = assemble(records(vec![first.clone(), tie.clone(), worse.clone()]));
        let better = assemble(records(vec![worse, tie, first]));

        assert_eq!(tied[0].gateway, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(better[0].gateway, Some(Ipv4Addr::new(192, 168, 1, 2)));
        assert_eq!(better[0].metric, Some(100));
    }

    #[test]
    fn test_the_agents_own_policy_tables_and_other_routes_are_no_default() {
        let table = |number| RouteRecord {
            table: number,
            ..default(2, 0)
        };
        let records = Records {
            links: vec![link(2, "eth0", None)],
            routes: vec![
                table(4750),
                table(4751),
                table(4752),
                table(4753),
                table(255),
                RouteRecord {
                    destination_len: 1,
                    ..default(2, 0)
                },
                RouteRecord {
                    unicast: false,
                    ..default(2, 0)
                },
            ],
            ..Records::default()
        };

        let found = assemble(records);

        assert_eq!(found[0].gateway, None);
        assert_eq!(found[0].metric, None);
    }

    #[test]
    fn test_a_default_in_the_main_table_beats_none_in_the_policy_tables() {
        let own = RouteRecord {
            table: 4751,
            gateway: Some(Ipv4Addr::new(10, 0, 0, 1)),
            ..default(2, 0)
        };
        let records = Records {
            links: vec![link(2, "eth0", None)],
            routes: vec![own, default(2, 100)],
            ..Records::default()
        };

        let found = assemble(records);

        assert_eq!(found[0].gateway, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(found[0].metric, Some(100));
    }

    #[test]
    fn test_a_default_straight_onto_the_link_still_counts() {
        let on_link = RouteRecord {
            gateway: None,
            ..default(2, 100)
        };
        let records = Records {
            links: vec![link(2, "eth0", None)],
            routes: vec![on_link],
            ..Records::default()
        };

        let found = assemble(records);

        assert_eq!(found[0].gateway, Some(Ipv4Addr::UNSPECIFIED));
    }

    #[test]
    fn test_a_route_of_a_link_that_is_gone_is_ignored() {
        let records = Records {
            links: vec![link(2, "eth0", None)],
            routes: vec![default(9, 1)],
            ..Records::default()
        };

        assert_eq!(assemble(records)[0].metric, None);
    }
}
