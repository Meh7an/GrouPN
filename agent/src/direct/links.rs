//! The LAN direct links (v0.3 M3.2): one beside each hub's link while that hub names
//! [`Candidates`], with every candidate as a peer. A [`Tracker`] per peer says when its overlay
//! address goes through the direct link; until then, and whenever it stops answering there, its
//! traffic takes the hub path.
//!
//! This runs apart from the agent's own loop, which can spend seconds on dialling a hub: a LAN
//! that went away has to be noticed within seconds whatever the agent is doing.

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddrV4},
    pin::Pin,
    time::Duration,
};

use router::PhysicalPath;
use shared::{
    HubProfile, Ipv4Network, ProfileId,
    direct::{DirectPeer, LinkProblem},
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use tokio::{
    sync::watch,
    time::{Instant, MissedTickBehavior, interval},
};
use tracing::{info, warn};

use super::{
    Board, Candidates, LinkState,
    tracker::{PROBE_EVERY, Sample, Step, Tracker},
};
use crate::parts::{BackendError, DirectLink, TunnelBackend};

/// How often the peers' counters are read.
const READ_EVERY: Duration = Duration::from_secs(1);
/// Every how many readings the peers are probed.
const PROBE_READINGS: u64 = PROBE_EVERY.as_secs() / READ_EVERY.as_secs();
/// Every how many readings each link is checked and the hubs' keys and addresses are read again.
const CHECK_READINGS: u64 = 5;
/// How long a link that could not be opened, or that failed, waits before it is opened again. A
/// changed network ends the wait.
const REOPEN_AFTER: Duration = Duration::from_secs(300);

/// Keeps a direct link to the peers of each hub in `candidates`, starting over whenever `paths`
/// changes, until either ends; then every link is closed. `hubs` reads the saved profiles, and
/// `board` is told which peers are direct.
pub(crate) async fn run<W, H, F>(
    tunnel: W,
    mut candidates: watch::Receiver<Candidates>,
    mut paths: watch::Receiver<PhysicalPath>,
    hubs: H,
    board: Board,
) where
    W: TunnelBackend,
    H: Fn() -> F + Send + 'static,
    F: Future<Output = Vec<HubProfile>> + Send + 'static,
{
    let mut links = Links {
        tunnel,
        hubs: BTreeMap::new(),
    };
    // Read on the side: a change of a profile holds the saved state while the agent dials.
    let mut reading: Option<Pin<Box<F>>> = None;
    let mut readings: u64 = 0;
    let mut ticks = interval(READ_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    candidates.mark_changed();
    loop {
        tokio::select! {
            changed = candidates.changed() => {
                if changed.is_err() {
                    break;
                }
                let wanted = candidates.borrow_and_update().clone();
                links.forget_others(&wanted).await;
                reading = (!wanted.is_empty()).then(|| Box::pin(hubs()));
            }
            changed = paths.changed() => {
                if changed.is_err() {
                    break;
                }
                links.restart().await;
            }
            saved = async {
                match &mut reading {
                    Some(reading) => reading.await,
                    None => std::future::pending().await,
                }
            } => {
                reading = None;
                let wanted = candidates.borrow().clone();
                links.follow(&wanted, &saved).await;
            }
            _ = ticks.tick(), if !candidates.borrow().is_empty() => {
                readings += 1;
                let check = readings.is_multiple_of(CHECK_READINGS);
                links.read(readings.is_multiple_of(PROBE_READINGS), check).await;
                if check && reading.is_none() {
                    reading = Some(Box::pin(hubs()));
                }
            }
        }
        board.set_links(links.states());
    }
    links.close().await;
    board.set_links(BTreeMap::new());
}

/// Every hub's direct link.
struct Links<W: TunnelBackend> {
    tunnel: W,
    hubs: BTreeMap<ProfileId, HubLink<W::Direct>>,
}

/// One hub's direct link and its peers.
struct HubLink<L> {
    slot: Slot,
    /// What the link is opened as, without its peers.
    spec: LinkSpec,
    /// `None` while it waits to be opened again.
    link: Option<L>,
    reopen_at: Instant,
    /// Why it could not be opened or was closed; `None` once it is open.
    problem: Option<LinkProblem>,
    peers: Vec<Peer>,
}

struct Peer {
    named: DirectPeer,
    /// The peer's address on the hub's overlay.
    address: Ipv4Addr,
    tracker: Tracker,
}

impl Peer {
    /// The peer at the address its tracker is at; `None` when it has none.
    fn spec(&self) -> Option<PeerSpec> {
        let lan = self.tracker.address()?;
        let endpoint = SocketAddrV4::new(lan.address(), self.named.port.get());
        Some(PeerSpec::direct(
            self.named.wg_public_key,
            endpoint,
            self.address,
        ))
    }

    fn is(&self, other: &DirectPeer) -> bool {
        let identity = |peer: &DirectPeer| (peer.wg_public_key, peer.host, peer.port);
        identity(&self.named) == identity(other)
    }
}

impl<W: TunnelBackend> Links<W> {
    /// Drops the hubs and peers `wanted` no longer names, at once and without reading anything:
    /// a hub that stops naming a peer takes its direct path away.
    async fn forget_others(&mut self, wanted: &Candidates) {
        let mut gone = Vec::new();
        for (id, hub) in &mut self.hubs {
            match wanted.get(id) {
                Some(peers) => hub.keep_only(peers).await,
                None => gone.push(*id),
            }
        }
        for id in gone {
            if let Some(mut hub) = self.hubs.remove(&id) {
                hub.close().await;
            }
        }
    }

    /// Makes the links those of `wanted`, with the keys, addresses and slots of `saved`.
    async fn follow(&mut self, wanted: &Candidates, saved: &[HubProfile]) {
        let now = Instant::now();
        let routed: Vec<Ipv4Network> = saved
            .iter()
            .filter(|hub| hub.connected || wanted.contains_key(&hub.id()))
            .flat_map(|hub| &hub.profile.lan_routes)
            .copied()
            .collect();
        self.forget_others(wanted).await;
        for (id, peers) in wanted {
            let profile = saved.iter().find(|hub| hub.id() == *id);
            let peers = profile.map_or_else(Vec::new, |hub| usable(peers, hub, &routed));
            let Some(profile) = profile.filter(|_| !peers.is_empty()) else {
                if let Some(mut hub) = self.hubs.remove(id) {
                    hub.close().await;
                }
                continue;
            };
            let spec = LinkSpec::direct(&profile.profile, Vec::new());
            if let Some(hub) = self.hubs.get_mut(id)
                && (hub.slot != profile.slot || hub.spec != spec)
            {
                hub.close().await;
                self.hubs.remove(id);
            }
            let hub = self.hubs.entry(*id).or_insert_with(|| HubLink {
                slot: profile.slot,
                spec,
                link: None,
                reopen_at: now,
                problem: None,
                peers: Vec::new(),
            });
            hub.follow(peers, now).await;
            hub.open_when_due(&self.tunnel, now).await;
        }
    }

    /// One round: reads each link's counters, moves its peers, and probes them when `probe`.
    async fn read(&mut self, probe: bool, check: bool) {
        for hub in self.hubs.values_mut() {
            hub.open_when_due(&self.tunnel, Instant::now()).await;
            if check {
                hub.check().await;
            }
            hub.read(Instant::now()).await;
            if probe {
                hub.probe();
            }
        }
    }

    /// Takes every peer back to the hub path and tries it again: the network changed, or the
    /// device woke.
    async fn restart(&mut self) {
        let now = Instant::now();
        for hub in self.hubs.values_mut() {
            hub.reopen_at = now;
            for index in 0..hub.peers.len() {
                let steps = hub.peers[index].tracker.restart(now);
                hub.take(index, steps, now).await;
            }
        }
    }

    fn states(&self) -> BTreeMap<ProfileId, LinkState> {
        self.hubs
            .iter()
            .map(|(id, hub)| (*id, hub.state()))
            .collect()
    }

    async fn close(&mut self) {
        for hub in self.hubs.values_mut() {
            hub.close().await;
        }
        self.hubs.clear();
    }
}

/// `peers` at the addresses this device reaches outside every hub's link. One inside a network
/// that a hub `routed` here would have the direct link's own packets go through a tunnel.
fn usable(peers: &[DirectPeer], hub: &HubProfile, routed: &[Ipv4Network]) -> Vec<DirectPeer> {
    peers
        .iter()
        .filter(|peer| peer.host.address(hub.profile.overlay) != hub.profile.address())
        .filter_map(|peer| {
            let addresses: Vec<_> = peer
                .addresses
                .iter()
                .filter(|lan| !routed.iter().any(|network| network.contains(lan.address())))
                .copied()
                .collect();
            (!addresses.is_empty()).then(|| DirectPeer {
                addresses,
                ..peer.clone()
            })
        })
        .collect()
}

impl<L: DirectLink> HubLink<L> {
    /// What the status shows of it. A closed link has every peer on the hub path.
    fn state(&self) -> LinkState {
        let direct = |peer: &&Peer| self.link.is_some() && peer.tracker.is_direct();
        LinkState {
            problem: self.problem,
            peers: self
                .peers
                .iter()
                .filter(direct)
                .map(|peer| peer.address)
                .collect(),
        }
    }

    /// Drops the peers `named` leaves out.
    async fn keep_only(&mut self, named: &[DirectPeer]) {
        let mut index = 0;
        while index < self.peers.len() {
            if named.iter().any(|peer| self.peers[index].is(peer)) {
                index += 1;
                continue;
            }
            let peer = self.peers.remove(index);
            if peer.tracker.is_direct() {
                self.go_hub(&peer).await;
            }
            if let Some(link) = &mut self.link
                && let Err(error) = link.remove_peer(&peer.named.wg_public_key).await
            {
                self.fail(&error).await;
            }
        }
    }

    /// Makes the peers `named`, each with its addresses as they are now.
    async fn follow(&mut self, named: Vec<DirectPeer>, now: Instant) {
        self.keep_only(&named).await;
        for new in named {
            if let Some(index) = self.peers.iter().position(|peer| peer.is(&new)) {
                let peer = &mut self.peers[index];
                let steps = peer.tracker.readdress(new.addresses.clone(), now);
                peer.named = new;
                self.take(index, steps, now).await;
                continue;
            }
            self.peers.push(Peer {
                address: new.host.address(self.spec.overlay),
                tracker: Tracker::new(new.addresses.clone(), now),
                named: new,
            });
            self.take(self.peers.len() - 1, vec![Step::Readdress], now)
                .await;
        }
    }

    /// Opens the link when it is closed and its wait is over, with every peer tried from the
    /// start.
    async fn open_when_due<W>(&mut self, tunnel: &W, now: Instant)
    where
        W: TunnelBackend<Direct = L>,
    {
        if self.link.is_some() || now < self.reopen_at {
            return;
        }
        for peer in &mut self.peers {
            peer.tracker = Tracker::new(peer.named.addresses.clone(), now);
        }
        let spec = LinkSpec {
            peers: self.peers.iter().filter_map(Peer::spec).collect(),
            ..self.spec.clone()
        };
        match tunnel.at(self.slot).open_direct(&spec).await {
            Ok(link) => {
                info!(slot = %self.slot, peers = spec.peers.len(), "the LAN direct link is open");
                self.link = Some(link);
                self.problem = None;
            }
            Err(error) => {
                warn!(
                    slot = %self.slot, %error,
                    "the LAN direct link could not be opened; its peers stay on the hub path"
                );
                self.reopen_at = now + REOPEN_AFTER;
                self.problem = Some(error.link_problem());
            }
        }
    }

    async fn read(&mut self, now: Instant) {
        let Some(link) = &self.link else {
            return;
        };
        let stats = link.stats().await;
        if let Err(error) = &stats {
            warn!(slot = %self.slot, %error, "reading the LAN direct link failed");
        }
        let stats = stats.ok();
        for index in 0..self.peers.len() {
            let peer = &mut self.peers[index];
            let sample = stats
                .iter()
                .flatten()
                .find(|stats| stats.public_key == peer.named.wg_public_key)
                .map(|stats| Sample {
                    received: stats.received_bytes,
                    shook_hands: stats.shook_hands,
                });
            let step = peer.tracker.observe(sample, now);
            self.take(index, step.into_iter().collect(), now).await;
        }
    }

    fn probe(&self) {
        let Some(link) = &self.link else {
            return;
        };
        for peer in self.peers.iter().filter(|peer| peer.tracker.wants_probes()) {
            link.probe(peer.address);
        }
    }

    async fn check(&mut self) {
        if let Some(link) = &mut self.link
            && let Err(error) = link.check().await
        {
            self.fail(&error).await;
        }
    }

    /// Carries out `steps` for the peer at `index`. A step on a link that is closed has nothing
    /// to do: every peer is on the hub path then, and opening the link starts them over.
    async fn take(&mut self, index: usize, steps: Vec<Step>, now: Instant) {
        for step in steps {
            let peer = &mut self.peers[index];
            let Some(link) = &mut self.link else {
                return;
            };
            match step {
                Step::Hub => match link.go_hub(peer.address).await {
                    Ok(()) => info!(host = %peer.named.host, "the peer is on the hub path again"),
                    Err(error) => self.fail(&error).await,
                },
                Step::Direct => match link.go_direct(peer.address).await {
                    Ok(()) => info!(host = %peer.named.host, "the peer is direct on the LAN"),
                    Err(error) => {
                        warn!(host = %peer.named.host, %error, "the peer stays on the hub path");
                        peer.tracker.refused(now);
                    }
                },
                Step::Readdress => {
                    if let Some(spec) = peer.spec()
                        && let Err(error) = link.set_peer(&spec).await
                    {
                        warn!(host = %peer.named.host, %error, "the peer cannot be tried");
                        peer.tracker.refused(now);
                    }
                }
                // WireGuard goes on trying to reach a silent peer for 90 s after the last probe;
                // for one made anew it has nothing to send.
                Step::Rest => {
                    if let Some(spec) = peer.spec()
                        && let Err(error) = renew(link, &spec).await
                    {
                        warn!(host = %peer.named.host, %error, "the peer is not left alone");
                    }
                }
            }
        }
    }

    async fn go_hub(&mut self, peer: &Peer) {
        if let Some(link) = &mut self.link {
            match link.go_hub(peer.address).await {
                Ok(()) => info!(host = %peer.named.host, "the peer is on the hub path again"),
                Err(error) => self.fail(&error).await,
            }
        }
    }

    /// Closes a link that no longer does what it should, which takes every peer back to the hub
    /// path.
    async fn fail(&mut self, error: &BackendError) {
        warn!(slot = %self.slot, %error, "the LAN direct link failed and is closed");
        self.close().await;
        self.reopen_at = Instant::now() + REOPEN_AFTER;
        self.problem = Some(error.link_problem());
    }

    async fn close(&mut self) {
        let Some(link) = self.link.take() else {
            return;
        };
        match link.close().await {
            Ok(()) => info!(slot = %self.slot, "the LAN direct link is closed"),
            Err(error) => warn!(slot = %self.slot, %error, "closing the LAN direct link failed"),
        }
    }
}

/// Takes `peer` off the link and puts it back, without the session and tries it had.
async fn renew(link: &mut impl DirectLink, peer: &PeerSpec) -> Result<(), BackendError> {
    link.remove_peer(&peer.public_key).await?;
    link.set_peer(peer).await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use shared::{
        Exit, Profile, Selection, WgPublicKey,
        direct::{HubLanDirect, PairAccess},
    };
    use tokio::time::sleep;

    use super::*;
    use crate::{
        Scoped,
        fake::{FakeDirect, FakeTunnel, sample_profile},
    };

    const TV: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 12);
    const NAS: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 13);

    fn saved() -> HubProfile {
        HubProfile {
            name: "home".parse().unwrap(),
            slot: Slot::new(1).unwrap(),
            connected: true,
            selection: Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            },
            profile: sample_profile(),
        }
    }

    fn peer(host: u8, lans: &[&str]) -> DirectPeer {
        DirectPeer {
            name: format!("peer-{host}").parse().unwrap(),
            host: host.try_into().unwrap(),
            wg_public_key: WgPublicKey::from_bytes([host; 32]),
            access: PairAccess::All,
            addresses: lans.iter().map(|lan| lan.parse().unwrap()).collect(),
            port: Slot::FIRST.direct_port(),
        }
    }

    fn tv() -> DirectPeer {
        peer(12, &["172.30.1.30/24"])
    }

    fn nas() -> DirectPeer {
        peer(13, &["172.30.1.40/24"])
    }

    struct Lab {
        link: Arc<FakeDirect>,
        saved: Arc<Mutex<HubProfile>>,
        candidates: watch::Sender<Candidates>,
        paths: watch::Sender<PhysicalPath>,
        board: Board,
        task: Scoped,
    }

    impl Lab {
        fn start(peers: Vec<DirectPeer>) -> Self {
            Self::on(Arc::new(FakeTunnel::default()), peers)
        }

        fn on(tunnel: Arc<FakeTunnel>, peers: Vec<DirectPeer>) -> Self {
            let link = tunnel.slot(saved().slot).direct();
            let saved = Arc::new(Mutex::new(saved()));
            let (candidates, candidates_seen) = watch::channel(Self::named(peers));
            let (paths, paths_seen) = watch::channel(PhysicalPath::default());
            let read = Arc::clone(&saved);
            let hubs = move || {
                let hub = read.lock().unwrap().clone();
                async move { vec![hub] }
            };
            let board = Board::default();
            let task = Scoped::spawn(run(
                tunnel,
                candidates_seen,
                paths_seen,
                hubs,
                board.clone(),
            ));
            Self {
                link,
                saved,
                candidates,
                paths,
                board,
                task,
            }
        }

        /// The hub's part as the status shows it.
        fn shown(&self) -> HubLanDirect {
            self.board.subscribe().borrow().hub(saved().id())
        }

        fn named(peers: Vec<DirectPeer>) -> Candidates {
            if peers.is_empty() {
                return Candidates::new();
            }
            [(saved().id(), peers)].into()
        }

        fn name(&self, peers: Vec<DirectPeer>) {
            self.candidates.send_replace(Self::named(peers));
        }

        /// Lets `seconds` pass while the peers of `heard` answer.
        async fn pass(&self, seconds: u64, heard: &[u8]) {
            for _ in 0..seconds {
                for &host in heard {
                    self.link.hear(WgPublicKey::from_bytes([host; 32]));
                }
                sleep(READ_EVERY).await;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_peer_that_answers_goes_direct_and_returns_to_the_hub_when_it_stops() {
        let lab = Lab::start(vec![tv(), nas()]);

        lab.pass(4, &[12]).await;
        assert_eq!(lab.link.direct(), [TV], "the other one never answered");
        assert_eq!(lab.shown().peers, [TV]);

        lab.pass(4, &[]).await;
        assert_eq!(lab.link.direct(), [TV]);
        lab.pass(4, &[]).await;
        assert!(lab.link.direct().is_empty(), "within 8 s");
        assert!(lab.shown().peers.is_empty());

        lab.pass(4, &[12]).await;
        assert_eq!(lab.link.direct(), [TV], "within 5 s");
        assert_eq!(lab.link.opens(), 1, "on the same link");
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_link_has_this_devices_key_and_each_peer_at_its_lan_address() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(1, &[]).await;

        let link = lab.link.spec().unwrap();
        let profile = sample_profile();
        assert_eq!(link.private_key, profile.wg_private_key);
        assert_eq!(link.address, profile.address());
        let peer = link.first_peer().unwrap();
        assert_eq!(peer.endpoint, "172.30.1.30:51830".parse().unwrap());
        assert_eq!(peer.allowed, vec!["10.66.0.12/32".parse().unwrap()]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_peers_are_probed_every_two_seconds_until_they_are_left_alone() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(10, &[]).await;
        let tried = lab.link.probes();
        assert!((4..=6).contains(&tried), "{tried} probes in 10 s");

        lab.pass(2, &[]).await;
        let tried = lab.link.probes();
        lab.pass(25, &[]).await;
        assert_eq!(lab.link.probes(), tried);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_peer_left_alone_is_made_anew_and_can_still_call() {
        let lab = Lab::start(vec![tv(), nas()]);
        lab.pass(4, &[12]).await;
        assert_eq!(lab.link.removals(), 0);

        lab.pass(10, &[12]).await;
        assert_eq!(lab.link.removals(), 1, "the one that never answered");
        assert_eq!(lab.link.peers().len(), 2);
        assert_eq!(lab.link.direct(), [TV]);

        lab.pass(4, &[12, 13]).await;
        assert_eq!(lab.link.direct(), [TV, NAS]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_peer_the_hub_stops_naming_leaves_at_once_and_the_last_one_closes_the_link() {
        let lab = Lab::start(vec![tv(), nas()]);
        lab.pass(4, &[12, 13]).await;
        assert_eq!(lab.link.direct(), [TV, NAS]);

        lab.name(vec![nas()]);
        sleep(Duration::from_millis(10)).await;
        assert_eq!(lab.link.direct(), [NAS]);
        assert_eq!(lab.link.peers().len(), 1);

        lab.name(Vec::new());
        sleep(Duration::from_millis(10)).await;
        assert!(!lab.link.is_open());
        assert!(lab.link.direct().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_changed_network_takes_every_peer_to_the_hub_at_once_and_tries_again() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(4, &[12]).await;
        assert_eq!(lab.link.direct(), [TV]);

        lab.paths.send_replace(PhysicalPath::default());
        sleep(Duration::from_millis(10)).await;
        assert!(lab.link.direct().is_empty());

        lab.pass(4, &[12]).await;
        assert_eq!(lab.link.direct(), [TV]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_address_behind_a_hubs_link_is_not_tried() {
        let lab = Lab::start(Vec::new());
        let routed = "172.30.1.0/24".parse().unwrap();
        lab.saved.lock().unwrap().profile.lan_routes.push(routed);

        lab.name(vec![tv(), peer(13, &["172.30.1.40/24", "172.31.0.40/24"])]);
        lab.pass(1, &[]).await;

        let peers = lab.link.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].endpoint, "172.31.0.40:51830".parse().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_link_that_cannot_be_opened_waits_until_the_network_changes() {
        let tunnel = Arc::new(FakeTunnel::default());
        let link = tunnel.slot(saved().slot).direct();
        link.refuse_opening(true);
        let lab = Lab::on(tunnel, vec![tv()]);
        lab.pass(200, &[]).await;
        assert_eq!(link.refusals(), 1);
        let problem = LinkProblem::NoNftables.sentence();
        assert_eq!(lab.shown().problem.as_deref(), Some(problem));

        link.refuse_opening(false);
        lab.paths.send_replace(PhysicalPath::default());
        lab.pass(5, &[12]).await;
        assert_eq!(link.direct(), [TV]);
        assert_eq!(lab.shown().problem, None);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_link_whose_guard_is_gone_is_closed() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(4, &[12]).await;
        lab.link.break_guard();

        lab.pass(6, &[12]).await;

        assert!(!lab.link.is_open());
        assert!(lab.link.direct().is_empty());
        let shown = lab.shown();
        assert!(shown.peers.is_empty() && shown.problem.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_peer_that_cannot_leave_the_direct_path_closes_the_link() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(4, &[12]).await;
        lab.link.refuse_hub();

        lab.pass(8, &[]).await;

        assert!(!lab.link.is_open());
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_new_address_of_this_device_opens_the_link_anew() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(4, &[12]).await;
        lab.saved.lock().unwrap().profile.wg_private_key =
            shared::WgPrivateKey::from_bytes([9; 32]);

        lab.pass(10, &[12]).await;

        assert_eq!(lab.link.opens(), 2);
        assert_eq!(lab.link.direct(), [TV]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_links_are_closed_when_the_agreement_ends() {
        let lab = Lab::start(vec![tv()]);
        lab.pass(4, &[12]).await;
        let Lab {
            link,
            candidates,
            board,
            mut task,
            ..
        } = lab;

        drop(candidates);
        task.join().await;

        assert!(!link.is_open());
        let standing = board.subscribe();
        assert!(standing.borrow().hub(saved().id()).peers.is_empty());
    }
}
