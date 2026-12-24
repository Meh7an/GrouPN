//! Which peers may try each other directly on a LAN (v0.3 M3.1): what each one announced, kept
//! in memory only, and the pairs that come out of it.
//!
//! LAN addresses are private data, so they are never written to the database or a log, and one is
//! named only to a peer whose own announcement may share its LAN. A restart forgets them all; the
//! devices announce again within a minute.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use shared::{
    ONLINE_WINDOW_SECONDS, WgPublicKey,
    direct::{DirectAnnouncement, DirectPeer, PairAccess},
};

use crate::db::repo::StoredPeer;

/// How long an announcement counts: as long as a silent peer counts as online, which is three of
/// the devices' rounds.
pub const ANNOUNCEMENT_TTL: Duration = Duration::from_secs(ONLINE_WINDOW_SECONDS.unsigned_abs());

#[derive(Debug)]
struct Announced {
    announcement: DirectAnnouncement,
    at: Instant,
}

/// The latest announcement of each peer. They are kept by WireGuard key, so a name or an address
/// given to another device never brings an old announcement with it.
#[derive(Debug, Default)]
pub struct Announcements(HashMap<WgPublicKey, Announced>);

impl Announcements {
    /// Takes `peer`'s announcement in place of its last one, or withdraws it when it has no
    /// address. Announcements older than [`ANNOUNCEMENT_TTL`] go.
    pub fn announce(&mut self, peer: WgPublicKey, announcement: DirectAnnouncement, now: Instant) {
        self.0.retain(|_, announced| is_fresh(announced, now));
        if announcement.addresses.is_empty() {
            self.0.remove(&peer);
        } else {
            let announced = Announced {
                announcement,
                at: now,
            };
            self.0.insert(peer, announced);
        }
    }

    /// Forgets every announcement, as when the hub turns LAN direct off.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The peers among `active` that `caller` may try, with the addresses that may share a LAN
    /// with one of its own. Each of a pair is named to the other or neither is. The hub accepts
    /// everything between two devices (`wg0`'s FORWARD rule), so every pair's access is
    /// [`PairAccess::All`].
    pub fn peers_of(
        &self,
        caller: &StoredPeer,
        active: &[StoredPeer],
        now: Instant,
    ) -> Vec<DirectPeer> {
        let Some(own) = self.fresh(caller, now) else {
            return Vec::new();
        };
        active
            .iter()
            .filter(|other| other.keys.wg_public_key != caller.keys.wg_public_key)
            .filter_map(|other| {
                let theirs = self.fresh(other, now)?;
                let addresses: Vec<_> = theirs
                    .addresses
                    .iter()
                    .filter(|address| own.addresses.iter().any(|mine| mine.may_share_lan(address)))
                    .copied()
                    .collect();
                (!addresses.is_empty()).then(|| DirectPeer {
                    name: other.peer.name().clone(),
                    host: other.peer.host(),
                    wg_public_key: other.keys.wg_public_key,
                    access: PairAccess::All,
                    addresses,
                    port: theirs.port,
                })
            })
            .collect()
    }

    fn fresh(&self, peer: &StoredPeer, now: Instant) -> Option<&DirectAnnouncement> {
        self.0
            .get(&peer.keys.wg_public_key)
            .filter(|announced| is_fresh(announced, now))
            .map(|announced| &announced.announcement)
    }
}

fn is_fresh(announced: &Announced, now: Instant) -> bool {
    now.saturating_duration_since(announced.at) < ANNOUNCEMENT_TTL
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use shared::{DeviceKind, HostNumber, Peer, Timestamp, VlessUuid};

    use super::*;
    use crate::db::repo::PeerKeys;

    fn stored(name: &str, host: u8, key: u8) -> StoredPeer {
        StoredPeer {
            peer: Peer::new(
                name.parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(host).unwrap(),
                Vec::new(),
            )
            .unwrap(),
            keys: PeerKeys {
                vless_uuid: VlessUuid::from_bytes([key; 16]),
                wg_private_key: None,
                wg_public_key: WgPublicKey::from_bytes([key; 32]),
            },
            created_at: Timestamp::from_unix_seconds(0),
            revoked_at: None,
        }
    }

    fn at(addresses: &[&str]) -> DirectAnnouncement {
        DirectAnnouncement {
            addresses: addresses.iter().map(|text| text.parse().unwrap()).collect(),
            port: NonZeroU16::new(51830).unwrap(),
        }
    }

    fn names(peers: &[DirectPeer]) -> Vec<&str> {
        peers.iter().map(|peer| peer.name.as_str()).collect()
    }

    #[test]
    fn test_a_pair_on_one_subnet_is_named_to_both_with_the_matching_address_only() {
        let now = Instant::now();
        let peers = [stored("desk-01", 11, 1), stored("laptop-02", 12, 2)];
        let mut announcements = Announcements::default();
        announcements.announce(
            peers[0].keys.wg_public_key,
            at(&["192.168.1.20/24", "10.9.0.4/16"]),
            now,
        );
        announcements.announce(peers[1].keys.wg_public_key, at(&["192.168.1.30/24"]), now);

        let of_desk = announcements.peers_of(&peers[0], &peers, now);
        let of_laptop = announcements.peers_of(&peers[1], &peers, now);

        assert_eq!(names(&of_desk), ["laptop-02"]);
        assert_eq!(names(&of_laptop), ["desk-01"]);
        let named: Vec<String> = of_laptop[0].addresses.iter().map(|a| a.to_text()).collect();
        assert_eq!(named, ["192.168.1.20/24"]);
        assert_eq!(of_laptop[0].wg_public_key, peers[0].keys.wg_public_key);
        assert_eq!(of_laptop[0].access, PairAccess::All);
    }

    #[test]
    fn test_a_peer_that_announces_nothing_learns_nothing() {
        let now = Instant::now();
        let peers = [stored("desk-01", 11, 1), stored("laptop-02", 12, 2)];
        let mut announcements = Announcements::default();
        announcements.announce(peers[0].keys.wg_public_key, at(&["192.168.1.20/24"]), now);

        assert!(announcements.peers_of(&peers[1], &peers, now).is_empty());

        announcements.announce(peers[1].keys.wg_public_key, at(&["192.168.1.30/24"]), now);
        assert_eq!(announcements.peers_of(&peers[1], &peers, now).len(), 1);
        announcements.announce(peers[1].keys.wg_public_key, at(&[]), now);
        assert!(announcements.peers_of(&peers[0], &peers, now).is_empty());
        assert!(announcements.peers_of(&peers[1], &peers, now).is_empty());
    }

    #[test]
    fn test_an_announcement_expires_for_both_sides() {
        let start = Instant::now();
        let peers = [stored("desk-01", 11, 1), stored("laptop-02", 12, 2)];
        let mut announcements = Announcements::default();
        announcements.announce(peers[0].keys.wg_public_key, at(&["192.168.1.20/24"]), start);
        let later = start + ANNOUNCEMENT_TTL;
        announcements.announce(peers[1].keys.wg_public_key, at(&["192.168.1.30/24"]), later);

        assert!(announcements.peers_of(&peers[1], &peers, later).is_empty());
        assert!(announcements.peers_of(&peers[0], &peers, later).is_empty());
        assert_eq!(announcements.0.len(), 1, "the old one is dropped");
    }

    #[test]
    fn test_a_revoked_peer_is_gone_and_its_name_brings_nothing_back() {
        let now = Instant::now();
        let peers = [stored("desk-01", 11, 1), stored("laptop-02", 12, 2)];
        let mut announcements = Announcements::default();
        for peer in &peers {
            announcements.announce(peer.keys.wg_public_key, at(&["192.168.1.20/24"]), now);
        }
        announcements.announce(peers[1].keys.wg_public_key, at(&["192.168.1.30/24"]), now);

        let without = [peers[0].clone()];
        assert!(announcements.peers_of(&peers[0], &without, now).is_empty());
        let same_name = [peers[0].clone(), stored("laptop-02", 12, 3)];
        assert!(
            announcements
                .peers_of(&peers[0], &same_name, now)
                .is_empty()
        );
    }
}
