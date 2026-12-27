//! The fake LAN that ListPeers and ListServices answer with: the design's sample peers on
//! 10.66.0.x, with presence and reachability the console can change.

use std::{fmt, net::Ipv4Addr, num::NonZeroU16};

use shared::{
    AccessLevel, AdminAction, DeviceKind, HostNumber, LocalService, Overlay, Peer, PeerName,
    PeerStatus, PhoneApp, Presence, ProfileId, Protocol, Reachability, ServiceEntry, ServiceSpec,
    Timestamp,
    api::{ApiError, ListedNames, MAX_MANUAL_NAMES, PeerList, ServiceList, check_manual_names},
    device::DeviceKey,
    device_list::{DeviceAddress, ProvenPeer},
};

/// How long ago the hub last checked a service, for the states that carry a time.
const CHECKED_SECONDS_AGO: i64 = 20;

/// When an offline sample peer was last seen: "2 h ago".
const LAST_SEEN_SECONDS_AGO: i64 = 2 * 60 * 60;

/// A peer's presence as the fake keeps it. An online peer's handshake stays the same age, as a
/// keepalive would keep it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Online { seconds_ago: i64 },
    Offline { last_seen: Option<Timestamp> },
}

#[derive(Debug, Clone)]
struct FakePeer {
    peer: Peer,
    seen: Seen,
    /// Whether it shares this device's LAN, so its traffic goes over it while it is online.
    direct: bool,
    /// What its key is made from when it proves which device it is: the same on every hub.
    device: Option<u8>,
    /// The names an admin gave it besides its own.
    names: Vec<PeerName>,
}

/// The sample devices that are on two hubs.
const NAS: u8 = 1;
const PHONE: u8 = 2;
const LAPTOP: u8 = 3;

/// As many names as a peer can have besides its own, one of them long.
const EIGHT_NAMES: [&str; MAX_MANUAL_NAMES] = [
    "cache",
    "docs",
    "photos",
    "media",
    "backup",
    "print",
    "git",
    "visitor-registration-terminal",
];

/// A reachability set from the console: [`Lan::set_reachability`] stamps it with a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    NotChecked,
    Checking,
    Reachable,
    Unreachable,
}

/// A console command named a peer or service the fake LAN does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotOnLan(String);

impl fmt::Display for NotOnLan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the fake LAN has no {}", self.0)
    }
}

impl std::error::Error for NotOnLan {}

impl NotOnLan {
    pub(crate) const fn named(what: String) -> Self {
        Self(what)
    }
}

/// The peers and services the hub would list.
#[derive(Debug, Clone)]
pub struct Lan {
    peers: Vec<FakePeer>,
    services: Vec<ServiceEntry>,
    /// Whether the hub knows names set by hand; one from before them lists none.
    takes_names: bool,
}

impl Lan {
    /// The design's sample: this device (laptop-07, 10.66.0.21), four nodes and two phones, with
    /// a published subnet, one phone offline and a service in each reachability state.
    pub fn sample(now: Timestamp) -> Self {
        let online = |seconds_ago| Seen::Online { seconds_ago };
        let peers = vec![
            fake_peer("laptop-07", DeviceKind::Node, 21, &[], online(5)),
            fake_peer("desk-01", DeviceKind::Node, 22, &[], online(12)).called(&EIGHT_NAMES),
            fake_peer("laptop-02", DeviceKind::Node, 23, &[], online(70))
                .proving(LAPTOP)
                .called(&["reception"]),
            fake_peer(
                "nas-04",
                DeviceKind::Node,
                24,
                &["192.168.50.0/24"],
                online(48),
            )
            .proving(NAS)
            .called(&["bank", "files"]),
            fake_peer(
                "phone-03",
                DeviceKind::App,
                25,
                &[],
                Seen::Offline {
                    last_seen: Some(seconds_before(now, LAST_SEEN_SECONDS_AGO)),
                },
            ),
            fake_peer("phone-05", DeviceKind::App, 26, &[], online(30))
                .with_groupn_app()
                .proving(PHONE),
        ];
        let checked_at = seconds_before(now, CHECKED_SECONDS_AGO);
        let services = vec![
            entry(
                "desk-01",
                "Remote desktop",
                Protocol::Tcp,
                3389,
                reachable(checked_at),
            ),
            at(
                entry("desk-01", "SSH", Protocol::Tcp, 22, reachable(checked_at)),
                AccessLevel::Full,
            ),
            entry(
                "laptop-02",
                "Game server",
                Protocol::Udp,
                27015,
                Reachability::NotChecked,
            ),
            at(
                entry(
                    "nas-04",
                    "File share",
                    Protocol::Tcp,
                    445,
                    reachable(checked_at),
                ),
                AccessLevel::Internet,
            ),
            entry(
                "nas-04",
                "Photos web app",
                Protocol::Tcp,
                8080,
                Reachability::Unreachable { checked_at },
            ),
            entry(
                "nas-04",
                "Media server",
                Protocol::Tcp,
                8096,
                Reachability::Checking,
            ),
        ];
        Self {
            peers,
            services,
            takes_names: true,
        }
    }

    /// Only this device, and no services: the views' empty pages.
    pub fn empty(now: Timestamp) -> Self {
        let mut lan = Self::sample(now);
        lan.peers.truncate(1);
        lan.services.clear();
        lan
    }

    /// Nobody at all, until a device is placed on it.
    pub const fn alone() -> Self {
        Self {
            peers: Vec::new(),
            services: Vec::new(),
            takes_names: true,
        }
    }

    /// The LAN of a hub that is not the first sample's: `device`, a node with one service, three
    /// of the sample's devices, one of them under another name, and another device that is called
    /// desk-01 too.
    pub fn office(device: &Peer) -> Self {
        let online = Seen::Online { seconds_ago: 20 };
        let mut lan = Self {
            peers: vec![
                fake_peer("build-01", DeviceKind::Node, 15, &[], online),
                fake_peer("desk-01", DeviceKind::Node, 22, &[], online).called(&["workshop"]),
                fake_peer("laptop-02", DeviceKind::Node, 41, &[], online).proving(LAPTOP),
                fake_peer("nas-04", DeviceKind::Node, 40, &[], online).proving(NAS),
                fake_peer("work-phone", DeviceKind::App, 42, &[], online)
                    .with_groupn_app()
                    .proving(PHONE),
            ],
            services: vec![entry(
                "build-01",
                "Build pages",
                Protocol::Tcp,
                8080,
                Reachability::NotChecked,
            )],
            takes_names: true,
        };
        lan.place(device, &[]);
        lan
    }

    /// Every peer with its presence as of `now`.
    pub fn peers(&self, now: Timestamp) -> PeerList {
        let peers = self
            .peers
            .iter()
            .map(|fake| PeerStatus {
                peer: fake.peer.clone(),
                presence: fake.seen.presence(now),
            })
            .collect();
        let named = self.peers.iter().filter(|fake| !fake.names.is_empty());
        let names = named.map(|fake| ListedNames {
            host: fake.peer.host(),
            names: fake.names.clone(),
        });
        PeerList {
            peers,
            devices: Vec::new(),
            names: self.takes_names.then(|| names.collect()),
        }
    }

    /// The names an admin gave the peer at `host`.
    pub fn names_of(&self, host: HostNumber) -> Vec<PeerName> {
        let mut peers = self.peers.iter();
        peers
            .find(|fake| fake.peer.host() == host)
            .map(|fake| self.listed_names(fake))
            .unwrap_or_default()
    }

    fn listed_names(&self, fake: &FakePeer) -> Vec<PeerName> {
        if self.takes_names {
            fake.names.clone()
        } else {
            Vec::new()
        }
    }

    /// Whether the hub knows names set by hand.
    pub const fn takes_names(&self) -> bool {
        self.takes_names
    }

    /// Makes the hub one that knows names set by hand, or one from before them.
    pub const fn set_takes_names(&mut self, takes_names: bool) {
        self.takes_names = takes_names;
    }

    /// Gives a peer these names and takes them from any other, as another admin could meanwhile.
    ///
    /// # Errors
    /// [`NotOnLan`] for a name the LAN does not hold.
    pub fn call(&mut self, name: &str, names: &[PeerName]) -> Result<(), NotOnLan> {
        self.named(name)?;
        for fake in &mut self.peers {
            if fake.peer.name().as_str() == name {
                fake.names = names.to_vec();
            } else {
                fake.names.retain(|held| !names.contains(held));
            }
        }
        Ok(())
    }

    /// Every peer but `own`, as the hub `hub` on `overlay` shows it in the list of devices.
    pub fn proven(
        &self,
        hub: ProfileId,
        overlay: Overlay,
        own: HostNumber,
        now: Timestamp,
    ) -> Vec<ProvenPeer> {
        self.peers
            .iter()
            .filter(|fake| fake.peer.host() != own)
            .map(|fake| ProvenPeer {
                place: DeviceAddress {
                    hub,
                    peer: fake.peer.clone(),
                    address: fake.peer.address(overlay),
                    presence: Some(fake.seen.presence(now)),
                },
                device: fake
                    .device
                    .map(|seed| DeviceKey::from_bytes([seed; 32]).id()),
                names: self.listed_names(fake),
            })
            .collect()
    }

    fn named(&mut self, name: &str) -> Result<&mut FakePeer, NotOnLan> {
        self.peers
            .iter_mut()
            .find(|fake| fake.peer.name().as_str() == name)
            .ok_or_else(|| NotOnLan(format!("peer {name}")))
    }

    /// Takes a peer's proof of which device it is, as an older app or phone has none.
    ///
    /// # Errors
    /// [`NotOnLan`] for a name the LAN does not hold.
    pub fn forget_proof(&mut self, name: &str) -> Result<(), NotOnLan> {
        self.named(name)?.device = None;
        Ok(())
    }

    /// Every announced service with its reachability.
    pub fn services(&self) -> ServiceList {
        ServiceList {
            services: self.services.clone(),
        }
    }

    /// Brings a peer online, or takes it offline as last seen now.
    ///
    /// # Errors
    /// [`NotOnLan`] for a name the LAN does not hold.
    pub fn set_online(&mut self, name: &str, online: bool, now: Timestamp) -> Result<(), NotOnLan> {
        let fake = self.named(name)?;
        fake.seen = match (online, fake.seen) {
            (true, Seen::Online { .. }) | (false, Seen::Offline { .. }) => fake.seen,
            (true, Seen::Offline { .. }) => Seen::Online { seconds_ago: 0 },
            (false, Seen::Online { seconds_ago }) => Seen::Offline {
                last_seen: Some(seconds_before(now, seconds_ago)),
            },
        };
        Ok(())
    }

    /// Puts a peer on this device's LAN, or takes it off.
    ///
    /// # Errors
    /// [`NotOnLan`] for a name the LAN does not hold.
    pub fn set_direct(&mut self, name: &str, direct: bool) -> Result<(), NotOnLan> {
        self.named(name)?.direct = direct;
        Ok(())
    }

    /// The addresses on `overlay` of the online peers on this device's LAN.
    pub fn direct(&self, overlay: Overlay) -> Vec<Ipv4Addr> {
        self.peers
            .iter()
            .filter(|fake| fake.direct && matches!(fake.seen, Seen::Online { .. }))
            .map(|fake| fake.peer.address(overlay))
            .collect()
    }

    /// Returns the peer other than `except` that uses `host`.
    pub fn used_by(&self, host: HostNumber, except: &PeerName) -> Option<&PeerName> {
        self.peers
            .iter()
            .map(|fake| &fake.peer)
            .find(|peer| peer.host() == host && peer.name() != except)
            .map(Peer::name)
    }

    /// The host numbers no peer uses, lowest first.
    pub fn free_hosts(&self) -> Vec<HostNumber> {
        (HostNumber::MIN..=HostNumber::MAX)
            .filter_map(|value| HostNumber::new(value).ok())
            .filter(|host| self.peers.iter().all(|fake| fake.peer.host() != *host))
            .collect()
    }

    /// Shows this device as the hub would after an address change or an announce: `device` at
    /// its address, announcing `announced`.
    pub fn place(&mut self, device: &Peer, announced: &[ServiceSpec]) {
        let found = self
            .peers
            .iter_mut()
            .find(|fake| fake.peer.name() == device.name());
        match found {
            Some(fake) => fake.peer = device.clone(),
            None => self.peers.insert(
                0,
                FakePeer {
                    peer: device.clone(),
                    seen: Seen::Online { seconds_ago: 0 },
                    direct: false,
                    device: None,
                    names: Vec::new(),
                },
            ),
        }
        self.services.retain(|entry| &entry.peer != device.name());
        self.services
            .extend(announced.iter().map(|service| ServiceEntry {
                peer: device.name().clone(),
                service: service.clone(),
                reachability: Reachability::NotChecked,
            }));
    }

    /// Returns the peer named `name`.
    ///
    /// # Errors
    /// [`ApiError::PeerNotFound`] for a name the LAN does not hold.
    pub fn peer(&self, name: &PeerName) -> Result<&Peer, ApiError> {
        self.peers
            .iter()
            .map(|fake| &fake.peer)
            .find(|peer| peer.name() == name)
            .ok_or_else(|| ApiError::PeerNotFound { name: name.clone() })
    }

    /// Checks an admin action against the LAN, as the server does before it issues a
    /// challenge and again before it runs one.
    ///
    /// # Errors
    /// [`ApiError::NameTaken`], [`ApiError::AddressTaken`] or [`ApiError::PeerNotFound`].
    pub fn check_admin(&self, action: &AdminAction) -> Result<(), ApiError> {
        match action {
            AdminAction::AddPeer { peer } => {
                self.check_name_free(peer.name(), None)?;
                self.check_free(peer.host(), peer.name())
            }
            AdminAction::SetPeerNames { name, names } => {
                self.peer(name)?;
                check_manual_names(names)?;
                names
                    .iter()
                    .try_for_each(|wanted| self.check_name_free(wanted, Some(name)))
            }
            AdminAction::ReaddressPeer { name, host } => {
                self.peer(name)?;
                self.check_free(*host, name)
            }
            AdminAction::RevokePeer { name }
            | AdminAction::ExportBundle { name }
            | AdminAction::SetPeerServices { name, .. }
            | AdminAction::SetPhoneApp { name, .. } => self.peer(name).map(|_| ()),
            AdminAction::Unlock
            | AdminAction::SetRealitySni { .. }
            | AdminAction::SetCdn { .. } => Ok(()),
        }
    }

    /// Checks an admin action, then changes the LAN as the hub would after it. A new peer is
    /// offline until its device connects; a revoked peer leaves with its services.
    ///
    /// # Errors
    /// As [`Lan::check_admin`].
    pub fn apply_admin(&mut self, action: &AdminAction) -> Result<(), ApiError> {
        self.check_admin(action)?;
        match action {
            AdminAction::AddPeer { peer } => self.peers.push(FakePeer {
                peer: peer.clone(),
                seen: Seen::Offline { last_seen: None },
                direct: false,
                device: None,
                names: Vec::new(),
            }),
            AdminAction::SetPeerNames { name, names } => {
                if let Some(fake) = self.peers.iter_mut().find(|fake| fake.peer.name() == name) {
                    fake.names.clone_from(names);
                }
            }
            AdminAction::RevokePeer { name } => {
                self.peers.retain(|fake| fake.peer.name() != name);
                self.services.retain(|entry| &entry.peer != name);
            }
            AdminAction::ReaddressPeer { name, host } => {
                if let Some(fake) = self.peers.iter_mut().find(|fake| fake.peer.name() == name) {
                    let peer = &fake.peer;
                    fake.peer =
                        Peer::new(name.clone(), peer.kind(), *host, peer.subnets().to_vec())
                            .map_err(|error| ApiError::Invalid {
                                message: error.to_string(),
                            })?;
                }
            }
            AdminAction::SetPeerServices { name, services } => {
                self.services.retain(|entry| &entry.peer != name);
                self.services
                    .extend(services.iter().map(|service| ServiceEntry {
                        peer: name.clone(),
                        service: service.clone(),
                        reachability: Reachability::NotChecked,
                    }));
            }
            AdminAction::SetPhoneApp { name, app } => {
                if let Some(fake) = self.peers.iter_mut().find(|fake| fake.peer.name() == name) {
                    fake.peer = fake.peer.clone().with_phone_app(*app);
                }
            }
            AdminAction::Unlock
            | AdminAction::ExportBundle { .. }
            | AdminAction::SetRealitySni { .. }
            | AdminAction::SetCdn { .. } => {}
        }
        Ok(())
    }

    /// Refuses `wanted` while a peer has it, as its own or set by hand; `holder` may keep the
    /// latter.
    fn check_name_free(
        &self,
        wanted: &PeerName,
        holder: Option<&PeerName>,
    ) -> Result<(), ApiError> {
        let taken = self.peers.iter().any(|fake| {
            let name = fake.peer.name();
            name == wanted || (Some(name) != holder && fake.names.contains(wanted))
        });
        if taken {
            return Err(ApiError::NameTaken {
                name: wanted.clone(),
            });
        }
        Ok(())
    }

    fn check_free(&self, host: HostNumber, name: &PeerName) -> Result<(), ApiError> {
        match self.used_by(host, name) {
            Some(by) => Err(ApiError::AddressTaken {
                host,
                by: by.clone(),
            }),
            None => Ok(()),
        }
    }

    /// Sets what the hub's last probe found for the service `peer` announces on `port`.
    ///
    /// # Errors
    /// [`NotOnLan`] when no such service is announced.
    pub fn set_reachability(
        &mut self,
        peer: &str,
        port: u16,
        probe: Probe,
        now: Timestamp,
    ) -> Result<(), NotOnLan> {
        let entry = self
            .services
            .iter_mut()
            .find(|entry| entry.peer.as_str() == peer && entry.service.port.get() == port)
            .ok_or_else(|| NotOnLan(format!("service on {peer} port {port}")))?;
        entry.reachability = match probe {
            Probe::NotChecked => Reachability::NotChecked,
            Probe::Checking => Reachability::Checking,
            Probe::Reachable => Reachability::Reachable { checked_at: now },
            Probe::Unreachable => Reachability::Unreachable { checked_at: now },
        };
        Ok(())
    }
}

/// The design's services on this device: one announced, one kept from peers.
pub fn sample_local() -> Vec<LocalService> {
    vec![
        LocalService {
            service: spec("Game server", Protocol::Udp, 27015),
            announced: true,
        },
        LocalService {
            service: spec("Printer settings page", Protocol::Tcp, 631),
            announced: false,
        },
    ]
}

fn fake_peer(name: &str, kind: DeviceKind, host: u8, subnets: &[&str], seen: Seen) -> FakePeer {
    // The samples are fixed in this file and checked by its tests, so they always parse.
    let peer = Peer::new(
        name.parse().expect("a sample peer name is a DNS label"),
        kind,
        HostNumber::new(host).expect("a sample host number is in 2-254"),
        subnets
            .iter()
            .map(|subnet| subnet.parse().expect("a sample subnet is a network"))
            .collect(),
    )
    .expect("a sample peer is valid");
    FakePeer {
        peer,
        seen,
        direct: false,
        device: None,
        names: Vec::new(),
    }
}

impl FakePeer {
    /// The same peer, proving that it is the device with a key made from `seed`.
    fn proving(self, seed: u8) -> Self {
        Self {
            device: Some(seed),
            ..self
        }
    }

    /// The same peer with the names an admin gave it.
    fn called(self, names: &[&str]) -> Self {
        // As in `fake_peer`: fixed samples, checked by the tests.
        let names = names
            .iter()
            .map(|name| name.parse().expect("a sample name is a DNS label"));
        Self {
            names: names.collect(),
            ..self
        }
    }

    /// The same phone with GrouPN's app, which can prove itself; sing-box can't.
    fn with_groupn_app(self) -> Self {
        Self {
            peer: self.peer.with_phone_app(PhoneApp::Groupn),
            ..self
        }
    }
}

impl Seen {
    fn presence(self, now: Timestamp) -> Presence {
        match self {
            Self::Online { seconds_ago } => Presence::Online {
                last_handshake: seconds_before(now, seconds_ago),
            },
            Self::Offline { last_seen } => Presence::Offline { last_seen },
        }
    }
}

fn entry(
    peer: &str,
    name: &str,
    protocol: Protocol,
    port: u16,
    reachability: Reachability,
) -> ServiceEntry {
    // As in `fake_peer`: fixed samples, checked by the tests.
    ServiceEntry {
        peer: peer.parse().expect("a sample peer name is a DNS label"),
        service: spec(name, protocol, port),
        reachability,
    }
}

/// `entry` announced at `level`.
fn at(mut entry: ServiceEntry, level: AccessLevel) -> ServiceEntry {
    entry.service.level = level;
    entry
}

fn spec(name: &str, protocol: Protocol, port: u16) -> ServiceSpec {
    // As in `fake_peer`: fixed samples, checked by the tests.
    ServiceSpec {
        name: name.parse().expect("a sample service name is valid"),
        protocol,
        port: NonZeroU16::new(port).expect("a sample port is not 0"),
        level: AccessLevel::default(),
    }
}

const fn reachable(checked_at: Timestamp) -> Reachability {
    Reachability::Reachable { checked_at }
}

const fn seconds_before(now: Timestamp, seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(now.unix_seconds() - seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Timestamp = Timestamp::from_unix_seconds(1_800_000_000);

    #[test]
    fn test_sample_lan_matches_the_design() {
        let lan = Lan::sample(NOW);
        let peers = lan.peers(NOW).peers;
        assert_eq!(peers.len(), 6);
        let online = peers
            .iter()
            .filter(|status| matches!(status.presence, Presence::Online { .. }))
            .count();
        assert_eq!(online, 5);
        let nas = peers
            .iter()
            .find(|status| status.peer.name().as_str() == "nas-04");
        assert_eq!(nas.unwrap().peer.subnets().len(), 1);
        assert_eq!(lan.services().services.len(), 6);
    }

    #[test]
    fn test_set_online_keeps_the_last_handshake_as_last_seen() {
        let mut lan = Lan::sample(NOW);
        lan.set_online("nas-04", false, NOW).unwrap();
        let peers = lan.peers(NOW).peers;
        let nas = peers
            .iter()
            .find(|status| status.peer.name().as_str() == "nas-04");
        assert_eq!(
            nas.unwrap().presence,
            Presence::Offline {
                last_seen: Some(seconds_before(NOW, 48))
            }
        );
        lan.set_online("nas-04", true, NOW).unwrap();
        assert!(lan.set_online("nobody", true, NOW).is_err());
    }

    #[test]
    fn test_set_reachability_stamps_the_probe_time() {
        let mut lan = Lan::sample(NOW);
        lan.set_reachability("nas-04", 8080, Probe::Reachable, NOW)
            .unwrap();
        let services = lan.services().services;
        let photos = services
            .iter()
            .find(|entry| entry.service.port.get() == 8080);
        assert_eq!(
            photos.unwrap().reachability,
            Reachability::Reachable { checked_at: NOW }
        );
        assert!(
            lan.set_reachability("nas-04", 1, Probe::Checking, NOW)
                .is_err()
        );
    }

    fn name(text: &str) -> PeerName {
        text.parse().unwrap()
    }

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn new_node(text: &str, number: u8) -> Peer {
        Peer::new(name(text), DeviceKind::Node, host(number), Vec::new()).unwrap()
    }

    fn listed(lan: &Lan) -> Vec<(String, u8)> {
        lan.peers(NOW)
            .peers
            .iter()
            .map(|status| (status.peer.name().to_string(), status.peer.host().get()))
            .collect()
    }

    #[test]
    fn test_admin_add_peer_lists_it_offline() {
        let mut lan = Lan::sample(NOW);
        let added = AdminAction::AddPeer {
            peer: new_node("test-01", 40),
        };
        lan.apply_admin(&added).unwrap();
        let status = lan
            .peers(NOW)
            .peers
            .into_iter()
            .find(|status| status.peer.name().as_str() == "test-01")
            .unwrap();
        assert_eq!(status.peer.host(), host(40));
        assert_eq!(status.presence, Presence::Offline { last_seen: None });
    }

    #[test]
    fn test_admin_add_peer_refuses_a_taken_name_or_address() {
        let lan = Lan::sample(NOW);
        let same_name = AdminAction::AddPeer {
            peer: new_node("desk-01", 40),
        };
        assert_eq!(
            lan.check_admin(&same_name),
            Err(ApiError::NameTaken {
                name: name("desk-01")
            })
        );
        let same_host = AdminAction::AddPeer {
            peer: new_node("test-01", 22),
        };
        assert_eq!(
            lan.check_admin(&same_host),
            Err(ApiError::AddressTaken {
                host: host(22),
                by: name("desk-01"),
            })
        );
    }

    #[test]
    fn test_admin_revoke_removes_the_peer_and_its_services() {
        let mut lan = Lan::sample(NOW);
        let revoked = AdminAction::RevokePeer {
            name: name("nas-04"),
        };
        lan.apply_admin(&revoked).unwrap();
        assert!(listed(&lan).iter().all(|(peer, _)| peer != "nas-04"));
        assert!(
            lan.services()
                .services
                .iter()
                .all(|entry| entry.peer.as_str() != "nas-04")
        );
        assert_eq!(
            lan.apply_admin(&revoked),
            Err(ApiError::PeerNotFound {
                name: name("nas-04")
            })
        );
    }

    #[test]
    fn test_admin_readdress_moves_the_peer_and_keeps_its_subnets() {
        let mut lan = Lan::sample(NOW);
        let moved = AdminAction::ReaddressPeer {
            name: name("nas-04"),
            host: host(30),
        };
        lan.apply_admin(&moved).unwrap();
        let nas = lan.peer(&name("nas-04")).unwrap();
        assert_eq!(nas.host(), host(30));
        assert_eq!(nas.subnets().len(), 1);

        let taken = AdminAction::ReaddressPeer {
            name: name("nas-04"),
            host: host(22),
        };
        assert_eq!(
            lan.apply_admin(&taken),
            Err(ApiError::AddressTaken {
                host: host(22),
                by: name("desk-01"),
            })
        );
    }

    #[test]
    fn test_admin_set_peer_services_replaces_them_unchecked() {
        let mut lan = Lan::sample(NOW);
        let set = AdminAction::SetPeerServices {
            name: name("desk-01"),
            services: vec![spec("Web", Protocol::Tcp, 80)],
        };
        lan.apply_admin(&set).unwrap();
        let desk: Vec<_> = lan
            .services()
            .services
            .into_iter()
            .filter(|entry| entry.peer.as_str() == "desk-01")
            .collect();
        assert_eq!(desk.len(), 1);
        assert_eq!(desk[0].reachability, Reachability::NotChecked);
    }

    #[test]
    fn test_admin_set_peer_names_lists_them_and_keeps_them_from_others() {
        let mut lan = Lan::sample(NOW);
        let set = |peer: &str, names: &[&str]| AdminAction::SetPeerNames {
            name: name(peer),
            names: names.iter().map(|text| name(text)).collect(),
        };
        lan.apply_admin(&set("desk-01", &["cloud", "web"])).unwrap();
        lan.apply_admin(&set("desk-01", &["cloud"])).unwrap();

        assert_eq!(lan.names_of(host(22)), [name("cloud")]);
        let taken = |wanted: &str| Err(ApiError::NameTaken { name: name(wanted) });
        assert_eq!(lan.check_admin(&set("nas-04", &["cloud"])), taken("cloud"));
        assert_eq!(
            lan.check_admin(&set("nas-04", &["desk-01"])),
            taken("desk-01")
        );
        let add = AdminAction::AddPeer {
            peer: new_node("cloud", 40),
        };
        assert_eq!(lan.check_admin(&add), taken("cloud"));
        lan.apply_admin(&AdminAction::RevokePeer {
            name: name("desk-01"),
        })
        .unwrap();
        assert_eq!(lan.check_admin(&add), Ok(()));
    }

    #[test]
    fn test_sample_names_are_ones_a_hub_takes() {
        for lan in [Lan::sample(NOW), Lan::office(&new_node("laptop-07", 12))] {
            let listed = lan.peers(NOW).names.unwrap();
            assert!(!listed.is_empty());
            for given in listed {
                let peers = lan.peers(NOW).peers;
                let owner = peers
                    .iter()
                    .find(|status| status.peer.host() == given.host)
                    .unwrap();
                let same = AdminAction::SetPeerNames {
                    name: owner.peer.name().clone(),
                    names: given.names,
                };
                assert_eq!(lan.check_admin(&same), Ok(()));
            }
        }
        assert_eq!(Lan::sample(NOW).names_of(host(22)).len(), MAX_MANUAL_NAMES);
    }

    #[test]
    fn test_a_hub_from_before_names_lists_none_and_has_them_back_once_updated() {
        let mut lan = Lan::sample(NOW);
        lan.set_takes_names(false);
        assert_eq!(lan.peers(NOW).names, None);
        assert!(lan.names_of(host(24)).is_empty());
        lan.set_takes_names(true);
        assert_eq!(lan.names_of(host(24)), [name("bank"), name("files")]);
    }

    #[test]
    fn test_call_moves_a_name_to_the_peer_as_another_admin_would() {
        let mut lan = Lan::sample(NOW);
        lan.call("phone-05", &[name("bank")]).unwrap();
        assert_eq!(lan.names_of(host(24)), [name("files")]);
        assert_eq!(lan.names_of(host(26)), [name("bank")]);
        assert!(lan.call("nobody", &[]).is_err());
    }

    #[test]
    fn test_empty_lan_holds_only_this_device() {
        let lan = Lan::empty(NOW);
        assert_eq!(lan.peers(NOW).peers.len(), 1);
        assert!(lan.services().services.is_empty());
    }
}
