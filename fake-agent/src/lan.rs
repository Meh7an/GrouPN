//! The fake LAN that ListPeers and ListServices answer with: the design's sample peers on
//! 10.66.0.x, with presence and reachability the console can change.

use std::{fmt, num::NonZeroU16};

use shared::{
    DeviceKind, HostNumber, LocalService, Peer, PeerName, PeerStatus, Presence, Protocol,
    Reachability, ServiceEntry, ServiceSpec, Timestamp,
    api::{PeerList, ServiceList},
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
}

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

/// The peers and services the hub would list.
#[derive(Debug, Clone)]
pub struct Lan {
    peers: Vec<FakePeer>,
    services: Vec<ServiceEntry>,
}

impl Lan {
    /// The design's sample: this device (laptop-07, 10.66.0.21), four nodes and two phones, with
    /// a published subnet, one phone offline and a service in each reachability state.
    pub fn sample(now: Timestamp) -> Self {
        let online = |seconds_ago| Seen::Online { seconds_ago };
        let peers = vec![
            fake_peer("laptop-07", DeviceKind::Node, 21, &[], online(5)),
            fake_peer("desk-01", DeviceKind::Node, 22, &[], online(12)),
            fake_peer("laptop-02", DeviceKind::Node, 23, &[], online(70)),
            fake_peer(
                "nas-04",
                DeviceKind::Node,
                24,
                &["192.168.50.0/24"],
                online(48),
            ),
            fake_peer(
                "phone-03",
                DeviceKind::App,
                25,
                &[],
                Seen::Offline {
                    last_seen: Some(seconds_before(now, LAST_SEEN_SECONDS_AGO)),
                },
            ),
            fake_peer("phone-05", DeviceKind::App, 26, &[], online(30)),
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
            entry("desk-01", "SSH", Protocol::Tcp, 22, reachable(checked_at)),
            entry(
                "laptop-02",
                "Game server",
                Protocol::Udp,
                27015,
                Reachability::NotChecked,
            ),
            entry(
                "nas-04",
                "File share",
                Protocol::Tcp,
                445,
                reachable(checked_at),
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
        Self { peers, services }
    }

    /// Only this device, and no services: the views' empty pages.
    pub fn empty(now: Timestamp) -> Self {
        let mut lan = Self::sample(now);
        lan.peers.truncate(1);
        lan.services.clear();
        lan
    }

    /// Every peer with its presence as of `now`.
    pub fn peers(&self, now: Timestamp) -> PeerList {
        let peers = self
            .peers
            .iter()
            .map(|fake| PeerStatus {
                peer: fake.peer.clone(),
                presence: match fake.seen {
                    Seen::Online { seconds_ago } => Presence::Online {
                        last_handshake: seconds_before(now, seconds_ago),
                    },
                    Seen::Offline { last_seen } => Presence::Offline { last_seen },
                },
            })
            .collect();
        PeerList { peers }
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
        let fake = self
            .peers
            .iter_mut()
            .find(|fake| fake.peer.name().as_str() == name)
            .ok_or_else(|| NotOnLan(format!("peer {name}")))?;
        fake.seen = match (online, fake.seen) {
            (true, Seen::Online { .. }) | (false, Seen::Offline { .. }) => fake.seen,
            (true, Seen::Offline { .. }) => Seen::Online { seconds_ago: 0 },
            (false, Seen::Online { seconds_ago }) => Seen::Offline {
                last_seen: Some(seconds_before(now, seconds_ago)),
            },
        };
        Ok(())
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
    FakePeer { peer, seen }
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

fn spec(name: &str, protocol: Protocol, port: u16) -> ServiceSpec {
    // As in `fake_peer`: fixed samples, checked by the tests.
    ServiceSpec {
        name: name.parse().expect("a sample service name is valid"),
        protocol,
        port: NonZeroU16::new(port).expect("a sample port is not 0"),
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

    #[test]
    fn test_empty_lan_holds_only_this_device() {
        let lan = Lan::empty(NOW);
        assert_eq!(lan.peers(NOW).peers.len(), 1);
        assert!(lan.services().services.is_empty());
    }
}
