//! Who is calling (decision 5): the peer whose own overlay address is the request's source.

use std::net::IpAddr;

use shared::{HostNumber, Overlay, api::ApiError};

use crate::db::repo::StoredPeer;

/// Finds the active peer whose own address in `overlay` is `source`.
///
/// Published subnets are part of a node's `AllowedIPs` but never identify anyone: a source
/// inside one, the hub's own `.1`, a free host, any address outside the overlay and any IPv6
/// address are all [`ApiError::NotAPeer`].
///
/// # Errors
/// [`ApiError::NotAPeer`].
pub fn identify(
    peers: &[StoredPeer],
    overlay: Overlay,
    source: IpAddr,
) -> Result<&StoredPeer, ApiError> {
    let IpAddr::V4(address) = source else {
        return Err(ApiError::NotAPeer);
    };
    let host = HostNumber::from_address(overlay, address).map_err(|_| ApiError::NotAPeer)?;
    peers
        .iter()
        .find(|stored| stored.peer.host() == host)
        .ok_or(ApiError::NotAPeer)
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use shared::{DeviceKind, Peer, Timestamp, VlessUuid, WgPublicKey};

    use super::*;
    use crate::db::repo::PeerKeys;

    fn stored(name: &str, number: u8, subnets: &[&str], seed: u8) -> StoredPeer {
        let subnets = subnets.iter().map(|text| text.parse().unwrap()).collect();
        let kind = DeviceKind::Node;
        let host = HostNumber::new(number).unwrap();
        StoredPeer {
            peer: Peer::new(name.parse().unwrap(), kind, host, subnets).unwrap(),
            keys: PeerKeys {
                vless_uuid: VlessUuid::from_bytes([seed; 16]),
                wg_private_key: None,
                wg_public_key: WgPublicKey::from_bytes([seed; 32]),
            },
            created_at: Timestamp::from_unix_seconds(0),
            revoked_at: None,
        }
    }

    fn peers() -> Vec<StoredPeer> {
        vec![
            stored("office-router", 2, &["192.168.10.0/24"], 1),
            stored("desk-01", 11, &[], 2),
        ]
    }

    fn from(address: [u8; 4]) -> IpAddr {
        IpAddr::V4(Ipv4Addr::from(address))
    }

    #[test]
    fn test_identify_own_overlay_address_is_that_peer() {
        let peers = peers();
        let caller = identify(&peers, Overlay::DEFAULT, from([10, 66, 0, 11])).unwrap();
        assert_eq!(caller.peer.name().as_str(), "desk-01");
        let caller = identify(&peers, Overlay::DEFAULT, from([10, 66, 0, 2])).unwrap();
        assert_eq!(caller.peer.name().as_str(), "office-router");
    }

    #[test]
    fn test_identify_follows_the_hubs_own_overlay() {
        let peers = peers();
        let own: Overlay = "10.67.0.0/24".parse().unwrap();
        let caller = identify(&peers, own, from([10, 67, 0, 11])).unwrap();
        assert_eq!(caller.peer.name().as_str(), "desk-01");
        assert_eq!(
            identify(&peers, own, from([10, 66, 0, 11])).map(|_| ()),
            Err(ApiError::NotAPeer)
        );
    }

    #[test]
    fn test_identify_published_subnet_is_never_identity() {
        let peers = peers();
        assert_eq!(
            identify(&peers, Overlay::DEFAULT, from([192, 168, 10, 2])).map(|_| ()),
            Err(ApiError::NotAPeer)
        );
    }

    #[test]
    fn test_identify_hub_free_host_outside_and_ipv6_are_not_peers() {
        let peers = peers();
        for source in [
            from([10, 66, 0, 1]),
            from([10, 66, 0, 12]),
            from([10, 66, 0, 255]),
            from([10, 66, 1, 11]),
            from([127, 0, 0, 1]),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ] {
            assert_eq!(
                identify(&peers, Overlay::DEFAULT, source).map(|_| ()),
                Err(ApiError::NotAPeer),
                "{source}"
            );
        }
    }
}
