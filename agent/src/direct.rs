//! LAN direct path, the agreement (v0.3 M3.1): this device tells the companion of each connected
//! hub where it is on its LANs, and the companion names the peers of that hub that may share one.
//! What comes out is [`Candidates`], the peers a direct link may be tried with. No traffic moves
//! here: [`links`] keeps the links, and [`tracker`] decides for each peer when its traffic goes
//! direct and when it goes back to the hub (M3.2).
//!
//! The hub decides, so its answer is a lease: a peer it no longer names is gone at once, and
//! while the hub does not answer its peers stay for [`LEASE`] and no longer. Nothing is saved, so
//! after a restart a hub has to answer before any peer is a candidate again.
//!
//! The user's switch and what comes of it are on the [`Board`], which the status shows (M3.3).
//! While it is off this device has no address to announce: it withdraws what the hubs hold, and
//! every peer goes back to its hub at once.

pub(crate) mod links;
mod tracker;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    time::Duration,
};

use shared::{
    AgentStatus, ConnectionState, Overlay, ProfileId, ProfileName, Timestamp,
    api::ApiError,
    direct::{
        DirectAnnouncement, DirectPeer, DirectPeers, HubLanDirect, LanAddress, LanDirectOffer,
        LinkProblem, PairAccess,
    },
    tunnel::Slot,
};
use tokio::{
    sync::watch,
    task::JoinSet,
    time::{Instant, sleep_until},
};
use tracing::{info, warn};

use crate::{
    companion::{Companion, CompanionError},
    parts::Clock,
    sync,
};

/// How often each hub is told this device's addresses, and so how long a peer that came or left
/// can go unnoticed.
pub const ANNOUNCE_EVERY: Duration = Duration::from_secs(20);
/// How often a hub that is too old for this is asked again.
pub const ASK_OLD_HUB_EVERY: Duration = Duration::from_secs(60);
/// How long a hub's peers stay candidates while it does not answer.
pub const LEASE: Duration = Duration::from_secs(600);
/// How often the leases are checked while there are candidates. A sleep stops the timers but not
/// the lease, so this is how long a lease that ended meanwhile can outlive the wake.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// The peers a direct link may be tried with, by hub, each with the addresses that may share a
/// LAN with this device now. A hub with none is left out. A peer known through two hubs is two
/// peers, each with its own key and port.
pub type Candidates = BTreeMap<ProfileId, Vec<DirectPeer>>;

/// How LAN direct stands: whether the user has it on, what each hub answered, and what the links
/// carry.
#[derive(Debug, Default)]
pub(crate) struct Standing {
    enabled: bool,
    offers: BTreeMap<ProfileId, LanDirectOffer>,
    links: BTreeMap<ProfileId, LinkState>,
}

/// One hub's direct link.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LinkState {
    problem: Option<LinkProblem>,
    peers: Vec<Ipv4Addr>,
}

impl Standing {
    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The part of the hub `id`, as the status shows it.
    pub(crate) fn hub(&self, id: ProfileId) -> HubLanDirect {
        let link = self.links.get(&id).cloned().unwrap_or_default();
        HubLanDirect {
            offer: self.offers.get(&id).copied(),
            problem: link.problem.map(|problem| problem.sentence().to_owned()),
            peers: link.peers,
        }
    }
}

/// Where the switch, the agreement and the links each write their part of the [`Standing`], and
/// the agent reads it for the status.
#[derive(Debug, Clone, Default)]
pub(crate) struct Board(watch::Sender<Standing>);

impl Board {
    pub(crate) fn subscribe(&self) -> watch::Receiver<Standing> {
        self.0.subscribe()
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.0.borrow().enabled
    }

    pub(crate) fn set_enabled(&self, on: bool) {
        self.put(|standing| &mut standing.enabled, on);
    }

    fn set_offers(&self, offers: BTreeMap<ProfileId, LanDirectOffer>) {
        self.put(|standing| &mut standing.offers, offers);
    }

    fn set_links(&self, links: BTreeMap<ProfileId, LinkState>) {
        self.put(|standing| &mut standing.links, links);
    }

    fn put<T: PartialEq>(&self, part: impl FnOnce(&mut Standing) -> &mut T, value: T) {
        self.0.send_if_modified(|standing| {
            let part = part(standing);
            let changed = *part != value;
            *part = value;
            changed
        });
    }
}

/// A hub whose overlay this device carries.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Carried {
    name: ProfileName,
    overlay: Overlay,
    slot: Slot,
    /// Whether its companion can be called now, through its own link.
    reachable: bool,
}

/// The hubs whose overlay this device carries: the selected one in `lan` or `full`, and each
/// other one the user left connected. One that is reconnecting is carried but not reachable.
fn carried(status: &AgentStatus) -> BTreeMap<ProfileId, Carried> {
    status
        .profiles
        .iter()
        .filter_map(|hub| {
            let connection = hub.connection;
            let selection = connection.selection()?;
            if hub.selected && !selection.profile.uses_overlay() {
                return None;
            }
            let reachable = if hub.selected {
                sync::on_overlay(connection)
            } else {
                matches!(connection, ConnectionState::Connected { .. })
            };
            let carried = Carried {
                name: hub.name.clone(),
                overlay: Overlay::containing(hub.address),
                slot: hub.slot,
                reachable,
            };
            Some((hub.id, carried))
        })
        .collect()
}

/// A moment by both clocks. A sleep stops the monotonic one on some systems, and the wall clock
/// can be set back.
#[derive(Debug, Clone, Copy)]
struct Moment {
    steady: Instant,
    wall: Timestamp,
}

impl Moment {
    /// Whether [`LEASE`] has passed since `self`, by whichever clock says so. A wall clock before
    /// `self` was set back, and how long ago `self` was is then not known.
    fn lapsed(self, now: Self) -> bool {
        let wall = now.wall.unix_seconds() - self.wall.unix_seconds();
        now.steady.saturating_duration_since(self.steady) >= LEASE
            || u64::try_from(wall).map_or(true, |seconds| seconds >= LEASE.as_secs())
    }
}

/// What a hub last answered.
#[derive(Debug)]
struct Answer {
    peers: Vec<DirectPeer>,
    at: Moment,
}

#[derive(Debug)]
struct Hub {
    carried: Carried,
    answer: Option<Answer>,
    /// Whether it takes part, by its last answer; `None` before one and once that is too old.
    offer: Option<LanDirectOffer>,
    /// Whether the companion may still hold addresses of this device.
    announced: bool,
    due: Instant,
    /// The call in flight. An answer to any other is too late.
    calling: Option<u64>,
    fault: Option<String>,
}

/// One announcement to make.
#[derive(Debug)]
struct Call {
    hub: ProfileId,
    serial: u64,
    overlay: Overlay,
    announcement: DirectAnnouncement,
}

/// How a [`Call`] ended.
#[derive(Debug)]
struct Ended {
    hub: ProfileId,
    serial: u64,
    withdrew: bool,
    outcome: Result<DirectPeers, CompanionError>,
}

/// What each hub knows of this device and what it answered: the decisions, with no clock and no
/// socket of their own.
#[derive(Debug, Default)]
struct Hubs {
    own: Vec<LanAddress>,
    hubs: BTreeMap<ProfileId, Hub>,
    serial: u64,
}

impl Hubs {
    /// Takes the hubs carried now and this device's addresses. A hub no longer carried takes its
    /// peers with it; one that became reachable, and every hub when the addresses changed, is
    /// told at once.
    fn follow(
        &mut self,
        mut carried: BTreeMap<ProfileId, Carried>,
        own: &[LanAddress],
        now: Instant,
    ) {
        let moved = self.own != own;
        if moved {
            self.own = own.to_vec();
        }
        self.hubs.retain(|id, hub| {
            let Some(new) = carried.remove(id) else {
                return false;
            };
            if (new.slot, new.overlay) != (hub.carried.slot, hub.carried.overlay) {
                carried.insert(*id, new);
                return false;
            }
            if moved || (new.reachable && !hub.carried.reachable) {
                hub.due = now;
            }
            hub.carried = new;
            true
        });
        for (id, carried) in carried {
            self.hubs.insert(
                id,
                Hub {
                    carried,
                    answer: None,
                    offer: None,
                    announced: false,
                    due: now,
                    calling: None,
                    fault: None,
                },
            );
        }
    }

    /// Drops the peers of each hub whose lease has ended, and asks that hub again.
    fn expire(&mut self, now: Moment) {
        for hub in self.hubs.values_mut() {
            if hub.answer.take_if(|answer| answer.at.lapsed(now)).is_some() {
                hub.offer = None;
                hub.due = now.steady;
                info!(hub = %hub.carried.name, "the hub's word on LAN peers is too old to keep");
            }
        }
    }

    /// The calls due now, which count as made. With no address to announce, a hub is called only
    /// to withdraw what it may still hold.
    fn calls(&mut self, now: Instant) -> Vec<Call> {
        let mut calls = Vec::new();
        for (id, hub) in &mut self.hubs {
            if !hub.wants_call(&self.own) || hub.due > now {
                continue;
            }
            self.serial += 1;
            hub.calling = Some(self.serial);
            hub.due = now + ANNOUNCE_EVERY;
            hub.announced |= !self.own.is_empty();
            calls.push(Call {
                hub: *id,
                serial: self.serial,
                overlay: hub.carried.overlay,
                announcement: DirectAnnouncement {
                    addresses: self.own.clone(),
                    port: hub.carried.slot.direct_port(),
                },
            });
        }
        calls
    }

    /// Takes a call's answer. A hub that refuses this device, or has no such call, vouches for
    /// nobody; one that cannot be reached or that failed leaves its last answer to the lease.
    fn ended(&mut self, ended: Ended, now: Moment) {
        let Some(hub) = self
            .hubs
            .get_mut(&ended.hub)
            .filter(|hub| hub.calling == Some(ended.serial))
        else {
            return;
        };
        hub.calling = None;
        hub.report(ended.outcome.as_ref().err());
        match ended.outcome {
            Ok(answer) => {
                hub.announced &= !ended.withdrew;
                hub.offer = Some(if answer.offered {
                    LanDirectOffer::Offered
                } else {
                    LanDirectOffer::TurnedOff
                });
                hub.answer = Some(Answer {
                    peers: answer.peers,
                    at: now,
                });
            }
            Err(CompanionError::Refused(ApiError::Internal))
            | Err(CompanionError::Unreachable(_) | CompanionError::Malformed(_)) => {}
            Err(CompanionError::Refused(_)) => {
                hub.answer = None;
                hub.offer = None;
            }
            Err(CompanionError::NotOffered) => {
                hub.answer = None;
                hub.offer = Some(LanDirectOffer::TooOld);
                hub.announced = false;
                hub.due = hub.due.max(now.steady + ASK_OLD_HUB_EVERY);
            }
        }
    }

    /// Whether each hub takes part, by its last answer. None is known while this device has no
    /// address to announce, since then no hub is asked.
    fn offers(&self) -> BTreeMap<ProfileId, LanDirectOffer> {
        if self.own.is_empty() {
            return BTreeMap::new();
        }
        self.hubs
            .iter()
            .filter_map(|(id, hub)| Some((*id, hub.offer?)))
            .collect()
    }

    /// The peers that may be tried now: those the hub lets this device reach in full, at a direct
    /// link's port and the addresses that may share a LAN with it as it is now. The port is
    /// checked here too, since a hub older than the check passes any on.
    fn candidates(&self) -> Candidates {
        self.hubs
            .iter()
            .filter_map(|(id, hub)| {
                let peers: Vec<_> = hub
                    .answer
                    .as_ref()?
                    .peers
                    .iter()
                    .filter_map(|peer| self.reachable(peer))
                    .collect();
                (!peers.is_empty()).then_some((*id, peers))
            })
            .collect()
    }

    fn reachable(&self, peer: &DirectPeer) -> Option<DirectPeer> {
        if peer.access != PairAccess::All || !Slot::is_direct_port(peer.port) {
            return None;
        }
        let addresses: Vec<_> = peer
            .addresses
            .iter()
            .filter(|address| self.own.iter().any(|own| own.may_share_lan(address)))
            .copied()
            .collect();
        (!addresses.is_empty()).then(|| DirectPeer {
            addresses,
            ..peer.clone()
        })
    }

    /// When something is due next by the clock alone.
    fn next_wake(&self, now: Instant) -> Instant {
        let check = self.hubs.values().any(|hub| hub.answer.is_some());
        self.hubs
            .values()
            .filter(|hub| hub.wants_call(&self.own))
            .map(|hub| hub.due)
            .chain(check.then_some(now + CHECK_EVERY))
            .min()
            .unwrap_or(now + ANNOUNCE_EVERY)
    }
}

impl Hub {
    fn wants_call(&self, own: &[LanAddress]) -> bool {
        self.carried.reachable && self.calling.is_none() && (self.announced || !own.is_empty())
    }

    /// Logs why the hub names nobody when that changes, and that it answers again.
    fn report(&mut self, error: Option<&CompanionError>) {
        let hub = &self.carried.name;
        let fault = error.map(ToString::to_string);
        if fault == self.fault {
            return;
        }
        match error {
            None => info!(%hub, "the hub names LAN peers again"),
            Some(CompanionError::NotOffered) => {
                info!(%hub, "the hub is too old to name LAN peers; its peers stay on the hub path");
            }
            Some(error) => warn!(%hub, %error, "announcing this device's LAN addresses failed"),
        }
        self.fault = fault;
    }
}

/// While `board` has LAN direct on, announces `lans` to every hub `status` says is carried, and
/// keeps `candidates` to what the hubs answer, until the agent stops.
pub(crate) async fn run(
    mut status: watch::Receiver<AgentStatus>,
    mut lans: watch::Receiver<Vec<LanAddress>>,
    companion: Companion,
    clock: impl Clock,
    candidates: watch::Sender<Candidates>,
    board: Board,
) {
    let mut hubs = Hubs::default();
    let mut calls = JoinSet::new();
    let mut standing = board.subscribe();
    loop {
        let now = Moment {
            steady: Instant::now(),
            wall: clock.now(),
        };
        let enabled = standing.borrow_and_update().is_enabled();
        let mut own = lans.borrow_and_update().clone();
        if !enabled {
            own.clear();
        }
        let carried = carried(&status.borrow_and_update());
        hubs.follow(carried, &own, now.steady);
        hubs.expire(now);
        publish(&candidates, hubs.candidates());
        board.set_offers(hubs.offers());
        for call in hubs.calls(now.steady) {
            calls.spawn(announce(companion.on(call.overlay), call));
        }
        let ended = tokio::select! {
            changed = status.changed() => match changed {
                Ok(()) => None,
                Err(_) => break,
            },
            changed = lans.changed() => match changed {
                Ok(()) => None,
                Err(_) => break,
            },
            Ok(()) = standing.changed() => None,
            Some(Ok(ended)) = calls.join_next() => Some(ended),
            () = sleep_until(hubs.next_wake(now.steady)) => None,
        };
        if let Some(ended) = ended {
            let now = Moment {
                steady: Instant::now(),
                wall: clock.now(),
            };
            hubs.ended(ended, now);
        }
    }
    publish(&candidates, Candidates::new());
    board.set_offers(BTreeMap::new());
}

async fn announce(companion: Companion, call: Call) -> Ended {
    Ended {
        hub: call.hub,
        serial: call.serial,
        withdrew: call.announcement.addresses.is_empty(),
        outcome: companion.announce_direct(&call.announcement).await,
    }
}

fn publish(candidates: &watch::Sender<Candidates>, now: Candidates) {
    let changed = candidates.send_if_modified(|current| {
        let changed = *current != now;
        if changed {
            *current = now;
        }
        changed
    });
    if changed {
        let current = candidates.borrow();
        let peers: BTreeSet<_> = current.values().flatten().map(|peer| &peer.name).collect();
        info!(
            hubs = current.len(),
            peers = peers.len(),
            "peers that may be on this LAN"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use serde_json::json;
    use shared::{Exit, Profile, ProfileStatus, Selection, WgPublicKey};
    use tokio::time::timeout;

    use super::*;
    use crate::{
        companion::stub::{self, Stub},
        fake::{CLOCK_START, FakeClock},
    };

    const WAIT: Duration = Duration::from_secs(10);

    fn lan(text: &str) -> LanAddress {
        text.parse().unwrap()
    }

    fn hub_id(key: u8) -> ProfileId {
        WgPublicKey::from_bytes([key; 32])
            .to_string()
            .parse()
            .unwrap()
    }

    fn peer(name: &str, address: &str) -> DirectPeer {
        DirectPeer {
            name: name.parse().unwrap(),
            host: 12.try_into().unwrap(),
            wg_public_key: WgPublicKey::from_bytes([7; 32]),
            access: PairAccess::All,
            addresses: vec![lan(address)],
            port: NonZeroU16::new(51830).unwrap(),
        }
    }

    fn connected(profile: Profile) -> ConnectionState {
        ConnectionState::Connected {
            selection: selection(profile),
            since: Timestamp::from_unix_seconds(CLOCK_START),
        }
    }

    fn down(profile: Profile) -> ConnectionState {
        ConnectionState::Down {
            selection: selection(profile),
            since: Timestamp::from_unix_seconds(CLOCK_START),
        }
    }

    fn selection(profile: Profile) -> Selection {
        Selection {
            profile,
            exit: Exit::Reality,
        }
    }

    /// The hub `key` on slot `key - 1` and overlay `10.20<key>.0.0/24`; hub 1 is the selected one.
    fn hub(key: u8, connection: ConnectionState) -> ProfileStatus {
        let address = std::net::Ipv4Addr::new(10, 200 + key, 0, 11);
        ProfileStatus {
            id: hub_id(key),
            name: format!("hub-{key}").parse().unwrap(),
            overlay: Overlay::containing(address).network(),
            address,
            slot: Slot::new(key - 1).unwrap(),
            selected: key == 1,
            connection,
            refused: None,
            exit_up: None,
            lan_direct: HubLanDirect::default(),
        }
    }

    fn status(profiles: Vec<ProfileStatus>) -> AgentStatus {
        AgentStatus {
            connection: ConnectionState::Off,
            selection: None,
            exits: Vec::new(),
            routes: Default::default(),
            rules: Default::default(),
            services_kept: 0,
            app_rules: Default::default(),
            adapters: Vec::new(),
            adapter_enforcement: Default::default(),
            address: None,
            health: None,
            profiles,
            max_profiles: 8,
            lan_direct: Some(true),
        }
    }

    /// [`Hubs`] with a clock the test moves.
    struct Lab {
        hubs: Hubs,
        now: Moment,
        own: Vec<LanAddress>,
    }

    impl Lab {
        fn new(own: &[&str]) -> Self {
            Self {
                hubs: Hubs::default(),
                now: Moment {
                    steady: Instant::now(),
                    wall: Timestamp::from_unix_seconds(CLOCK_START),
                },
                own: own.iter().map(|text| lan(text)).collect(),
            }
        }

        fn pass(&mut self, steady: u64, wall: i64) {
            self.now.steady += Duration::from_secs(steady);
            self.now.wall = Timestamp::from_unix_seconds(self.now.wall.unix_seconds() + wall);
            self.hubs.expire(self.now);
        }

        fn follow(&mut self, profiles: Vec<ProfileStatus>) -> Vec<Call> {
            let carried = carried(&status(profiles));
            self.hubs.follow(carried, &self.own, self.now.steady);
            self.hubs.calls(self.now.steady)
        }

        fn end(&mut self, call: &Call, outcome: Result<Vec<DirectPeer>, CompanionError>) {
            let ended = Ended {
                hub: call.hub,
                serial: call.serial,
                withdrew: call.announcement.addresses.is_empty(),
                outcome: outcome.map(|peers| DirectPeers {
                    peers,
                    offered: true,
                }),
            };
            self.hubs.ended(ended, self.now);
        }

        /// The selected hub connected and answering with `peers`.
        fn answered(own: &[&str], peers: Vec<DirectPeer>) -> Self {
            let mut lab = Self::new(own);
            let calls = lab.follow(vec![hub(1, connected(Profile::Lan))]);
            lab.end(&calls[0], Ok(peers));
            lab
        }

        fn names(&self) -> Vec<String> {
            self.hubs
                .candidates()
                .values()
                .flatten()
                .map(|peer| peer.name.to_string())
                .collect()
        }
    }

    fn unreachable() -> CompanionError {
        CompanionError::Unreachable("no answer".to_owned())
    }

    #[test]
    fn test_every_connected_hub_is_told_the_same_addresses_and_its_own_port() {
        let mut lab = Lab::new(&["192.168.1.20/24"]);

        let calls = lab.follow(vec![
            hub(1, connected(Profile::Full)),
            hub(2, connected(Profile::Lan)),
            hub(3, ConnectionState::Off),
            hub(4, down(Profile::Lan)),
        ]);

        let told: Vec<_> = calls
            .iter()
            .map(|call| (call.hub, call.announcement.port.get()))
            .collect();
        assert_eq!(told, [(hub_id(1), 51830), (hub_id(2), 51831)]);
        assert!(
            calls
                .iter()
                .all(|call| call.announcement.addresses == lab.own)
        );
        assert_ne!(calls[0].overlay, calls[1].overlay);
    }

    #[test]
    fn test_the_internet_profile_announces_nothing_and_drops_the_hubs_peers() {
        let mut lab = Lab::answered(&["192.168.1.20/24"], vec![peer("tv", "192.168.1.30/24")]);
        assert_eq!(lab.names(), ["tv"]);

        lab.pass(120, 120);
        assert!(
            lab.follow(vec![hub(1, connected(Profile::Internet))])
                .is_empty()
        );

        assert!(lab.names().is_empty());
    }

    #[test]
    fn test_a_peer_the_hub_stops_naming_is_gone_with_the_answer() {
        let two = vec![
            peer("tv", "192.168.1.30/24"),
            peer("nas", "192.168.1.40/24"),
        ];
        let mut lab = Lab::answered(&["192.168.1.20/24"], two);
        assert_eq!(lab.names(), ["tv", "nas"]);

        lab.pass(60, 60);
        let calls = lab.follow(vec![hub(1, connected(Profile::Lan))]);
        lab.end(&calls[0], Ok(vec![peer("nas", "192.168.1.40/24")]));

        assert_eq!(lab.names(), ["nas"]);
    }

    #[test]
    fn test_only_peers_with_full_access_on_a_subnet_of_this_device_are_candidates() {
        let stricter = DirectPeer {
            access: PairAccess::Unknown,
            ..peer("limited", "192.168.1.31/24")
        };
        let mut both = peer("tv", "192.168.1.30/24");
        both.addresses.push(lan("172.16.0.5/24"));
        let elsewhere = peer("office", "10.1.2.3/24");

        let lab = Lab::answered(&["192.168.1.20/24"], vec![stricter, both, elsewhere]);

        let candidates = lab.hubs.candidates();
        assert_eq!(lab.names(), ["tv"]);
        assert_eq!(
            candidates[&hub_id(1)][0].addresses,
            [lan("192.168.1.30/24")]
        );
    }

    #[test]
    fn test_a_peer_at_a_port_no_direct_link_uses_is_no_candidate() {
        let at = |name, port| DirectPeer {
            port: NonZeroU16::new(port).unwrap(),
            ..peer(name, "192.168.1.30/24")
        };

        let lab = Lab::answered(
            &["192.168.1.20/24"],
            vec![at("dns", 53), at("tv", 51837), at("past", 51838)],
        );

        assert_eq!(lab.names(), ["tv"]);
    }

    #[test]
    fn test_a_hub_that_stops_answering_keeps_its_peers_for_the_lease_only() {
        let mut lab = Lab::answered(&["192.168.1.20/24"], vec![peer("tv", "192.168.1.30/24")]);
        for _ in 0..9 {
            lab.pass(60, 60);
            let calls = lab.follow(vec![hub(1, connected(Profile::Lan))]);
            lab.end(&calls[0], Err(unreachable()));
        }
        assert!(lab.follow(vec![hub(1, down(Profile::Lan))]).is_empty());
        lab.pass(59, 59);
        assert_eq!(lab.names(), ["tv"], "9 min 59 s after the answer");

        lab.pass(1, 1);

        assert!(lab.names().is_empty());
    }

    #[test]
    fn test_the_lease_counts_a_sleep_and_ends_when_the_clock_is_set_back() {
        let peers = || vec![peer("tv", "192.168.1.30/24")];
        let mut slept = Lab::answered(&["192.168.1.20/24"], peers());
        slept.pass(0, 599);
        assert_eq!(slept.names(), ["tv"]);
        slept.pass(0, 1);
        assert!(slept.names().is_empty());
        let asked = slept.follow(vec![hub(1, connected(Profile::Lan))]);
        assert_eq!(asked.len(), 1, "the hub is asked again at once");

        let mut set_back = Lab::answered(&["192.168.1.20/24"], peers());
        set_back.pass(30, -3600);
        assert!(set_back.names().is_empty());
    }

    #[test]
    fn test_a_refusal_drops_the_peers_at_once_and_a_failure_of_the_server_does_not() {
        let after = |error| {
            let peers = vec![peer("tv", "192.168.1.30/24")];
            let mut lab = Lab::answered(&["192.168.1.20/24"], peers);
            lab.pass(60, 60);
            let calls = lab.follow(vec![hub(1, connected(Profile::Lan))]);
            lab.end(&calls[0], Err(error));
            lab.names().len()
        };

        assert_eq!(after(CompanionError::Refused(ApiError::NotAPeer)), 0);
        assert_eq!(after(CompanionError::NotOffered), 0);
        assert_eq!(after(CompanionError::Refused(ApiError::Internal)), 1);
        assert_eq!(after(CompanionError::Malformed("status 502".to_owned())), 1);
    }

    #[test]
    fn test_a_hub_is_told_every_twenty_seconds_and_one_too_old_is_asked_every_minute() {
        let on = || vec![hub(1, connected(Profile::Lan))];
        let mut lab = Lab::answered(&["192.168.1.20/24"], Vec::new());
        lab.pass(19, 19);
        assert!(lab.follow(on()).is_empty());
        lab.pass(1, 1);
        let calls = lab.follow(on());

        lab.end(&calls[0], Err(CompanionError::NotOffered));

        lab.pass(59, 59);
        assert!(lab.follow(on()).is_empty());
        lab.pass(1, 1);
        assert_eq!(lab.follow(on()).len(), 1);
    }

    #[test]
    fn test_each_hubs_part_follows_its_last_answer() {
        let offer = |lab: &Lab| lab.hubs.offers().get(&hub_id(1)).copied();
        let on = || vec![hub(1, connected(Profile::Lan))];
        let mut lab = Lab::new(&["192.168.1.20/24"]);
        let calls = lab.follow(on());
        assert_eq!(offer(&lab), None, "not asked yet");
        lab.end(&calls[0], Ok(Vec::new()));
        assert_eq!(offer(&lab), Some(LanDirectOffer::Offered));

        lab.pass(20, 20);
        let calls = lab.follow(on());
        let turned_off = Ended {
            hub: calls[0].hub,
            serial: calls[0].serial,
            withdrew: false,
            outcome: Ok(DirectPeers {
                peers: Vec::new(),
                offered: false,
            }),
        };
        lab.hubs.ended(turned_off, lab.now);
        assert_eq!(offer(&lab), Some(LanDirectOffer::TurnedOff));

        lab.pass(20, 20);
        let calls = lab.follow(on());
        lab.end(&calls[0], Err(unreachable()));
        assert_eq!(
            offer(&lab),
            Some(LanDirectOffer::TurnedOff),
            "its last word"
        );

        lab.pass(20, 20);
        let calls = lab.follow(on());
        lab.end(&calls[0], Err(CompanionError::NotOffered));
        assert_eq!(offer(&lab), Some(LanDirectOffer::TooOld));

        lab.own.clear();
        lab.follow(on());
        assert_eq!(offer(&lab), None, "on no LAN");
    }

    #[test]
    fn test_leaving_the_lan_drops_its_peers_at_once_and_withdraws_once() {
        let mut lab = Lab::answered(&["192.168.1.20/24"], vec![peer("tv", "192.168.1.30/24")]);
        let on = || vec![hub(1, connected(Profile::Lan))];
        lab.own.clear();

        let calls = lab.follow(on());

        assert!(lab.names().is_empty());
        assert!(calls[0].announcement.addresses.is_empty());
        lab.end(&calls[0], Ok(Vec::new()));
        lab.pass(120, 120);
        assert!(lab.follow(on()).is_empty(), "nothing is left to withdraw");
    }

    #[test]
    fn test_a_withdrawal_that_failed_is_made_again() {
        let mut lab = Lab::answered(&["192.168.1.20/24"], Vec::new());
        let on = || vec![hub(1, connected(Profile::Lan))];
        lab.own.clear();
        let calls = lab.follow(on());
        lab.end(&calls[0], Err(unreachable()));

        lab.pass(60, 60);

        assert_eq!(lab.follow(on()).len(), 1);
    }

    #[test]
    fn test_an_answer_from_before_the_hub_was_turned_off_is_ignored() {
        let mut lab = Lab::new(&["192.168.1.20/24"]);
        let on = || vec![hub(1, connected(Profile::Lan))];
        let before = lab.follow(on());
        lab.follow(vec![hub(1, ConnectionState::Off)]);
        let after = lab.follow(on());

        lab.end(&before[0], Ok(vec![peer("tv", "192.168.1.30/24")]));
        assert!(lab.names().is_empty());

        lab.end(&after[0], Ok(vec![peer("nas", "192.168.1.40/24")]));
        assert_eq!(lab.names(), ["nas"]);
    }

    #[test]
    fn test_new_addresses_during_a_call_are_announced_when_it_ends() {
        let mut lab = Lab::new(&["192.168.1.20/24"]);
        let on = || vec![hub(1, connected(Profile::Lan))];
        let calls = lab.follow(on());
        lab.own = vec![lan("10.1.2.3/24")];
        assert!(lab.follow(on()).is_empty(), "one call at a time");

        lab.end(&calls[0], Ok(Vec::new()));

        let next = lab.follow(on());
        assert_eq!(next[0].announcement.addresses, [lan("10.1.2.3/24")]);
    }

    struct Running {
        status: watch::Sender<AgentStatus>,
        lans: watch::Sender<Vec<LanAddress>>,
        candidates: watch::Receiver<Candidates>,
        board: Board,
        task: crate::Scoped,
    }

    fn start(stub: &Stub, profiles: Vec<ProfileStatus>) -> Running {
        let (status, status_seen) = watch::channel(status(profiles));
        let (lans, lans_seen) = watch::channel(vec![lan("192.168.1.20/24")]);
        let (sender, candidates) = watch::channel(Candidates::new());
        let companion = Companion::new(stub.address);
        let board = Board::default();
        board.set_enabled(true);
        let task = crate::Scoped::spawn(run(
            status_seen,
            lans_seen,
            companion,
            FakeClock::default(),
            sender,
            board.clone(),
        ));
        Running {
            status,
            lans,
            candidates,
            board,
            task,
        }
    }

    impl Running {
        async fn until(&mut self, check: impl FnMut(&Candidates) -> bool) {
            timeout(WAIT, self.candidates.wait_for(check))
                .await
                .expect("the candidates did not come")
                .unwrap();
        }
    }

    fn naming(name: &str, address: &str) -> (&'static str, String) {
        let peers = DirectPeers {
            peers: vec![peer(name, address)],
            offered: true,
        };
        ("200 OK", serde_json::to_string(&peers).unwrap())
    }

    #[tokio::test]
    async fn test_run_announces_on_connect_and_at_once_on_a_new_address() {
        let stub = stub::serve(vec![
            naming("tv", "192.168.1.30/24"),
            naming("nas", "10.1.2.9/24"),
        ])
        .await;
        let mut running = start(&stub, vec![hub(1, connected(Profile::Lan))]);
        running.until(|candidates| candidates.len() == 1).await;

        running.lans.send_replace(vec![lan("10.1.2.3/24")]);
        running
            .until(|candidates| {
                candidates
                    .get(&hub_id(1))
                    .is_some_and(|peers| peers[0].name.as_str() == "nas")
            })
            .await;

        let seen = stub.seen.lock().unwrap().clone();
        assert_eq!(seen[0].line, "PUT /v1/direct HTTP/1.1");
        let body: serde_json::Value = serde_json::from_str(&seen[0].body).unwrap();
        assert_eq!(
            body,
            json!({"addresses": ["192.168.1.20/24"], "port": 51830})
        );
        let body: serde_json::Value = serde_json::from_str(&seen[1].body).unwrap();
        assert_eq!(body["addresses"], json!(["10.1.2.3/24"]));
    }

    #[tokio::test]
    async fn test_turning_it_off_drops_the_peers_and_withdraws_and_turning_it_on_asks_again() {
        let stub = stub::serve(vec![
            naming("tv", "192.168.1.30/24"),
            ("200 OK", r#"{"peers":[]}"#.to_owned()),
            naming("tv", "192.168.1.30/24"),
        ])
        .await;
        let asked = async |times: usize| {
            let enough = async {
                while stub.seen.lock().unwrap().len() < times {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            timeout(WAIT, enough).await.expect("the hub was not asked");
        };
        let mut running = start(&stub, vec![hub(1, connected(Profile::Lan))]);
        let mut standing = running.board.subscribe();
        running.until(|candidates| candidates.len() == 1).await;
        let offered = |standing: &Standing| standing.hub(hub_id(1)).offer.is_some();
        timeout(WAIT, standing.wait_for(offered))
            .await
            .unwrap()
            .unwrap();

        running.board.set_enabled(false);
        running.until(Candidates::is_empty).await;
        timeout(WAIT, standing.wait_for(|standing| !offered(standing)))
            .await
            .unwrap()
            .unwrap();
        asked(2).await;
        running.board.set_enabled(true);
        asked(3).await;
        running.until(|candidates| candidates.len() == 1).await;

        let addresses: Vec<_> = stub
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|seen| {
                let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
                body["addresses"].as_array().unwrap().len()
            })
            .collect();
        assert_eq!(addresses, [1, 0, 1]);
    }

    #[tokio::test]
    async fn test_run_clears_the_candidates_when_the_hub_is_turned_off_or_the_agent_stops() {
        let stub = stub::serve(vec![
            naming("tv", "192.168.1.30/24"),
            naming("tv", "192.168.1.30/24"),
        ])
        .await;
        let mut running = start(&stub, vec![hub(1, connected(Profile::Lan))]);
        running.until(|candidates| candidates.len() == 1).await;

        running
            .status
            .send_replace(status(vec![hub(1, ConnectionState::Off)]));
        running.until(Candidates::is_empty).await;

        running
            .status
            .send_replace(status(vec![hub(1, connected(Profile::Lan))]));
        running.until(|candidates| candidates.len() == 1).await;
        let Running {
            status,
            lans: _lans,
            candidates,
            board: _board,
            mut task,
        } = running;
        drop(status);
        timeout(WAIT, task.join()).await.unwrap();
        assert!(candidates.borrow().is_empty());
    }
}
