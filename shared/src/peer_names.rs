//! The names a device reaches its peers by (v0.3 M5.1), all under one private zone,
//! [`PEER_ZONE`]. A peer's hub already holds its [`PeerName`], one label and unique on that hub,
//! so nothing has to be named twice. The hub's admin can give a peer more names, unique among all
//! the names of that hub, and they work as its own does:
//!
//! - `royalmac`, and `royalmac.groupn.internal`, which the OS makes of it: the first connected
//!   hub in order that has the name says which device it is, and the device's address is the one
//!   the list of devices shows first.
//! - `royalmac.home.groupn.internal`: the peer of that name on the hub `home`.
//!
//! [`PeerNames::lookup`] answers for every name in the zone and for every peer's bare name, so
//! that whoever asks it never has to pass one on to another DNS server.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    iter,
    net::Ipv4Addr,
};

use crate::{
    PeerName, ProfileId, ProfileName,
    device_list::{self, ProvenPeer},
};

/// The zone of the peers' names. ICANN keeps `internal` for private use, so no public name can
/// be in it.
pub const PEER_ZONE: &str = "groupn.internal";

/// How many seconds a peer's address may be cached: few, since a device on two hubs is reached
/// where it is online.
pub const PEER_TTL: u32 = 10;

/// Names that programs look up by themselves (Windows for the last two), which must never lead
/// to a peer.
const RESERVED: [&str; 3] = ["localhost", "wpad", "isatap"];

/// Whether `name` is one a peer may not be reached by with its short name.
pub fn is_reserved(name: &PeerName) -> bool {
    RESERVED.contains(&name.as_str())
}

/// A peer, and whether a connected link carries traffic to it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedPeer {
    pub peer: ProvenPeer,
    pub reached: bool,
}

impl NamedPeer {
    /// Every name of the peer on its hub, its own first.
    fn names(&self) -> impl Iterator<Item = &PeerName> {
        iter::once(self.peer.place.peer.name()).chain(&self.peer.names)
    }
}

/// A hub and its peers, this device among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedHub {
    pub name: ProfileName,
    pub peers: Vec<NamedPeer>,
}

/// One peer's name on one hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEntry {
    pub name: PeerName,
    /// The peer's own name on this hub, which `name` is unless an admin gave it.
    pub peer: PeerName,
    pub hub: ProfileId,
    pub hub_name: ProfileName,
    /// The peer's address on this hub.
    pub address: Ipv4Addr,
    /// The first address of the peer's device, where its short names lead. It is the same in every
    /// entry of one device; the peer's own while no name of it answers.
    pub device_address: Ipv4Addr,
    /// Whether the names answer: a connected link carries traffic to the peer.
    pub active: bool,
    /// Whether the short name leads to this device.
    pub short: bool,
}

impl NameEntry {
    /// Whether an admin gave the peer this name.
    pub fn is_manual(&self) -> bool {
        self.name != self.peer
    }

    /// The name that holds whatever other hubs call their peers.
    pub fn full_name(&self) -> String {
        format!("{}.{}.{PEER_ZONE}", self.name, self.hub_name)
    }
}

/// Which names work with a device's OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameSupport {
    /// None: the OS cannot be made to ask the agent.
    Unsupported,
    /// Those with the zone behind them; a bare one would go to the physical network's resolvers.
    FullOnly,
    /// Every form.
    Short,
}

/// The names of this device and its hubs' peers, for the apps and the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameList {
    pub support: NameSupport,
    pub entries: Vec<NameEntry>,
}

/// What a lookup of a peer's name gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameAnswer {
    Address(Ipv4Addr),
    /// The name exists and has no address: the zone's own.
    Empty,
    /// No peer has the name, or none that can be reached now.
    NoSuchName,
}

/// Every known peer's names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerNames {
    entries: Vec<NameEntry>,
    /// Each short name, with its address while it is active.
    short: BTreeMap<PeerName, Option<Ipv4Addr>>,
}

impl PeerNames {
    /// The names of `hubs`, which come in order, the selected one first.
    pub fn new(hubs: &[NamedHub]) -> Self {
        let peers = || {
            hubs.iter()
                .flat_map(|hub| hub.peers.iter().map(move |peer| (hub, peer)))
        };
        let reached: Vec<ProvenPeer> = peers()
            .filter(|(_, named)| named.reached)
            .map(|(_, named)| named.peer.clone())
            .collect();
        let mut firsts = BTreeMap::new();
        for device in device_list::merge(reached) {
            let places = device.addresses.iter();
            let first = device.addresses.first().map(|place| place.address);
            firsts.extend(places.filter_map(|place| Some(((place.hub, place.address), first?))));
        }
        let first_of = |named: &NamedPeer| {
            let place = &named.peer.place;
            firsts.get(&(place.hub, place.address)).copied()
        };
        let mut short: BTreeMap<PeerName, Option<Ipv4Addr>> = BTreeMap::new();
        for (_, named) in peers() {
            for name in named.names().filter(|name| !is_reserved(name)) {
                match short.entry(name.clone()) {
                    Entry::Vacant(free) => {
                        free.insert(first_of(named));
                    }
                    Entry::Occupied(mut taken) if taken.get().is_none() => {
                        taken.insert(first_of(named));
                    }
                    Entry::Occupied(_) => {}
                }
            }
        }
        let entries = peers()
            .flat_map(|(hub, named)| named.names().map(move |name| (hub, named, name)))
            .map(|(hub, named, name)| {
                let place = &named.peer.place;
                let first = first_of(named);
                NameEntry {
                    name: name.clone(),
                    peer: place.peer.name().clone(),
                    hub: place.hub,
                    hub_name: hub.name.clone(),
                    address: place.address,
                    device_address: first.unwrap_or(place.address),
                    active: named.reached,
                    short: first.is_some() && short.get(name).copied().flatten() == first,
                }
            })
            .collect();
        Self { entries, short }
    }

    /// The names, hub by hub.
    pub fn entries(&self) -> &[NameEntry] {
        &self.entries
    }

    /// The short names that answer now.
    pub fn short_names(&self) -> impl Iterator<Item = &PeerName> {
        let active = self.short.iter().filter(|(_, address)| address.is_some());
        active.map(|(name, _)| name)
    }

    /// Whether any name answers now.
    pub fn is_active(&self) -> bool {
        self.entries.iter().any(|entry| entry.active)
    }

    /// Answers for `name`, lowercase and without a final dot; `None` when it is no peer's, so
    /// other resolvers may be asked. A peer that is known but not reached now is
    /// [`NameAnswer::NoSuchName`], never `None`.
    pub fn lookup(&self, name: &str) -> Option<NameAnswer> {
        let Some((label, hub)) = in_zone(name) else {
            let (_, address) = self
                .short
                .iter()
                .find(|(short, _)| short.as_str() == name)?;
            return Some(address.map_or(NameAnswer::NoSuchName, NameAnswer::Address));
        };
        let address = match (label, hub) {
            ("", _) => return Some(NameAnswer::Empty),
            (label, None) => self
                .short
                .iter()
                .find(|(short, _)| short.as_str() == label)
                .and_then(|(_, address)| *address),
            (label, Some(hub)) => self
                .entries
                .iter()
                .find(|entry| entry.name.as_str() == label && entry.hub_name.as_str() == hub)
                .filter(|entry| entry.active)
                .map(|entry| entry.address),
        };
        Some(address.map_or(NameAnswer::NoSuchName, NameAnswer::Address))
    }
}

/// The parts of `name` before the zone: a peer's and a hub's; `None` for a name outside it. The
/// zone's own name gives an empty peer.
fn in_zone(name: &str) -> Option<(&str, Option<&str>)> {
    let inside = name.strip_suffix(PEER_ZONE)?;
    if inside.is_empty() {
        return Some(("", None));
    }
    let inside = inside.strip_suffix('.')?;
    Some(match inside.split_once('.') {
        Some((peer, hub)) => (peer, Some(hub)),
        None => (inside, None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DeviceKind, HostNumber, Peer, Presence, Timestamp, WgPublicKey,
        device::{DeviceId, DeviceKey},
        device_list::DeviceAddress,
    };

    const HOME: u8 = 201;
    const OFFICE: u8 = 202;

    fn device(seed: u8) -> Option<DeviceId> {
        Some(DeviceKey::from_bytes([seed; 32]).id())
    }

    fn online() -> Option<Presence> {
        Some(Presence::Online {
            last_handshake: Timestamp::from_unix_seconds(1_000),
        })
    }

    fn offline() -> Option<Presence> {
        Some(Presence::Offline { last_seen: None })
    }

    /// The peer `name` at host `host` of the hub `on`.
    fn peer(
        on: u8,
        (name, host): (&str, u8),
        presence: Option<Presence>,
        device: Option<DeviceId>,
    ) -> NamedPeer {
        let peer = Peer::new(
            name.parse().unwrap(),
            DeviceKind::Node,
            HostNumber::new(host).unwrap(),
            Vec::new(),
        )
        .unwrap();
        NamedPeer {
            peer: ProvenPeer {
                place: DeviceAddress {
                    hub: ProfileId::from_hub_key(WgPublicKey::from_bytes([on; 32])),
                    address: Ipv4Addr::new(10, on, 0, host),
                    peer,
                    presence,
                },
                device,
                names: Vec::new(),
            },
            reached: true,
        }
    }

    /// `peer` with the names an admin gave it.
    fn called(mut peer: NamedPeer, names: &[&str]) -> NamedPeer {
        peer.peer.names = names.iter().map(|name| name.parse().unwrap()).collect();
        peer
    }

    fn away(mut peer: NamedPeer) -> NamedPeer {
        peer.reached = false;
        peer
    }

    fn names(home: Vec<NamedPeer>, office: Vec<NamedPeer>) -> PeerNames {
        let hub = |name: &str, peers| NamedHub {
            name: name.parse().unwrap(),
            peers,
        };
        PeerNames::new(&[hub("home", home), hub("office", office)])
    }

    fn at(on: u8, host: u8) -> Option<NameAnswer> {
        Some(NameAnswer::Address(Ipv4Addr::new(10, on, 0, host)))
    }

    const NOBODY: Option<NameAnswer> = Some(NameAnswer::NoSuchName);

    #[test]
    fn test_lookup_all_three_forms_lead_to_the_peer() {
        let names = names(vec![peer(HOME, ("royalmac", 20), online(), None)], vec![]);

        for form in [
            "royalmac",
            "royalmac.groupn.internal",
            "royalmac.home.groupn.internal",
        ] {
            assert_eq!(names.lookup(form), at(HOME, 20), "{form}");
        }
        assert!(names.is_active());
        assert_eq!(
            names.entries()[0].full_name(),
            "royalmac.home.groupn.internal"
        );
    }

    #[test]
    fn test_lookup_leaves_other_names_to_other_resolvers() {
        let names = names(vec![peer(HOME, ("royalmac", 20), online(), None)], vec![]);

        for other in [
            "example.com",
            "nosuch",
            "royalmac.lan",
            "xgroupn.internal",
            "internal",
            "",
        ] {
            assert_eq!(names.lookup(other), None, "{other}");
        }
    }

    #[test]
    fn test_lookup_never_leaves_a_name_of_the_zone_or_of_a_known_peer_to_others() {
        let known = away(peer(HOME, ("royalmac", 20), online(), None));
        for names in [names(vec![known], vec![]), PeerNames::default()] {
            for unknown in [
                "nosuch.groupn.internal",
                "royalmac.groupn.internal",
                "royalmac.home.groupn.internal",
                "royalmac.nohub.groupn.internal",
                "a.royalmac.home.groupn.internal",
                ".groupn.internal",
            ] {
                let answer = names.lookup(unknown);
                assert!(
                    matches!(answer, Some(NameAnswer::NoSuchName | NameAnswer::Empty)),
                    "{unknown}"
                );
            }
            assert_eq!(names.lookup("groupn.internal"), Some(NameAnswer::Empty));
            assert!(!names.is_active());
        }
        let known = away(peer(HOME, ("royalmac", 20), online(), None));
        assert_eq!(names(vec![known], vec![]).lookup("royalmac"), NOBODY);
    }

    #[test]
    fn test_lookup_an_offline_peer_keeps_its_address() {
        let names = names(vec![peer(HOME, ("nas", 24), offline(), None)], vec![]);

        assert_eq!(names.lookup("nas"), at(HOME, 24));
    }

    #[test]
    fn test_lookup_one_name_on_two_hubs_is_the_first_hubs() {
        let names = names(
            vec![peer(HOME, ("nas", 24), offline(), device(1))],
            vec![peer(OFFICE, ("nas", 40), online(), device(2))],
        );

        assert_eq!(names.lookup("nas"), at(HOME, 24));
        assert_eq!(names.lookup("nas.office.groupn.internal"), at(OFFICE, 40));
        let short: Vec<bool> = names.entries().iter().map(|entry| entry.short).collect();
        assert_eq!(short, [true, false]);
    }

    #[test]
    fn test_lookup_a_hub_that_is_not_reached_leaves_the_name_to_the_next() {
        let names = names(
            vec![away(peer(HOME, ("nas", 24), online(), None))],
            vec![peer(OFFICE, ("nas", 40), online(), None)],
        );

        assert_eq!(names.lookup("nas"), at(OFFICE, 40));
        assert_eq!(names.lookup("nas.home.groupn.internal"), NOBODY);
    }

    #[test]
    fn test_lookup_a_proven_device_on_two_hubs_is_reached_where_it_is_online() {
        let names = names(
            vec![peer(HOME, ("laptop", 23), offline(), device(1))],
            vec![
                peer(OFFICE, ("laptop", 40), online(), device(1)),
                peer(OFFICE, ("work-laptop", 41), online(), None),
            ],
        );

        assert_eq!(names.lookup("laptop"), at(OFFICE, 40));
        assert_eq!(names.lookup("laptop.home.groupn.internal"), at(HOME, 23));
        let short: Vec<bool> = names.entries().iter().map(|entry| entry.short).collect();
        assert_eq!(short, [true, true, true]);
    }

    #[test]
    fn test_lookup_each_name_of_one_device_leads_to_it() {
        let names = names(
            vec![peer(HOME, ("phone", 26), online(), device(1))],
            vec![peer(OFFICE, ("work-phone", 30), online(), device(1))],
        );

        assert_eq!(names.lookup("phone"), at(HOME, 26));
        assert_eq!(names.lookup("work-phone"), at(HOME, 26));
        assert_eq!(
            names.lookup("work-phone.office.groupn.internal"),
            at(OFFICE, 30)
        );
    }

    #[test]
    fn test_lookup_a_manual_name_works_in_all_three_forms_as_the_peers_own() {
        let nas = called(
            peer(HOME, ("nas-04", 24), online(), None),
            &["bank", "files"],
        );
        let names = names(vec![nas], vec![]);

        for name in ["nas-04", "bank", "files"] {
            for form in [
                name.to_owned(),
                format!("{name}.groupn.internal"),
                format!("{name}.home.groupn.internal"),
            ] {
                assert_eq!(names.lookup(&form), at(HOME, 24), "{form}");
            }
        }
        let entries: Vec<(&str, bool)> = names
            .entries()
            .iter()
            .map(|entry| (entry.name.as_str(), entry.is_manual()))
            .collect();
        assert_eq!(
            entries,
            [("nas-04", false), ("bank", true), ("files", true)]
        );
    }

    #[test]
    fn test_lookup_a_manual_name_of_a_peer_not_reached_never_goes_to_others() {
        let nas = called(peer(HOME, ("nas-04", 24), online(), None), &["bank"]);
        let names = names(vec![away(nas)], vec![]);

        assert_eq!(names.lookup("bank"), NOBODY);
        assert!(!names.entries()[1].short);
    }

    #[test]
    fn test_lookup_a_manual_name_on_one_hub_and_a_device_on_the_next_is_the_first_hubs() {
        let given = called(peer(HOME, ("nas-04", 24), offline(), None), &["bank"]);
        let own = peer(OFFICE, ("bank", 40), online(), None);
        let first = names(vec![given.clone()], vec![own.clone()]);
        assert_eq!(first.lookup("bank"), at(HOME, 24));
        assert_eq!(first.lookup("bank.office.groupn.internal"), at(OFFICE, 40));

        let away_first = names(vec![away(given)], vec![own]);
        assert_eq!(away_first.lookup("bank"), at(OFFICE, 40));
    }

    #[test]
    fn test_lookup_a_manual_name_leads_to_the_devices_first_address() {
        let names = names(
            vec![peer(HOME, ("laptop", 23), online(), device(1))],
            vec![called(
                peer(OFFICE, ("laptop", 40), online(), device(1)),
                &["work"],
            )],
        );

        assert_eq!(names.lookup("work"), at(HOME, 23));
        assert_eq!(names.lookup("work.office.groupn.internal"), at(OFFICE, 40));
        for entry in names.entries() {
            assert_eq!(entry.device_address, Ipv4Addr::new(10, HOME, 0, 23));
            assert!(entry.short);
        }
    }

    #[test]
    fn test_lookup_reserved_manual_name_from_a_hub_has_no_short_form() {
        let nas = called(peer(HOME, ("nas-04", 24), online(), None), &["wpad"]);
        let names = names(vec![nas], vec![]);

        assert_eq!(names.lookup("wpad"), None);
        assert_eq!(names.lookup("wpad.groupn.internal"), NOBODY);
        assert!(!names.entries()[1].short);
    }

    #[test]
    fn test_lookup_reserved_names_have_no_short_form() {
        for reserved in RESERVED {
            let names = names(vec![peer(HOME, (reserved, 24), online(), None)], vec![]);

            assert_eq!(names.lookup(reserved), None, "{reserved}");
            let suffixed = format!("{reserved}.{PEER_ZONE}");
            assert_eq!(names.lookup(&suffixed), NOBODY, "{reserved}");
            assert!(!names.entries()[0].short);
        }
    }
}
