//! Fakes for every part, recording what the agent asked of them.

use std::{
    collections::{BTreeSet, HashMap},
    fmt, io,
    net::Ipv4Addr,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering},
    },
    time::Duration,
};

use overlay_core::{RouterPlan, TransportConfig};
use router::{AppFailure, AppGroup, AppPaths, PathLink, PhysicalPath};
use shared::{
    AgentStatus, CdnEndpoint, ClientProfile, ConnectionState, DeviceKind, DomainName, Exit,
    ExitFailure, Host, HostNumber, Overlay, Peer, PortHealth, Profile, ProfileId, ProfileStatus,
    Selection, ServerEndpoint, Timestamp, WgPublicKey,
    direct::{HubLanDirect, LinkProblem},
    peer_names::PeerNames,
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use tokio::{
    io::{DuplexStream, ReadHalf, WriteHalf, duplex, split},
    time::Instant,
};

use crate::{
    parts::{
        BackendError, Clock, DirectLink, DirectPeerStats, OverlayInterface, PlaceError,
        RoutePolicy, Router, SystemProbe, Transport, TunnelBackend, WireGuardStats,
    },
    process::{ChildExit, ChildSpec, ProcessRunner, RunningChild},
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

/// A node profile with both exits, as in shared's tests.
pub fn sample_profile() -> ClientProfile {
    let host = |number| HostNumber::new(number).unwrap();
    let peer = Peer::new(
        "desk-01".parse().unwrap(),
        DeviceKind::Node,
        host(22),
        vec![],
    )
    .unwrap();
    ClientProfile {
        peer,
        wg_private_key: format!("{}d3c=", "d3d3".repeat(10)).parse().unwrap(),
        vless_uuid: "22222222-2222-4222-8222-222222222222".parse().unwrap(),
        server: ServerEndpoint {
            address: Ipv4Addr::new(198, 51, 100, 10),
            reality_sni: "www.example.com".parse().unwrap(),
            reality_public_key: format!("{}IiI", "IiIi".repeat(10)).parse().unwrap(),
            short_id: "0123456789abcdef".parse().unwrap(),
            wg_public_key: format!("{}REQ=", "RERE".repeat(10)).parse().unwrap(),
            reality_port: 443,
        },
        cdn: Some(CdnEndpoint {
            domain: "cdn.example.com".parse().unwrap(),
            edge: Some("104.16.1.1".parse().unwrap()),
            path: "/fedcba9876543210".parse().unwrap(),
        }),
        lan_routes: vec!["10.66.0.0/24".parse().unwrap()],
        app_hosts: vec![host(23)],
        node_mtu: 60000,
        app_mtu: 9000,
        overlay: Overlay::DEFAULT,
    }
}

/// The ID of the hub [`hub`] makes with the same `key`.
pub fn hub_id(key: u8) -> ProfileId {
    ProfileId::from_hub_key(WgPublicKey::from_bytes([key; 32]))
}

pub fn selection(profile: Profile) -> Selection {
    Selection {
        profile,
        exit: Exit::Reality,
    }
}

pub fn connected(profile: Profile) -> ConnectionState {
    ConnectionState::Connected {
        selection: selection(profile),
        since: Timestamp::from_unix_seconds(CLOCK_START),
    }
}

pub fn down(profile: Profile) -> ConnectionState {
    ConnectionState::Down {
        selection: selection(profile),
        since: Timestamp::from_unix_seconds(CLOCK_START),
    }
}

/// The hub `key` on slot `key - 1`, with this device at `10.20<key>.0.11`; hub 1 is the selected
/// one.
pub fn hub(key: u8, connection: ConnectionState) -> ProfileStatus {
    let address = Ipv4Addr::new(10, 200 + key, 0, 11);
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

/// The status of an agent with the hubs `profiles`.
pub fn status(profiles: Vec<ProfileStatus>) -> AgentStatus {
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
        adapter_exceptions: Vec::new(),
        address: None,
        health: None,
        profiles,
        max_profiles: 8,
        lan_direct: Some(true),
    }
}

/// A transport whose exits answer or fail as the test says; its streams swallow everything. It
/// notes the adapter it was told to dial on at each connect, each stream and each probe.
#[derive(Debug, Default)]
pub struct FakeTransport {
    connects: Mutex<Vec<Exit>>,
    edges: Mutex<Vec<Host>>,
    failing: Mutex<Option<ExitFailure>>,
    disconnects: AtomicU32,
    dial_failures: AtomicU32,
    far_ends: Arc<Mutex<Vec<DuplexStream>>>,
    /// The adapter the transport dials on now; `None` leaves the route to the OS.
    bound: Arc<Mutex<Option<u32>>>,
    binds: Mutex<Vec<Option<u32>>>,
    connected_on: Mutex<Vec<Option<u32>>>,
    streams_on: Arc<Mutex<Vec<Option<u32>>>>,
    probes: Mutex<Vec<(Exit, u32)>>,
    /// The adapters whose probes fail; every other adapter's succeeds.
    dead: Mutex<Vec<u32>>,
    /// How long each probe takes to answer.
    probe_delay: Mutex<Duration>,
    checks: Mutex<Vec<Exit>>,
    /// Why every check of the exit fails while connects may still answer, while set.
    check_failing: Mutex<Option<ExitFailure>>,
    /// How long each check of the exit takes to answer.
    check_delay: Mutex<Duration>,
    /// The transports made for other hubs, in the order made.
    fresh: Mutex<Vec<Arc<FakeTransport>>>,
}

impl FakeTransport {
    /// The transports made for other hubs, in the order made.
    pub fn fresh_ones(&self) -> Vec<Arc<FakeTransport>> {
        lock(&self.fresh).clone()
    }

    pub fn fail_with(&self, failure: Option<ExitFailure>) {
        *lock(&self.failing) = failure;
    }

    /// Counts a dial through the exit as failed, as a flow's does.
    pub fn fail_a_dial(&self) {
        self.dial_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub fn connects(&self) -> Vec<Exit> {
        lock(&self.connects).clone()
    }

    /// The adapter the transport dials on now.
    pub fn bound(&self) -> Option<u32> {
        *lock(&self.bound)
    }

    /// Every adapter the agent bound the transport to, in order; `None` where it let go.
    pub fn binds(&self) -> Vec<Option<u32>> {
        lock(&self.binds).clone()
    }

    /// The adapter in force at each connect.
    pub fn connected_on(&self) -> Vec<Option<u32>> {
        lock(&self.connected_on).clone()
    }

    /// The adapter in force at each stream wgframe opened.
    pub fn streams_on(&self) -> Vec<Option<u32>> {
        lock(&self.streams_on).clone()
    }

    /// Each probe of an adapter, as the exit and the interface index.
    pub fn probes(&self) -> Vec<(Exit, u32)> {
        lock(&self.probes).clone()
    }

    /// Makes every probe take `delay` to answer.
    pub fn slow_probes(&self, delay: Duration) {
        *lock(&self.probe_delay) = delay;
    }

    /// Each check of the exit, as the exit checked.
    pub fn checks(&self) -> Vec<Exit> {
        lock(&self.checks).clone()
    }

    /// Makes every check of the exit fail with `failure`, or follow the connects again.
    pub fn fail_checks(&self, failure: Option<ExitFailure>) {
        *lock(&self.check_failing) = failure;
    }

    /// Makes every check of the exit take `delay` to answer.
    pub fn slow_checks(&self, delay: Duration) {
        *lock(&self.check_delay) = delay;
    }

    /// Makes the probes through the adapter with interface `index` fail, or succeed again.
    pub fn kill_path(&self, index: u32, dead: bool) {
        let mut paths = lock(&self.dead);
        paths.retain(|&path| path != index);
        if dead {
            paths.push(index);
        }
    }

    /// The CDN server of each connect to the CDN exit.
    pub fn edges(&self) -> Vec<Host> {
        lock(&self.edges).clone()
    }

    pub fn disconnects(&self) -> u32 {
        self.disconnects.load(Ordering::Relaxed)
    }
}

impl Transport for Arc<FakeTransport> {
    type Upstream = FakeUpstream;
    type RouterExit = Arc<FakeTransport>;

    fn fresh(&self) -> Self {
        let made = Arc::new(FakeTransport::default());
        *lock(&made.failing) = *lock(&self.failing);
        lock(&self.fresh).push(Arc::clone(&made));
        made
    }

    fn router_exit(&self) -> Arc<FakeTransport> {
        Arc::clone(self)
    }

    fn dial_failures(&self) -> u32 {
        self.dial_failures.load(Ordering::Relaxed)
    }

    async fn connect(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        lock(&self.connects).push(exit);
        lock(&self.connected_on).push(*lock(&self.bound));
        if let (Exit::Cdn, Some(cdn)) = (exit, &config.cdn) {
            lock(&self.edges).push(cdn.server.clone());
        }
        match *lock(&self.failing) {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }

    async fn check_exit(&self, _config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        lock(&self.checks).push(exit);
        let delay = *lock(&self.check_delay);
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let failing = lock(&self.check_failing).or(*lock(&self.failing));
        match failing {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }

    async fn disconnect(&self) {
        self.disconnects.fetch_add(1, Ordering::Relaxed);
    }

    fn upstream(&self) -> FakeUpstream {
        FakeUpstream {
            far_ends: Arc::clone(&self.far_ends),
            bound: Arc::clone(&self.bound),
            streams_on: Arc::clone(&self.streams_on),
        }
    }

    fn bind_adapter(&self, index: Option<u32>) {
        *lock(&self.bound) = index;
        lock(&self.binds).push(index);
    }

    async fn probe_adapter(
        &self,
        _config: &TransportConfig,
        exit: Exit,
        index: u32,
        _limit: Duration,
    ) -> bool {
        lock(&self.probes).push((exit, index));
        let delay = *lock(&self.probe_delay);
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        !lock(&self.dead).contains(&index)
    }
}

/// Opens in-memory streams whose far ends stay open and never answer.
#[derive(Debug, Clone)]
pub struct FakeUpstream {
    far_ends: Arc<Mutex<Vec<DuplexStream>>>,
    bound: Arc<Mutex<Option<u32>>>,
    streams_on: Arc<Mutex<Vec<Option<u32>>>>,
}

impl fmt::Display for FakeUpstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the fake transport")
    }
}

impl wgframe::Upstream for FakeUpstream {
    type Reader = ReadHalf<DuplexStream>;
    type Writer = WriteHalf<DuplexStream>;

    async fn open(&self) -> io::Result<(Self::Reader, Self::Writer)> {
        let (near, far) = duplex(1 << 20);
        lock(&self.streams_on).push(*lock(&self.bound));
        lock(&self.far_ends).push(far);
        Ok(split(near))
    }
}

/// A router that keeps every plan it was given, resolves every name to the address set, and
/// reports the physical path set.
#[derive(Debug, Default)]
pub struct FakeRouter {
    plans: Mutex<Vec<RouterPlan>>,
    address: Mutex<Option<Ipv4Addr>>,
    lookups: AtomicU32,
    path: Mutex<PhysicalPath>,
    hand_overs: AtomicU32,
    interfaces: Mutex<Vec<Option<OverlayInterface>>>,
    placed: Mutex<Vec<(u32, u32, AppGroup)>>,
    adapters: Mutex<Vec<Option<u32>>>,
    place_refusal: Mutex<Option<PlaceError>>,
    /// Why every plan is refused, while set.
    apply_refusal: Mutex<Option<String>>,
    /// Why a plan that holds an application rule is refused, while set: what a Linux without
    /// nftables does.
    app_refusal: Mutex<Option<String>>,
    /// Why a plan that has the peers' names answered is refused, while set.
    names_refusal: Mutex<Option<String>>,
    names: Mutex<PeerNames>,
    refused: AtomicU32,
    /// Each set of exits the agent gave, by profile.
    exits: Mutex<Vec<Exits>>,
    app_paths: Mutex<Vec<AppPaths>>,
    app_failures: Mutex<Vec<AppFailure>>,
}

/// One set of exits the agent gave the router, by profile.
type Exits = Vec<(ProfileId, Arc<FakeTransport>)>;

/// The interface [`FakeTunnel`] names while it is up.
pub fn fake_interface() -> OverlayInterface {
    OverlayInterface {
        index: 7,
        name: "fakewg".to_owned(),
    }
}

/// A physical path over `link` through gateway `gateway`.
pub fn path_over(link: &str, gateway: [u8; 4]) -> PhysicalPath {
    PhysicalPath {
        v4: Some(PathLink {
            name: link.to_owned(),
            index: 4,
            gateway: Some(Ipv4Addr::from(gateway).into()),
        }),
        v6: None,
    }
}

impl FakeRouter {
    pub fn set_physical(&self, path: PhysicalPath) {
        *lock(&self.path) = path;
    }

    pub fn resolve_to(&self, address: Option<Ipv4Addr>) {
        *lock(&self.address) = address;
    }

    pub fn lookups(&self) -> u32 {
        self.lookups.load(Ordering::Relaxed)
    }

    pub fn hand_overs(&self) -> u32 {
        self.hand_overs.load(Ordering::Relaxed)
    }

    pub fn plans(&self) -> Vec<RouterPlan> {
        lock(&self.plans).clone()
    }

    /// Each interface the agent named, in order; `None` where it said WireGuard is down.
    pub fn interfaces(&self) -> Vec<Option<OverlayInterface>> {
        lock(&self.interfaces).clone()
    }

    pub fn last_plan(&self) -> RouterPlan {
        lock(&self.plans)
            .last()
            .cloned()
            .expect("a plan was applied")
    }

    /// Each process the agent placed, as its pid, its user and the group it was placed in.
    pub fn placed(&self) -> Vec<(u32, u32, AppGroup)> {
        lock(&self.placed).clone()
    }

    /// Each adapter the agent bound the direct sockets to, in order; `None` where it let go.
    pub fn adapters(&self) -> Vec<Option<u32>> {
        lock(&self.adapters).clone()
    }

    /// The adapter the direct sockets are on now.
    pub fn adapter(&self) -> Option<u32> {
        lock(&self.adapters).last().copied().flatten()
    }

    /// Each set of adapters the agent gave the applications with an exception, in order.
    pub fn app_paths(&self) -> Vec<AppPaths> {
        lock(&self.app_paths).clone()
    }

    /// The adapters the router says it passes over from now on.
    pub fn fail_app_paths(&self, failures: Vec<AppFailure>) {
        *lock(&self.app_failures) = failures;
    }

    /// Makes every plan fail with `reason` as its error text; `None` lets them succeed again.
    pub fn refuse_plans(&self, reason: Option<&str>) {
        *lock(&self.apply_refusal) = reason.map(str::to_owned);
    }

    /// Makes a plan that holds an application rule fail with `reason`; `None` stops it.
    pub fn refuse_app_plans(&self, reason: Option<&str>) {
        *lock(&self.app_refusal) = reason.map(str::to_owned);
    }

    /// Makes a plan that has the peers' names answered fail with `reason`; `None` stops it.
    pub fn refuse_name_plans(&self, reason: Option<&str>) {
        *lock(&self.names_refusal) = reason.map(str::to_owned);
    }

    /// The names the agent gave last.
    pub fn names(&self) -> PeerNames {
        lock(&self.names).clone()
    }

    /// How many plans were refused.
    pub fn refused(&self) -> u32 {
        self.refused.load(Ordering::Relaxed)
    }

    /// Makes the next placements fail with `error`; `None` lets them succeed again.
    pub fn refuse_placing(&self, error: Option<PlaceError>) {
        *lock(&self.place_refusal) = error;
    }

    /// The exits the agent gave last, by profile; empty before it gave any.
    pub fn exits(&self) -> Vec<(ProfileId, Arc<FakeTransport>)> {
        lock(&self.exits).last().cloned().unwrap_or_default()
    }
}

impl Router for Arc<FakeRouter> {
    type Exit = Arc<FakeTransport>;

    fn set_exits(&self, exits: Vec<(ProfileId, Arc<FakeTransport>)>) {
        lock(&self.exits).push(exits);
    }

    async fn apply(&self, plan: &RouterPlan) -> Result<(), BackendError> {
        let has_app = plan
            .entries
            .iter()
            .any(|entry| entry.list_entry().is_some_and(|entry| entry.rule.is_app()));
        let refusal = lock(&self.apply_refusal)
            .clone()
            .or_else(|| lock(&self.app_refusal).clone().filter(|_| has_app))
            .or_else(|| {
                lock(&self.names_refusal)
                    .clone()
                    .filter(|_| plan.peer_names)
            });
        if let Some(reason) = refusal {
            self.refused.fetch_add(1, Ordering::Relaxed);
            return Err(BackendError::new(reason));
        }
        lock(&self.plans).push(plan.clone());
        Ok(())
    }

    async fn hand_over(&self) -> Result<(), BackendError> {
        self.hand_overs.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn tun_up(&self) -> Option<bool> {
        lock(&self.plans)
            .last()
            .is_some_and(|plan| !plan.tun_routes.is_empty() || plan.peer_names)
            .then_some(true)
    }

    async fn resolve(&self, _name: &DomainName) -> Result<Ipv4Addr, BackendError> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        lock(&self.address).ok_or_else(|| BackendError::new("no resolver answered"))
    }

    fn physical(&self) -> PhysicalPath {
        lock(&self.path).clone()
    }

    async fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        lock(&self.interfaces).push(interface);
    }

    async fn set_adapter(&self, index: Option<u32>) {
        lock(&self.adapters).push(index);
    }

    fn set_app_paths(&self, paths: AppPaths) {
        lock(&self.app_paths).push(paths);
    }

    fn set_peer_names(&self, names: PeerNames) {
        *lock(&self.names) = names;
    }

    fn app_failures(&self) -> Vec<AppFailure> {
        lock(&self.app_failures).clone()
    }

    async fn place_process(&self, pid: u32, uid: u32, group: AppGroup) -> Result<(), PlaceError> {
        if let Some(error) = lock(&self.place_refusal).clone() {
            return Err(error);
        }
        lock(&self.placed).push((pid, uid, group));
        Ok(())
    }
}

/// WireGuard that counts ups and downs and reports the stats the test sets.
#[derive(Debug, Default)]
pub struct FakeTunnel {
    ups: AtomicU32,
    downs: AtomicU32,
    adopts: AtomicU32,
    hand_overs: AtomicU32,
    /// Whether an earlier run left a wg0 that `adopt` keeps.
    pub left_up: AtomicBool,
    /// What the wg0 an earlier run left was set up to route.
    pub left_routes: Mutex<RoutePolicy>,
    stats: Mutex<WireGuardStats>,
    link: Mutex<Option<LinkSpec>>,
    /// What the WireGuard that is up routes; `None` while it is down.
    routes: Mutex<Option<RoutePolicy>>,
    up_routes: Mutex<Vec<RoutePolicy>>,
    nudges: AtomicU32,
    /// The links of the other slots, made on first use; slot 0 is this one.
    slots: Mutex<Vec<(Slot, Arc<FakeTunnel>)>>,
    direct: Arc<FakeDirect>,
}

impl FakeTunnel {
    /// The slot's LAN direct link.
    pub fn direct(&self) -> Arc<FakeDirect> {
        Arc::clone(&self.direct)
    }

    /// The fake of `slot`'s link: this one for the first slot.
    pub fn slot(self: &Arc<Self>, slot: Slot) -> Arc<Self> {
        if slot == Slot::FIRST {
            return Arc::clone(self);
        }
        let mut slots = lock(&self.slots);
        if let Some((_, tunnel)) = slots.iter().find(|(held, _)| *held == slot) {
            return Arc::clone(tunnel);
        }
        let tunnel = Arc::new(Self::default());
        slots.push((slot, Arc::clone(&tunnel)));
        tunnel
    }

    /// The link that is up; `None` while it is down.
    pub fn link(&self) -> Option<LinkSpec> {
        lock(&self.link).clone()
    }

    /// How many datagrams the agent sent the hub through WireGuard after a new stream.
    pub fn nudges(&self) -> u32 {
        self.nudges.load(Ordering::Relaxed)
    }

    /// What the WireGuard that is up routes; `None` while it is down.
    pub fn routes(&self) -> Option<RoutePolicy> {
        *lock(&self.routes)
    }

    /// The policy of each `up`, in order.
    pub fn up_routes(&self) -> Vec<RoutePolicy> {
        lock(&self.up_routes).clone()
    }

    pub fn adopts(&self) -> u32 {
        self.adopts.load(Ordering::Relaxed)
    }

    pub fn hand_overs(&self) -> u32 {
        self.hand_overs.load(Ordering::Relaxed)
    }

    pub fn ups(&self) -> u32 {
        self.ups.load(Ordering::Relaxed)
    }

    pub fn downs(&self) -> u32 {
        self.downs.load(Ordering::Relaxed)
    }

    pub fn set_stats(&self, stats: WireGuardStats) {
        *lock(&self.stats) = stats;
    }
}

/// A slot's LAN direct link: its peers, whose traffic goes through it, and how the test has it
/// fail. What a peer sent counts across openings.
#[derive(Debug, Default)]
pub struct FakeDirect {
    state: Mutex<FakeDirectState>,
}

#[derive(Debug, Default)]
struct FakeDirectState {
    spec: Option<LinkSpec>,
    received: HashMap<WgPublicKey, u64>,
    direct: BTreeSet<Ipv4Addr>,
    probes: u32,
    opens: u32,
    refusals: u32,
    removals: u32,
    refuses_opening: bool,
    refuses_hub: bool,
    guard_broken: bool,
}

impl FakeDirect {
    /// Counts one datagram from the peer with `key`.
    pub fn hear(&self, key: WgPublicKey) {
        *lock(&self.state).received.entry(key).or_default() += 32;
    }

    /// The overlay addresses whose traffic goes through the link.
    pub fn direct(&self) -> Vec<Ipv4Addr> {
        lock(&self.state).direct.iter().copied().collect()
    }

    /// The link as it is open, its peers as they are now; `None` while it is closed.
    pub fn spec(&self) -> Option<LinkSpec> {
        lock(&self.state).spec.clone()
    }

    pub fn peers(&self) -> Vec<PeerSpec> {
        self.spec().map(|spec| spec.peers).unwrap_or_default()
    }

    pub fn is_open(&self) -> bool {
        lock(&self.state).spec.is_some()
    }

    pub fn probes(&self) -> u32 {
        lock(&self.state).probes
    }

    pub fn opens(&self) -> u32 {
        lock(&self.state).opens
    }

    /// How many times opening was refused.
    pub fn refusals(&self) -> u32 {
        lock(&self.state).refusals
    }

    /// How many times a peer was taken off the link.
    pub fn removals(&self) -> u32 {
        lock(&self.state).removals
    }

    pub fn refuse_opening(&self, refuse: bool) {
        lock(&self.state).refuses_opening = refuse;
    }

    /// Makes taking a peer back to the hub path fail.
    pub fn refuse_hub(&self) {
        lock(&self.state).refuses_hub = true;
    }

    /// Removes what limits the link's incoming traffic, for good.
    pub fn break_guard(&self) {
        lock(&self.state).guard_broken = true;
    }
}

/// An open [`FakeDirect`].
#[derive(Debug)]
pub struct FakeDirectLink(Arc<FakeDirect>);

impl DirectLink for FakeDirectLink {
    async fn set_peer(&mut self, peer: &PeerSpec) -> Result<(), BackendError> {
        if let Some(spec) = &mut lock(&self.0.state).spec {
            spec.peers.retain(|held| held.public_key != peer.public_key);
            spec.peers.push(peer.clone());
        }
        Ok(())
    }

    async fn remove_peer(&mut self, key: &WgPublicKey) -> Result<(), BackendError> {
        let mut state = lock(&self.0.state);
        state.removals += 1;
        state.received.remove(key);
        if let Some(spec) = &mut state.spec {
            spec.peers.retain(|held| held.public_key != *key);
        }
        Ok(())
    }

    async fn stats(&self) -> Result<Vec<DirectPeerStats>, BackendError> {
        let state = lock(&self.0.state);
        let peers = state.spec.iter().flat_map(|spec| &spec.peers);
        Ok(peers
            .map(|peer| {
                let received = state.received.get(&peer.public_key).copied();
                DirectPeerStats {
                    public_key: peer.public_key,
                    received_bytes: received.unwrap_or_default(),
                    shook_hands: received.is_some(),
                }
            })
            .collect())
    }

    fn probe(&self, _address: Ipv4Addr) {
        lock(&self.0.state).probes += 1;
    }

    async fn go_direct(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        lock(&self.0.state).direct.insert(address);
        Ok(())
    }

    async fn go_hub(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        let mut state = lock(&self.0.state);
        if state.refuses_hub {
            return Err(BackendError::new("the route would not go"));
        }
        state.direct.remove(&address);
        Ok(())
    }

    async fn check(&mut self) -> Result<(), BackendError> {
        if lock(&self.0.state).guard_broken {
            return Err(BackendError::new("the guard is gone"));
        }
        Ok(())
    }

    async fn close(self) -> Result<(), BackendError> {
        let mut state = lock(&self.0.state);
        state.spec = None;
        state.direct.clear();
        Ok(())
    }
}

impl TunnelBackend for Arc<FakeTunnel> {
    type Direct = FakeDirectLink;

    async fn open_direct(&self, link: &LinkSpec) -> Result<FakeDirectLink, BackendError> {
        let mut state = lock(&self.direct.state);
        if state.refuses_opening {
            state.refusals += 1;
            return Err(BackendError::new("nft is not installed")
                .with_link_problem(LinkProblem::NoNftables));
        }
        state.opens += 1;
        state.spec = Some(link.clone());
        Ok(FakeDirectLink(Arc::clone(&self.direct)))
    }

    fn at(&self, slot: Slot) -> Self {
        self.slot(slot)
    }

    async fn up(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), BackendError> {
        self.ups.fetch_add(1, Ordering::Relaxed);
        lock(&self.stats).up = true;
        *lock(&self.link) = Some(link.clone());
        *lock(&self.routes) = Some(routes);
        lock(&self.up_routes).push(routes);
        Ok(())
    }

    async fn down(&self) -> Result<(), BackendError> {
        self.downs.fetch_add(1, Ordering::Relaxed);
        lock(&self.stats).up = false;
        *lock(&self.link) = None;
        *lock(&self.routes) = None;
        Ok(())
    }

    async fn adopt(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<bool, BackendError> {
        self.adopts.fetch_add(1, Ordering::Relaxed);
        if !self.left_up.swap(false, Ordering::Relaxed) {
            return Ok(false);
        }
        if *lock(&self.left_routes) != routes {
            return Ok(false);
        }
        lock(&self.stats).up = true;
        *lock(&self.link) = Some(link.clone());
        *lock(&self.routes) = Some(routes);
        Ok(true)
    }

    async fn hand_over(&self) -> Result<bool, BackendError> {
        self.hand_overs.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }

    async fn stats(&self) -> Result<WireGuardStats, BackendError> {
        Ok(*lock(&self.stats))
    }

    fn interface(&self, _link: &LinkSpec) -> Option<OverlayInterface> {
        Some(fake_interface())
    }

    async fn nudge(&self, _overlay: Overlay) -> Result<(), BackendError> {
        self.nudges.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// The port answer the test sets.
#[derive(Debug)]
pub struct FakeProbe {
    port: Mutex<PortHealth>,
}

impl Default for FakeProbe {
    fn default() -> Self {
        Self {
            port: Mutex::new(PortHealth::NotListening),
        }
    }
}

impl FakeProbe {
    pub fn set_port(&self, health: PortHealth) {
        *lock(&self.port) = health;
    }
}

impl SystemProbe for Arc<FakeProbe> {
    async fn udp_port(&self, _port: u16) -> PortHealth {
        lock(&self.port).clone()
    }
}

/// Wall-clock seconds that follow Tokio's clock, so paused tests move it too. A clone shares its
/// jumps.
#[derive(Debug, Clone)]
pub struct FakeClock {
    origin: Instant,
    jumped: Arc<AtomicI64>,
}

/// Where [`FakeClock`] starts.
pub const CLOCK_START: i64 = 1_764_320_000;

impl Default for FakeClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            jumped: Arc::default(),
        }
    }
}

impl FakeClock {
    /// Moves the wall clock on by `seconds` while Tokio's clock stands still, as a sleep does.
    pub fn sleep_for(&self, seconds: i64) {
        self.jumped.fetch_add(seconds, Ordering::Relaxed);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        let elapsed = i64::try_from(self.origin.elapsed().as_secs()).unwrap();
        let jumped = self.jumped.load(Ordering::Relaxed);
        Timestamp::from_unix_seconds(CLOCK_START + elapsed + jumped)
    }
}

/// Starts children that print their output and exit at once, or fail to start.
#[derive(Debug)]
pub struct FakeRunner {
    output: Option<&'static [u8]>,
    spawned: AtomicU32,
}

impl FakeRunner {
    pub fn exiting_with(output: &'static [u8]) -> Self {
        Self {
            output: Some(output),
            spawned: AtomicU32::new(0),
        }
    }

    pub fn failing_to_spawn() -> Self {
        Self {
            output: None,
            spawned: AtomicU32::new(0),
        }
    }

    pub fn spawned(&self) -> u32 {
        self.spawned.load(Ordering::Relaxed)
    }
}

impl ProcessRunner for FakeRunner {
    type Child = FakeChild;

    fn spawn(&self, _spec: &ChildSpec) -> io::Result<FakeChild> {
        self.spawned.fetch_add(1, Ordering::Relaxed);
        match self.output {
            Some(output) => Ok(FakeChild {
                output: Some(output),
            }),
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    }
}

#[derive(Debug)]
pub struct FakeChild {
    output: Option<&'static [u8]>,
}

impl RunningChild for FakeChild {
    type Output = &'static [u8];

    fn take_output(&mut self) -> Vec<&'static [u8]> {
        self.output.take().into_iter().collect()
    }

    async fn wait(&mut self) -> io::Result<ChildExit> {
        Ok(ChildExit { code: Some(1) })
    }
}
