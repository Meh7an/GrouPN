//! The LAN peers on a hub's WireGuardNT adapter (v0.3 M3.2b): what the driver has to change for
//! each, with no driver, so it is tested on every OS.
//!
//! Windows holds an address on one adapter only, so a direct link has none of its own: the peers
//! join the hub's, and the one that holds a peer's `/32`, hub or LAN peer, carries its traffic.
//! While that is the hub, WireGuard has nothing to send the LAN peer and does not count what the
//! peer sends, so a peer is tried by handshakes: each probe makes it anew with a keepalive due,
//! which starts one at once.

use std::net::Ipv4Addr;

use shared::{WgPublicKey, tunnel::PeerSpec};

use crate::wg_config::{PeerChange, PeerRow};

/// The keepalive of a peer that is tried. Only its first one matters: the driver sends it as soon
/// as it is set.
const TRY_KEEPALIVE_SECS: u16 = 25;

/// A LAN peer's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanPeerStats {
    pub public_key: WgPublicKey,
    /// Grows across the times the peer was made anew.
    pub received_bytes: u64,
    pub shook_hands: bool,
}

#[derive(Debug)]
struct LanPeer {
    spec: PeerSpec,
    /// The peer's overlay address.
    address: Ipv4Addr,
    is_direct: bool,
    /// What the driver counted when it was last read; it starts over with a peer made anew.
    counted: u64,
    stats: LanPeerStats,
}

impl LanPeer {
    fn change(&self) -> PeerChange {
        let mut spec = self.spec.clone();
        if !self.is_direct {
            spec.allowed.clear();
        }
        PeerChange::set(&spec)
    }

    fn count(&mut self, row: &PeerRow) {
        let received = row.stats.received_bytes;
        // A driver that counts less than before made the peer anew.
        let new = received.checked_sub(self.counted).unwrap_or(received);
        self.counted = received;
        self.stats.received_bytes += new;
        self.stats.shook_hands = row.stats.latest_handshake.is_some();
    }
}

/// The LAN peers of one adapter.
#[derive(Debug, Default)]
pub struct LanPeers(Vec<LanPeer>);

impl LanPeers {
    /// Adds the peer `spec` names, allowed its one overlay address once it is direct, or points
    /// it at another endpoint; `None` when `spec` allows no address.
    pub fn set(&mut self, spec: &PeerSpec) -> Option<PeerChange> {
        if let Some(peer) = self.find_key(&spec.public_key) {
            peer.spec.endpoint = spec.endpoint;
            return Some(peer.change());
        }
        let peer = LanPeer {
            spec: spec.clone(),
            address: spec.allowed.first()?.network(),
            is_direct: false,
            counted: 0,
            stats: LanPeerStats {
                public_key: spec.public_key,
                received_bytes: 0,
                shook_hands: false,
            },
        };
        let change = peer.change();
        self.0.push(peer);
        Some(change)
    }

    /// Forgets the peer with `key`.
    pub fn remove(&mut self, key: &WgPublicKey) -> PeerChange {
        self.0.retain(|peer| peer.spec.public_key != *key);
        PeerChange::remove(*key)
    }

    /// Makes the peer at `address` anew, at the endpoint it was last heard from in `rows`;
    /// `None` for a direct one, whose traffic shows that it lives, and for an unknown one.
    pub fn renew(&mut self, address: Ipv4Addr, rows: &[PeerRow]) -> Option<[PeerChange; 2]> {
        let peer = self.find(address).filter(|peer| !peer.is_direct)?;
        let row = rows
            .iter()
            .find(|row| row.public_key == peer.spec.public_key);
        if let Some(row) = row {
            peer.count(row);
        }
        peer.counted = 0;
        let spec = PeerSpec {
            endpoint: row
                .and_then(|row| row.endpoint)
                .unwrap_or(peer.spec.endpoint),
            allowed: Vec::new(),
            keepalive_secs: Some(TRY_KEEPALIVE_SECS),
            ..peer.spec.clone()
        };
        Some([PeerChange::remove(spec.public_key), PeerChange::set(&spec)])
    }

    /// What gives the peer at `address` its traffic, or the hub again; `None` for an unknown
    /// one. [`Self::moved`] follows once the driver took it.
    pub fn move_to(&self, address: Ipv4Addr, direct: bool) -> Option<PeerChange> {
        let peer = self.0.iter().find(|peer| peer.address == address)?;
        let allowed = if direct {
            peer.spec.allowed.clone()
        } else {
            Vec::new()
        };
        Some(PeerChange::allow(peer.spec.public_key, allowed))
    }

    /// Notes that the peer at `address` is direct, or on the hub path.
    pub fn moved(&mut self, address: Ipv4Addr, direct: bool) {
        if let Some(peer) = self.find(address) {
            peer.is_direct = direct;
        }
    }

    pub fn is_direct(&self, address: Ipv4Addr) -> bool {
        self.0
            .iter()
            .any(|peer| peer.address == address && peer.is_direct)
    }

    pub fn any_direct(&self) -> bool {
        self.0.iter().any(|peer| peer.is_direct)
    }

    /// Takes a reading of the adapter's peers.
    pub fn count(&mut self, rows: &[PeerRow]) -> Vec<LanPeerStats> {
        for peer in &mut self.0 {
            if let Some(row) = rows
                .iter()
                .find(|row| row.public_key == peer.spec.public_key)
            {
                peer.count(row);
            }
        }
        self.0.iter().map(|peer| peer.stats).collect()
    }

    /// Whether the adapter lost one of the peers, as it does when the hub's link is made anew.
    pub fn is_missing_any(&self, rows: &[PeerRow]) -> bool {
        self.0.iter().any(|peer| {
            !rows
                .iter()
                .any(|row| row.public_key == peer.spec.public_key)
        })
    }

    /// Every peer as it should be on the adapter.
    pub fn all(&self) -> Vec<PeerChange> {
        self.0.iter().map(LanPeer::change).collect()
    }

    /// What removes every peer.
    pub fn none(&self) -> Vec<PeerChange> {
        self.0
            .iter()
            .map(|peer| PeerChange::remove(peer.spec.public_key))
            .collect()
    }

    fn find(&mut self, address: Ipv4Addr) -> Option<&mut LanPeer> {
        self.0.iter_mut().find(|peer| peer.address == address)
    }

    fn find_key(&mut self, key: &WgPublicKey) -> Option<&mut LanPeer> {
        self.0.iter_mut().find(|peer| peer.spec.public_key == *key)
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddrV4;

    use shared::Timestamp;

    use super::*;
    use crate::wg_config::PeerStats;

    const ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 9);
    const ANNOUNCED: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 9), 51830);

    fn key() -> WgPublicKey {
        WgPublicKey::from_bytes([5; 32])
    }

    fn spec() -> PeerSpec {
        PeerSpec::direct(key(), ANNOUNCED, ADDRESS)
    }

    fn without_networks(spec: &PeerSpec) -> PeerSpec {
        PeerSpec {
            allowed: Vec::new(),
            ..spec.clone()
        }
    }

    fn row(received_bytes: u64, endpoint: SocketAddrV4) -> PeerRow {
        PeerRow {
            public_key: key(),
            endpoint: Some(endpoint),
            stats: PeerStats {
                latest_handshake: (received_bytes > 0).then(|| Timestamp::from_unix_seconds(5)),
                received_bytes,
                sent_bytes: 0,
            },
        }
    }

    fn one() -> LanPeers {
        let mut peers = LanPeers::default();
        peers.set(&spec()).unwrap();
        peers
    }

    #[test]
    fn test_a_new_peer_is_allowed_nothing() {
        let mut peers = LanPeers::default();
        let change = peers.set(&spec()).unwrap();
        assert_eq!(change, PeerChange::set(&without_networks(&spec())));
        assert!(!peers.any_direct());
    }

    #[test]
    fn test_a_peer_that_allows_no_address_is_refused() {
        let mut peers = LanPeers::default();
        assert_eq!(peers.set(&without_networks(&spec())), None);
        assert!(peers.all().is_empty());
    }

    #[test]
    fn test_a_direct_peer_keeps_its_address_when_its_endpoint_changes() {
        let mut peers = one();
        peers.moved(ADDRESS, true);
        let moved = PeerSpec {
            endpoint: SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 77), 51830),
            ..spec()
        };
        assert_eq!(peers.set(&moved), Some(PeerChange::set(&moved)));
        assert_eq!(peers.all(), [PeerChange::set(&moved)]);
    }

    #[test]
    fn test_moving_a_peer_gives_and_takes_its_one_address() {
        let mut peers = one();
        assert_eq!(
            peers.move_to(ADDRESS, true),
            Some(PeerChange::allow(key(), spec().allowed))
        );
        assert!(!peers.is_direct(ADDRESS), "not before the driver took it");
        peers.moved(ADDRESS, true);
        assert!(peers.is_direct(ADDRESS) && peers.any_direct());
        assert_eq!(
            peers.move_to(ADDRESS, false),
            Some(PeerChange::allow(key(), Vec::new()))
        );
        assert_eq!(peers.move_to(Ipv4Addr::new(10, 66, 0, 10), true), None);
    }

    #[test]
    fn test_a_peer_is_renewed_where_it_was_last_heard_from() {
        let mut peers = one();
        let elsewhere = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 50), 40000);
        let expected = |endpoint| {
            let spec = PeerSpec {
                endpoint,
                keepalive_secs: Some(TRY_KEEPALIVE_SECS),
                ..without_networks(&spec())
            };
            Some([PeerChange::remove(key()), PeerChange::set(&spec)])
        };

        assert_eq!(peers.renew(ADDRESS, &[]), expected(ANNOUNCED));
        assert_eq!(
            peers.renew(ADDRESS, &[row(148, elsewhere)]),
            expected(elsewhere)
        );
    }

    #[test]
    fn test_a_direct_or_unknown_peer_is_not_renewed() {
        let mut peers = one();
        assert_eq!(peers.renew(Ipv4Addr::new(10, 66, 0, 10), &[]), None);
        peers.moved(ADDRESS, true);
        assert_eq!(peers.renew(ADDRESS, &[row(92, ANNOUNCED)]), None);
    }

    #[test]
    fn test_received_bytes_grow_across_renewals_that_each_count_the_same() {
        let mut peers = one();
        let received = |stats: Vec<LanPeerStats>| stats[0].received_bytes;
        assert_eq!(received(peers.count(&[row(0, ANNOUNCED)])), 0);
        assert_eq!(received(peers.count(&[row(92, ANNOUNCED)])), 92);
        peers.renew(ADDRESS, &[row(92, ANNOUNCED)]).unwrap();
        assert_eq!(received(peers.count(&[row(0, ANNOUNCED)])), 92);
        assert_eq!(received(peers.count(&[row(92, ANNOUNCED)])), 184);
        assert_eq!(received(peers.count(&[row(124, ANNOUNCED)])), 216);
    }

    #[test]
    fn test_what_came_since_the_last_reading_counts_when_the_peer_is_renewed() {
        let mut peers = one();
        peers.renew(ADDRESS, &[row(148, ANNOUNCED)]).unwrap();
        let stats = peers.count(&[row(0, ANNOUNCED)]);
        assert_eq!(stats[0].received_bytes, 148);
        assert!(!stats[0].shook_hands, "the new one has not yet");
    }

    #[test]
    fn test_a_peer_the_adapter_lost_is_noticed_and_put_back_as_it_was() {
        let mut peers = one();
        assert!(!peers.is_missing_any(&[row(0, ANNOUNCED)]));
        assert!(peers.is_missing_any(&[]));
        peers.moved(ADDRESS, true);
        assert_eq!(peers.all(), [PeerChange::set(&spec())]);
    }

    #[test]
    fn test_a_removed_peer_is_forgotten() {
        let mut peers = one();
        assert_eq!(peers.none(), [PeerChange::remove(key())]);
        assert_eq!(peers.remove(&key()), PeerChange::remove(key()));
        assert!(peers.none().is_empty() && peers.count(&[]).is_empty());
    }
}
