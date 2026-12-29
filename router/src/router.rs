//! The router as the agent drives it: plans in, a TUN that comes and goes with them, and an event
//! when the TUN goes by itself.

use std::{
    io,
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

use overlay_core::{PlanEntry, ROUTER_FAKE_IP_RANGE, RouterPlan, Verdict};
use shared::{
    AppPlatform, ProfileId, RoutingRule, RuleListKind,
    peer_names::{PEER_ZONE, PeerNames},
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
    task::spawn_blocking,
};
use tracing::{debug, warn};

use crate::{
    app_paths::{AppFailure, AppPaths},
    core::{Core, Dispatcher, Link},
    direct,
    error::Error,
    exit::Exit,
    fakeip::FakePool,
    net::Network,
    platform::{
        AppGroup, AppMarks, Device, DnsCapture, NetworkConfig, PeerNaming, PhysicalPath, Platform,
        TunConfig, Wake,
    },
    stack,
    table::Table,
};

/// The agent's TUN: its addresses are the method's benchmark range, and the MTU is the apps' (M0.10
/// measured 3.1 Gbps down at 9000 and 1.2 at 1500).
pub const TUN: TunConfig = TunConfig {
    address: Ipv4Addr::new(198, 19, 0, 1),
    resolver: Ipv4Addr::new(198, 19, 0, 2),
    prefix_len: 30,
    mtu: 9000,
};

const TCP_BUFFER: usize = 256 * 1024;
/// TCP connections open at once; SYNs past them are dropped.
pub const MAX_TCP_FLOWS: usize = 2048;
const MAX_UDP_FLOWS: usize = 512;
const PACKET_QUEUE: usize = 1024;

/// How much memory the flows may take. The worst case for TCP is [`Limits::flow_bytes`] for each of
/// `max_flows`: connections that nobody reads while their peers keep sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Each TCP flow's buffer in the stack, one for each direction.
    pub tcp_buffer: usize,
    /// TCP connections open at once; SYNs past them are dropped.
    pub max_flows: usize,
    /// The largest piece of a TCP flow's stream moved between the stack and its task at once.
    pub piece: usize,
    /// Pieces waiting between the two, for each direction.
    pub pieces: usize,
    /// UDP flows open at once; a new one past them replaces the oldest.
    pub max_udp_flows: usize,
    /// Datagrams waiting for each UDP flow's task.
    pub udp_queue: usize,
    /// Empty packets of the TUN's size kept for reuse after a burst.
    pub spare_packets: usize,
}

impl Limits {
    /// A desktop's: almost 3 MiB for a TCP flow at worst, and 2048 of them.
    pub const DESKTOP: Self = Self {
        tcp_buffer: TCP_BUFFER,
        max_flows: MAX_TCP_FLOWS,
        piece: 128 * 1024,
        pieces: 8,
        max_udp_flows: MAX_UDP_FLOWS,
        udp_queue: 64,
        spare_packets: 1024,
    };

    /// What one TCP flow holds at most: the stack's buffers, the waiting pieces, and beside them
    /// one that is read, one half taken by the stack and one half written.
    #[must_use]
    pub const fn flow_bytes(&self) -> usize {
        2 * self.tcp_buffer + (2 * self.pieces + 3) * self.piece
    }
}

/// How much a closing TUN takes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Teardown {
    /// The router stops for good, or the plan needs no TUN: everything goes, application marks
    /// included.
    Full,
    /// The TUN goes but the router opens it again: only what is the TUN's goes.
    Reset,
}

/// What the router reports by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The TUN stopped while a plan needed it.
    TunLost,
    /// An adapter is passed over for an application that prefers it, or no longer is
    /// ([`Router::app_failures`]).
    AppPathsChanged,
}

/// The agent's router: it applies plans, and owns the TUN while they need one.
pub struct Router<P: Platform, E: Exit> {
    core: Arc<Core<P, E>>,
    events: mpsc::Sender<Event>,
    life: tokio::sync::Mutex<Life>,
    /// Whether the last plan needs a TUN.
    wanted: AtomicBool,
    alive: Arc<AtomicBool>,
    limits: Limits,
}

#[derive(Default)]
struct Life {
    swept: bool,
    /// Whether the platform holds a TUN an earlier run handed over, not yet opened by this one.
    kept: bool,
    running: Option<Running>,
    /// What the platform has set; `None` when that is nothing or unknown.
    network: Option<NetworkConfig>,
}

/// The stack's thread, stopped when dropped.
struct Running {
    stop: Arc<AtomicBool>,
    waker: Arc<dyn Wake>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.waker.wake();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reports the stack's end, also when its thread panics.
struct EndGuard {
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    events: mpsc::Sender<Event>,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if !self.stop.load(Ordering::Acquire) {
            let _ = self.events.try_send(Event::TunLost);
        }
    }
}

impl<P: Platform, E: Exit> std::fmt::Debug for Router<P, E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Router")
            .field("tun_up", &self.tun_up())
            .finish_non_exhaustive()
    }
}

impl<P: Platform, E: Exit> Router<P, E> {
    /// Makes a router with no plan and no TUN. `events` receives what happens by itself.
    pub fn new(platform: P, exit: E, events: mpsc::Sender<Event>) -> Self {
        // The range is a constant, checked by this module's tests.
        let range = fake_range().expect("the FakeIP range is an IPv4 network");
        let pool = FakePool::new(range.0, range.1);
        Self {
            core: Arc::new(Core::new(platform, exit, pool, events.clone())),
            events,
            life: tokio::sync::Mutex::default(),
            wanted: AtomicBool::new(false),
            alive: Arc::new(AtomicBool::new(false)),
            limits: Limits::DESKTOP,
        }
    }

    /// Caps the flows' memory at `limits` from the next TUN it opens.
    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Switches to `plan`: new flows follow it at once, live ones only when a change of mode or
    /// rules moves them. A plan that needs no TUN takes it down. The first call also takes
    /// over the TUN an earlier run handed over, or removes what a crashed run left.
    ///
    /// # Errors
    /// Returns why the TUN, its routes or its DNS could not be set; the TUN is closed then.
    pub async fn apply(&self, plan: &RouterPlan) -> Result<(), Error> {
        let platform = &self.core.platform;
        let wanted = network(plan, platform.marks_apps(), platform.peer_naming())?;
        let mut life = self.life.lock().await;
        if !life.swept {
            match self.core.platform.resume().await {
                Ok(kept) => life.kept = kept,
                Err(error) => warn!(%error, "sweeping what a crash left failed"),
            }
            life.swept = true;
        }
        let table = Table::new(plan);
        self.core.exits.forget_all_but(table.up());
        self.core.flows.switch(table);
        // The marked traffic of an *always* application, or of one with an adapter exception, is
        // routed into the TUN, whatever the routes. The peers' names need its resolver alone.
        let needs_tun =
            !wanted.tun_routes.is_empty() || wanted.app_marks.need_tun() || wanted.peer_names;
        self.wanted.store(needs_tun, Ordering::Release);
        if !needs_tun {
            let closed = self
                .close(&mut life, Teardown::Full)
                .await
                .map_err(Error::Clear);
            if let Err(error) = self.core.platform.release_apps().await {
                warn!(%error, "removing the application groups failed");
            }
            return closed;
        }
        if life.running.is_some() && !self.alive.load(Ordering::Acquire) {
            // The TUN was lost and is opened again below.
            self.reset_logged(&mut life).await;
        }
        if life.running.is_none() {
            let device = self.core.platform.open(&TUN).await.map_err(Error::Open)?;
            life.kept = false;
            life.running = Some(self.start(device).map_err(Error::Stack)?);
        }
        if life.network.as_ref() != Some(&wanted) {
            if let Err(error) = self.core.platform.configure(&wanted).await {
                // The agent applies the plan again, so this is a reset, not a stop.
                self.reset_logged(&mut life).await;
                return Err(Error::Configure(error));
            }
            life.network = Some(wanted);
        }
        Ok(())
    }

    /// Whether the TUN is up; `None` while the plan needs none.
    pub fn tun_up(&self) -> Option<bool> {
        self.wanted
            .load(Ordering::Acquire)
            .then(|| self.alive.load(Ordering::Acquire))
    }

    /// The platform the router was made with, which it drives itself: a caller may use what the
    /// platform offers besides [`Platform`], such as naming WireGuard's interface for pinned
    /// services. The router keeps the platform by value, so this borrows it for as long as the
    /// router lives.
    pub fn platform(&self) -> &P {
        &self.core.platform
    }

    /// Gives each connected profile its own exit (v0.3 M2.1): a flow the plan sends through a
    /// profile's VPN takes that profile's exit, and a profile with none counts as down. With none
    /// set, as before, every VPN flow takes the exit the router was made with.
    pub fn set_exits(&self, exits: Vec<(ProfileId, E)>) {
        self.core.exits.set(exits);
    }

    /// Says which adapters the applications with an exception use from now on. New flows follow
    /// at once; one that left by an adapter that is not ready any more ends.
    pub fn set_app_paths(&self, paths: AppPaths) {
        let mut preferred: Vec<u32> = paths
            .apps
            .iter()
            .flat_map(|(_, adapters)| adapters)
            .copied()
            .collect();
        preferred.sort_unstable();
        preferred.dedup();
        self.core.platform.prefer_adapters(&preferred);
        self.core.paths.set(&paths);
        self.core.flows.set_ready(paths.ready);
    }

    /// Answers for the peers in `names` from now on, whenever a query reaches the router. A
    /// plan with [`RouterPlan::peer_names`] makes the OS send them here.
    pub fn set_peer_names(&self, names: PeerNames) {
        self.core.set_names(names);
    }

    /// The adapters passed over now, each for one application.
    pub fn app_failures(&self) -> Vec<AppFailure> {
        self.core.paths.failures()
    }

    /// Resolves a name on the physical network, past the router and the exit.
    ///
    /// # Errors
    /// Returns why no resolver gave an address.
    pub async fn resolve(&self, name: &str) -> io::Result<Ipv4Addr> {
        direct::resolve(&self.core.platform, None, name).await
    }

    /// The physical path as the platform last read it.
    pub fn physical(&self) -> PhysicalPath {
        self.core.platform.physical().borrow().clone()
    }

    /// Changes of the physical path, as the platform sees them.
    pub fn physical_changes(&self) -> watch::Receiver<PhysicalPath> {
        self.core.platform.physical()
    }

    #[cfg(test)]
    pub fn core(&self) -> &Core<P, E> {
        &self.core
    }

    fn start(&self, mut device: P::Device) -> io::Result<Running> {
        let (packets, injected) = mpsc::channel(PACKET_QUEUE);
        let waker = device.waker();
        let link = Link {
            packets,
            waker: Arc::clone(&waker),
            mtu: usize::from(TUN.mtu),
            resolver: TUN.resolver,
            prefix_len: TUN.prefix_len,
            limits: self.limits,
        };
        let dispatcher = Dispatcher {
            core: Arc::clone(&self.core),
            link: Arc::new(link),
            runtime: Handle::current(),
        };
        let config = stack::Config {
            mtu: usize::from(TUN.mtu),
            address: TUN.resolver,
            prefix_len: TUN.prefix_len,
            limits: self.limits,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let guard = EndGuard {
            stop: Arc::clone(&stop),
            alive: Arc::clone(&self.alive),
            events: self.events.clone(),
        };
        let mut running = Running {
            stop: Arc::clone(&stop),
            waker: Arc::clone(&waker),
            thread: None,
        };
        self.alive.store(true, Ordering::Release);
        self.core.flows.open();
        let thread = std::thread::Builder::new()
            .name("router-stack".to_owned())
            .spawn(move || {
                let _guard = guard;
                match stack::run(&mut device, waker, &config, &dispatcher, injected, &stop) {
                    Ok(stats) => debug!(?stats, "the stack stopped"),
                    Err(error) => warn!(%error, "the TUN failed"),
                }
            })?;
        running.thread = Some(thread);
        Ok(running)
    }

    /// Ends the flows and the stack for a restart of the agent. The TUN's routes and DNS stay for
    /// the next run where the platform keeps the TUN across it, and go elsewhere.
    ///
    /// # Errors
    /// Returns what the platform could not keep or remove.
    pub async fn hand_over(&self) -> io::Result<()> {
        let mut life = self.life.lock().await;
        self.wanted.store(false, Ordering::Release);
        let Some(running) = life.running.take() else {
            return Ok(());
        };
        life.network = None;
        let left = self.core.platform.hand_over().await;
        self.end(running).await;
        left
    }

    /// Takes the routes and DNS back, then ends the flows and closes the TUN. A TUN kept from an
    /// earlier run but never opened by this one has its routes and DNS taken back too.
    async fn close(&self, life: &mut Life, teardown: Teardown) -> io::Result<()> {
        let Some(running) = life.running.take() else {
            if std::mem::take(&mut life.kept) {
                return self.take_back(teardown).await;
            }
            return Ok(());
        };
        life.network = None;
        let cleared = self.take_back(teardown).await;
        self.end(running).await;
        cleared
    }

    async fn take_back(&self, teardown: Teardown) -> io::Result<()> {
        match teardown {
            Teardown::Full => self.core.platform.clear().await,
            Teardown::Reset => self.core.platform.reset().await,
        }
    }

    /// Ends the flows, then stops the stack's thread, which closes the TUN.
    async fn end(&self, mut running: Running) {
        self.core.close();
        self.core.exits.forget();
        running.stop();
        if let Some(thread) = running.thread.take() {
            // A panic in the stack has been reported by its guard.
            let _ = spawn_blocking(move || thread.join()).await;
        }
    }

    /// Closes a TUN that the router opens again: the platform keeps what must hold meanwhile.
    async fn reset_logged(&self, life: &mut Life) {
        if let Err(error) = self.close(life, Teardown::Reset).await {
            warn!(%error, "removing the TUN's routes and DNS failed");
        }
    }
}

/// The groups of applications a marking platform must mark for `plan`, each with the first
/// application rule of the plan that decides for that group. A group with none is not marked,
/// which is also how a rule's removal frees the applications already in it. An application with an
/// adapter exception has a group of its own, and stands for its list's group only when that has no
/// other rule: the exception would else hold for the whole group.
fn app_marks(plan: &RouterPlan) -> AppMarks {
    let matcher = plan.app_matcher(AppPlatform::Linux);
    let mut marks = AppMarks::default();
    let rules = || {
        plan.entries
            .iter()
            .filter_map(PlanEntry::list_entry)
            .filter_map(|entry| match entry.rule {
                RoutingRule::App(app) => Some((app.id(), Verdict::from(entry))),
                _ => None,
            })
            .filter(|(app, verdict)| matcher.verdict(app) == Some(*verdict))
    };
    let (excepted, plain): (Vec<_>, Vec<_>) =
        rules().partition(|(app, _)| plan.excepted.contains(app));
    for (app, verdict) in plain.into_iter().chain(excepted) {
        marks.add(verdict.into(), app);
    }
    for app in &plan.excepted {
        let always = matcher.list(app) == Some(RuleListKind::Always);
        marks.add(AppGroup::own(app, always), app);
    }
    marks
}

/// What `plan` needs the platform to set; each pinned address also needs its overlay route. Only
/// a platform that `marks_apps` is given the application marks, and only one whose `naming` goes
/// through the router the peers' names.
fn network(
    plan: &RouterPlan,
    marks_apps: bool,
    naming: PeerNaming,
) -> Result<NetworkConfig, Error> {
    let networks = |texts: &[String]| -> Result<Vec<Network>, Error> {
        texts.iter().map(|text| text.parse()).collect()
    };
    let peer_names = plan.peer_names && naming.needs_router();
    let mut names = plan.fake_ip_domains.clone();
    if peer_names {
        names.push(PEER_ZONE.to_owned());
    }
    names.sort();
    names.dedup();
    let dns = if plan.captures_all() {
        DnsCapture::All
    } else if names.is_empty() {
        DnsCapture::None
    } else {
        DnsCapture::Names(names)
    };
    let mut pinned: Vec<Ipv4Addr> = plan.pins.iter().map(|pin| pin.address).collect();
    pinned.sort();
    pinned.dedup();
    Ok(NetworkConfig {
        tun_routes: networks(&plan.tun_routes)?,
        excluded_routes: networks(&plan.excluded_routes)?,
        dns,
        peer_names,
        overlay_routes: pinned
            .into_iter()
            .map(|address| Network {
                address: address.into(),
                prefix_len: 32,
            })
            .collect(),
        app_marks: if marks_apps {
            app_marks(plan)
        } else {
            AppMarks::default()
        },
    })
}

fn fake_range() -> Option<(Ipv4Addr, u8)> {
    let (address, prefix_len) = ROUTER_FAKE_IP_RANGE.split_once('/')?;
    Some((address.parse().ok()?, prefix_len.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fake_range_is_the_plans() {
        assert_eq!(fake_range(), Some((Ipv4Addr::new(198, 18, 0, 0), 16)));
    }
}
