//! The peers of every connected hub as one list of devices (v0.3 M3.5). Each hub's companion is
//! asked on its own when an app wants the list, so one that is slow or down holds nobody else's
//! peers back. What it last listed is kept in memory while this device stays connected to it, and
//! shown without presence once it stops answering.
//!
//! A hub says who its peers are, and nothing it says links them to another hub's: which entries
//! are one device is decided here, from proofs this device checks itself ([`shared::device`]).

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use shared::{
    AgentStatus, ConnectionState, Overlay, Peer, ProfileId, ProfileStatus,
    api::{ApiError, PeerList},
    device_list::{self, DeviceAddress, DeviceList, HubListing, ListedHub, ProvenPeer},
};
use tokio::{
    sync::watch,
    time::{Instant, timeout},
};
use tracing::debug;

use crate::{
    companion::{Companion, CompanionError},
    direct::{Carried, carried},
};

/// How long one list waits for the hubs. An answer that comes later is in the next one.
const LIST_WAIT: Duration = Duration::from_secs(3);
/// How old a hub's last list may be and still count as how things are, so that one lost answer or
/// a short reconnect does not turn every peer unknown. The apps ask every 30 seconds.
const CURRENT_FOR: Duration = Duration::from_secs(60);

/// What each connected hub last listed. Clones share it.
#[derive(Debug, Clone, Default)]
pub(crate) struct HubPeers(Arc<Mutex<BTreeMap<ProfileId, Hub>>>);

#[derive(Debug)]
struct Hub {
    overlay: Overlay,
    answer: Option<Answer>,
    /// Closed once the call in flight has ended, and with it anyone's wait for it.
    asking: Option<watch::Receiver<()>>,
}

#[derive(Debug)]
struct Answer {
    /// Every peer the hub listed, this device among them.
    peers: Vec<ProvenPeer>,
    /// This device's address there.
    own: Ipv4Addr,
    at: Instant,
}

impl Answer {
    /// The peers but for this device.
    fn others(&self) -> impl Iterator<Item = &ProvenPeer> {
        let peers = self.peers.iter();
        peers.filter(|peer| peer.place.address != self.own)
    }
}

impl HubPeers {
    /// Asks every hub that `status` says can be reached, and lists the devices they name but for
    /// this one.
    pub(crate) async fn list(&self, status: &AgentStatus, companion: &Companion) -> DeviceList {
        wait_for(self.ask(status, companion, |_| true)).await;
        self.listed(status)
    }

    /// Asks the hubs that are not the selected one, and returns the other peers each lists now,
    /// with the overlay they are on. A hub that did not answer lately is left out.
    pub(crate) async fn of_others(
        &self,
        status: &AgentStatus,
        companion: &Companion,
    ) -> BTreeMap<ProfileId, (Overlay, Vec<Peer>)> {
        let selected = status.profiles.iter().find(|hub| hub.selected);
        let selected = selected.map(|hub| hub.id);
        wait_for(self.ask(status, companion, |id| Some(id) != selected)).await;
        self.hubs()
            .iter()
            .filter(|(id, _)| Some(**id) != selected)
            .filter_map(|(id, hub)| {
                let answer = hub.answer.as_ref()?;
                let peers = answer.others().map(|peer| peer.place.peer.clone());
                (answer.at.elapsed() < CURRENT_FOR).then(|| (*id, (hub.overlay, peers.collect())))
            })
            .collect()
    }

    /// What each hub that answered lately lists, this device included.
    pub(crate) fn current(&self) -> BTreeMap<ProfileId, Vec<ProvenPeer>> {
        self.hubs()
            .iter()
            .filter_map(|(id, hub)| {
                let answer = hub.answer.as_ref()?;
                (answer.at.elapsed() < CURRENT_FOR).then(|| (*id, answer.peers.clone()))
            })
            .collect()
    }

    /// Forgets the hubs no longer connected, and asks each of the others that is `wanted` unless a
    /// call to it is still on its way.
    fn ask(
        &self,
        status: &AgentStatus,
        companion: &Companion,
        wanted: impl Fn(ProfileId) -> bool,
    ) -> Vec<watch::Receiver<()>> {
        let carried = carried(status);
        let mut hubs = self.hubs();
        hubs.retain(|id, hub| {
            carried
                .get(id)
                .is_some_and(|now| now.overlay == hub.overlay)
        });
        carried
            .into_iter()
            .filter(|(id, hub)| hub.reachable && wanted(*id))
            .map(|(id, Carried { overlay, own, .. })| {
                let hub = hubs.entry(id).or_insert(Hub {
                    overlay,
                    answer: None,
                    asking: None,
                });
                if let Some(asking) = hub.asking.as_ref().filter(|asking| is_open(asking)) {
                    return asking.clone();
                }
                let (ended, asking) = watch::channel(());
                hub.asking = Some(asking.clone());
                let (board, companion) = (self.clone(), companion.on(overlay));
                tokio::spawn(async move {
                    let outcome = companion.peers().await;
                    board.answered(id, overlay, own, outcome);
                    drop(ended);
                });
                asking
            })
            .collect()
    }

    /// Takes a hub's answer, unless this device left the hub meanwhile. One that refuses this
    /// device has no peers for it any more; one that failed leaves its last list as it was.
    fn answered(
        &self,
        id: ProfileId,
        overlay: Overlay,
        own: Ipv4Addr,
        outcome: Result<PeerList, CompanionError>,
    ) {
        let answer = match outcome {
            Ok(list) => Some(Answer {
                peers: proven(id, overlay, list),
                own,
                at: Instant::now(),
            }),
            Err(CompanionError::Refused(refusal)) if refusal != ApiError::Internal => None,
            Err(error) => {
                debug!(%error, "a hub did not list its peers");
                return;
            }
        };
        if let Some(hub) = self
            .hubs()
            .get_mut(&id)
            .filter(|hub| hub.overlay == overlay)
        {
            hub.answer = answer;
        }
    }

    /// The list as it is known now, with the hubs in the order of `status`.
    fn listed(&self, status: &AgentStatus) -> DeviceList {
        let known = self.hubs();
        let mut hubs = Vec::new();
        let mut peers = Vec::new();
        for hub in &status.profiles {
            let answer = known.get(&hub.id).and_then(|known| known.answer.as_ref());
            let Some(listing) = listing(hub, answer) else {
                continue;
            };
            hubs.push(ListedHub {
                id: hub.id,
                name: hub.name.clone(),
                listing,
            });
            let shown = match listing {
                HubListing::Current | HubListing::LastKnown => answer,
                HubListing::Unanswered | HubListing::Connecting | HubListing::Unused => None,
            };
            for mut peer in shown.into_iter().flat_map(Answer::others).cloned() {
                if listing == HubListing::LastKnown {
                    peer.place.presence = None;
                }
                peers.push(peer);
            }
        }
        DeviceList {
            hubs,
            devices: device_list::merge(peers),
        }
    }

    fn hubs(&self) -> MutexGuard<'_, BTreeMap<ProfileId, Hub>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How `hub`'s part of the list stands with its last answer; `None` for one that is off.
fn listing(hub: &ProfileStatus, answer: Option<&Answer>) -> Option<HubListing> {
    let selection = hub.connection.selection()?;
    if hub.selected && !selection.profile.uses_overlay() {
        return Some(HubListing::Unused);
    }
    Some(match (answer, hub.connection) {
        (None, ConnectionState::Connecting { .. }) => HubListing::Connecting,
        (None, _) => HubListing::Unanswered,
        (Some(_), ConnectionState::Down { .. }) => HubListing::LastKnown,
        (Some(answer), _) if answer.at.elapsed() < CURRENT_FOR => HubListing::Current,
        (Some(_), _) => HubListing::LastKnown,
    })
}

/// The peers `hub` lists, each with the device its proof holds for and the names it was given by
/// hand. This device is among them, since it can have such names too.
pub(crate) fn proven(hub: ProfileId, overlay: Overlay, list: PeerList) -> Vec<ProvenPeer> {
    let devices: BTreeMap<_, _> = list
        .devices
        .iter()
        .filter_map(|listed| Some((listed.host.get(), listed.device(hub)?)))
        .collect();
    let mut names: BTreeMap<_, _> = list
        .names
        .into_iter()
        .flatten()
        .map(|given| (given.host.get(), given.names))
        .collect();
    list.peers
        .into_iter()
        .map(|status| ProvenPeer {
            device: devices.get(&status.peer.host().get()).copied(),
            names: names.remove(&status.peer.host().get()).unwrap_or_default(),
            place: DeviceAddress {
                hub,
                address: status.peer.address(overlay),
                peer: status.peer,
                presence: Some(status.presence),
            },
        })
        .collect()
}

/// Waits for the calls `asked` to end, [`LIST_WAIT`] at most.
async fn wait_for(asked: Vec<watch::Receiver<()>>) {
    let answers = async {
        for mut asking in asked {
            // It is only ever closed.
            let _ = asking.changed().await;
        }
    };
    if timeout(LIST_WAIT, answers).await.is_err() {
        debug!("a hub did not list its peers in time");
    }
}

/// Whether the call that holds the other end is still on its way.
fn is_open(asking: &watch::Receiver<()>) -> bool {
    asking.has_changed().is_ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use shared::{
        DeviceKind, HostNumber, Peer, PeerStatus, Presence, Profile, Timestamp, WgPublicKey,
        device::{DeviceKey, ListedDevice},
    };
    use tokio::time::advance;

    use super::*;
    use crate::{
        companion::stub,
        fake::{connected, down, hub, hub_id, selection, status},
    };

    const ONLINE: Presence = Presence::Online {
        last_handshake: Timestamp::from_unix_seconds(1_000),
    };

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    /// The WireGuard key of the peer `number` on the hub `key`.
    fn wg(key: u8, number: u8) -> WgPublicKey {
        WgPublicKey::from_bytes([key ^ number; 32])
    }

    /// The hub `key`'s list of the peers `(name, host number)`, all online, this device among them.
    fn list(key: u8, peers: &[(&str, u8)]) -> PeerList {
        let peers = peers
            .iter()
            .chain(&[("this-device", 11)])
            .map(|(name, number)| PeerStatus {
                peer: Peer::new(
                    name.parse().unwrap(),
                    DeviceKind::Node,
                    host(*number),
                    Vec::new(),
                )
                .unwrap(),
                presence: ONLINE,
            })
            .collect();
        assert!(key > 0);
        PeerList {
            peers,
            ..PeerList::default()
        }
    }

    /// `list` with the proof the device grown from `seed` made for the peer `number` on `key`.
    fn prove(mut list: PeerList, key: u8, number: u8, seed: u8) -> PeerList {
        list.devices.push(ListedDevice {
            host: host(number),
            wg_public_key: wg(key, number),
            proof: DeviceKey::from_bytes([seed; 32]).prove(hub_id(key), wg(key, number)),
        });
        list
    }

    /// What the hubs `(key, list)` answered to a device connected to all of them.
    fn answered(lists: Vec<(u8, PeerList)>) -> HubPeers {
        let board = HubPeers::default();
        for (key, list) in lists {
            let place = hub(key, connected(Profile::Lan));
            let overlay = Overlay::containing(place.address);
            board.hubs().insert(
                hub_id(key),
                Hub {
                    overlay,
                    answer: None,
                    asking: None,
                },
            );
            board.answered(hub_id(key), overlay, place.address, Ok(list));
        }
        board
    }

    fn both(first: ConnectionState, second: ConnectionState) -> AgentStatus {
        status(vec![hub(1, first), hub(2, second)])
    }

    fn both_connected() -> AgentStatus {
        both(connected(Profile::Lan), connected(Profile::Lan))
    }

    fn listings(list: &DeviceList) -> Vec<HubListing> {
        list.hubs.iter().map(|hub| hub.listing).collect()
    }

    /// Each device's name and addresses, as `nas-04 10.201.0.24 10.202.0.24`.
    fn shown(list: &DeviceList) -> Vec<String> {
        list.devices
            .iter()
            .map(|device| {
                device
                    .addresses
                    .iter()
                    .fold(device.name.to_string(), |text, place| {
                        format!("{text} {}", place.address)
                    })
            })
            .collect()
    }

    /// nas-04 on both hubs with its proofs, and one more peer on each.
    fn nas_on_both() -> HubPeers {
        let first = list(1, &[("nas-04", 24), ("desk-01", 22)]);
        let second = list(2, &[("nas-04", 40), ("build-02", 31)]);
        answered(vec![
            (1, prove(first, 1, 24, 1)),
            (2, prove(second, 2, 40, 1)),
        ])
    }

    #[tokio::test]
    async fn test_every_connected_hubs_peers_are_listed_without_this_device() {
        let devices = nas_on_both().listed(&both_connected());

        assert_eq!(listings(&devices), [HubListing::Current; 2]);
        assert_eq!(
            shown(&devices),
            [
                "build-02 10.202.0.31",
                "desk-01 10.201.0.22",
                "nas-04 10.201.0.24 10.202.0.40",
            ]
        );
    }

    #[tokio::test]
    async fn test_an_older_hub_or_peer_without_a_proof_is_listed_apart() {
        let first = prove(list(1, &[("nas-04", 24)]), 1, 24, 1);
        let board = answered(vec![(1, first), (2, list(2, &[("nas-04", 40)]))]);

        assert_eq!(
            shown(&board.listed(&both_connected())),
            ["nas-04 10.201.0.24", "nas-04 10.202.0.40"]
        );
    }

    #[tokio::test]
    async fn test_a_peer_that_claims_another_devices_identity_is_listed_apart() {
        let real = prove(list(1, &[("nas-04", 24)]), 1, 24, 1);
        let mut copied = list(2, &[("nas-04", 66)]);
        copied.devices.push(ListedDevice {
            host: host(66),
            wg_public_key: wg(2, 66),
            proof: real.devices[0].proof,
        });
        let mut moved = copied.clone();
        moved.devices[0].wg_public_key = wg(1, 24);

        for claim in [copied, moved] {
            let board = answered(vec![(1, real.clone()), (2, claim)]);
            assert_eq!(
                shown(&board.listed(&both_connected())),
                ["nas-04 10.201.0.24", "nas-04 10.202.0.66"]
            );
        }
    }

    #[tokio::test]
    async fn test_a_hub_that_drops_keeps_its_last_list_without_presence() {
        let board = nas_on_both();
        let devices = board.listed(&both(connected(Profile::Lan), down(Profile::Lan)));

        assert_eq!(
            listings(&devices),
            [HubListing::Current, HubListing::LastKnown]
        );
        let states: Vec<_> = devices
            .devices
            .iter()
            .map(|device| (device.name.as_str(), device.presence))
            .collect();
        assert_eq!(
            states,
            [
                ("desk-01", Some(ONLINE)),
                ("nas-04", Some(ONLINE)),
                ("build-02", None),
            ]
        );
        assert_eq!(devices.devices[1].addresses[1].presence, None);
    }

    #[tokio::test]
    async fn test_a_hub_the_user_left_takes_its_peers_along() {
        let board = nas_on_both();
        let left = both(connected(Profile::Lan), ConnectionState::Off);

        let devices = board.listed(&left);

        assert_eq!(listings(&devices), [HubListing::Current]);
        assert_eq!(
            shown(&devices),
            ["desk-01 10.201.0.22", "nas-04 10.201.0.24"]
        );
        let _ = board.ask(&left, &Companion::default(), |_| true);
        assert_eq!(board.hubs().len(), 1, "and its list is forgotten");
    }

    #[tokio::test]
    async fn test_the_selected_hub_in_the_internet_profile_lists_nobody() {
        let board = nas_on_both();
        let internet = both(connected(Profile::Internet), connected(Profile::Lan));

        let devices = board.listed(&internet);

        assert_eq!(
            listings(&devices),
            [HubListing::Unused, HubListing::Current]
        );
        assert_eq!(
            shown(&devices),
            ["build-02 10.202.0.31", "nas-04 10.202.0.40"]
        );
    }

    #[tokio::test]
    async fn test_a_hub_that_never_answered_says_whether_it_is_still_connecting() {
        let connecting = ConnectionState::Connecting {
            selection: selection(Profile::Lan),
        };
        let devices = HubPeers::default().listed(&both(connecting, down(Profile::Lan)));

        assert_eq!(
            listings(&devices),
            [HubListing::Connecting, HubListing::Unanswered]
        );
        assert!(devices.devices.is_empty());
        assert_eq!(
            HubPeers::default().listed(&status(Vec::new())),
            DeviceList::default()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_list_counts_as_current_for_a_minute_without_a_new_answer() {
        let board = nas_on_both();
        let overlay = Overlay::containing(Ipv4Addr::new(10, 201, 0, 0));
        let unanswered = || CompanionError::Unreachable("no answer".to_owned());

        advance(CURRENT_FOR - Duration::from_secs(1)).await;
        board.answered(hub_id(1), overlay, Ipv4Addr::LOCALHOST, Err(unanswered()));
        assert_eq!(
            listings(&board.listed(&both_connected())),
            [HubListing::Current; 2]
        );

        advance(Duration::from_secs(1)).await;
        assert_eq!(
            listings(&board.listed(&both_connected())),
            [HubListing::LastKnown; 2]
        );
    }

    #[tokio::test]
    async fn test_a_hub_that_refuses_this_device_has_no_peers_for_it() {
        let board = nas_on_both();
        let overlay = Overlay::containing(Ipv4Addr::new(10, 202, 0, 0));
        let refused = Err(CompanionError::Refused(ApiError::NotAPeer));

        board.answered(hub_id(2), overlay, Ipv4Addr::LOCALHOST, refused);

        let devices = board.listed(&both_connected());
        assert_eq!(
            listings(&devices),
            [HubListing::Current, HubListing::Unanswered]
        );
        assert_eq!(
            shown(&devices),
            ["desk-01 10.201.0.22", "nas-04 10.201.0.24"]
        );
    }

    #[tokio::test]
    async fn test_a_hub_that_does_not_answer_holds_nobody_elses_peers_back() {
        let first = stub::serve(vec![(
            "200 OK",
            json!(list(1, &[("desk-01", 22)])).to_string(),
        )])
        .await;
        // It takes the connection and never answers.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let overlay = |second| Overlay::containing(Ipv4Addr::new(10, second, 0, 0));
        let companion = Companion::stubs(vec![
            (overlay(201), first.address),
            (overlay(202), silent.local_addr().unwrap()),
        ]);
        let board = HubPeers::default();

        let started = Instant::now();
        let devices = board.list(&both_connected(), &companion).await;

        assert!(started.elapsed() < LIST_WAIT * 2);
        assert_eq!(
            listings(&devices),
            [HubListing::Current, HubListing::Unanswered]
        );
        assert_eq!(shown(&devices), ["desk-01 10.201.0.22"]);
        let waiting = board.ask(&both_connected(), &companion, |_| true);
        assert_eq!(waiting.len(), 2);
        assert!(
            is_open(&waiting[1]),
            "the call on its way is waited for again, not doubled"
        );
    }
}
