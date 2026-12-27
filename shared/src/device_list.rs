//! The peers of every connected hub as one list of devices (v0.3 M3.5): a device that proves to be
//! the same on several hubs is one entry with all its addresses. Two peers that do not prove it
//! stay two devices, whatever they are called.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use crate::{DeviceKind, Peer, PeerName, Presence, ProfileId, ProfileName, device::DeviceId};

/// How a hub's part of the list stands. A hub the user left off is not in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HubListing {
    /// Its peers are listed as it has them now.
    Current,
    /// It does not answer; its peers are the last it listed, and whether they are online is not
    /// known.
    LastKnown,
    /// It has not answered since this device connected to it, so none of its peers are listed.
    Unanswered,
    /// This device is still connecting to it.
    Connecting,
    /// The selected hub in the internet profile, which does not use its LAN.
    Unused,
}

/// One of the hubs the list is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedHub {
    pub id: ProfileId,
    pub name: ProfileName,
    pub listing: HubListing,
}

/// A device's place on one hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAddress {
    pub hub: ProfileId,
    /// The device as this hub lists it, with the name it has there.
    pub peer: Peer,
    pub address: Ipv4Addr,
    /// `None` while the hub does not answer.
    pub presence: Option<Presence>,
}

/// One device, on every hub that lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// What the selected hub calls it, or the first hub in order that lists it.
    pub name: PeerName,
    pub kind: DeviceKind,
    /// Online when it is on any hub, else not known (`None`) when it is not on any, else the
    /// latest it was seen.
    pub presence: Option<Presence>,
    /// Never empty. The first is the one to show and copy: the selected hub's, unless the device
    /// is online on another hub only.
    pub addresses: Vec<DeviceAddress>,
}

/// The devices on every connected hub, with the hubs in order, the selected one first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceList {
    pub hubs: Vec<ListedHub>,
    pub devices: Vec<Device>,
}

/// A peer of one hub, with the device its proof holds for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenPeer {
    pub place: DeviceAddress,
    pub device: Option<DeviceId>,
    /// The names the hub's admin gave it besides its own (v0.3 M5.1).
    pub names: Vec<PeerName>,
}

/// Makes one entry of each device among `peers`, which come in the hubs' order. They are sorted
/// online, not known and offline, each by name.
///
/// A device ID that one hub lists twice (a cloned machine, or an old entry nobody revoked) does not
/// say which of the two is the other hub's, so it merges nothing.
pub fn merge(peers: Vec<ProvenPeer>) -> Vec<Device> {
    let ambiguous = listed_twice(&peers);
    let mut places: Vec<Vec<DeviceAddress>> = Vec::new();
    let mut known: BTreeMap<DeviceId, usize> = BTreeMap::new();
    for ProvenPeer { place, device, .. } in peers {
        match device.filter(|device| !ambiguous.contains(device)) {
            Some(device) => {
                let index = *known.entry(device).or_insert(places.len());
                match places.get_mut(index) {
                    Some(same) => same.push(place),
                    None => places.push(vec![place]),
                }
            }
            None => places.push(vec![place]),
        }
    }
    let mut devices: Vec<Device> = places.into_iter().filter_map(one_device).collect();
    devices.sort_by_cached_key(|device| {
        (
            rank(device.presence),
            device.name.clone(),
            device.addresses.first().map(|place| place.address),
        )
    });
    devices
}

fn listed_twice(peers: &[ProvenPeer]) -> BTreeSet<DeviceId> {
    let mut seen = BTreeSet::new();
    peers
        .iter()
        .filter_map(|peer| Some((peer.place.hub, peer.device?)))
        .filter(|place| !seen.insert(*place))
        .map(|(_, device)| device)
        .collect()
}

fn one_device(mut addresses: Vec<DeviceAddress>) -> Option<Device> {
    let first = addresses.first()?;
    let (name, kind) = (first.peer.name().clone(), first.peer.kind());
    let presence = overall(&addresses);
    let reached = addresses
        .iter()
        .position(|place| matches!(place.presence, Some(Presence::Online { .. })));
    if let Some(index) = reached {
        addresses[..=index].rotate_right(1);
    }
    Some(Device {
        name,
        kind,
        presence,
        addresses,
    })
}

fn overall(addresses: &[DeviceAddress]) -> Option<Presence> {
    addresses
        .iter()
        .map(|place| place.presence)
        .min_by_key(|presence| (rank(*presence), Reverse(last_seen(*presence))))
        .flatten()
}

const fn rank(presence: Option<Presence>) -> u8 {
    match presence {
        Some(Presence::Online { .. }) => 0,
        None => 1,
        Some(Presence::Offline { .. }) => 2,
    }
}

fn last_seen(presence: Option<Presence>) -> Option<i64> {
    match presence? {
        Presence::Online { last_handshake } => Some(last_handshake.unix_seconds()),
        Presence::Offline { last_seen } => last_seen.map(|at| at.unix_seconds()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HostNumber, Timestamp, WgPublicKey, device::DeviceKey};

    const HOME: u8 = 66;
    const OFFICE: u8 = 67;

    fn hub(number: u8) -> ProfileId {
        ProfileId::from_hub_key(WgPublicKey::from_bytes([number; 32]))
    }

    fn device(seed: u8) -> Option<DeviceId> {
        Some(DeviceKey::from_bytes([seed; 32]).id())
    }

    fn online() -> Option<Presence> {
        Some(Presence::Online {
            last_handshake: Timestamp::from_unix_seconds(1_000),
        })
    }

    fn offline(last_seen: i64) -> Option<Presence> {
        Some(Presence::Offline {
            last_seen: Some(Timestamp::from_unix_seconds(last_seen)),
        })
    }

    fn peer(
        on: u8,
        name: &str,
        host: u8,
        presence: Option<Presence>,
        device: Option<DeviceId>,
    ) -> ProvenPeer {
        let peer = Peer::new(
            name.parse().unwrap(),
            DeviceKind::Node,
            HostNumber::new(host).unwrap(),
            Vec::new(),
        )
        .unwrap();
        ProvenPeer {
            place: DeviceAddress {
                hub: hub(on),
                peer,
                address: Ipv4Addr::new(10, on, 0, host),
                presence,
            },
            device,
            names: Vec::new(),
        }
    }

    /// Each device as its name and its addresses.
    fn shown(devices: &[Device]) -> Vec<(String, Vec<String>)> {
        devices
            .iter()
            .map(|device| {
                let addresses = device
                    .addresses
                    .iter()
                    .map(|place| place.address.to_string())
                    .collect();
                (device.name.to_string(), addresses)
            })
            .collect()
    }

    fn entry(name: &str, addresses: &[&str]) -> (String, Vec<String>) {
        let addresses = addresses.iter().map(ToString::to_string).collect();
        (name.to_owned(), addresses)
    }

    #[test]
    fn test_a_device_on_two_hubs_is_one_entry_named_by_the_first() {
        let devices = merge(vec![
            peer(HOME, "phone-05", 26, online(), device(1)),
            peer(HOME, "nas-04", 24, online(), device(2)),
            peer(OFFICE, "work-phone", 30, online(), device(1)),
        ]);

        assert_eq!(
            shown(&devices),
            [
                entry("nas-04", &["10.66.0.24"]),
                entry("phone-05", &["10.66.0.26", "10.67.0.30"]),
            ]
        );
        assert_eq!(
            devices[1].addresses[1].peer.name().as_str(),
            "work-phone",
            "its other name stays with its address"
        );
    }

    #[test]
    fn test_one_name_on_two_devices_stays_two_entries() {
        let devices = merge(vec![
            peer(HOME, "desk-01", 22, online(), None),
            peer(OFFICE, "desk-01", 22, online(), device(1)),
        ]);

        assert_eq!(
            shown(&devices),
            [
                entry("desk-01", &["10.66.0.22"]),
                entry("desk-01", &["10.67.0.22"]),
            ]
        );
    }

    #[test]
    fn test_an_address_that_is_online_comes_first() {
        let devices = merge(vec![
            peer(HOME, "laptop-02", 23, offline(500), device(1)),
            peer(OFFICE, "laptop-02", 40, online(), device(1)),
        ]);
        assert_eq!(
            shown(&devices),
            [entry("laptop-02", &["10.67.0.40", "10.66.0.23"])]
        );
        assert_eq!(devices[0].presence, online());

        let away = merge(vec![
            peer(HOME, "laptop-02", 23, offline(500), device(1)),
            peer(OFFICE, "laptop-02", 40, offline(900), device(1)),
        ]);
        assert_eq!(
            shown(&away),
            [entry("laptop-02", &["10.66.0.23", "10.67.0.40"])],
            "offline everywhere: the selected hub's"
        );
        assert_eq!(away[0].presence, offline(900), "the latest it was seen");
    }

    #[test]
    fn test_a_hub_that_does_not_answer_leaves_presence_unknown() {
        let devices = merge(vec![
            peer(HOME, "laptop-02", 23, offline(500), device(1)),
            peer(HOME, "phone-03", 25, offline(500), None),
            peer(HOME, "nas-04", 24, online(), device(2)),
            peer(OFFICE, "laptop-02", 40, None, device(1)),
            peer(OFFICE, "nas-04", 41, None, device(2)),
        ]);

        let states: Vec<_> = devices
            .iter()
            .map(|device| (device.name.as_str(), device.presence))
            .collect();
        assert_eq!(
            states,
            [
                ("nas-04", online()),
                ("laptop-02", None),
                ("phone-03", offline(500)),
            ]
        );
        assert_eq!(
            devices[1].addresses[0].address.to_string(),
            "10.66.0.23",
            "not known to be reachable elsewhere"
        );
    }

    #[test]
    fn test_an_id_listed_twice_on_one_hub_merges_nothing() {
        let devices = merge(vec![
            peer(HOME, "laptop-02", 23, online(), device(1)),
            peer(OFFICE, "laptop-02", 40, online(), device(1)),
            peer(OFFICE, "laptop-old", 41, offline(500), device(1)),
        ]);

        assert_eq!(
            shown(&devices),
            [
                entry("laptop-02", &["10.66.0.23"]),
                entry("laptop-02", &["10.67.0.40"]),
                entry("laptop-old", &["10.67.0.41"]),
            ]
        );
    }

    #[test]
    fn test_a_peer_never_seen_is_offline_and_no_peers_are_no_devices() {
        let never = Some(Presence::Offline { last_seen: None });
        let devices = merge(vec![
            peer(HOME, "new-01", 50, never, device(1)),
            peer(OFFICE, "new-01", 50, offline(100), device(1)),
        ]);
        assert_eq!(devices[0].presence, offline(100));
        assert_eq!(merge(Vec::new()), []);
    }
}
