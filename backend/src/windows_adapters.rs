//! The machine's network adapters as Windows lists them: what `GetAdaptersAddresses` says of each
//! IPv4 adapter, and the IPv4 route table's default routes, in; one [`Found`] per adapter out,
//! with the id, the kind and the default route the agent's adapter rules work from (v0.2 M3.3).
//!
//! Windows is read in `windows::adapters`; what only computes lives here, so its tests run on
//! every OS.
//!
//! - The id is the adapter's GUID (its `AdapterName`), which survives a reboot and a rename; the
//!   name is its alias ("Ethernet 2", "Wi-Fi"), as Settings shows it.
//! - The kind comes from `IfType`. Ethernet whose description names a hypervisor's adapter
//!   (Hyper-V, VMware, VirtualBox, a Parallels host-only network) is virtual, and Ethernet or a
//!   virtual adapter that a VPN driver makes (TAP, Wintun, WireGuardNT) is a tunnel.
//! - An adapter's default route is its lowest `0.0.0.0/0` by route metric plus interface
//!   metric, the sum Windows ranks routes by; a tie goes to the route listed first.

use std::net::Ipv4Addr;

use shared::{AdapterId, AdapterKind};

use crate::found::{Found, lans};

const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_PPP: u32 = 23;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_PROP_VIRTUAL: u32 = 53;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_TYPE_TUNNEL: u32 = 131;
const IF_TYPE_WWANPP: u32 = 243;
const IF_TYPE_WWANPP2: u32 = 244;

/// Words in an Ethernet adapter's description, in lower case, that make it a hypervisor's.
const HYPERVISOR_WORDS: [&str; 4] = [
    "hyper-v virtual ethernet",
    "vmware virtual ethernet",
    "virtualbox host-only",
    "parallels host-only",
];
/// Words in an adapter's description, in lower case, that make it a VPN driver's.
const VPN_WORDS: [&str; 4] = ["tap-windows", "wintun", "wireguard", "openvpn"];

/// One adapter, as `GetAdaptersAddresses` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterRecord {
    pub index: u32,
    /// `AdapterName`: the GUID in braces.
    pub guid: String,
    /// `FriendlyName`.
    pub alias: String,
    pub description: String,
    pub if_type: u32,
    /// `OperStatus` is up.
    pub up: bool,
    /// Each address with its prefix length.
    pub ipv4: Vec<(Ipv4Addr, u8)>,
}

/// One IPv4 default route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultRecord {
    pub index: u32,
    /// `None` for a route straight onto the link.
    pub gateway: Option<Ipv4Addr>,
    /// The route's metric plus its interface's.
    pub metric: u32,
}

/// Turns what Windows listed into adapters, in the order of their interface indexes.
pub fn assemble(mut adapters: Vec<AdapterRecord>, defaults: &[DefaultRecord]) -> Vec<Found> {
    adapters.sort_by_key(|adapter| adapter.index);
    adapters
        .into_iter()
        .map(|adapter| {
            let default = defaults
                .iter()
                .filter(|route| route.index == adapter.index)
                .min_by_key(|route| route.metric);
            Found {
                index: adapter.index,
                id: adapter
                    .guid
                    .parse()
                    .or_else(|_| adapter.alias.parse::<AdapterId>())
                    .unwrap_or_else(|_| fallback_id(adapter.index)),
                kind: kind_of(adapter.if_type, &adapter.description),
                up: adapter.up,
                ipv4: adapter.ipv4.iter().map(|&(address, _)| address).collect(),
                lans: lans(
                    &adapter.ipv4,
                    matches!(adapter.if_type, IF_TYPE_WWANPP | IF_TYPE_WWANPP2),
                ),
                gateway: default.map(|route| route.gateway.unwrap_or(Ipv4Addr::UNSPECIFIED)),
                metric: default.map(|route| route.metric),
                name: adapter.alias,
            }
        })
        .collect()
}

/// An id for an adapter whose GUID and alias are both no valid id, which Windows never gives.
fn fallback_id(index: u32) -> AdapterId {
    format!("interface {index}")
        .parse()
        .expect("a short printable text is an id")
}

fn kind_of(if_type: u32, description: &str) -> AdapterKind {
    let description = description.to_ascii_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| description.contains(word));
    match if_type {
        IF_TYPE_SOFTWARE_LOOPBACK => AdapterKind::Loopback,
        IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => AdapterKind::Wireless,
        IF_TYPE_TUNNEL | IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL => AdapterKind::Tunnel,
        IF_TYPE_ETHERNET_CSMACD if says(&VPN_WORDS) => AdapterKind::Tunnel,
        IF_TYPE_ETHERNET_CSMACD if says(&HYPERVISOR_WORDS) => AdapterKind::Virtual,
        IF_TYPE_ETHERNET_CSMACD => AdapterKind::Wired,
        _ => AdapterKind::Virtual,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUID: &str = "{3F2504E0-4F89-11D3-9A0C-0305E82C3301}";

    fn ethernet(index: u32, guid: &str, alias: &str) -> AdapterRecord {
        AdapterRecord {
            index,
            guid: guid.to_owned(),
            alias: alias.to_owned(),
            description: "Intel(R) Ethernet Connection I219-V".to_owned(),
            if_type: IF_TYPE_ETHERNET_CSMACD,
            up: true,
            ipv4: vec![(Ipv4Addr::new(192, 168, 1, 10), 24)],
        }
    }

    fn default(index: u32, last: u8, metric: u32) -> DefaultRecord {
        DefaultRecord {
            index,
            gateway: Some(Ipv4Addr::new(192, 168, 1, last)),
            metric,
        }
    }

    fn kind(if_type: u32, description: &str) -> AdapterKind {
        kind_of(if_type, description)
    }

    #[test]
    fn test_the_guid_is_the_id_and_the_alias_the_name() {
        let found = assemble(vec![ethernet(12, GUID, "Ethernet 2")], &[]);

        assert_eq!(found[0].id.as_str(), GUID);
        assert_eq!(found[0].name, "Ethernet 2");
        assert_eq!(found[0].index, 12);
    }

    #[test]
    fn test_an_adapter_with_no_valid_guid_is_named_by_its_alias() {
        let found = assemble(vec![ethernet(3, "", "Ethernet")], &[]);

        assert_eq!(found[0].id.as_str(), "Ethernet");
    }

    #[test]
    fn test_mobile_broadband_is_no_lan() {
        let mut modem = ethernet(7, GUID, "Cellular");
        modem.if_type = IF_TYPE_WWANPP;

        let found = assemble(vec![modem, ethernet(12, "{B}", "Ethernet")], &[]);

        assert!(found[0].lans.is_empty());
        assert_eq!(found[1].lans, ["192.168.1.10/24".parse().unwrap()]);
    }

    #[test]
    fn test_kinds_come_from_the_interface_type() {
        assert_eq!(
            kind(IF_TYPE_ETHERNET_CSMACD, "Realtek PCIe GbE"),
            AdapterKind::Wired
        );
        assert_eq!(
            kind(IF_TYPE_IEEE80211, "Intel Wi-Fi 6E AX211"),
            AdapterKind::Wireless
        );
        assert_eq!(
            kind(IF_TYPE_WWANPP, "Mobile Broadband"),
            AdapterKind::Wireless
        );
        assert_eq!(
            kind(IF_TYPE_SOFTWARE_LOOPBACK, "Loopback"),
            AdapterKind::Loopback
        );
        assert_eq!(kind(IF_TYPE_TUNNEL, "Teredo"), AdapterKind::Tunnel);
        assert_eq!(
            kind(IF_TYPE_PPP, "WAN Miniport (PPPOE)"),
            AdapterKind::Tunnel
        );
        assert_eq!(kind(144, "1394 Net Adapter"), AdapterKind::Virtual);
    }

    #[test]
    fn test_vpn_drivers_are_tunnels_whatever_type_they_report() {
        assert_eq!(
            kind(IF_TYPE_PROP_VIRTUAL, "Tailscale Tunnel"),
            AdapterKind::Tunnel
        );
        assert_eq!(
            kind(IF_TYPE_PROP_VIRTUAL, "WireGuard Tunnel"),
            AdapterKind::Tunnel
        );
        assert_eq!(
            kind(IF_TYPE_ETHERNET_CSMACD, "TAP-Windows Adapter V9"),
            AdapterKind::Tunnel
        );
        assert_eq!(
            kind(IF_TYPE_ETHERNET_CSMACD, "Wintun Userspace Tunnel"),
            AdapterKind::Tunnel
        );
    }

    #[test]
    fn test_a_hypervisors_ethernet_is_virtual_and_a_guests_own_nic_is_wired() {
        assert_eq!(
            kind(IF_TYPE_ETHERNET_CSMACD, "Hyper-V Virtual Ethernet Adapter"),
            AdapterKind::Virtual
        );
        assert_eq!(
            kind(
                IF_TYPE_ETHERNET_CSMACD,
                "VMware Virtual Ethernet Adapter for VMnet8"
            ),
            AdapterKind::Virtual
        );
        assert_eq!(
            kind(
                IF_TYPE_ETHERNET_CSMACD,
                "VirtualBox Host-Only Ethernet Adapter"
            ),
            AdapterKind::Virtual
        );
        assert_eq!(
            kind(IF_TYPE_ETHERNET_CSMACD, "Parallels VirtIO Ethernet Adapter"),
            AdapterKind::Wired
        );
    }

    #[test]
    fn test_the_default_route_is_the_lowest_metric_sum_and_lands_on_its_adapter() {
        let adapters = vec![
            ethernet(12, GUID, "Ethernet"),
            ethernet(15, "{B}", "Ethernet 2"),
        ];
        let defaults = [default(12, 9, 60), default(12, 1, 35), default(15, 2, 25)];

        let found = assemble(adapters, &defaults);

        assert_eq!(found[0].gateway, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(found[0].metric, Some(35));
        assert_eq!(found[1].gateway, Some(Ipv4Addr::new(192, 168, 1, 2)));
        assert_eq!(found[1].metric, Some(25));
    }

    #[test]
    fn test_a_default_straight_onto_the_link_still_counts_and_none_leaves_no_gateway() {
        let adapters = vec![
            ethernet(12, GUID, "Ethernet"),
            ethernet(15, "{B}", "Ethernet 2"),
        ];
        let defaults = [DefaultRecord {
            index: 12,
            gateway: None,
            metric: 5,
        }];

        let found = assemble(adapters, &defaults);

        assert_eq!(found[0].gateway, Some(Ipv4Addr::UNSPECIFIED));
        assert_eq!(found[1].gateway, None);
        assert_eq!(found[1].metric, None);
    }

    #[test]
    fn test_adapters_come_out_in_the_order_of_their_indexes_with_their_state() {
        let mut down = ethernet(4, "{A}", "Wi-Fi");
        down.up = false;
        down.ipv4.clear();

        let found = assemble(vec![ethernet(12, GUID, "Ethernet"), down], &[]);

        assert_eq!(found[0].name, "Wi-Fi");
        assert!(!found[0].up);
        assert!(found[0].ipv4.is_empty());
        assert!(found[1].up);
    }
}
