//! One network adapter as an OS reader hands it to the agent's adapter table (v0.2 M3.3), the
//! same on every OS.

use std::net::Ipv4Addr;

use shared::{AdapterId, AdapterKind, direct::LanAddress};

/// One adapter, as the agent's table takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub index: u32,
    pub name: String,
    pub id: AdapterId,
    pub kind: AdapterKind,
    pub up: bool,
    pub ipv4: Vec<Ipv4Addr>,
    /// The private addresses among `ipv4` with their subnets; none on mobile data, whose private
    /// addresses are the carrier's network and no LAN (v0.3 M3.1).
    pub lans: Vec<LanAddress>,
    /// The gateway of the link's default route; the unspecified address for a default route
    /// straight onto the link, which a bound socket follows all the same.
    pub gateway: Option<Ipv4Addr>,
    pub metric: Option<u32>,
}

/// The LAN addresses among an adapter's addresses and prefix lengths.
pub(crate) fn lans(addresses: &[(Ipv4Addr, u8)], mobile_data: bool) -> Vec<LanAddress> {
    if mobile_data {
        return Vec::new();
    }
    addresses
        .iter()
        .filter_map(|&(address, prefix_len)| LanAddress::new(address, prefix_len).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lans_keeps_private_addresses_and_nothing_of_mobile_data() {
        let addresses = [
            (Ipv4Addr::new(192, 168, 1, 10), 24),
            (Ipv4Addr::new(203, 0, 113, 7), 24),
            (Ipv4Addr::new(169, 254, 3, 4), 16),
            (Ipv4Addr::new(10, 0, 0, 5), 32),
        ];

        let found = lans(&addresses, false);

        assert_eq!(found, ["192.168.1.10/24".parse().unwrap()]);
        assert!(lans(&addresses, true).is_empty());
    }
}
