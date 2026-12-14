//! Fakes for every part, recording what the agent asked of them.

use std::{
    fmt, io,
    net::Ipv4Addr,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering},
    },
};

use overlay_core::{RouterPlan, TransportConfig};
use router::{PathLink, PhysicalPath};
use shared::{
    CdnEndpoint, ClientProfile, DeviceKind, DomainName, Exit, ExitFailure, Host, HostNumber, Peer,
    PortHealth, RuleListKind, ServerEndpoint, Timestamp,
};
use tokio::{
    io::{DuplexStream, ReadHalf, WriteHalf, duplex, split},
    time::Instant,
};

use crate::{
    parts::{
        BackendError, Clock, OverlayInterface, PlaceError, RoutePolicy, Router, SystemProbe,
        Transport, TunnelBackend, WireGuardStats,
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
    }
}

/// A transport whose exits answer or fail as the test says; its streams swallow everything.
#[derive(Debug, Default)]
pub struct FakeTransport {
    connects: Mutex<Vec<Exit>>,
    edges: Mutex<Vec<Host>>,
    failing: Mutex<Option<ExitFailure>>,
    disconnects: AtomicU32,
    far_ends: Arc<Mutex<Vec<DuplexStream>>>,
}

impl FakeTransport {
    pub fn fail_with(&self, failure: Option<ExitFailure>) {
        *lock(&self.failing) = failure;
    }

    pub fn connects(&self) -> Vec<Exit> {
        lock(&self.connects).clone()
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

    async fn connect(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        lock(&self.connects).push(exit);
        if let (Exit::Cdn, Some(cdn)) = (exit, &config.cdn) {
            lock(&self.edges).push(cdn.server.clone());
        }
        match *lock(&self.failing) {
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
        }
    }
}

/// Opens in-memory streams whose far ends stay open and never answer.
#[derive(Debug, Clone)]
pub struct FakeUpstream {
    far_ends: Arc<Mutex<Vec<DuplexStream>>>,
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
    placed: Mutex<Vec<(u32, u32, RuleListKind)>>,
    place_refusal: Mutex<Option<PlaceError>>,
    /// Why every plan is refused, while set.
    apply_refusal: Mutex<Option<String>>,
    /// Why a plan that holds an application rule is refused, while set: what a Linux without
    /// nftables does.
    app_refusal: Mutex<Option<String>>,
    refused: AtomicU32,
}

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

    /// Each process the agent placed, as its pid, its user and the list it was placed for.
    pub fn placed(&self) -> Vec<(u32, u32, RuleListKind)> {
        lock(&self.placed).clone()
    }

    /// Makes every plan fail with `reason` as its error text; `None` lets them succeed again.
    pub fn refuse_plans(&self, reason: Option<&str>) {
        *lock(&self.apply_refusal) = reason.map(str::to_owned);
    }

    /// Makes a plan that holds an application rule fail with `reason`; `None` stops it.
    pub fn refuse_app_plans(&self, reason: Option<&str>) {
        *lock(&self.app_refusal) = reason.map(str::to_owned);
    }

    /// How many plans were refused.
    pub fn refused(&self) -> u32 {
        self.refused.load(Ordering::Relaxed)
    }

    /// Makes the next placements fail with `error`; `None` lets them succeed again.
    pub fn refuse_placing(&self, error: Option<PlaceError>) {
        *lock(&self.place_refusal) = error;
    }
}

impl Router for Arc<FakeRouter> {
    async fn apply(&self, plan: &RouterPlan) -> Result<(), BackendError> {
        let has_app = plan.entries.iter().any(|entry| {
            entry
                .list_entry()
                .is_some_and(|(rule, _)| matches!(rule, shared::RoutingRule::App(_)))
        });
        let refusal = lock(&self.apply_refusal)
            .clone()
            .or_else(|| lock(&self.app_refusal).clone().filter(|_| has_app));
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
            .is_some_and(|plan| !plan.tun_routes.is_empty())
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

    async fn place_process(
        &self,
        pid: u32,
        uid: u32,
        list: RuleListKind,
    ) -> Result<(), PlaceError> {
        if let Some(error) = lock(&self.place_refusal).clone() {
            return Err(error);
        }
        lock(&self.placed).push((pid, uid, list));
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
    profile: Mutex<Option<ClientProfile>>,
    /// What the WireGuard that is up routes; `None` while it is down.
    routes: Mutex<Option<RoutePolicy>>,
    up_routes: Mutex<Vec<RoutePolicy>>,
}

impl FakeTunnel {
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

    /// The profile WireGuard is up for; `None` while it is down.
    pub fn profile(&self) -> Option<ClientProfile> {
        lock(&self.profile).clone()
    }

    pub fn downs(&self) -> u32 {
        self.downs.load(Ordering::Relaxed)
    }

    pub fn set_stats(&self, stats: WireGuardStats) {
        *lock(&self.stats) = stats;
    }
}

impl TunnelBackend for Arc<FakeTunnel> {
    async fn up(&self, profile: &ClientProfile, routes: RoutePolicy) -> Result<(), BackendError> {
        self.ups.fetch_add(1, Ordering::Relaxed);
        lock(&self.stats).up = true;
        *lock(&self.profile) = Some(profile.clone());
        *lock(&self.routes) = Some(routes);
        lock(&self.up_routes).push(routes);
        Ok(())
    }

    async fn down(&self) -> Result<(), BackendError> {
        self.downs.fetch_add(1, Ordering::Relaxed);
        lock(&self.stats).up = false;
        *lock(&self.profile) = None;
        *lock(&self.routes) = None;
        Ok(())
    }

    async fn adopt(
        &self,
        profile: &ClientProfile,
        routes: RoutePolicy,
    ) -> Result<bool, BackendError> {
        self.adopts.fetch_add(1, Ordering::Relaxed);
        if !self.left_up.swap(false, Ordering::Relaxed) {
            return Ok(false);
        }
        if *lock(&self.left_routes) != routes {
            return Ok(false);
        }
        lock(&self.stats).up = true;
        *lock(&self.profile) = Some(profile.clone());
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

    fn interface(&self, _profile: &ClientProfile) -> Option<OverlayInterface> {
        Some(fake_interface())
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
