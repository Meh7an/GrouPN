//! The address pool of the hub's overlay (`10.66.0.0/24` on every 0.2.x hub) and the published
//! subnets: which hosts are free, and which addresses and subnets a peer may take.

use shared::{HostNumber, Ipv4Network, Overlay, Peer, PeerName, api::ApiError};

/// Every host number no peer in `peers` holds, lowest first.
pub fn free_hosts<'a>(peers: impl IntoIterator<Item = &'a Peer>) -> Vec<HostNumber> {
    let used: Vec<HostNumber> = peers.into_iter().map(Peer::host).collect();
    (HostNumber::MIN..=HostNumber::MAX)
        .filter_map(|number| HostNumber::new(number).ok())
        .filter(|host| !used.contains(host))
        .collect()
}

/// The lowest free host number.
///
/// # Errors
/// [`ApiError::PoolFull`] when every host from 2 to 254 is taken.
pub fn first_free<'a>(peers: impl IntoIterator<Item = &'a Peer>) -> Result<HostNumber, ApiError> {
    free_hosts(peers).first().copied().ok_or(ApiError::PoolFull)
}

/// Checks that no peer other than `except` holds `host`.
///
/// # Errors
/// [`ApiError::AddressTaken`] naming the peer that holds it.
pub fn check_host_free<'a>(
    peers: impl IntoIterator<Item = &'a Peer>,
    host: HostNumber,
    except: Option<&PeerName>,
) -> Result<(), ApiError> {
    let holder = peers
        .into_iter()
        .find(|peer| peer.host() == host && Some(peer.name()) != except);
    match holder {
        Some(peer) => Err(ApiError::AddressTaken {
            host,
            by: peer.name().clone(),
        }),
        None => Ok(()),
    }
}

/// Checks that none of `candidate`'s subnets overlaps the hub's `overlay` or a subnet another
/// peer publishes: two peers routing the same addresses would make the hub's `AllowedIPs`
/// ambiguous.
///
/// # Errors
/// [`ApiError::Invalid`] naming the subnet and the overlay, or both subnets and the other peer.
pub fn check_subnets_free<'a>(
    overlay: Overlay,
    peers: impl IntoIterator<Item = &'a Peer>,
    candidate: &Peer,
) -> Result<(), ApiError> {
    shared::check_outside_overlay(overlay, candidate.subnets()).map_err(|error| {
        ApiError::Invalid {
            message: error.to_string(),
        }
    })?;
    for other in peers {
        if other.name() == candidate.name() {
            continue;
        }
        if let Some((subnet, held)) = overlap(candidate.subnets(), other.subnets()) {
            return Err(ApiError::Invalid {
                message: format!(
                    "subnet {subnet} overlaps {held}, published by {}",
                    other.name()
                ),
            });
        }
    }
    Ok(())
}

fn overlap(subnets: &[Ipv4Network], held: &[Ipv4Network]) -> Option<(Ipv4Network, Ipv4Network)> {
    subnets.iter().find_map(|subnet| {
        held.iter()
            .find(|other| subnet.overlaps(other))
            .map(|other| (*subnet, *other))
    })
}

#[cfg(test)]
mod tests {
    use shared::DeviceKind;

    use super::*;

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn node(name: &str, number: u8, subnets: &[&str]) -> Peer {
        let subnets = subnets.iter().map(|text| text.parse().unwrap()).collect();
        Peer::new(
            name.parse().unwrap(),
            DeviceKind::Node,
            host(number),
            subnets,
        )
        .unwrap()
    }

    #[test]
    fn test_free_hosts_skip_held_ones_lowest_first() {
        let peers = [node("desk-01", 2, &[]), node("lab-05", 4, &[])];
        let free = free_hosts(&peers);
        assert_eq!(free.len(), 251);
        assert_eq!(&free[..2], &[host(3), host(5)]);
        assert_eq!(free.last(), Some(&host(254)));
        assert_eq!(first_free(&peers), Ok(host(3)));
    }

    #[test]
    fn test_first_free_when_every_host_is_held_is_pool_full() {
        let peers: Vec<Peer> = (HostNumber::MIN..=HostNumber::MAX)
            .map(|number| node(&format!("n{number}"), number, &[]))
            .collect();
        assert!(free_hosts(&peers).is_empty());
        assert_eq!(first_free(&peers), Err(ApiError::PoolFull));
    }

    #[test]
    fn test_check_host_free_names_the_holder_but_not_the_peer_itself() {
        let peers = [node("desk-01", 2, &[]), node("lab-05", 4, &[])];
        assert_eq!(
            check_host_free(&peers, host(4), None),
            Err(ApiError::AddressTaken {
                host: host(4),
                by: "lab-05".parse().unwrap(),
            })
        );
        assert_eq!(
            check_host_free(&peers, host(4), Some(&"lab-05".parse().unwrap())),
            Ok(())
        );
        assert_eq!(check_host_free(&peers, host(9), None), Ok(()));
    }

    #[test]
    fn test_check_subnets_free_refuses_any_overlap_not_only_equal() {
        let peers = [node("office-router", 2, &["192.168.10.0/24"])];
        for subnet in ["192.168.10.0/24", "192.168.10.128/25", "192.168.0.0/16"] {
            let candidate = node("lab-05", 4, &[subnet]);
            assert!(matches!(
                check_subnets_free(Overlay::DEFAULT, &peers, &candidate),
                Err(ApiError::Invalid { .. })
            ));
        }
        let candidate = node("lab-05", 4, &["192.168.11.0/24"]);
        assert_eq!(
            check_subnets_free(Overlay::DEFAULT, &peers, &candidate),
            Ok(())
        );
    }

    #[test]
    fn test_check_subnets_free_ignores_the_peers_own_subnets() {
        let peers = [node("office-router", 2, &["192.168.10.0/24"])];
        let same = node("office-router", 2, &["192.168.10.0/24"]);
        assert_eq!(check_subnets_free(Overlay::DEFAULT, &peers, &same), Ok(()));
    }

    #[test]
    fn test_check_subnets_free_refuses_the_hubs_own_overlay_only() {
        let inside = node("lab-05", 4, &["10.66.0.128/25"]);
        let own: Overlay = "10.67.0.0/24".parse().unwrap();
        assert!(matches!(
            check_subnets_free(Overlay::DEFAULT, &[], &inside),
            Err(ApiError::Invalid { .. })
        ));
        assert_eq!(check_subnets_free(own, &[], &inside), Ok(()));
        let wide = node("lab-05", 4, &["10.0.0.0/8"]);
        assert!(check_subnets_free(own, &[], &wide).is_err());
    }
}
