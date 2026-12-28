//! The connection state machine: it brings the exit, wgframe, WireGuard and the router up and
//! down, reacts to what they report, runs the health checks, and publishes the status stream.
//!
//! It drives the selected profile as it always has; the other connected profiles (v0.3 M2.1),
//! each on a link slot of its own, follow in [`others`].

mod names;
mod others;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use contract::PlaceRefusal;
use overlay_core::{
    Mode, RouterInput, RouterPlan, ServicePin, TransportConfig, TunnelState, Verdict, WhenDown,
    active_app_rules,
};
use router::{AppGroup, AppPaths, PeerNaming, PhysicalPath, Steps};
use shared::{
    AdapterEnforcement, AdapterExceptions, AdapterId, AdapterRules, AgentStatus, AppId,
    AppRuleStatus, CdnEndpoint, ClientProfile, ConnectionState, DomainName, Exit, ExitFailure,
    ExitHealth, HealthCheck, Host, HubProfile, PortHealth, ProcessEntry, ProcessHealth, Profile,
    ProfileId, ProfileName, ReconnectCause as Cause, RoutingRule, RuleEntry, RuleListKind,
    RuleLists, Selection, StreamHealth, Timestamp, TunnelHealth,
    device_list::ProvenPeer,
    direct::LanAddress,
    method::LOCAL_FRAME_UDP_PORT,
    peer_names::PeerNames,
    tunnel::{LinkSpec, Slot},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, MissedTickBehavior, interval, sleep, sleep_until},
};
use tracing::{debug, info, warn};
use wgframe::{Client, ClientConfig, StreamStatus, Upstream};

use crate::{
    adapters::{
        AdapterSource, Adapters, Decision, EXIT_PROBE_TIMEOUT, MoveReason, current_enforcement,
        system_source,
    },
    apps::AppRuleSupport,
    diagnostics::EventLog,
    direct::{Board, Standing},
    error::Error,
    parts::{
        BackendError, Clock, RoutePolicy, Router, Signal, SystemProbe, Transport, TunnelBackend,
        WireGuardStats,
    },
    pins::{self, Known},
    restart::{Scoped, supervise},
    resume::Left,
    routes::routes,
};

/// How often the health checks run.
pub const HEALTH_EVERY: Duration = Duration::from_secs(5);
/// How often a down exit is tried again (M0.7).
pub const PROBE_EVERY: Duration = Duration::from_secs(2);
/// Once the exit has been down this long, it is tried every [`PROBE_SLOW_EVERY`] instead, until a
/// network change or a wake (M6.1).
pub const PROBE_SLOW_AFTER: Duration = Duration::from_secs(60);
pub const PROBE_SLOW_EVERY: Duration = Duration::from_secs(10);
/// A router plan the platform refused is tried again after this, doubling up to
/// [`REPAIR_MAX`], while the agent is connected.
pub const REPAIR_FIRST: Duration = Duration::from_secs(3);
pub const REPAIR_MAX: Duration = Duration::from_secs(30);
/// A burst of network notices is read once, this long after the first.
pub const NETWORK_SETTLE: Duration = Duration::from_secs(2);
/// A health tick whose wall-clock gap passes its monotonic gap by more than this many seconds
/// follows a sleep: the monotonic clock stops while the device sleeps.
pub const SLEEP_GAP_SECS: i64 = 20;
/// WireGuard re-handshakes every 2 minutes under traffic; a handshake older than this while
/// sending marks the stream as one-way.
pub const HANDSHAKE_STALE_SECS: i64 = 180;
/// Internet traffic waits while REALITY is down (Locked Decisions, 2026-12-02).
pub const WHEN_DOWN: WhenDown = WhenDown::Wait;
const WGFRAME: &str = "wgframe";
/// How long a new wgframe waits for the one it replaces to let go of the port: dropping the old
/// one aborts its tasks, and an abort takes effect on the task's next poll, not at once.
const FRAME_BIND_GRACE: Duration = Duration::from_secs(1);
const FRAME_BIND_RETRY: Duration = Duration::from_millis(20);
const COMMAND_QUEUE: usize = 16;
const SIGNAL_QUEUE: usize = 64;
const PROBE_REPORT_QUEUE: usize = 4;
/// The least time between two ticks of the adapter failover, so a wake that no tick can answer
/// does not spin.
const ADAPTER_TICK_FLOOR: Duration = Duration::from_millis(100);
/// How many probes one decision may skip for want of an exit before the agent stops asking.
const SKIPPED_PROBES: usize = 4;

/// Where the agent's own pieces listen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The first link slot's wgframe UDP endpoint, its WireGuard's peer: 127.0.0.1:51821 on a
    /// node. Slot n listens n ports above it; port 0 gives every slot a port of the OS's choice.
    pub frame_listen: SocketAddr,
    /// How many profiles may be connected at once: every link slot, or one where the platform
    /// holds a single hub (Android until v0.3 M2.4).
    pub max_profiles: u8,
    /// How long wgframe lets a handshake go unanswered before it replaces its stream.
    pub frame_stall_timeout: Duration,
    /// What this OS does with application rules; a test sets what it needs.
    pub apps: AppRuleSupport,
    /// How far this agent enforces adapter rules, which the status reports; the OS's constant
    /// unless its adapters could not be read.
    pub adapter_enforcement: AdapterEnforcement,
    /// Whether the agent takes every change and connects nothing, not even for *always* rules or
    /// kept services: an iPhone changes its state while its VPN is off (v0.3 M7.3).
    pub resting: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, LOCAL_FRAME_UDP_PORT)),
            max_profiles: Slot::COUNT,
            frame_stall_timeout: Duration::from_secs(15),
            apps: AppRuleSupport::current(),
            adapter_enforcement: current_enforcement(),
            resting: false,
        }
    }
}

/// The parts the agent drives.
#[derive(Debug)]
pub struct Parts<T, R, W, S, C> {
    pub transport: T,
    pub router: R,
    pub tunnel: W,
    pub probe: S,
    pub clock: C,
}

type Reply = oneshot::Sender<Result<(), Error>>;

/// The selected profile's name and link slot (v0.3 M2.1).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SelectedHub {
    pub name: ProfileName,
    pub slot: Slot,
}

impl SelectedHub {
    /// What a profile saved by 0.2.x is: its default name, on the first slot, which its link
    /// has always had.
    pub fn default_for(profile: &ClientProfile) -> Self {
        Self {
            name: ProfileName::default_for(profile),
            slot: Slot::FIRST,
        }
    }
}

/// What the agent starts from: the saved state, and what the run before handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resumed {
    pub profile: Option<ClientProfile>,
    /// The selected profile's name and slot; `None` means [`SelectedHub::default_for`].
    pub hub: Option<SelectedHub>,
    /// The other hub profiles, connected or not; the agent connects them once asked by
    /// [`AgentHandle::set_profiles`].
    pub others: Vec<HubProfile>,
    pub selection: Selection,
    pub rules: RuleLists,
    pub adapter_rules: AdapterRules,
    pub adapter_exceptions: AdapterExceptions,
    /// Whether the user left it connected: a connect follows at once, so the rules wait for it
    /// instead of taking a router pass of their own.
    pub connect: bool,
    pub left: Left,
    /// The peers and services the server last listed, with this device's levels, so services
    /// kept while off are kept from the start.
    pub known: Known,
    /// The peers each hub last listed, so their names answer before the hubs do.
    pub peers: BTreeMap<ProfileId, Vec<ProvenPeer>>,
}

#[derive(Debug)]
enum Command {
    Resume {
        saved: Box<Resumed>,
        reply: Reply,
    },
    HandOver {
        reply: oneshot::Sender<Left>,
    },
    Import {
        profile: Box<ClientProfile>,
        selection: Selection,
        reply: Reply,
    },
    SetRules {
        lists: RuleLists,
        reply: Reply,
    },
    SetAdapterRules {
        rules: AdapterRules,
        reply: Reply,
    },
    SetAdapterExceptions {
        exceptions: AdapterExceptions,
        reply: Reply,
    },
    Connect {
        selection: Option<Selection>,
        reply: Reply,
    },
    Disconnect {
        reply: Reply,
    },
    Select {
        selection: Selection,
        reply: Reply,
    },
    Update {
        profile: Box<ClientProfile>,
        reply: Reply,
    },
    SetServices {
        known: Box<Known>,
        reply: Reply,
    },
    SetPeers {
        listed: BTreeMap<ProfileId, Vec<ProvenPeer>>,
        reply: Reply,
    },
    Place {
        caller: Option<Caller>,
        place: Place,
        reply: Reply,
    },
    SetProfiles {
        hub: Option<SelectedHub>,
        others: Vec<HubProfile>,
        reply: Reply,
    },
    Switch {
        to: Box<HubProfile>,
        others: Vec<HubProfile>,
        reply: Reply,
    },
    HoldProfiles {
        held: bool,
        reply: Reply,
    },
}

/// Where a launcher asks for its process to be placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// With the applications of a rule list.
    Group(AppGroup),
    /// On its own, as this application, which has an adapter exception.
    App(AppId),
}

/// The process on the other end of a local connection, as the transport read it from the
/// connection's credentials at accept time: the pid and the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller {
    pub pid: u32,
    pub uid: u32,
}

/// Talks to a running [`Agent`]: requests, the status stream, and the signal channel the
/// transport and the router report through.
#[derive(Debug, Clone)]
pub struct AgentHandle {
    commands: mpsc::Sender<Command>,
    signals: mpsc::Sender<Signal>,
    status: watch::Receiver<AgentStatus>,
    events: EventLog,
    physical: watch::Receiver<PhysicalPath>,
    lans: watch::Receiver<Vec<LanAddress>>,
    lan_direct: Board,
    names: watch::Receiver<PeerNames>,
    naming: PeerNaming,
}

impl AgentHandle {
    /// Takes the saved state: the profile and the rules, and what the run before handed over,
    /// which the next connect takes over. Left connected, the rules wait for that connect, so the
    /// router is set once; otherwise they apply now. A saved profile the agent refuses is
    /// skipped with a warning, as a damaged file is.
    ///
    /// # Errors
    /// [`Error::Backend`] when the router refuses the off plan.
    pub async fn resume(&self, saved: Resumed) -> Result<(), Error> {
        self.call(|reply| Command::Resume {
            saved: Box::new(saved),
            reply,
        })
        .await
    }

    /// Ends the flows and the connection for a restart of the agent, leaving WireGuard and the
    /// router's TUN up where the OS keeps them, and returns what was left for the next run.
    ///
    /// # Errors
    /// [`Error::Stopped`] when the agent no longer runs.
    pub async fn hand_over(&self) -> Result<Left, Error> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(Command::HandOver { reply })
            .await
            .map_err(|_| Error::Stopped)?;
        answer.await.map_err(|_| Error::Stopped)
    }

    /// Takes a device profile and the selection the next connect uses, dropping any tunnel up
    /// for the previous one.
    ///
    /// # Errors
    /// [`Error::ExitUnavailable`] when the profile has no such exit.
    pub async fn import(&self, profile: ClientProfile, selection: Selection) -> Result<(), Error> {
        self.call(|reply| Command::Import {
            profile: Box::new(profile),
            selection,
            reply,
        })
        .await
    }

    /// Replaces the routing rules; the router follows at once, connected or off.
    ///
    /// # Errors
    /// [`Error::Backend`] when the router refuses the new plan.
    pub async fn set_rules(&self, lists: RuleLists) -> Result<(), Error> {
        self.call(|reply| Command::SetRules { lists, reply }).await
    }

    /// Replaces the adapter rules; they apply to the adapters at once, connected or off.
    ///
    /// # Errors
    /// [`Error::Stopped`] when the agent no longer runs.
    pub async fn set_adapter_rules(&self, rules: AdapterRules) -> Result<(), Error> {
        self.call(|reply| Command::SetAdapterRules { rules, reply })
            .await
    }

    /// Replaces the adapters that applications prefer. New connections follow at once, connected
    /// or off; the previous exceptions come back when the router refuses the plan the new ones
    /// need.
    ///
    /// # Errors
    /// As [`set_rules`](Self::set_rules).
    pub async fn set_adapter_exceptions(&self, exceptions: AdapterExceptions) -> Result<(), Error> {
        self.call(|reply| Command::SetAdapterExceptions { exceptions, reply })
            .await
    }

    /// Connects with `selection`, or with the stored one. An exit that does not answer leaves
    /// the agent down and probing, which is not an error.
    ///
    /// # Errors
    /// [`Error::NoProfile`], [`Error::ExitUnavailable`], [`Error::PortInUse`] when another
    /// program holds wgframe's port, or [`Error::Backend`].
    pub async fn connect(&self, selection: Option<Selection>) -> Result<(), Error> {
        self.call(|reply| Command::Connect { selection, reply })
            .await
    }

    /// Disconnects; the exit stays up while *always* rules need it, and with it WireGuard while
    /// services are kept while off.
    ///
    /// # Errors
    /// [`Error::Backend`] when the router refuses the off plan.
    pub async fn disconnect(&self) -> Result<(), Error> {
        self.call(|reply| Command::Disconnect { reply }).await
    }

    /// Changes the profile or the exit. While connected, a profile change reconfigures
    /// WireGuard and the router in place, and an exit change reconnects the transport.
    ///
    /// # Errors
    /// As [`connect`](Self::connect).
    pub async fn select(&self, selection: Selection) -> Result<(), Error> {
        self.call(|reply| Command::Select { selection, reply })
            .await
    }

    /// Replaces the profile with a newer one of the same device, keeping the tunnel up: the
    /// transport reconnects only when the exit in use changed, and WireGuard goes down and up
    /// only when its own settings did (routes, phones, address). A selected exit the profile no
    /// longer has falls back to REALITY.
    ///
    /// # Errors
    /// [`Error::NoProfile`] before an import, or [`Error::Backend`].
    pub async fn update(&self, profile: ClientProfile) -> Result<(), Error> {
        self.call(|reply| Command::Update {
            profile: Box::new(profile),
            reply,
        })
        .await
    }

    /// Replaces what the agent knows of the peers and their services, with this device's levels
    /// applied. The services pinned in the current mode follow at once, the tunnel brought up
    /// or down as they need; nothing is touched when the pins are the same.
    ///
    /// # Errors
    /// [`Error::Backend`] when the router refuses the new plan.
    pub async fn set_services(&self, known: Known) -> Result<(), Error> {
        self.call(|reply| Command::SetServices {
            known: Box::new(known),
            reply,
        })
        .await
    }

    /// Takes the peers each hub in `listed` lists now, with the devices their proofs hold for,
    /// which the names they are reached by follow. A hub that is not in it keeps its last list.
    ///
    /// # Errors
    /// [`Error::Stopped`] when the agent has stopped.
    pub async fn set_peers(
        &self,
        listed: BTreeMap<ProfileId, Vec<ProvenPeer>>,
    ) -> Result<(), Error> {
        self.call(|reply| Command::SetPeers { listed, reply }).await
    }

    /// The names the peers are reached by, as they answer now.
    pub fn peer_names(&self) -> watch::Receiver<PeerNames> {
        self.names.clone()
    }

    /// How this device's OS gets the peers' names answered.
    pub fn peer_naming(&self) -> PeerNaming {
        self.naming
    }

    /// Places the calling process where `place` says: its traffic, and its children's, follows the
    /// application rules of that group, or the rule and the exception of that application, for as
    /// long as it lives. A launcher asks for itself before it starts an application, and `caller`
    /// is what the connection says it is, `None` when the transport could not tell.
    ///
    /// # Errors
    /// [`Error::Placement`] when this agent places no processes, no application rule that acts is
    /// in the group, the application has no exception that acts, or `caller` is unknown or gone;
    /// [`Error::NoProfile`] before an import, since the rules act only with a profile;
    /// [`Error::Backend`] when the OS refused.
    pub async fn place(&self, caller: Option<Caller>, place: Place) -> Result<(), Error> {
        self.call(|reply| Command::Place {
            caller,
            place,
            reply,
        })
        .await
    }

    /// Takes the selected profile's name and slot (when given) and the other hub profiles as
    /// they are now (v0.3 M2.1): those marked connected are brought up, each through its own hub,
    /// and the rest taken down. One whose overlay overlaps a connected profile's stays off, and
    /// the status says why.
    ///
    /// # Errors
    /// [`Error::Stopped`] when the agent has stopped.
    pub async fn set_profiles(
        &self,
        hub: Option<SelectedHub>,
        others: Vec<HubProfile>,
    ) -> Result<(), Error> {
        self.call(|reply| Command::SetProfiles { hub, others, reply })
            .await
    }

    /// Makes `to` the selected profile and `others` the rest (v0.3 M2.1). The links of the
    /// profiles connected on both sides of the switch stay up; `to` connects or stays off as
    /// its `connected` says.
    ///
    /// # Errors
    /// As [`connect`](Self::connect) for `to`.
    pub async fn switch(&self, to: HubProfile, others: Vec<HubProfile>) -> Result<(), Error> {
        self.call(|reply| Command::Switch {
            to: Box::new(to),
            others,
            reply,
        })
        .await
    }

    /// Keeps the other profiles off, whatever [`set_profiles`](Self::set_profiles) says of them,
    /// until called with `false`, which brings back those marked connected. A switch while held
    /// leaves the new selected profile off too. For a device whose VPN is not always there: an
    /// Android phone before its VpnService runs (v0.3 M2.4). The exits that rules name are kept.
    ///
    /// # Errors
    /// [`Error::Stopped`] when the agent has stopped.
    pub async fn hold_profiles(&self, held: bool) -> Result<(), Error> {
        self.call(|reply| Command::HoldProfiles { held, reply })
            .await
    }

    /// Returns the status stream.
    pub fn status(&self) -> watch::Receiver<AgentStatus> {
        self.status.clone()
    }

    /// Returns the channel the transport and the router report through.
    pub fn signals(&self) -> mpsc::Sender<Signal> {
        self.signals.clone()
    }

    /// Returns what the agent saw happen, for diagnostics.
    pub fn events(&self) -> &EventLog {
        &self.events
    }

    /// Returns the physical path the agent last saw.
    pub fn physical(&self) -> PhysicalPath {
        self.physical.borrow().clone()
    }

    /// Returns the physical path as it changes. A wake from sleep sends it again as it is.
    pub fn paths(&self) -> watch::Receiver<PhysicalPath> {
        self.physical.clone()
    }

    /// Returns this device's addresses on its LANs, as its adapters have them. None where no
    /// adapter is read, as on Android.
    pub fn lans(&self) -> watch::Receiver<Vec<LanAddress>> {
        self.lans.clone()
    }

    /// Where LAN direct is switched and says how it stands; the status shows it.
    pub(crate) fn lan_direct(&self) -> &Board {
        &self.lan_direct
    }

    async fn call(&self, command: impl FnOnce(Reply) -> Command) -> Result<(), Error> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(command(reply))
            .await
            .map_err(|_| Error::Stopped)?;
        answer.await.map_err(|_| Error::Stopped)?
    }
}

/// What the transport holds and how its exit has done.
#[derive(Debug, Clone, Copy, Default)]
struct ExitTrack {
    /// The exit the transport is connected or connecting to; `None` while it holds none.
    target: Option<Exit>,
    up: bool,
    last_success: Option<Timestamp>,
    failures: u32,
    last_failure: Option<ExitFailure>,
    /// When the failures in a row began, for slowing the probes.
    down_since: Option<Instant>,
}

impl ExitTrack {
    /// Whether the exit answers; `None` while none is held or it was not tried yet.
    fn answers(&self) -> Option<bool> {
        (self.target.is_some() && (self.up || self.last_failure.is_some())).then_some(self.up)
    }
}

#[derive(Debug)]
struct Frame {
    _task: Scoped,
    status: watch::Receiver<StreamStatus>,
    health: watch::Receiver<ProcessHealth>,
}

impl Frame {
    /// Supervises wgframe on `listen`, its stream opened through `upstream`.
    fn start<U: Upstream + Clone>(listen: SocketAddr, stall: Duration, upstream: U) -> Self {
        let (stream_tx, status) = watch::channel(StreamStatus::default());
        let (health_tx, health) = watch::channel(ProcessHealth::Stopped);
        let task = supervise(
            WGFRAME,
            move || run_frame(listen, stall, upstream.clone(), stream_tx.clone()),
            health_tx,
        );
        Self {
            _task: task,
            status,
            health,
        }
    }
}

#[derive(Debug)]
struct State {
    profile: Option<ClientProfile>,
    /// The selected profile's name and link slot; `None` is [`SelectedHub::default_for`].
    hub: Option<SelectedHub>,
    /// The other hub profiles as last given, connected or not.
    others: Vec<HubProfile>,
    /// Whether the other profiles are kept off for now, those marked connected included.
    others_held: bool,
    /// The mode the router keeps while the selected profile is switched, when internet traffic
    /// was captured before and will be after: it waits for the new exit, as in a reconnect.
    switching: Option<Mode>,
    /// The profiles the user asked to connect that were refused, and why.
    refused: Vec<(ProfileId, String)>,
    /// The other slots whose links the run before handed over, until a profile takes each over.
    adopt_slots: Vec<Slot>,
    /// Whether the router has an exit per profile, which it has while other profiles are
    /// connected.
    exits_published: bool,
    transport_config: Option<TransportConfig>,
    rules: RuleLists,
    /// The peers and services the pins are chosen from.
    known: Known,
    /// What each hub last listed, for the peers' names.
    listed: BTreeMap<ProfileId, names::Listed>,
    /// Whether the last plan has the peers' names answered.
    names_planned: bool,
    /// Whether the router refused to answer them where they alone needed its TUN.
    names_refused: bool,
    selection: Option<Selection>,
    connection: ConnectionState,
    reconnect: Option<Cause>,
    exit: ExitTrack,
    /// What a CDN edge given as a name resolved to.
    edge: Option<Ipv4Addr>,
    /// The mode and hub addresses of the plan whose TUN is up.
    captured: Option<(Mode, Vec<Ipv4Addr>)>,
    wireguard_up: bool,
    /// What the WireGuard that is up routes; meaningless while it is down.
    wireguard_routes: RoutePolicy,
    /// Whether the next bring-up first tries the wg0 the run before handed over.
    adopt_tunnel: bool,
    overlay_since: Option<Timestamp>,
    last_stream: StreamStatus,
    last_stats: Option<WireGuardStats>,
    send_only_since: Option<Timestamp>,
    health: Option<HealthCheck>,
    /// The physical path last seen.
    path: PhysicalPath,
    /// When the path is read again after a network notice.
    network_due: Option<Instant>,
    /// The wall and monotonic clocks at the last health tick, to notice a sleep.
    last_tick: Option<(Timestamp, Instant)>,
    last_probe: Option<Instant>,
    /// Why the router's plan is not applied, while it is not, and when to try again.
    router_fault: Option<RouterFault>,
    /// Whether the apply in progress is a retry.
    repairing: bool,
    /// The adapter the agent's own sockets are kept on, by interface index; `None` leaves them to
    /// the OS's routing.
    bound_adapter: Option<u32>,
    /// The adapter, by interface index, that the last adapter move opened the exit's stream on;
    /// `None` once a network change has redialled it since.
    stream_adapter: Option<u32>,
    /// A probe of the exit through an adapter, a task of its own that ends with a report.
    adapter_probe: Option<Scoped>,
    /// A check of the exit after a dial through it failed, a task of its own that ends with a
    /// report. The dials that fail while it runs share it.
    exit_check: Option<Scoped>,
    /// The earliest the adapter failover is ticked again.
    adapter_floor: Option<Instant>,
    /// The adapters that applications prefer over the device-wide order.
    exceptions: AdapterExceptions,
    /// What the router was last told of them.
    app_paths: AppPaths,
    /// Whether the hub is owed a datagram through WireGuard once wgframe's replaced stream is open.
    nudge_owed: bool,
}

/// A probe of the exit through one adapter, as its task reports it.
#[derive(Debug)]
struct ProbeReport {
    adapter: AdapterId,
    answered: bool,
}

/// A check of the exit, as its task reports it.
#[derive(Debug)]
struct CheckReport {
    exit: Exit,
    outcome: Result<(), ExitFailure>,
    elapsed: Duration,
}

/// A router plan the platform refused.
#[derive(Debug)]
struct RouterFault {
    /// The platform's words.
    problem: String,
    /// How many retries have failed since the last change or success.
    tries: u32,
    due: Instant,
}

fn log_adapter_decision(decision: &Decision) {
    match decision {
        Decision::Move { from, to, why } => info!(
            from = from.as_ref().map(ToString::to_string),
            %to,
            ?why,
            "the adapter in use changed"
        ),
        Decision::NoAdapter => debug!("no adapter can carry the tunnel"),
        Decision::Stay | Decision::Probe { .. } | Decision::Pending { .. } => {}
    }
}

/// How long to wait before the retry after `tries` failed ones: 3 s, doubling to 30 s.
fn repair_delay(tries: u32) -> Duration {
    REPAIR_FIRST
        .saturating_mul(2u32.saturating_pow(tries.min(8)))
        .min(REPAIR_MAX)
}

impl Default for State {
    fn default() -> Self {
        Self {
            profile: None,
            hub: None,
            others: Vec::new(),
            others_held: false,
            switching: None,
            refused: Vec::new(),
            adopt_slots: Vec::new(),
            exits_published: false,
            transport_config: None,
            rules: RuleLists::new(),
            known: Known::default(),
            listed: BTreeMap::new(),
            names_planned: false,
            names_refused: false,
            selection: None,
            connection: ConnectionState::Off,
            reconnect: None,
            exit: ExitTrack::default(),
            edge: None,
            captured: None,
            wireguard_up: false,
            wireguard_routes: RoutePolicy::Full,
            adopt_tunnel: false,
            overlay_since: None,
            last_stream: StreamStatus::default(),
            last_stats: None,
            send_only_since: None,
            health: None,
            path: PhysicalPath::default(),
            network_due: None,
            last_tick: None,
            last_probe: None,
            router_fault: None,
            repairing: false,
            bound_adapter: None,
            stream_adapter: None,
            adapter_probe: None,
            exit_check: None,
            adapter_floor: None,
            exceptions: AdapterExceptions::new(),
            app_paths: AppPaths::default(),
            nudge_owed: false,
        }
    }
}

/// The agent's connection state machine. Run it with [`run`](Self::run); talk to it through
/// its [`AgentHandle`].
#[derive(Debug)]
pub struct Agent<T, R, W, S, C> {
    parts: Parts<T, R, W, S, C>,
    settings: Settings,
    commands: mpsc::Receiver<Command>,
    signals: mpsc::Receiver<Signal>,
    status: watch::Sender<AgentStatus>,
    state: State,
    frame: Option<Frame>,
    /// The link of each slot in use, made from `parts.tunnel` on first use.
    tunnels: BTreeMap<Slot, W>,
    /// The other connected profiles (v0.3 M2.1).
    others: BTreeMap<ProfileId, others::Other<T>>,
    events: EventLog,
    physical: watch::Sender<PhysicalPath>,
    lans: watch::Sender<Vec<LanAddress>>,
    names: watch::Sender<PeerNames>,
    lan_direct: watch::Receiver<Standing>,
    adapters: Adapters,
    probe_reports: mpsc::Receiver<ProbeReport>,
    probe_sender: mpsc::Sender<ProbeReport>,
    check_reports: mpsc::Receiver<CheckReport>,
    check_sender: mpsc::Sender<CheckReport>,
    /// Where a start's steps are reported.
    steps: Steps,
}

enum Event {
    Command(Command),
    Signal(Signal),
    Health,
    Probe,
    Frame,
    NetworkSettled,
    /// The router's plan is tried again.
    Repair,
    /// The adapter failover is due: a probe of the carrier, or a better adapter ready.
    AdapterWake,
    /// A probe of the exit through an adapter ended.
    AdapterProbed(ProbeReport),
    /// A check of the exit after a failed dial ended.
    ExitChecked(CheckReport),
    /// LAN direct was switched, or a hub or a peer changed its part.
    LanDirect,
    Closed,
}

impl<T, R, W, S, C> Agent<T, R, W, S, C>
where
    T: Transport,
    R: Router<Exit = T::RouterExit>,
    W: TunnelBackend,
    S: SystemProbe,
    C: Clock,
{
    /// Creates an agent that is off, with no profile, and its handle.
    pub fn new(parts: Parts<T, R, W, S, C>, settings: Settings) -> (Self, AgentHandle) {
        let (command_tx, commands) = mpsc::channel(COMMAND_QUEUE);
        let (signal_tx, signals) = mpsc::channel(SIGNAL_QUEUE);
        let (probe_sender, probe_reports) = mpsc::channel(PROBE_REPORT_QUEUE);
        let (check_sender, check_reports) = mpsc::channel(PROBE_REPORT_QUEUE);
        let state = State {
            path: parts.router.physical(),
            ..State::default()
        };
        let events = EventLog::default();
        let (physical, physical_rx) = watch::channel(state.path.clone());
        let (lans, lans_rx) = watch::channel(Vec::new());
        let (names, names_rx) = watch::channel(PeerNames::default());
        let naming = parts.router.peer_naming();
        let lan_direct = Board::default();
        let (status, status_rx) = watch::channel(AgentStatus {
            connection: ConnectionState::Off,
            selection: None,
            exits: Vec::new(),
            routes: shared::Routes::default(),
            rules: state.rules.counts(),
            services_kept: 0,
            app_rules: AppRuleStatus {
                enforcement: settings.apps.enforcement,
                ..AppRuleStatus::default()
            },
            adapters: Vec::new(),
            adapter_enforcement: settings.adapter_enforcement,
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: u32::from(settings.max_profiles),
            lan_direct: Some(lan_direct.is_enabled()),
        });
        let agent = Self {
            parts,
            settings,
            commands,
            signals,
            status,
            state,
            frame: None,
            tunnels: BTreeMap::new(),
            others: BTreeMap::new(),
            events: events.clone(),
            physical,
            lans,
            names,
            lan_direct: lan_direct.subscribe(),
            adapters: Adapters::new(system_source()),
            probe_reports,
            probe_sender,
            check_reports,
            check_sender,
            steps: Steps::default(),
        };
        let handle = AgentHandle {
            commands: command_tx,
            signals: signal_tx,
            status: status_rx,
            events,
            physical: physical_rx,
            lans: lans_rx,
            lan_direct,
            names: names_rx,
            naming,
        };
        (agent, handle)
    }

    /// The WireGuard the LAN direct links are opened with: another handle to this OS's, which
    /// holds no hub's link.
    pub(crate) fn direct_tunnel(&self) -> W {
        self.parts.tunnel.at(Slot::FIRST)
    }

    /// Reads the machine's adapters from `source` instead of this OS's.
    #[must_use]
    pub fn with_adapter_source(mut self, source: impl AdapterSource) -> Self {
        self.adapters = Adapters::new(Box::new(source));
        self
    }

    /// Reports each step of the start to `steps`. A dial that failed is not one, so an upgrade
    /// does not wait on a hub that never answers.
    #[must_use]
    pub fn with_steps(mut self, steps: Steps) -> Self {
        self.steps = steps;
        self
    }

    /// Reports `enforcement` as how far this agent enforces adapter rules, where the OS's
    /// constant does not hold: its adapters could not be read.
    #[must_use]
    pub fn with_adapter_enforcement(mut self, enforcement: AdapterEnforcement) -> Self {
        self.settings.adapter_enforcement = enforcement;
        self.status
            .send_modify(|status| status.adapter_enforcement = enforcement);
        self
    }

    /// Runs until every handle is dropped, then takes everything down.
    pub async fn run(mut self) {
        let mut health = ticks(HEALTH_EVERY);
        let mut probe = ticks(PROBE_EVERY);
        loop {
            let probing = self.probing();
            let repair_due = self.repair_due();
            let adapter_due = self.adapter_due();
            let frame_status = self.frame.as_mut().map(|frame| &mut frame.status);
            let frame = async move {
                match frame_status {
                    Some(status) => status.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            };
            let network_due = self.state.network_due;
            let network = async move {
                match network_due {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            let repair = async move {
                match repair_due {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            let adapter_wake = async move {
                match adapter_due {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            let event = tokio::select! {
                command = self.commands.recv() => command.map_or(Event::Closed, Event::Command),
                Some(signal) = self.signals.recv() => Event::Signal(signal),
                _ = health.tick() => Event::Health,
                _ = probe.tick(), if probing => Event::Probe,
                true = frame => Event::Frame,
                () = network => Event::NetworkSettled,
                () = repair => Event::Repair,
                () = adapter_wake => Event::AdapterWake,
                Some(report) = self.probe_reports.recv() => Event::AdapterProbed(report),
                Some(report) = self.check_reports.recv() => Event::ExitChecked(report),
                Ok(()) = self.lan_direct.changed() => Event::LanDirect,
            };
            match event {
                Event::Command(command) => self.handle(command).await,
                Event::Signal(signal) => {
                    self.on_signal(signal).await;
                    self.health_pass().await;
                }
                Event::Health => {
                    if self.woke() {
                        self.recover_path().await;
                    } else {
                        self.check_path().await;
                    }
                    self.health_pass().await;
                }
                Event::Probe => {
                    if self.exit_probing() && self.probe_due() {
                        self.probe().await;
                    }
                    self.others_pass(true).await;
                    self.health_pass().await;
                }
                Event::Frame => {
                    if self.on_frame_status() {
                        self.health_pass().await;
                    }
                    self.nudge_hub().await;
                }
                Event::NetworkSettled => {
                    self.state.network_due = None;
                    self.check_path().await;
                    self.refresh_adapters().await;
                    self.health_pass().await;
                }
                Event::Repair => {
                    self.repair_router().await;
                    self.health_pass().await;
                }
                Event::AdapterWake => {
                    self.adapter_tick().await;
                    self.publish();
                }
                Event::AdapterProbed(report) => {
                    self.adapter_probed(report).await;
                    self.publish();
                }
                Event::ExitChecked(report) => {
                    self.exit_checked(report).await;
                    self.health_pass().await;
                }
                Event::LanDirect => self.publish(),
                Event::Closed => {
                    self.shut_down().await;
                    return;
                }
            }
        }
    }

    async fn handle(&mut self, command: Command) {
        self.take_path_while_idle();
        let (result, reply) = match command {
            Command::Resume { saved, reply } => (self.resume(*saved).await, reply),
            Command::HandOver { reply } => {
                let left = self.hand_over().await;
                let _ = reply.send(left);
                return;
            }
            Command::Import {
                profile,
                selection,
                reply,
            } => (self.import(*profile, selection).await, reply),
            Command::SetRules { lists, reply } => (self.set_rules(lists).await, reply),
            Command::SetAdapterRules { rules, reply } => {
                self.set_adapter_rules(rules).await;
                (Ok(()), reply)
            }
            Command::SetAdapterExceptions { exceptions, reply } => {
                (self.set_adapter_exceptions(exceptions).await, reply)
            }
            Command::Connect { selection, reply } => {
                let connected = self.connect(selection).await;
                self.drop_unadopted().await;
                (connected, reply)
            }
            Command::Disconnect { reply } => (self.disconnect().await, reply),
            Command::Select { selection, reply } => (self.select(selection).await, reply),
            Command::Update { profile, reply } => (self.update(*profile).await, reply),
            Command::SetServices { known, reply } => (self.set_services(*known).await, reply),
            Command::SetPeers { listed, reply } => {
                self.set_peers(listed).await;
                (Ok(()), reply)
            }
            Command::Place {
                caller,
                place,
                reply,
            } => (self.place(caller, place).await, reply),
            Command::SetProfiles { hub, others, reply } => {
                (self.set_profiles(hub, others).await, reply)
            }
            Command::Switch { to, others, reply } => (self.switch(*to, others).await, reply),
            Command::HoldProfiles { held, reply } => {
                self.hold_profiles(held).await;
                (Ok(()), reply)
            }
        };
        self.health_pass().await;
        let _ = reply.send(result);
    }

    /// Applies the adapter rules to the adapters at once: the carrier is chosen again, and the
    /// sockets follow it.
    async fn set_adapter_rules(&mut self, rules: AdapterRules) {
        let decision = self.adapters.set_rules(rules, Instant::now().into_std());
        self.apply_adapter_decision(decision).await;
    }

    /// Replaces the adapter exceptions, and puts the previous ones back when the router refuses
    /// the plan the new ones need.
    async fn set_adapter_exceptions(&mut self, exceptions: AdapterExceptions) -> Result<(), Error> {
        let previous = std::mem::replace(&mut self.state.exceptions, exceptions);
        let Err(cause) = self.apply_exceptions().await else {
            return Ok(());
        };
        warn!(%cause, "the router refused the new exceptions; putting the previous ones back");
        self.state.exceptions = previous;
        let restored = self.apply_exceptions().await;
        if let Err(error) = &restored {
            warn!(%error, "the router refused the previous exceptions too");
        }
        Err(Error::not_applied(&cause, restored))
    }

    /// Hands the exceptions as they are now to the adapters and to the router, whose plan must
    /// let it see the applications they name.
    async fn apply_exceptions(&mut self) -> Result<(), Error> {
        self.adapters.set_exceptions(self.state.exceptions.clone());
        self.sync_app_paths();
        self.apply_router().await
    }

    /// Tells the router which adapters the applications with an exception use now, when that
    /// changed.
    fn sync_app_paths(&mut self) {
        let paths = self
            .adapters
            .app_paths(|app| self.excepts(app), Instant::now().into_std());
        if paths != self.state.app_paths {
            info!(paths = ?paths.apps.iter().map(|(_, adapters)| adapters).collect::<Vec<_>>(),
                "the adapters of applications with an exception changed");
            self.parts.router.set_app_paths(paths.clone());
            self.state.app_paths = paths;
        }
    }

    /// Whether this agent holds `app` to the adapters its exception prefers.
    fn excepts(&self, app: &AppId) -> bool {
        let apps = self.settings.apps;
        apps.enforcement.is_enforced()
            && self.settings.adapter_enforcement.is_enforced()
            && !apps.cannot_enforce(app)
    }

    /// The applications with an exception that acts here.
    fn excepted(&self) -> Vec<AppId> {
        self.state
            .exceptions
            .entries()
            .iter()
            .map(|exception| exception.app())
            .filter(|app| self.excepts(app))
            .cloned()
            .collect()
    }

    /// Reads the adapters again, after a change of the network.
    async fn refresh_adapters(&mut self) {
        let decision = self.adapters.refresh(Instant::now().into_std());
        self.apply_adapter_decision(decision).await;
    }

    /// Whether anything runs through the exit now, which is when the adapter failover has a path
    /// to watch: connected, or off with the exit held for *always* rules or kept services.
    fn adapters_active(&self) -> bool {
        self.state.exit.target.is_some()
    }

    /// When the adapter failover is ticked next, while it is active, or an application's
    /// preferred adapter that came back may be used, whichever is first.
    fn adapter_due(&self) -> Option<Instant> {
        let failover = self
            .adapters_active()
            .then(|| self.adapters.next_wake())
            .flatten()
            .map(|due| {
                let due = Instant::from_std(due);
                self.state.adapter_floor.map_or(due, |floor| due.max(floor))
            });
        let returned = self
            .adapters
            .next_path_wake(Instant::now().into_std())
            .map(Instant::from_std);
        failover.into_iter().chain(returned).min()
    }

    async fn adapter_tick(&mut self) {
        if !self.adapters_active() {
            self.sync_app_paths();
            return;
        }
        let now = Instant::now();
        self.state.adapter_floor = Some(now + ADAPTER_TICK_FLOOR);
        let decision = self.adapters.tick(now.into_std());
        self.apply_adapter_decision(decision).await;
    }

    async fn adapter_probed(&mut self, report: ProbeReport) {
        self.state.adapter_probe = None;
        let ProbeReport { adapter, answered } = report;
        let decision = self
            .adapters
            .probed(adapter, answered, Instant::now().into_std());
        self.apply_adapter_decision(decision).await;
    }

    /// Does what the failover decided, then has the router follow with the applications that
    /// prefer adapters of their own.
    async fn apply_adapter_decision(&mut self, decision: Decision) {
        self.follow_decision(decision).await;
        self.sync_app_paths();
    }

    /// Starts a probe, or follows the carrier with the sockets. A probe that cannot be made (no
    /// exit is held) counts as answered, since the link state is all there is to go by then.
    async fn follow_decision(&mut self, mut decision: Decision) {
        for _ in 0..SKIPPED_PROBES {
            log_adapter_decision(&decision);
            let Decision::Probe { adapter, .. } = decision else {
                let moved = match decision {
                    Decision::Move { why, .. } => Some(why),
                    _ => None,
                };
                self.follow_adapters(moved).await;
                return;
            };
            if self.spawn_adapter_probe(&adapter).await {
                return;
            }
            decision = self
                .adapters
                .probed(adapter, true, Instant::now().into_std());
        }
    }

    /// Asks, on a task of its own, whether the exit answers through `adapter`; `false` when there
    /// is no exit to ask or no way to dial it.
    async fn spawn_adapter_probe(&mut self, adapter: &AdapterId) -> bool {
        let (Some(exit), Some(index)) = (self.state.exit.target, self.adapters.index_of(adapter))
        else {
            return false;
        };
        let Some(config) = self.state.transport_config.clone() else {
            return false;
        };
        let Some(config) = self.with_edge(config, exit).await else {
            return false;
        };
        let transport = self.parts.transport.clone();
        let reports = self.probe_sender.clone();
        let adapter = adapter.clone();
        self.state.adapter_probe = Some(Scoped::spawn(async move {
            let answered = transport
                .probe_adapter(&config, exit, index, EXIT_PROBE_TIMEOUT)
                .await;
            let _ = reports.send(ProbeReport { adapter, answered }).await;
        }));
        true
    }

    /// Keeps the agent's sockets on the adapter the failover now says (or on none, which leaves
    /// them to the OS), and when the carrier moved, replaces what ran through the old one: the
    /// exit's connections, wgframe's stream and the router's plan.
    ///
    /// The first choice of a carrier only does that when it changes how the sockets are bound; a
    /// carrier that is the adapter the OS routes by needs nothing.
    async fn follow_adapters(&mut self, moved: Option<MoveReason>) {
        let wanted = self.adapters.binding();
        let rebound = wanted != self.state.bound_adapter;
        if rebound {
            info!(adapter = ?wanted, "the sockets' adapter changed");
            self.state.bound_adapter = wanted;
            self.parts.transport.bind_adapter(wanted);
            self.others_bind(wanted);
            self.parts.router.set_adapter(wanted).await;
        }
        if moved.is_some() {
            self.stop_adapter_probe();
        }
        let redial = match moved {
            Some(MoveReason::First) => rebound,
            Some(_) => true,
            None => false,
        };
        if redial && self.adapters_active() {
            self.parts.transport.disconnect().await;
            self.recover_path().await;
            self.state.stream_adapter = self.adapters.carrier_index();
        }
    }

    /// Stops the probe in flight and forgets it: its answer is no longer wanted.
    fn stop_adapter_probe(&mut self) {
        if self.state.adapter_probe.take().is_some() {
            self.adapters.cancel_probe();
        }
        while self.probe_reports.try_recv().is_ok() {}
    }

    async fn resume(&mut self, saved: Resumed) -> Result<(), Error> {
        self.state.rules = saved.rules;
        self.state.exceptions = saved.adapter_exceptions;
        self.adapters.set_exceptions(self.state.exceptions.clone());
        self.set_adapter_rules(saved.adapter_rules).await;
        self.refresh_adapters().await;
        self.steps.done("adapters read");
        self.state.known = saved.known;
        self.state.listed = saved
            .peers
            .into_iter()
            .map(|(hub, peers)| (hub, names::Listed::saved(peers)))
            .collect();
        self.state.edge = saved.left.edge;
        self.state.adopt_tunnel = saved.left.tunnel;
        self.state.adopt_slots = saved.left.links;
        self.state.hub = saved.hub;
        self.state.others = saved.others;
        if let Some(profile) = saved.profile {
            match check_exit(&profile, saved.selection.exit) {
                Ok(()) => {
                    self.state.transport_config = Some(TransportConfig::new(&profile));
                    self.adapters.set_overlay(profile.overlay);
                    self.state.profile = Some(profile);
                    self.state.selection = Some(saved.selection);
                }
                Err(error) => warn!(%error, "the saved profile was refused"),
            }
        }
        if saved.connect && self.state.profile.is_some() {
            return Ok(());
        }
        let result = self.sync_off().await;
        self.drop_unadopted().await;
        result
    }

    /// Takes down a wg0 the run before handed over that this run did not take over: it would
    /// hold the overlay address with no stream behind it.
    async fn drop_unadopted(&mut self) {
        let slot = self.selected_slot();
        if std::mem::take(&mut self.state.adopt_tunnel)
            && let Err(error) = self.tunnel(slot).down().await
        {
            warn!(%error, "removing the WireGuard the last run left failed");
        }
    }

    /// Leaves WireGuard and the router's TUN for the next run, then lets the exit go.
    async fn hand_over(&mut self) -> Left {
        if let Err(error) = self.parts.router.hand_over().await {
            warn!(%error, "leaving the router's TUN for the next run failed");
        }
        let slot = self.selected_slot();
        let tunnel = self.state.wireguard_up
            && self
                .tunnel(slot)
                .hand_over()
                .await
                .inspect_err(|error| warn!(%error, "leaving WireGuard for the next run failed"))
                .unwrap_or(false);
        let links = self.others_hand_over().await;
        // Left or gone, it is no longer this run's to take down.
        self.state.wireguard_up = false;
        self.publish_interface().await;
        self.overlay_down().await;
        self.release_exit().await;
        self.state.connection = ConnectionState::Off;
        self.state.reconnect = None;
        self.publish();
        info!(tunnel, links = links.len(), "handed over for a restart");
        Left {
            tunnel,
            slot,
            links,
            edge: self.state.edge,
            apps: Vec::new(),
        }
    }

    async fn import(&mut self, profile: ClientProfile, selection: Selection) -> Result<(), Error> {
        check_exit(&profile, selection.exit)?;
        self.overlay_down().await;
        self.release_exit().await;
        self.state.connection = ConnectionState::Off;
        self.state.reconnect = None;
        self.state.edge = None;
        self.state.known = Known::default();
        self.state.transport_config = Some(TransportConfig::new(&profile));
        self.adapters.set_overlay(profile.overlay);
        if self.selected_id() != Some(ProfileId::of(&profile)) {
            self.state.hub = None;
        }
        self.state.profile = Some(profile);
        self.state.selection = Some(selection);
        self.publish_exits();
        self.sync_off().await
    }

    /// Keeps `lists` only once the router has them, and runs the exits of the profiles they name.
    /// When the router refuses, the previous rules are put back and applied again, so the rules,
    /// the router and the status agree on the old ones, and the error says why and whether the
    /// old ones came back.
    async fn set_rules(&mut self, lists: RuleLists) -> Result<(), Error> {
        let previous = std::mem::replace(&mut self.state.rules, lists);
        let Err(cause) = self.apply_rules().await else {
            return Ok(());
        };
        warn!(%cause, "the router refused the new rules; putting the previous ones back");
        self.state.rules = previous;
        let restored = self.apply_rules().await;
        if let Err(error) = &restored {
            warn!(%error, "the router refused the previous rules too");
        }
        Err(Error::not_applied(&cause, restored))
    }

    /// Sets the exits and the router for the rules as they are now.
    async fn apply_rules(&mut self) -> Result<(), Error> {
        self.sync_others(None).await;
        if self.state.connection == ConnectionState::Off {
            self.sync_off().await
        } else {
            self.apply_router().await
        }
    }

    async fn connect(&mut self, selection: Option<Selection>) -> Result<(), Error> {
        if self.settings.resting {
            return Err(Error::Resting);
        }
        let profile = self.state.profile.as_ref().ok_or(Error::NoProfile)?;
        let selection = selection.or(self.state.selection).ok_or(Error::NoProfile)?;
        check_exit(profile, selection.exit)?;
        if self.state.connection != ConnectionState::Off {
            return self.select(selection).await;
        }
        if let Some(hub) = self.selected_hub() {
            shared::check_overlay(&hub, self.linked_hubs())?;
        }
        if selection.profile.uses_overlay() {
            self.check_frame_port().await?;
            self.steps.done("port checked");
        }
        self.state.selection = Some(selection);
        self.state.connection = ConnectionState::Connecting { selection };
        self.publish();
        self.ensure_exit(selection.exit).await;
        if let Err(error) = self.bring_up(selection).await {
            warn!(%error, "connecting failed");
            let _ = self.disconnect().await;
            return Err(error);
        }
        self.settle(selection);
        // Said before the health pass reads the system: an upgrade waits for it.
        self.publish();
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), Error> {
        self.state.connection = ConnectionState::Off;
        self.state.reconnect = None;
        self.sync_off().await
    }

    async fn select(&mut self, selection: Selection) -> Result<(), Error> {
        let profile = self.state.profile.as_ref().ok_or(Error::NoProfile)?;
        check_exit(profile, selection.exit)?;
        let Some(current) = self.state.connection.selection() else {
            self.state.selection = Some(selection);
            return self.sync_off().await;
        };
        if selection.profile.uses_overlay() && !current.profile.uses_overlay() {
            self.check_frame_port().await?;
        }
        self.state.selection = Some(selection);
        if selection.exit != current.exit {
            self.reconnecting(selection, Cause::Exit);
            self.connect_exit(selection.exit).await;
        }
        self.bring_up(selection).await?;
        self.settle(selection);
        Ok(())
    }

    async fn update(&mut self, profile: ClientProfile) -> Result<(), Error> {
        let old = self.state.profile.take().ok_or(Error::NoProfile)?;
        let config = TransportConfig::new(&profile);
        let held = self.state.exit.target;
        let exit_changed = held.is_some_and(|exit| {
            self.state
                .transport_config
                .as_ref()
                .is_none_or(|old| !same_exit(old, &config, exit))
        });
        let tunnel_changed = !same_tunnel(&old, &profile);
        let selection = self
            .state
            .selection
            .map(|selection| available(&profile, selection));
        self.state.transport_config = Some(config);
        self.adapters.set_overlay(profile.overlay);
        self.state.profile = Some(profile);
        self.state.selection = selection;
        let Some(selection) = selection else {
            return Ok(());
        };
        let Some(current) = self.state.connection.selection() else {
            if exit_changed {
                self.state.edge = None;
                self.connect_exit(selection.exit).await;
            }
            if tunnel_changed {
                self.wireguard_down("taking WireGuard down for the new profile failed")
                    .await;
            }
            return self.sync_off().await;
        };
        if exit_changed || current.exit != selection.exit {
            self.reconnecting(selection, Cause::Exit);
            self.state.edge = None;
            self.connect_exit(selection.exit).await;
        }
        if tunnel_changed {
            self.wireguard_down("taking WireGuard down for the new profile failed")
                .await;
        }
        self.bring_up(selection).await?;
        self.settle(selection);
        Ok(())
    }

    /// While off, keeps the exit connected, and WireGuard with it, for *always* rules and for the
    /// services kept while off, or lets them go. Only the exit is for the rules: with no service
    /// kept WireGuard goes down, and where one is the tunnel stays up for its pin alone. A rule
    /// that names another profile keeps that profile's exit, not this one.
    async fn sync_off(&mut self) -> Result<(), Error> {
        if self.settings.resting {
            return Ok(());
        }
        let kept = !self.pins(Mode::Off).is_empty();
        if !kept {
            self.overlay_down().await;
        }
        let exit = self.state.selection.map(|selection| selection.exit);
        match exit {
            Some(exit) if (self.has_own_always_rule() || kept) && self.state.profile.is_some() => {
                self.ensure_exit(exit).await;
            }
            _ => self.release_exit().await,
        }
        if kept && let Err(error) = self.overlay_up(RoutePolicy::PinnedOnly).await {
            warn!(%error, "bringing WireGuard up for the services kept while off failed");
        }
        self.apply_router().await
    }

    /// Whether some rule that acts puts applications in `group`.
    fn has_app_rule(&self, group: AppGroup) -> bool {
        self.enforced_rules()
            .entries()
            .any(|entry| entry.rule.is_app() && AppGroup::from(Verdict::from(entry)) == group)
    }

    /// The group of `app` alone, when it has an exception that acts.
    fn own_group(&self, app: &AppId) -> Option<AppGroup> {
        let excepted = self.excepted().into_iter().find(|named| named == app)?;
        let always = self.enforced_rules().entries().any(|entry| {
            entry.list == RuleListKind::Always
                && matches!(entry.rule, RoutingRule::App(rule) if *rule.id() == excepted)
        });
        Some(AppGroup::own(&excepted, always))
    }

    /// Places a launcher's process where it asks, once the agent has something to mark it for: a
    /// profile, since the rules act only with one, and an application rule of that group, or an
    /// exception of that application, that acts.
    async fn place(&mut self, caller: Option<Caller>, place: Place) -> Result<(), Error> {
        if !self.settings.apps.places_processes() {
            return Err(Error::Placement(PlaceRefusal::NotSupported));
        }
        if self.state.profile.is_none() {
            return Err(Error::NoProfile);
        }
        let group = match place {
            Place::Group(group) => Some(group).filter(|&group| self.has_app_rule(group)),
            Place::App(app) => self.own_group(&app),
        };
        let group = group.ok_or(Error::Placement(PlaceRefusal::NoRule))?;
        let Some(Caller { pid, uid }) = caller else {
            return Err(Error::Placement(PlaceRefusal::UnknownCaller));
        };
        self.parts.router.place_process(pid, uid, group).await?;
        info!(pid, ?group, "placed a process in a group of applications");
        Ok(())
    }

    /// Follows a change of the pins: the tunnel is brought up or down as the new ones need, and
    /// the router gets its new plan.
    async fn set_services(&mut self, known: Known) -> Result<(), Error> {
        let mode = self.current_mode();
        let before = self.pins(mode);
        self.state.known = known;
        if self.pins(mode) == before {
            return Ok(());
        }
        match self.state.connection.selection() {
            Some(selection) => self.bring_up(selection).await,
            None => self.sync_off().await,
        }
    }

    async fn on_signal(&mut self, signal: Signal) {
        match signal {
            Signal::ExitFailed(failure) => {
                let Some(exit) = self.state.exit.target else {
                    return;
                };
                if self.state.exit.up {
                    self.check_exit(exit, failure).await;
                } else {
                    self.record_exit(Err(failure));
                }
                let decision = self.adapters.dial_failed(Instant::now().into_std());
                self.apply_adapter_decision(decision).await;
            }
            Signal::ExitClosed => {
                let Some(exit) = self.state.exit.target else {
                    return;
                };
                if let Some(selection) = self.state.connection.selection() {
                    self.reconnecting(selection, Cause::Exit);
                    self.publish();
                }
                self.connect_exit(exit).await;
                self.after_exit_change().await;
            }
            Signal::TunLost => {
                if let Some(selection) = self.state.connection.selection() {
                    self.reconnecting(selection, Cause::Tunnel);
                    self.state.wireguard_up = false;
                    self.publish_interface().await;
                    self.publish();
                    self.recover_tunnel(selection).await;
                } else if self.state.wireguard_up {
                    self.state.wireguard_up = false;
                    self.publish_interface().await;
                    self.sync_off_logged().await;
                } else {
                    self.apply_router_logged().await;
                }
            }
            Signal::NetworkChanged => {
                self.state
                    .network_due
                    .get_or_insert_with(|| Instant::now() + NETWORK_SETTLE);
            }
            Signal::AdaptersChanged => self.refresh_adapters().await,
            // The health pass after every signal publishes the status, which reads them.
            Signal::AppPathsChanged => {}
        }
    }

    /// Asks, on a task of its own, whether `exit` still answers after a dial through it failed,
    /// unless a check already runs. The exit stays up meanwhile: one slow dial is not enough to
    /// fail every rule open.
    async fn check_exit(&mut self, exit: Exit, failure: ExitFailure) {
        if self.state.exit_check.is_some() {
            return;
        }
        let Some(config) = self.state.transport_config.clone() else {
            return;
        };
        info!(
            ?exit,
            ?failure,
            "a dial through the exit failed; checking the exit"
        );
        let Some(config) = self.with_edge(config, exit).await else {
            self.exit_down(ExitFailure::Other).await;
            return;
        };
        let transport = self.parts.transport.clone();
        let reports = self.check_sender.clone();
        self.state.exit_check = Some(Scoped::spawn(async move {
            let started = std::time::Instant::now();
            let outcome = transport.check_exit(&config, exit).await;
            let elapsed = started.elapsed();
            let _ = reports
                .send(CheckReport {
                    exit,
                    outcome,
                    elapsed,
                })
                .await;
        }));
    }

    /// Takes the check's answer: the exit is down only if it did not answer either.
    async fn exit_checked(&mut self, report: CheckReport) {
        self.state.exit_check = None;
        let CheckReport {
            exit,
            outcome,
            elapsed,
        } = report;
        info!(
            ?exit,
            ms = elapsed.as_millis(),
            up = outcome.is_ok(),
            "the exit's check ended"
        );
        if self.state.exit.target != Some(exit) || !self.state.exit.up {
            return;
        }
        match outcome {
            Ok(()) => {
                self.record_exit(Ok(()));
            }
            Err(failure) => self.exit_down(failure).await,
        }
    }

    /// Records the exit's failure; an exit that was up goes down, and the rules fail open.
    async fn exit_down(&mut self, failure: ExitFailure) {
        let was_up = self.state.exit.up;
        self.record_exit(Err(failure));
        if was_up {
            warn!(?failure, "the exit went down; rules fail open");
            self.after_exit_change().await;
        }
    }

    /// Stops the check in flight and forgets it: its answer is about an exit no longer held.
    fn stop_exit_check(&mut self) {
        self.state.exit_check = None;
        while self.check_reports.try_recv().is_ok() {}
    }

    /// Reads the physical path; a path that moved since the last read starts the recovery.
    async fn check_path(&mut self) {
        let path = self.parts.router.physical();
        if path == self.state.path {
            return;
        }
        self.record_path(&path);
        let moved_there = self.state.exit.up
            && self.state.stream_adapter.is_some()
            && self.state.stream_adapter == path.v4.as_ref().map(|link| link.index);
        self.set_path(path);
        if moved_there {
            // The adapter failover already moved the stream to this path: only the routes follow.
            info!("the exit's stream already leaves by the new path; it is kept");
            self.apply_router_logged().await;
            return;
        }
        self.recover_path().await;
    }

    /// Takes the physical path as it is now while no hub uses it. A phone's core learns its network
    /// only after it started, and what connects right after that is on that network already: it
    /// must not be taken for moved, and connected anew, once the notice has settled.
    fn take_path_while_idle(&mut self) {
        let idle = self.state.connection == ConnectionState::Off
            && self.state.exit.target.is_none()
            && self.others.is_empty();
        if !idle {
            return;
        }
        let path = self.parts.router.physical();
        if path != self.state.path {
            self.record_path(&path);
            self.set_path(path);
        }
    }

    fn record_path(&self, path: &PhysicalPath) {
        info!(path = %describe_path(path), "the physical network changed");
        self.events
            .record(format!("network changed: {}", describe_path(path)));
    }

    fn set_path(&mut self, path: PhysicalPath) {
        self.physical.send_replace(path.clone());
        self.state.path = path;
    }

    /// Whether the device slept since the last health tick: the wall clock moved on further
    /// than the monotonic clock, which stops during a sleep.
    fn woke(&mut self) -> bool {
        let wall = self.parts.clock.now();
        let monotonic = Instant::now();
        let slept = self
            .state
            .last_tick
            .and_then(|(last_wall, last_monotonic)| {
                let monotonic_gap = monotonic.duration_since(last_monotonic).as_secs();
                let gap = wall
                    .seconds_since(last_wall)
                    .saturating_sub(i64::try_from(monotonic_gap).unwrap_or(i64::MAX));
                (gap > SLEEP_GAP_SECS).then_some(gap)
            });
        self.state.last_tick = Some((wall, monotonic));
        if let Some(gap) = slept {
            info!(seconds = gap, "the device woke from sleep");
            self.events
                .record(format!("woke from sleep after about {gap} s"));
            let path = self.parts.router.physical();
            self.set_path(path);
        }
        slept.is_some()
    }

    /// Rebuilds what a network change or a wake may have broken: the exit's connection (its
    /// CDN edge looked up again), wgframe's stream and the router's routes. The probes start
    /// fast again. The sync runs by itself once connected again.
    async fn recover_path(&mut self) {
        self.state.stream_adapter = None;
        self.state.exit.down_since = None;
        self.state.last_probe = None;
        let Some(selection) = self.state.connection.selection() else {
            // While off, only *always* rules and the services kept use the exit.
            if let Some(exit) = self.state.exit.target {
                self.state.edge = None;
                self.connect_exit(exit).await;
                self.restart_frame();
                self.apply_router_logged().await;
            }
            self.others_follow_path().await;
            return;
        };
        self.reconnecting(selection, Cause::Network);
        self.publish();
        self.state.edge = None;
        self.connect_exit(selection.exit).await;
        self.restart_frame();
        self.apply_router_logged().await;
        self.settle(selection);
        self.others_follow_path().await;
    }

    /// Replaces wgframe's stream when one runs, so it opens through the exit as it is now.
    fn restart_frame(&mut self) {
        if self.frame.is_some() {
            self.frame = None;
            self.frame = Some(self.start_frame());
            self.state.last_stream = StreamStatus::default();
            self.state.last_stats = None;
            self.state.send_only_since = None;
            self.state.nudge_owed = true;
        }
    }

    /// Once the stream that replaced the last one is open, sends the hub one datagram through
    /// WireGuard: its WireGuard keeps sending to the old stream's endpoint until it sees a packet
    /// from the new one.
    async fn nudge_hub(&mut self) {
        let open = self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.status.borrow().open);
        if !self.state.nudge_owed || !open || !self.state.wireguard_up {
            return;
        }
        self.state.nudge_owed = false;
        let Some(overlay) = self.state.profile.as_ref().map(|profile| profile.overlay) else {
            return;
        };
        let slot = self.selected_slot();
        if let Err(error) = self.tunnel(slot).nudge(overlay).await {
            warn!(%error, "sending the hub a datagram through the new stream failed");
        }
    }

    /// Whether a probe is due: every tick at first, every [`PROBE_SLOW_EVERY`] once the exit
    /// has been down for [`PROBE_SLOW_AFTER`].
    fn probe_due(&mut self) -> bool {
        let now = Instant::now();
        let slow = self
            .state
            .exit
            .down_since
            .is_some_and(|since| now.duration_since(since) >= PROBE_SLOW_AFTER);
        let due = !slow
            || self
                .state
                .last_probe
                .is_none_or(|at| now.duration_since(at) >= PROBE_SLOW_EVERY);
        if due {
            self.state.last_probe = Some(now);
        }
        due
    }

    async fn probe(&mut self) {
        let Some(exit) = self.state.exit.target else {
            return;
        };
        if self.connect_exit(exit).await {
            self.after_exit_change().await;
        }
    }

    /// Follows a change of the exit's health: the router fails open or comes back, and the
    /// connection settles on connected or down.
    async fn after_exit_change(&mut self) {
        self.apply_router_logged().await;
        if let Some(selection) = self.state.connection.selection() {
            self.settle(selection);
        }
    }

    async fn recover_tunnel(&mut self, selection: Selection) {
        match self.bring_up(selection).await {
            Ok(()) => self.settle(selection),
            Err(error) => warn!(%error, "the TUN is not back yet"),
        }
    }

    /// Brings WireGuard and wgframe up when the profile uses the overlay or has services pinned,
    /// and down when it has neither, then sets the router. WireGuard routes the overlay where
    /// the profile uses it, and only carries the pins otherwise.
    async fn bring_up(&mut self, selection: Selection) -> Result<(), Error> {
        let mode = mode(selection.profile);
        if selection.profile.uses_overlay() {
            self.overlay_up(RoutePolicy::Full).await?;
        } else if !self.pins(mode).is_empty() {
            self.overlay_up(RoutePolicy::PinnedOnly).await?;
        } else {
            self.overlay_down().await;
        }
        self.apply_router().await
    }

    /// Reads wgframe's stream status; returns whether it changed the connection.
    fn on_frame_status(&mut self) -> bool {
        let Some(frame) = &mut self.frame else {
            return false;
        };
        let status = *frame.status.borrow_and_update();
        let stalled = status.stalls > self.state.last_stream.stalls;
        self.state.last_stream = status;
        match self.state.connection {
            ConnectionState::Connected { selection, .. } if stalled => {
                warn!("wgframe's stream went one-way and was replaced");
                let now = self.parts.clock.now();
                self.state.send_only_since.get_or_insert(now);
                self.reconnecting(selection, Cause::Stream);
                true
            }
            _ => false,
        }
    }

    async fn health_pass(&mut self) {
        let now = self.parts.clock.now();
        if let (Some(Cause::Tunnel), Some(selection)) =
            (self.state.reconnect, self.state.connection.selection())
        {
            self.recover_tunnel(selection).await;
        }
        let overlay = self.state.wireguard_up
            || self
                .state
                .connection
                .selection()
                .is_some_and(|selection| selection.profile.uses_overlay());
        let slot = self.selected_slot();
        let tunnel = if overlay {
            match self.tunnel(slot).stats().await {
                Ok(stats) => Some(self.assess_stream(stats, now)),
                Err(error) => {
                    warn!(%error, "reading WireGuard's state failed");
                    None
                }
            }
        } else {
            self.state.last_stats = None;
            None
        };
        let frame_port = if overlay {
            let port = self.frame_listen(slot).port();
            Some(self.parts.probe.udp_port(port).await)
        } else {
            None
        };
        self.others_pass(false).await;
        let processes = self
            .frame
            .as_ref()
            .map(|frame| {
                vec![ProcessEntry {
                    name: WGFRAME.to_owned(),
                    health: *frame.health.borrow(),
                }]
            })
            .unwrap_or_default();
        let before = self
            .state
            .health
            .as_ref()
            .map(|health| health.processes.as_slice())
            .unwrap_or_default();
        for text in process_events(before, &processes) {
            self.events.record(text);
        }
        let exit = self.state.exit;
        self.state.health = Some(HealthCheck {
            checked_at: now,
            tunnel,
            frame_port,
            processes,
            exit: exit.target.map(|target| ExitHealth {
                exit: target,
                last_success: exit.last_success,
                failures: exit.failures,
                last_failure: exit.last_failure,
            }),
            router_tun_up: self.parts.router.tun_up(),
            router_problem: self
                .state
                .router_fault
                .as_ref()
                .map(|fault| fault.problem.clone()),
        });
        self.publish();
    }

    /// Judges the stream from WireGuard's counters: a handshake older than
    /// [`HANDSHAKE_STALE_SECS`] while sending and receiving nothing replaces the stream, and
    /// traffic coming back settles a stream reconnect.
    fn assess_stream(&mut self, stats: WireGuardStats, now: Timestamp) -> TunnelHealth {
        let previous = self.state.last_stats.replace(stats);
        let received = previous.is_some_and(|last| stats.received_bytes > last.received_bytes);
        let sent = previous.is_some_and(|last| stats.sent_bytes > last.sent_bytes);
        let handshake = stats.latest_handshake.or(self.state.overlay_since);
        let stale = handshake.is_some_and(|at| now.seconds_since(at) > HANDSHAKE_STALE_SECS);
        if received {
            self.state.send_only_since = None;
            if let (Some(Cause::Stream), Some(selection)) =
                (self.state.reconnect, self.state.connection.selection())
            {
                self.settle(selection);
            }
        } else if sent && stale && self.state.send_only_since.is_none() {
            warn!("WireGuard sends and its handshake is stale; replacing the stream");
            self.state.send_only_since = Some(now);
            self.frame = Some(self.start_frame());
            self.state.last_stream = StreamStatus::default();
            if let ConnectionState::Connected { selection, .. } = self.state.connection {
                self.reconnecting(selection, Cause::Stream);
            }
        }
        let open = self
            .frame
            .as_ref()
            .is_some_and(|frame| frame.status.borrow().open);
        let stream = match self.state.send_only_since {
            Some(since) => StreamHealth::SendOnly { since },
            None if !open => StreamHealth::Closed,
            None if received => StreamHealth::Flowing,
            None => StreamHealth::Idle,
        };
        TunnelHealth {
            up: stats.up,
            mtu: stats.mtu,
            latest_handshake: stats.latest_handshake,
            received_bytes: stats.received_bytes,
            sent_bytes: stats.sent_bytes,
            stream,
        }
    }

    /// The wgframe endpoint of `slot`: [`Settings::frame_listen`]'s port and the slot's number
    /// above it, or a port of the OS's choice when that one is 0.
    fn frame_listen(&self, slot: Slot) -> SocketAddr {
        let base = self.settings.frame_listen;
        let port = match base.port() {
            0 => 0,
            port => port.saturating_add(u16::from(slot.index())),
        };
        SocketAddr::new(base.ip(), port)
    }

    async fn check_frame_port(&self) -> Result<(), Error> {
        let port = self.frame_listen(self.selected_slot()).port();
        match self.parts.probe.udp_port(port).await {
            PortHealth::InUse { by } => Err(Error::PortInUse { port, by }),
            PortHealth::Listening | PortHealth::NotListening => Ok(()),
        }
    }

    /// Connects `exit` unless the transport already carries it.
    async fn ensure_exit(&mut self, exit: Exit) {
        if self.state.exit.target != Some(exit) || !self.state.exit.up {
            self.connect_exit(exit).await;
        }
    }

    /// Connects `exit` and records the outcome; returns whether it is up.
    async fn connect_exit(&mut self, exit: Exit) -> bool {
        let Some(config) = self.state.transport_config.clone() else {
            return false;
        };
        let replaces = self.state.exit.target.is_some_and(|held| held != exit);
        if self.state.exit.target != Some(exit) {
            self.stop_exit_check();
            self.state.exit = ExitTrack::default();
            self.state.exit.target = Some(exit);
        }
        let Some(config) = self.with_edge(config, exit).await else {
            if replaces {
                self.parts.transport.disconnect().await;
            }
            return self.record_exit(Err(ExitFailure::Other));
        };
        self.keep_exit_out().await;
        let dialed = std::time::Instant::now();
        let outcome = self.parts.transport.connect(&config, exit).await;
        info!(
            ?exit,
            ms = dialed.elapsed().as_millis(),
            up = outcome.is_ok(),
            "the exit answered"
        );
        if outcome.is_ok() {
            self.steps.done("exit connected");
        }
        self.record_exit(outcome)
    }

    /// `config` as `exit` is dialed: a CDN edge given as a name is replaced by the address it
    /// resolved to. `None` when the name did not resolve.
    async fn with_edge(
        &mut self,
        mut config: TransportConfig,
        exit: Exit,
    ) -> Option<TransportConfig> {
        if let (Exit::Cdn, Some(cdn)) = (exit, &mut config.cdn)
            && let Host::Domain(name) = &cdn.server
        {
            cdn.server = Host::Ip(self.edge_address(name).await?);
        }
        Some(config)
    }

    /// The address of a CDN edge given as a name, looked up past the tunnel it would carry. A
    /// failed connect looks it up again.
    async fn edge_address(&mut self, name: &DomainName) -> Option<Ipv4Addr> {
        if self.state.edge.is_none() || self.state.exit.failures > 0 {
            match self.parts.router.resolve(name).await {
                Ok(address) => self.state.edge = Some(address),
                Err(error) => warn!(%error, "the CDN edge's name was not resolved"),
            }
        }
        self.state.edge
    }

    /// Takes the exit's address out of a capture already up, or its dial would enter the TUN.
    async fn keep_exit_out(&mut self) {
        let Some((mode, addresses)) = self.state.captured.clone() else {
            return;
        };
        if addresses != self.hub_addresses()
            && let Err(error) = self.apply_plan(mode).await
        {
            warn!(%error, "the router refused its plan");
        }
    }

    /// Every connected hub's address, which the capture leaves out: the selected profile's exit
    /// first, then the other profiles' hubs.
    fn hub_addresses(&self) -> Vec<Ipv4Addr> {
        let selected = self
            .state
            .profile
            .as_ref()
            .map(|profile| self.server_address(profile));
        selected
            .into_iter()
            .chain(self.other_hub_addresses())
            .collect()
    }

    fn record_exit(&mut self, outcome: Result<(), ExitFailure>) -> bool {
        let exit = &mut self.state.exit;
        match outcome {
            Ok(()) => {
                exit.up = true;
                exit.failures = 0;
                exit.last_success = Some(self.parts.clock.now());
                exit.down_since = None;
            }
            Err(failure) => {
                exit.up = false;
                exit.failures = exit.failures.saturating_add(1);
                exit.last_failure = Some(failure);
                exit.down_since.get_or_insert_with(Instant::now);
            }
        }
        exit.up
    }

    async fn release_exit(&mut self) {
        if self.state.exit.target.is_some() {
            self.parts.transport.disconnect().await;
            self.state.exit = ExitTrack::default();
        }
        self.stop_adapter_probe();
        self.stop_exit_check();
    }

    /// Brings wgframe and WireGuard up, WireGuard routing what `routes` says. WireGuard that is
    /// up with the other policy is taken down first: the interface is made again, a new session.
    async fn overlay_up(&mut self, routes: RoutePolicy) -> Result<(), Error> {
        if self.state.wireguard_up && self.state.wireguard_routes != routes {
            self.wireguard_down("taking WireGuard down for the other routes failed")
                .await;
        }
        if self.frame.is_none() {
            self.frame = Some(self.start_frame());
            self.state.overlay_since = Some(self.parts.clock.now());
        }
        if !self.state.wireguard_up {
            let link = self.selected_link().ok_or(Error::NoProfile)?;
            let slot = self.selected_slot();
            let adopt = std::mem::take(&mut self.state.adopt_tunnel);
            let kept = adopt
                && self
                    .tunnel(slot)
                    .adopt(&link, routes)
                    .await
                    .inspect_err(|error| warn!(%error, "taking over WireGuard failed"))
                    .unwrap_or(false);
            if kept {
                self.state.nudge_owed = true;
            } else {
                self.tunnel(slot).up(&link, routes).await?;
            }
            self.state.wireguard_up = true;
            self.state.wireguard_routes = routes;
            self.publish_interface().await;
            self.steps.done("WireGuard up");
        }
        Ok(())
    }

    async fn overlay_down(&mut self) {
        self.wireguard_down("taking WireGuard down failed").await;
        self.frame = None;
        self.state.nudge_owed = false;
        self.state.overlay_since = None;
        self.state.last_stats = None;
        self.state.last_stream = StreamStatus::default();
        self.state.send_only_since = None;
    }

    /// Takes WireGuard down when it is up, logging `failure` if the OS refuses.
    async fn wireguard_down(&mut self, failure: &'static str) {
        if !self.state.wireguard_up {
            return;
        }
        let slot = self.selected_slot();
        if let Err(error) = self.tunnel(slot).down().await {
            warn!(%error, "{failure}");
        }
        self.state.wireguard_up = false;
        self.publish_interface().await;
    }

    /// The selected profile's link: its hub at its slot's wgframe port. It routes its subnets
    /// whatever the other profiles' links route, as the selected one comes first.
    fn selected_link(&self) -> Option<LinkSpec> {
        let profile = self.state.profile.as_ref()?;
        Some(LinkSpec::hub(profile, self.selected_slot()))
    }

    /// Tells the router which interface is WireGuard's, or that none is, for the pinned
    /// services' sockets.
    async fn publish_interface(&self) {
        let interface = self
            .selected_link()
            .filter(|_| self.state.wireguard_up)
            .and_then(|link| {
                let tunnel = self.tunnels.get(&self.selected_slot())?;
                tunnel.interface(&link)
            });
        self.parts.router.set_overlay_interface(interface).await;
    }

    fn start_frame(&self) -> Frame {
        Frame::start(
            self.frame_listen(self.selected_slot()),
            self.settings.frame_stall_timeout,
            self.parts.transport.upstream(),
        )
    }

    async fn apply_router(&mut self) -> Result<(), Error> {
        self.apply_plan(self.planned_mode()).await
    }

    fn current_mode(&self) -> Mode {
        mode_of(self.state.connection, self.state.selection)
    }

    /// The services pinned in `mode`; none without a profile, which names this device.
    fn pins(&self, mode: Mode) -> Vec<ServicePin> {
        let Some(profile) = &self.state.profile else {
            return Vec::new();
        };
        let known = &self.state.known;
        pins::pins(
            mode,
            profile.overlay,
            profile.peer.name(),
            &known.peers,
            &known.services,
        )
    }

    async fn sync_off_logged(&mut self) {
        if let Err(error) = self.sync_off().await {
            warn!(%error, "the router refused its plan");
        }
    }

    async fn apply_plan(&mut self, mode: Mode) -> Result<(), Error> {
        if self.settings.resting {
            return Ok(());
        }
        let Some(profile) = &self.state.profile else {
            return Ok(());
        };
        let hub_addresses = self.hub_addresses();
        let pins = pins::plan_pins(mode, profile.overlay, self.pins(mode));
        let input = RouterInput {
            lists: &self.enforced_rules(),
            mode,
            tunnel: if self.state.exit.up {
                TunnelState::Up
            } else {
                TunnelState::Down
            },
            when_down: WHEN_DOWN,
            exit: self.selected_id(),
            others_up: &self.others_up(),
            hub_addresses: &hub_addresses,
            pins: &pins,
            apps_capture_all: self.settings.apps.captures_all(),
        };
        let names = self.names_in(mode);
        let plan =
            RouterPlan::with_exceptions(input, self.excepted()).with_peer_names(names.is_active());
        self.state.names_planned = plan.peer_names;
        self.parts.router.set_peer_names(names);
        self.state.captured = None;
        let mut applied = self.parts.router.apply(&plan).await;
        let names_alone = plan.peer_names && plan.tun_routes.is_empty();
        match &applied {
            Err(error) if names_alone => {
                let error = error.clone();
                let without = plan.clone().with_peer_names(false);
                applied = self.parts.router.apply(&without).await;
                if applied.is_ok() {
                    self.names_failed(&error);
                }
            }
            Err(_) => {}
            Ok(()) => self.state.names_refused = false,
        }
        if let Err(error) = applied {
            self.router_failed(&error);
            return Err(error.into());
        }
        self.router_applied();
        self.steps.done("router set");
        if !plan.tun_routes.is_empty() {
            self.state.captured = Some((mode, hub_addresses));
        }
        Ok(())
    }

    /// Notes that the router refused its plan, so that the status says why and the agent tries
    /// again while connected. A failure from a change of rules or mode starts the schedule over;
    /// a failed retry waits longer. The log gets each distinct reason once.
    fn router_failed(&mut self, error: &BackendError) {
        let problem = error.to_string();
        let (known, tries) = match &self.state.router_fault {
            Some(fault) => (
                fault.problem == problem,
                if self.state.repairing {
                    fault.tries.saturating_add(1)
                } else {
                    0
                },
            ),
            None => (false, 0),
        };
        if !known {
            warn!(%problem, "the router could not apply its plan; the agent will try again");
            self.events
                .record(format!("the router could not apply its plan: {problem}"));
        }
        self.state.router_fault = Some(RouterFault {
            problem,
            tries,
            due: Instant::now() + repair_delay(tries),
        });
    }

    /// Notes that the router has its plan.
    fn router_applied(&mut self) {
        if self.state.router_fault.take().is_some() {
            info!("the router applied its plan");
            self.events.record("the router applied its plan again");
        }
    }

    /// When the router's plan is tried again: while the router refuses it and the agent is
    /// connected. A user who disconnects ends the retries.
    fn repair_due(&self) -> Option<Instant> {
        self.state
            .router_fault
            .as_ref()
            .filter(|_| self.state.connection != ConnectionState::Off)
            .map(|fault| fault.due)
    }

    /// Applies the current rules and plan again.
    async fn repair_router(&mut self) {
        self.state.repairing = true;
        let _ = self.apply_router().await;
        self.state.repairing = false;
        // A pass that changed nothing (no profile) must not spin.
        if let Some(fault) = &mut self.state.router_fault
            && fault.due <= Instant::now()
        {
            fault.due = Instant::now() + REPAIR_MAX;
        }
    }

    /// The rules the agent acts on: the stored ones, without the application rules while this
    /// OS's agent does not enforce them yet, without the ones it can never enforce (Safari on
    /// macOS), and without the ones that name a profile this device no longer has, so that they
    /// neither keep an exit up nor change the router's plan.
    fn enforced_rules(&self) -> Cow<'_, RuleLists> {
        let rules = &self.state.rules;
        if rules.entries().all(|entry| self.is_enforced(entry)) {
            Cow::Borrowed(rules)
        } else {
            Cow::Owned(rules.filtered(|entry| self.is_enforced(entry)))
        }
    }

    fn is_enforced(&self, entry: RuleEntry<'_>) -> bool {
        let apps = self.settings.apps;
        let enforceable = match entry.rule {
            RoutingRule::App(app) => {
                apps.enforcement.is_enforced() && !apps.cannot_enforce(app.id())
            }
            _ => true,
        };
        enforceable && entry.via.is_none_or(|profile| self.has_profile(profile))
    }

    /// Whether this device holds the hub profile `id`, connected or not.
    fn has_profile(&self, id: ProfileId) -> bool {
        self.selected_id() == Some(id) || self.state.others.iter().any(|hub| hub.id() == id)
    }

    /// Whether an *always* rule sends traffic through the selected profile's exit: one that
    /// names no profile, or this one.
    fn has_own_always_rule(&self) -> bool {
        let selected = self.selected_id();
        self.enforced_rules().entries().any(|entry| {
            entry.list == RuleListKind::Always
                && entry.via.is_none_or(|profile| Some(profile) == selected)
        })
    }

    /// Whether every *always* rule's exit carries traffic.
    fn always_up(&self) -> bool {
        let selected = self.selected_id();
        let up = self.others_up();
        self.enforced_rules()
            .entries()
            .filter(|entry| entry.list == RuleListKind::Always)
            .all(|entry| match entry.via {
                Some(profile) if Some(profile) != selected => up.contains(&profile),
                _ => self.state.exit.up,
            })
    }

    /// The stored application rules that this OS's agent cannot enforce, in list order.
    fn not_enforceable(&self) -> Vec<AppId> {
        let apps = self.settings.apps;
        [RuleListKind::Always, RuleListKind::Never]
            .into_iter()
            .flat_map(|kind| self.state.rules.list(kind))
            .filter_map(|rule| match rule {
                RoutingRule::App(app) if apps.cannot_enforce(app.id()) => Some(app.id().clone()),
                _ => None,
            })
            .collect()
    }

    /// The application rules as the status shows them. Without a profile there is no router
    /// plan, so none of them acts.
    fn app_rule_status(&self) -> AppRuleStatus {
        let enforcement = self.settings.apps.enforcement;
        let active = if enforcement.is_enforced() && self.state.profile.is_some() {
            active_app_rules(&self.enforced_rules(), self.current_mode())
        } else {
            0
        };
        AppRuleStatus {
            stored: self.state.rules.app_counts().total(),
            active,
            enforcement,
            not_enforceable: self.not_enforceable(),
        }
    }

    /// The exit's own address, which the router keeps out of its capture.
    fn server_address(&self, profile: &ClientProfile) -> Ipv4Addr {
        let exit = self
            .state
            .exit
            .target
            .or(self.state.selection.map(|selection| selection.exit))
            .unwrap_or(Exit::Reality);
        exit_address(profile, exit, self.state.edge)
    }

    async fn apply_router_logged(&mut self) {
        if let Err(error) = self.apply_router().await {
            warn!(%error, "the router refused its plan");
        }
    }

    fn reconnecting(&mut self, selection: Selection, cause: Cause) {
        self.state.connection = ConnectionState::Reconnecting {
            selection,
            since: self.parts.clock.now(),
            cause: Some(cause),
        };
        self.state.reconnect = Some(cause);
    }

    /// Ends a transition: connected while the exit is up, down while it is not.
    fn settle(&mut self, selection: Selection) {
        let now = self.parts.clock.now();
        self.state.connection = match (self.state.exit.up, self.state.connection) {
            (true, ConnectionState::Connected { since, .. }) => {
                ConnectionState::Connected { selection, since }
            }
            (true, _) => ConnectionState::Connected {
                selection,
                since: now,
            },
            (false, ConnectionState::Down { since, .. }) => {
                ConnectionState::Down { selection, since }
            }
            (false, _) => ConnectionState::Down {
                selection,
                since: now,
            },
        };
        self.state.reconnect = None;
    }

    /// Whether the probes tick: the selected profile's exit or another profile's is down.
    fn probing(&self) -> bool {
        self.exit_probing() || self.others_probing()
    }

    /// Whether the selected profile's exit is held and down.
    fn exit_probing(&self) -> bool {
        self.state.exit.target.is_some() && !self.state.exit.up
    }

    fn publish(&mut self) {
        // The status names the adapters in use now, so the router must know them by then.
        self.sync_app_paths();
        self.publish_names();
        let state = &self.state;
        let status = AgentStatus {
            connection: state.connection,
            selection: state.selection,
            exits: state
                .profile
                .as_ref()
                .map(ClientProfile::exits)
                .unwrap_or_default(),
            routes: routes(
                state.connection,
                state.selection,
                self.enforced_rules().counts(),
                self.always_up(),
            ),
            rules: state.rules.counts(),
            services_kept: u32::try_from(self.pins(self.current_mode()).len()).unwrap_or(u32::MAX),
            app_rules: self.app_rule_status(),
            adapters: self.adapters.status(),
            adapter_enforcement: self.settings.adapter_enforcement,
            adapter_exceptions: self.adapters.exception_status(
                &self.parts.router.app_failures(),
                |app| self.settings.apps.cannot_enforce(app),
                Instant::now().into_std(),
            ),
            address: state.profile.as_ref().map(ClientProfile::address),
            health: state.health.clone(),
            profiles: self.profile_statuses(),
            max_profiles: u32::from(self.settings.max_profiles),
            lan_direct: Some(self.lan_direct.borrow().is_enabled()),
        };
        let previous = self.status.borrow().connection;
        if std::mem::discriminant(&previous) != std::mem::discriminant(&status.connection) {
            let event = connection_event(status.connection, &state.exit);
            info!(connection = %event, "the connection changed");
            self.events.record(event);
        }
        self.status.send_if_modified(|current| {
            let changed = *current != status;
            if changed {
                *current = status;
            }
            changed
        });
        let lans = self.adapters.lans();
        self.lans.send_if_modified(|current| {
            let changed = *current != lans;
            *current = lans;
            changed
        });
    }

    async fn shut_down(&mut self) {
        self.others_down().await;
        self.overlay_down().await;
        self.release_exit().await;
        self.state.connection = ConnectionState::Off;
        self.state.rules = RuleLists::new();
        self.state.known = Known::default();
        self.apply_router_logged().await;
        self.publish();
    }
}

/// One run of wgframe's client: binds WireGuard's endpoint and carries it through the transport,
/// reporting each change of its stream.
async fn run_frame<U: Upstream + Clone>(
    listen: SocketAddr,
    stall_timeout: Duration,
    upstream: U,
    report: watch::Sender<StreamStatus>,
) -> Result<(), wgframe::Error> {
    let mut config = ClientConfig::new(listen, upstream);
    config.stall_timeout = stall_timeout;
    let client = bind_frame(config).await?;
    let mut status = client.status();
    let forward = async {
        while status.changed().await.is_ok() {
            report.send_replace(*status.borrow_and_update());
        }
    };
    tokio::select! {
        result = client.run() => result.map(|never| match never {}),
        () = forward => Ok(()),
    }
}

/// Binds wgframe's endpoint, waiting up to [`FRAME_BIND_GRACE`] while the address is in use.
async fn bind_frame<U: Upstream + Clone>(
    config: ClientConfig<U>,
) -> Result<Client<U>, wgframe::Error> {
    let deadline = Instant::now() + FRAME_BIND_GRACE;
    loop {
        match Client::bind(config.clone()).await {
            Err(wgframe::Error::BindUdp { source, .. })
                if source.kind() == io::ErrorKind::AddrInUse && Instant::now() < deadline =>
            {
                sleep(FRAME_BIND_RETRY).await;
            }
            bound => return bound,
        }
    }
}

/// The physical path in words, without its addresses: "IPv4 en0 with a gateway, no IPv6".
pub(crate) fn describe_path(path: &PhysicalPath) -> String {
    let side = |family: &str, link: Option<&router::PathLink>| match link {
        Some(link) if link.gateway.is_some() => format!("{family} {} with a gateway", link.name),
        Some(link) => format!("{family} {}", link.name),
        None => format!("no {family}"),
    };
    format!(
        "{}, {}",
        side("IPv4", path.v4.as_ref()),
        side("IPv6", path.v6.as_ref())
    )
}

/// The event a new connection state makes in the diagnostics log.
fn connection_event(connection: ConnectionState, exit: &ExitTrack) -> String {
    let selection = |selection: Selection| format!("{} via {}", selection.profile, selection.exit);
    match connection {
        ConnectionState::Off => "off".to_owned(),
        ConnectionState::Connecting { selection: chosen } => {
            format!("connecting ({})", selection(chosen))
        }
        ConnectionState::Connected {
            selection: chosen, ..
        } => format!("connected ({})", selection(chosen)),
        ConnectionState::Reconnecting {
            selection: chosen,
            cause,
            ..
        } => {
            let cause = match cause {
                Some(Cause::Exit) => ": replacing the exit connection",
                Some(Cause::Stream) => ": replacing the stream",
                Some(Cause::Tunnel) => ": bringing the tunnel back",
                Some(Cause::Network) => ": network change or wake",
                None => "",
            };
            format!("reconnecting ({}){cause}", selection(chosen))
        }
        ConnectionState::Down {
            selection: chosen, ..
        } => {
            let failure = exit
                .last_failure
                .map_or_else(String::new, |failure| format!(", exit failed: {failure:?}"));
            format!("down ({}){failure}", selection(chosen))
        }
    }
}

/// What changed between two health passes' supervised parts: restarts and crash loops.
fn process_events(before: &[ProcessEntry], after: &[ProcessEntry]) -> Vec<String> {
    after
        .iter()
        .filter_map(|entry| {
            let previous = before
                .iter()
                .find(|old| old.name == entry.name)
                .map(|old| old.health);
            let name = &entry.name;
            match (previous, entry.health) {
                (Some(ProcessHealth::CrashLoop { .. }), ProcessHealth::CrashLoop { .. }) => None,
                (_, ProcessHealth::CrashLoop { restarts_24h }) => Some(format!(
                    "{name} keeps stopping: crash loop, {restarts_24h} restarts in 24 h"
                )),
                (
                    Some(ProcessHealth::Running {
                        restarts_24h: earlier,
                    }),
                    ProcessHealth::Running { restarts_24h },
                ) if restarts_24h > earlier => Some(format!(
                    "{name} restarted ({restarts_24h} restarts in 24 h)"
                )),
                (Some(ProcessHealth::CrashLoop { .. }), ProcessHealth::Running { .. }) => {
                    Some(format!("{name} running again"))
                }
                _ => None,
            }
        })
        .collect()
}

fn ticks(every: Duration) -> tokio::time::Interval {
    let mut ticks = interval(every);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticks
}

fn check_exit(profile: &ClientProfile, exit: Exit) -> Result<(), Error> {
    if profile.exits().contains(&exit) {
        Ok(())
    } else {
        Err(Error::ExitUnavailable { exit })
    }
}

/// `selection`, with REALITY in place of an exit `profile` no longer has.
fn available(profile: &ClientProfile, selection: Selection) -> Selection {
    if profile.exits().contains(&selection.exit) {
        selection
    } else {
        warn!(exit = ?selection.exit, "the server no longer offers this exit; using REALITY");
        Selection {
            exit: Exit::Reality,
            ..selection
        }
    }
}

/// Whether `exit` is dialed the same way in both configs.
fn same_exit(old: &TransportConfig, new: &TransportConfig, exit: Exit) -> bool {
    match exit {
        Exit::Reality => old.reality == new.reality,
        Exit::Cdn => old.cdn == new.cdn,
    }
}

/// Whether WireGuard would come up the same for both profiles.
fn same_tunnel(old: &ClientProfile, new: &ClientProfile) -> bool {
    old.peer == new.peer
        && old.wg_private_key == new.wg_private_key
        && old.server.wg_public_key == new.server.wg_public_key
        && old.lan_routes == new.lan_routes
        && old.app_hosts == new.app_hosts
        && old.node_mtu == new.node_mtu
        && old.app_mtu == new.app_mtu
}

fn mode(profile: Profile) -> Mode {
    match profile {
        Profile::Lan => Mode::Lan,
        Profile::Internet => Mode::Internet,
        Profile::Full => Mode::Full,
    }
}

/// The router's mode for a connection and the selection the next connect uses: off whenever
/// the agent is, whatever is selected.
pub(crate) fn mode_of(connection: ConnectionState, selection: Option<Selection>) -> Mode {
    match (connection, selection) {
        (ConnectionState::Off, _) | (_, None) => Mode::Off,
        (_, Some(selection)) => mode(selection.profile),
    }
}

/// An exit's address. `edge` is what a CDN edge given as a name resolved to; until then the REALITY
/// server's address stands in, as nothing is dialed yet.
fn exit_address(profile: &ClientProfile, exit: Exit, edge: Option<Ipv4Addr>) -> Ipv4Addr {
    match (exit, &profile.cdn) {
        (
            Exit::Cdn,
            Some(CdnEndpoint {
                edge: Some(Host::Ip(address)),
                ..
            }),
        ) => *address,
        (Exit::Cdn, Some(_)) => edge.unwrap_or(profile.server.address),
        _ => profile.server.address,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use overlay_core::Route;
    use shared::{
        AppPlatform, DomainMatch, Overlay, RouteState, RoutingRule, RuleListKind,
        peer_names::NameAnswer,
    };
    use tokio::time::{sleep, timeout};

    use super::*;
    use crate::{
        adapters::testing::{FakeSource, wired},
        fake::{
            CLOCK_START, FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel, path_over,
            sample_profile,
        },
    };

    const WAIT: Duration = Duration::from_secs(30);
    /// Past [`NETWORK_SETTLE`], so a test reads after the agent has, never in a tie with it.
    const SETTLED: Duration = Duration::from_secs(3);

    struct Harness {
        handle: AgentHandle,
        transport: Arc<FakeTransport>,
        router: Arc<FakeRouter>,
        tunnel: Arc<FakeTunnel>,
        probe: Arc<FakeProbe>,
        clock: FakeClock,
    }

    impl Harness {
        fn start(settings: Settings) -> Self {
            Self::start_with(settings, None)
        }

        /// Starts with `adapters` as the machine's adapters, or this OS's source without one.
        fn start_with(settings: Settings, adapters: Option<FakeSource>) -> Self {
            let transport = Arc::new(FakeTransport::default());
            let router = Arc::new(FakeRouter::default());
            router.set_physical(path_over("en0", [192, 168, 1, 1]));
            let tunnel = Arc::new(FakeTunnel::default());
            let probe = Arc::new(FakeProbe::default());
            let clock = FakeClock::default();
            let parts = Parts {
                transport: Arc::clone(&transport),
                router: Arc::clone(&router),
                tunnel: Arc::clone(&tunnel),
                probe: Arc::clone(&probe),
                clock: clock.clone(),
            };
            let (agent, handle) = Agent::new(parts, settings);
            let agent = match adapters {
                Some(source) => agent.with_adapter_source(source),
                None => agent,
            };
            tokio::spawn(agent.run());
            Self {
                handle,
                transport,
                router,
                tunnel,
                probe,
                clock,
            }
        }

        async fn imported(profile: Profile) -> Self {
            let harness = Self::start(Settings {
                frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
                ..Settings::default()
            });
            harness
                .handle
                .import(sample_profile(), selection(profile, Exit::Reality))
                .await
                .unwrap();
            harness
        }

        fn status(&self) -> AgentStatus {
            self.handle.status().borrow().clone()
        }

        async fn until(&self, check: impl FnMut(&AgentStatus) -> bool) -> AgentStatus {
            let mut status = self.handle.status();
            timeout(WAIT, status.wait_for(check))
                .await
                .expect("the status changed in time")
                .expect("the agent is running")
                .clone()
        }

        async fn signal(&self, signal: Signal) {
            self.handle.signals().send(signal).await.unwrap();
        }
    }

    fn selection(profile: Profile, exit: Exit) -> Selection {
        Selection { profile, exit }
    }

    /// The route of a flow through the sample profile's hub.
    fn vpn() -> Route {
        Route::Vpn(ProfileId::of(&sample_profile()))
    }

    fn always(entry: &str) -> RuleLists {
        let mut lists = RuleLists::new();
        let rule = RoutingRule::parse(entry, DomainMatch::default()).unwrap();
        lists.add(RuleListKind::Always, rule).unwrap();
        lists
    }

    fn is_connected(status: &AgentStatus) -> bool {
        matches!(status.connection, ConnectionState::Connected { .. })
    }

    fn is_down(status: &AgentStatus) -> bool {
        matches!(status.connection, ConnectionState::Down { .. })
    }

    fn is_reconnecting_for(cause: Cause) -> impl Fn(&AgentStatus) -> bool {
        move |status| {
            matches!(
                status.connection,
                ConnectionState::Reconnecting { cause: Some(seen), .. } if seen == cause
            )
        }
    }

    fn texts(agent: &Harness) -> Vec<String> {
        agent
            .handle
            .events()
            .snapshot()
            .into_iter()
            .map(|event| event.text)
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn test_network_change_redials_replaces_the_stream_and_reapplies_the_router() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        let connects = agent.transport.connects().len();
        let plans = agent.router.plans().len();

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;

        let back = agent.until(is_connected).await;
        assert_eq!(back.routes.always, Some(RouteState::Through));
        assert_eq!(agent.transport.connects().len(), connects + 1);
        assert!(agent.router.plans().len() > plans, "the router follows");
        assert_eq!(agent.handle.physical(), path_over("en1", [10, 0, 0, 1]));
        let texts = texts(&agent);
        let changed = texts
            .iter()
            .position(|text| text.starts_with("network changed: IPv4 en1"))
            .expect("the change is recorded");
        assert_eq!(
            texts[changed + 1..],
            [
                "reconnecting (full via reality): network change or wake",
                "connected (full via reality)"
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_reconnecting_names_its_cause_in_the_status() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        agent.transport.fail_with(Some(ExitFailure::Timeout));

        agent.signal(Signal::ExitClosed).await;

        agent.until(is_down).await;
        let texts = texts(&agent);
        assert!(
            texts
                .contains(&"reconnecting (full via reality): replacing the exit connection".into()),
            "{texts:?}"
        );
        agent.transport.fail_with(None);
        agent.until(is_connected).await;
        agent.tunnel.set_stats(WireGuardStats {
            up: true,
            mtu: Some(60000),
            latest_handshake: Some(Timestamp::from_unix_seconds(CLOCK_START - 200)),
            received_bytes: 0,
            sent_bytes: 4096,
        });
        agent.until(is_reconnecting_for(Cause::Stream)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_burst_of_network_notices_is_read_once_after_it_settles() {
        let agent = Harness::imported(Profile::Lan).await;
        agent.handle.connect(None).await.unwrap();
        let connects = agent.transport.connects().len();

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        for _ in 0..5 {
            agent.signal(Signal::NetworkChanged).await;
        }
        sleep(NETWORK_SETTLE / 2).await;
        assert_eq!(agent.transport.connects().len(), connects, "still settling");
        sleep(SETTLED).await;

        assert_eq!(agent.transport.connects().len(), connects + 1);
        assert!(is_connected(&agent.status()));
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_notice_without_a_path_change_changes_nothing() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        let connects = agent.transport.connects().len();

        agent.signal(Signal::NetworkChanged).await;
        sleep(NETWORK_SETTLE * 2).await;

        assert_eq!(agent.transport.connects().len(), connects);
        assert!(is_connected(&agent.status()));
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_path_change_with_no_notice_is_caught_by_the_health_pass() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        let connects = agent.transport.connects().len();

        agent
            .router
            .set_physical(path_over("wlan0", [172, 20, 10, 1]));
        sleep(HEALTH_EVERY + Duration::from_secs(1)).await;

        assert_eq!(agent.transport.connects().len(), connects + 1);
        assert!(is_connected(&agent.status()));
    }

    #[tokio::test(start_paused = true)]
    async fn test_wake_from_sleep_reconnects_and_is_recorded() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        sleep(HEALTH_EVERY).await;
        let connects = agent.transport.connects().len();

        agent.clock.sleep_for(3600);
        sleep(HEALTH_EVERY).await;

        agent.until(is_connected).await;
        assert_eq!(agent.transport.connects().len(), connects + 1);
        let texts = texts(&agent);
        assert!(
            texts.iter().any(|text| text.starts_with("woke from sleep")),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text.ends_with(": network change or wake")),
            "{texts:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_time_passing_without_a_clock_gap_is_no_wake() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        let connects = agent.transport.connects().len();

        sleep(Duration::from_secs(120)).await;

        assert_eq!(agent.transport.connects().len(), connects);
        assert!(!texts(&agent).iter().any(|text| text.starts_with("woke")));
    }

    #[tokio::test(start_paused = true)]
    async fn test_network_change_while_down_brings_the_rules_back() {
        let agent = Harness::imported(Profile::Internet).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.transport.fail_with(Some(ExitFailure::Timeout));
        agent.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
        let down = agent.until(is_down).await;
        assert_eq!(down.routes.always, Some(RouteState::Bypassed));
        assert_eq!(agent.router.last_plan().entries[0].route, Route::Direct);

        agent.transport.fail_with(None);
        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;

        let back = agent.status();
        assert!(is_connected(&back), "{:?}", back.connection);
        assert_eq!(back.routes.always, Some(RouteState::Through));
        assert_eq!(agent.router.last_plan().tunnel, TunnelState::Up);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_failed_dial_with_a_check_that_answers_leaves_the_exit_up() {
        let agent = Harness::imported(Profile::Internet).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;
        let plans = agent.router.plans().len();

        agent.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
        sleep(SETTLED).await;

        assert_eq!(agent.transport.checks(), [Exit::Reality]);
        let status = agent.status();
        assert!(is_connected(&status), "{:?}", status.connection);
        assert_eq!(status.routes.always, Some(RouteState::Through));
        assert_eq!(
            agent.router.plans().len(),
            plans,
            "the router's plan is unchanged"
        );
        let exit = status.health.unwrap().exit.unwrap();
        assert_eq!(exit.failures, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_failed_dial_with_a_check_that_fails_takes_the_exit_down() {
        let agent = Harness::imported(Profile::Internet).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;

        agent.transport.fail_with(Some(ExitFailure::Timeout));
        agent.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
        let down = agent.until(is_down).await;

        assert_eq!(agent.transport.checks(), [Exit::Reality]);
        assert_eq!(down.routes.always, Some(RouteState::Bypassed));
        assert_eq!(agent.router.last_plan().entries[0].route, Route::Direct);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_burst_of_failed_dials_shares_one_check() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;
        agent.transport.slow_checks(Duration::from_secs(2));

        for _ in 0..5 {
            agent.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
        }
        sleep(SETTLED).await;

        assert_eq!(agent.transport.checks().len(), 1);
        assert!(is_connected(&agent.status()));
    }

    #[tokio::test(start_paused = true)]
    async fn test_probes_slow_after_a_minute_down_and_speed_up_on_a_network_change() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        agent.transport.fail_with(Some(ExitFailure::Refused));
        agent.signal(Signal::ExitFailed(ExitFailure::Refused)).await;
        agent.until(is_down).await;

        sleep(PROBE_SLOW_AFTER).await;
        let before = agent.transport.connects().len();
        sleep(Duration::from_secs(30)).await;
        let slow = agent.transport.connects().len() - before;
        assert!((3..=4).contains(&slow), "{slow} probes in 30 s");

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;
        let before = agent.transport.connects().len();
        sleep(Duration::from_secs(10)).await;
        let fast = agent.transport.connects().len() - before;
        assert!(fast >= 4, "{fast} probes in 10 s after the change");
    }

    #[tokio::test(start_paused = true)]
    async fn test_network_change_while_off_keeps_always_rules_on_the_exit() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        let connects = agent.transport.connects().len();

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;

        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!(status.routes.always, Some(RouteState::Through));
        assert_eq!(agent.transport.connects().len(), connects + 1);
        assert_eq!(agent.router.last_plan().mode, Mode::Off);
    }

    #[tokio::test(start_paused = true)]
    async fn test_network_change_while_off_without_rules_dials_nothing() {
        let agent = Harness::imported(Profile::Full).await;

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        sleep(NETWORK_SETTLE * 2).await;

        assert!(agent.transport.connects().is_empty());
        assert_eq!(agent.status().connection, ConnectionState::Off);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_network_learned_just_before_connecting_does_not_connect_twice() {
        let agent = Harness::imported(Profile::Full).await;

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        agent.handle.connect(None).await.unwrap();
        sleep(SETTLED).await;

        assert_eq!(agent.transport.connects().len(), 1);
        assert_eq!(agent.handle.physical(), path_over("en1", [10, 0, 0, 1]));
        assert!(is_connected(&agent.status()));
    }

    #[test]
    fn test_process_events_name_restarts_and_crash_loops() {
        let entry = |health| ProcessEntry {
            name: WGFRAME.to_owned(),
            health,
        };
        let running = |restarts_24h| entry(ProcessHealth::Running { restarts_24h });
        let looping = entry(ProcessHealth::CrashLoop { restarts_24h: 5 });

        assert_eq!(
            process_events(&[running(0)], &[running(1)]),
            ["wgframe restarted (1 restarts in 24 h)"]
        );
        assert_eq!(
            process_events(&[running(4)], std::slice::from_ref(&looping)),
            ["wgframe keeps stopping: crash loop, 5 restarts in 24 h"]
        );
        let same = std::slice::from_ref(&looping);
        assert!(process_events(same, same).is_empty());
        assert_eq!(
            process_events(&[looping], &[running(5)]),
            ["wgframe running again"]
        );
    }

    #[test]
    fn test_describe_path_leaves_addresses_out() {
        let path = path_over("en0", [192, 168, 1, 1]);

        assert_eq!(describe_path(&path), "IPv4 en0 with a gateway, no IPv6");
        assert_eq!(describe_path(&PhysicalPath::default()), "no IPv4, no IPv6");
    }

    #[tokio::test(start_paused = true)]
    async fn test_connect_with_the_frame_port_held_is_refused_naming_the_holder() {
        let agent = Harness::imported(Profile::Full).await;
        agent.probe.set_port(PortHealth::InUse {
            by: Some("wgframe".to_owned()),
        });

        let refused = agent.handle.connect(None).await;

        assert_eq!(
            refused,
            Err(Error::PortInUse {
                port: 0,
                by: Some("wgframe".to_owned()),
            })
        );
        assert_eq!(agent.tunnel.ups(), 0);
        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert!(status.health.is_some(), "a health check ran");

        agent
            .handle
            .connect(Some(selection(Profile::Internet, Exit::Reality)))
            .await
            .unwrap();
        assert!(
            is_connected(&agent.status()),
            "internet needs no frame port"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_profile_switch_reconfigures_wireguard_and_the_router_in_place() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        let ConnectionState::Connected { since, .. } = agent.status().connection else {
            panic!("not connected: {:?}", agent.status().connection);
        };
        assert_eq!(agent.tunnel.ups(), 1);
        assert_eq!(agent.router.last_plan().mode, Mode::Full);
        let health = agent.status().health.expect("a health check ran");
        assert_eq!(health.processes[0].name, WGFRAME);
        assert_eq!(health.frame_port, Some(PortHealth::NotListening));
        sleep(Duration::from_secs(30)).await;

        agent
            .handle
            .select(selection(Profile::Internet, Exit::Reality))
            .await
            .unwrap();
        assert_eq!(agent.tunnel.downs(), 1);
        assert_eq!(agent.router.last_plan().mode, Mode::Internet);
        let status = agent.status();
        assert_eq!(
            status.connection,
            ConnectionState::Connected {
                selection: selection(Profile::Internet, Exit::Reality),
                since,
            }
        );
        let health = status.health.expect("a health check ran");
        assert_eq!(health.tunnel, None);
        assert!(health.processes.is_empty(), "wgframe stopped");

        agent
            .handle
            .select(selection(Profile::Lan, Exit::Reality))
            .await
            .unwrap();
        assert_eq!(agent.tunnel.ups(), 2);
        assert_eq!(agent.router.last_plan().mode, Mode::Lan);
        assert_eq!(
            agent.transport.connects(),
            [Exit::Reality],
            "the transport stayed connected"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_exit_switch_reconnects_the_transport_and_excludes_the_new_exit() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();

        agent
            .handle
            .select(selection(Profile::Full, Exit::Cdn))
            .await
            .unwrap();

        assert_eq!(agent.transport.connects(), [Exit::Reality, Exit::Cdn]);
        assert_eq!(agent.tunnel.ups(), 1);
        assert_eq!(agent.router.last_plan().excluded_routes, ["104.16.1.1/32"]);
        let status = agent.status();
        assert_eq!(
            status.connection.selection(),
            Some(selection(Profile::Full, Exit::Cdn))
        );
        assert!(is_connected(&status));
    }

    #[tokio::test(start_paused = true)]
    async fn test_exit_switch_leaves_the_new_exit_out_of_the_capture_before_dialing_it() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        agent.transport.fail_with(Some(ExitFailure::Timeout));

        agent
            .handle
            .select(selection(Profile::Full, Exit::Cdn))
            .await
            .unwrap();

        // The plan for the dial, then the one for its outcome.
        let plans = agent.router.plans();
        let [.., before, after] = plans.as_slice() else {
            panic!("{plans:?}");
        };
        assert_eq!(before.excluded_routes, ["104.16.1.1/32"]);
        assert_eq!(after.excluded_routes, ["104.16.1.1/32"]);
        assert_eq!(plans.len(), 4, "import, connect, dial, outcome");
        assert!(is_down(&agent.status()));
    }

    fn named_edge() -> ClientProfile {
        let mut profile = sample_profile();
        profile.cdn.as_mut().unwrap().edge = None;
        profile
    }

    #[tokio::test(start_paused = true)]
    async fn test_named_cdn_edge_is_resolved_and_resolved_again_after_a_failure() {
        let agent = Harness::start(Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            ..Settings::default()
        });
        let cdn = selection(Profile::Internet, Exit::Cdn);
        agent.handle.import(named_edge(), cdn).await.unwrap();
        let first = Ipv4Addr::new(104, 16, 7, 7);
        let second = Ipv4Addr::new(104, 16, 8, 8);
        agent.router.resolve_to(Some(first));

        agent.handle.connect(None).await.unwrap();

        assert!(is_connected(&agent.status()));
        assert_eq!(agent.transport.edges(), [Host::Ip(first)]);
        assert_eq!(agent.router.last_plan().excluded_routes, ["104.16.7.7/32"]);
        assert_eq!(agent.router.lookups(), 1);

        agent.router.resolve_to(Some(second));
        agent.transport.fail_checks(Some(ExitFailure::Refused));
        agent.signal(Signal::ExitFailed(ExitFailure::Refused)).await;
        agent
            .until(|status| is_connected(status) && agent.router.lookups() > 1)
            .await;

        assert_eq!(agent.transport.edges().last(), Some(&Host::Ip(second)));
        assert_eq!(agent.router.last_plan().excluded_routes, ["104.16.8.8/32"]);
        assert_eq!(
            agent.router.lookups(),
            2,
            "an exit that is up is not asked again"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_named_cdn_edge_that_does_not_resolve_is_an_exit_down() {
        let agent = Harness::start(Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            ..Settings::default()
        });
        let reality = selection(Profile::Internet, Exit::Reality);
        agent.handle.import(named_edge(), reality).await.unwrap();
        agent.handle.connect(None).await.unwrap();

        agent
            .handle
            .select(selection(Profile::Internet, Exit::Cdn))
            .await
            .unwrap();

        assert!(is_down(&agent.status()));
        assert!(agent.transport.edges().is_empty());
        assert_eq!(agent.transport.disconnects(), 1, "REALITY was let go");
        assert_eq!(agent.router.last_plan().tunnel, TunnelState::Down);

        agent.router.resolve_to(Some(Ipv4Addr::new(104, 16, 7, 7)));
        agent.until(is_connected).await;
    }

    #[tokio::test(start_paused = true)]
    async fn test_off_with_always_rules_captures_only_those_entries() {
        let agent = Harness::imported(Profile::Full).await;
        assert!(agent.transport.connects().is_empty());

        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();

        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!(status.rules.always, 1);
        assert_eq!(status.routes.always, Some(RouteState::Through));
        assert_eq!(status.routes.internet, Some(RouteState::Direct));
        let plan = agent.router.last_plan();
        assert_eq!(plan.mode, Mode::Off);
        assert_eq!(plan.tun_routes, ["203.0.113.7/32"]);
        assert_eq!(plan.tunnel, TunnelState::Up);
        assert_eq!(plan.unmatched, Route::Direct);
        assert_eq!(agent.transport.connects(), [Exit::Reality]);
        assert_eq!(agent.tunnel.ups(), 0, "WireGuard stays off");

        agent.handle.set_rules(RuleLists::new()).await.unwrap();

        assert_eq!(agent.transport.disconnects(), 1);
        assert!(agent.router.last_plan().tun_routes.is_empty());
        assert_eq!(agent.status().routes.always, None);
    }

    fn app_rules(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (kind, ids) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for id in ids {
                let rule = RoutingRule::parse(&format!("app:{id}"), DomainMatch::default());
                lists.add(kind, rule.unwrap()).unwrap();
            }
        }
        lists
    }

    /// An agent on an OS that enforces application rules as `enforcement` says, and whose router
    /// needs the TUN to take everything for them when `needs_capture`.
    async fn with_app_support(enforcement: shared::AppEnforcement, needs_capture: bool) -> Harness {
        let agent = Harness::start(Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            apps: AppRuleSupport {
                platform: AppPlatform::Linux,
                enforcement,
                needs_capture,
            },
            ..Settings::default()
        });
        agent
            .handle
            .import(sample_profile(), selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();
        agent
    }

    /// An agent as macOS runs it: best-effort, the TUN taking everything for *always* rules.
    async fn on_macos() -> Harness {
        let agent = Harness::start(Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            apps: AppRuleSupport::for_platform(AppPlatform::MacOs),
            ..Settings::default()
        });
        agent
            .handle
            .import(sample_profile(), selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();
        agent
    }

    #[tokio::test(start_paused = true)]
    async fn test_app_rules_not_enforced_yet_are_stored_and_reported_but_change_nothing() {
        let agent = with_app_support(shared::AppEnforcement::NotYet, true).await;

        agent
            .handle
            .set_rules(app_rules(&["/usr/bin/a"], &["/usr/bin/b"]))
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(status.rules.always, 1);
        assert_eq!(status.rules.never, 1);
        assert_eq!(status.app_rules.stored, 2);
        assert_eq!(status.app_rules.active, 0);
        assert_eq!(status.app_rules.enforcement, shared::AppEnforcement::NotYet);
        assert_eq!(status.routes.always, None, "no rule that acts");
        let plan = agent.router.last_plan();
        assert!(plan.tun_routes.is_empty());
        assert!(plan.entries.is_empty());
        assert!(!plan.app_capture, "even where the OS needs the capture");
        assert!(
            agent.transport.connects().is_empty(),
            "the exit is not kept up"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_always_app_rule_makes_the_tun_take_everything_while_off_where_the_os_needs_it() {
        let agent = with_app_support(shared::AppEnforcement::Exact, true).await;

        agent
            .handle
            .set_rules(app_rules(&["/usr/bin/a"], &[]))
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!(status.app_rules.active, 1);
        assert_eq!(status.routes.always, Some(RouteState::Through));
        let plan = agent.router.last_plan();
        assert_eq!(plan.mode, Mode::Off);
        assert!(plan.app_capture);
        assert_eq!(
            plan.tun_routes,
            ["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"]
        );
        assert_eq!(
            plan.unmatched,
            Route::Direct,
            "everything else goes straight back out"
        );
        assert_eq!(agent.transport.connects(), [Exit::Reality]);
        assert_eq!(agent.tunnel.ups(), 0, "WireGuard stays off");
    }

    #[tokio::test(start_paused = true)]
    async fn test_app_rule_needs_no_capture_where_the_os_marks_the_traffic_itself() {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;

        agent
            .handle
            .set_rules(app_rules(&["/usr/bin/a"], &[]))
            .await
            .unwrap();

        let plan = agent.router.last_plan();
        assert!(!plan.app_capture);
        assert!(plan.tun_routes.is_empty());
        assert_eq!(plan.entries.len(), 1, "the rule is in the plan");
        assert_eq!(agent.status().app_rules.active, 1);
    }

    fn lists_of(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = app_rules(always, never);
        let domain = RoutingRule::parse("203.0.113.7", DomainMatch::default()).unwrap();
        lists.add(RuleListKind::Always, domain).unwrap();
        lists
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_refused_rules_change_while_off_puts_the_previous_rules_back() {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.router.refuse_app_plans(Some("nft is not installed"));

        let refused = agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &[]))
            .await
            .unwrap_err();

        assert_eq!(
            refused.to_string(),
            "could not apply the rules: nft is not installed; the previous rules are back"
        );
        assert_eq!(agent.router.refused(), 1);
        let status = agent.status();
        assert_eq!((status.rules.always, status.app_rules.stored), (1, 0));
        assert_eq!(status.app_rules.active, 0);
        assert_eq!(status.connection, ConnectionState::Off);
        let plan = agent.router.last_plan();
        assert_eq!(
            plan.tun_routes,
            ["203.0.113.7/32"],
            "the router has the old rules"
        );
        assert!(
            plan.entries
                .iter()
                .filter_map(|entry| entry.list_entry())
                .all(|entry| !entry.rule.is_app())
        );
        agent.router.refuse_app_plans(None);
        agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &[]))
            .await
            .unwrap();
        assert_eq!(agent.status().app_rules.stored, 1, "a later change works");
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_refused_rules_change_while_connected_keeps_the_connection_and_the_old_plan() {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;
        agent.router.refuse_app_plans(Some("nft is not installed"));

        let refused = agent
            .handle
            .set_rules(lists_of(&[], &["/usr/bin/b"]))
            .await
            .unwrap_err();

        assert!(matches!(
            refused,
            Error::RulesNotApplied {
                restore_failure: None,
                ..
            }
        ));
        let status = agent.status();
        assert!(is_connected(&status), "{status:?}");
        assert_eq!((status.rules.always, status.rules.never), (1, 0));
        assert_eq!(status.app_rules.stored, 0);
        let plan = agent.router.last_plan();
        assert_eq!(plan.mode, Mode::Full);
        assert_eq!(plan.entries.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_refused_rules_change_says_when_the_previous_rules_would_not_come_back() {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;
        agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &[]))
            .await
            .unwrap();
        agent.router.refuse_plans(Some("ip is not installed"));

        let refused = agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &["/usr/bin/b"]))
            .await
            .unwrap_err();

        assert_eq!(
            refused.to_string(),
            "could not apply the rules: ip is not installed; putting the previous rules back \
             failed too: ip is not installed"
        );
        assert_eq!(agent.router.refused(), 2);
        let status = agent.status();
        assert_eq!(
            (status.rules.always, status.rules.never),
            (2, 0),
            "the agent still holds the previous rules"
        );
        agent.router.refuse_plans(None);
        agent.handle.set_rules(RuleLists::new()).await.unwrap();
        assert_eq!(agent.status().app_rules.stored, 0);
    }

    /// A connected agent with an *always* domain rule, whose router then refuses a rules change
    /// that needs the tool it lost and cannot take the old rules back either.
    async fn connected_with_a_broken_router(problem: &str) -> Harness {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;
        agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &[]))
            .await
            .unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;
        agent.router.refuse_plans(Some(problem));
        agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &["/usr/bin/b"]))
            .await
            .unwrap_err();
        agent
    }

    fn router_problem(agent: &Harness) -> Option<String> {
        agent
            .status()
            .health
            .and_then(|health| health.router_problem)
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_double_failure_is_reported_and_repaired_by_the_agent_itself() {
        let agent = connected_with_a_broken_router("nft is not installed").await;

        let status = agent.status();
        assert!(is_connected(&status), "the connection itself stays up");
        assert_eq!(
            router_problem(&agent).as_deref(),
            Some("nft is not installed")
        );
        assert_eq!(
            status.health.unwrap().router_tun_up,
            Some(true),
            "the fake keeps its plan"
        );
        let applied = agent.router.plans().len();

        agent.router.refuse_plans(None);
        sleep(Duration::from_millis(3100)).await;

        assert_eq!(
            router_problem(&agent),
            None,
            "repaired without any user action"
        );
        assert_eq!(agent.router.plans().len(), applied + 1);
        let plan = agent.router.last_plan();
        assert_eq!(
            plan.entries.len(),
            2,
            "the current rules are applied, not the old ones"
        );
        assert!(is_connected(&agent.status()));
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_retries_back_off_from_three_to_thirty_seconds() {
        let agent = connected_with_a_broken_router("nft is not installed").await;
        let base = agent.router.refused();

        let mut seen = Vec::new();
        for wait in [3100, 6000, 12_000, 24_000, 30_000, 30_000] {
            sleep(Duration::from_millis(wait)).await;
            seen.push(agent.router.refused() - base);
        }

        assert_eq!(
            seen,
            [1, 2, 3, 4, 5, 6],
            "one try per wait: 3, 6, 12, 24, 30, 30 s"
        );
        assert_eq!(
            router_problem(&agent).as_deref(),
            Some("nft is not installed")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_failing_router_gets_no_retry_storm() {
        let agent = connected_with_a_broken_router("nft is not installed").await;
        let base = agent.router.refused();

        sleep(Duration::from_secs(100)).await;

        assert_eq!(
            agent.router.refused() - base,
            5,
            "tries at 3, 9, 21, 45 and 75 s only"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_new_failure_from_a_change_starts_the_schedule_over() {
        let agent = connected_with_a_broken_router("nft is not installed").await;
        sleep(Duration::from_secs(25)).await;
        let before = agent.router.refused();

        agent
            .handle
            .set_rules(lists_of(&[], &["/usr/bin/c"]))
            .await
            .unwrap_err();
        let after_change = agent.router.refused();
        sleep(Duration::from_millis(3100)).await;

        assert_eq!(after_change - before, 2, "the change and its restore");
        assert_eq!(
            agent.router.refused() - after_change,
            1,
            "three seconds after the change, not the 24 the schedule had reached"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_success_resets_the_schedule_and_a_later_failure_starts_at_three_seconds() {
        let agent = connected_with_a_broken_router("nft is not installed").await;
        sleep(Duration::from_secs(25)).await;
        agent.router.refuse_plans(None);
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        assert_eq!(router_problem(&agent), None);
        agent.router.refuse_plans(Some("ip is not installed"));
        let base = agent.router.refused();

        agent.transport.fail_checks(Some(ExitFailure::Timeout));
        agent.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
        sleep(Duration::from_millis(3200)).await;

        assert_eq!(
            router_problem(&agent).as_deref(),
            Some("ip is not installed"),
            "a new reason replaces the old one"
        );
        assert!(
            agent.router.refused() - base >= 2,
            "the failure, and a retry 3 s later rather than 24 s"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_disconnect_ends_the_retries() {
        let agent = connected_with_a_broken_router("nft is not installed").await;

        let _ = agent.handle.disconnect().await;
        let after_disconnect = agent.router.refused();
        sleep(Duration::from_secs(300)).await;

        assert_eq!(
            agent.router.refused(),
            after_disconnect,
            "no retry while off"
        );
        assert_eq!(agent.status().connection, ConnectionState::Off);
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_apply_that_fails_after_connecting_is_retried_too() {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;
        agent
            .router
            .refuse_plans(Some("setting the TUN's routes failed"));

        agent.transport.fail_checks(Some(ExitFailure::Timeout));
        agent.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
        sleep(Duration::from_millis(100)).await;
        assert_eq!(
            router_problem(&agent).as_deref(),
            Some("setting the TUN's routes failed")
        );
        agent.router.refuse_plans(None);
        sleep(Duration::from_millis(3200)).await;

        assert_eq!(router_problem(&agent), None);
        assert!(is_connected(&agent.status()) || is_down(&agent.status()));
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_same_reason_is_recorded_once_and_the_repair_once() {
        let agent = connected_with_a_broken_router("nft is not installed").await;

        sleep(Duration::from_secs(60)).await;
        agent.router.refuse_plans(None);
        sleep(Duration::from_secs(31)).await;

        let events = texts(&agent);
        let count = |part: &str| events.iter().filter(|text| text.contains(part)).count();
        assert_eq!(
            count("could not apply its plan: nft is not installed"),
            1,
            "{events:#?}"
        );
        assert_eq!(count("applied its plan again"), 1, "{events:#?}");
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_different_reason_is_recorded_again() {
        let agent = connected_with_a_broken_router("nft is not installed").await;

        agent.router.refuse_plans(Some("ip is not installed"));
        sleep(Duration::from_millis(3100)).await;

        let events = texts(&agent);
        assert!(
            events
                .iter()
                .any(|text| text.ends_with("could not apply its plan: ip is not installed")),
            "{events:#?}"
        );
        assert_eq!(
            router_problem(&agent).as_deref(),
            Some("ip is not installed")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_refused_connect_leaves_the_agent_off_with_its_rules() {
        let agent = with_app_support(shared::AppEnforcement::Exact, false).await;
        agent
            .handle
            .set_rules(lists_of(&["/usr/bin/a"], &[]))
            .await
            .unwrap();
        agent.router.refuse_plans(Some("nft is not installed"));

        let refused = agent.handle.connect(None).await.unwrap_err();

        assert!(matches!(refused, Error::Backend(_)), "{refused:?}");
        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!((status.rules.always, status.app_rules.stored), (2, 1));
        agent.router.refuse_plans(None);
        agent.handle.connect(None).await.unwrap();
        agent.until(is_connected).await;
    }

    #[tokio::test(start_paused = true)]
    async fn test_never_app_rule_alone_changes_nothing_while_off() {
        let agent = with_app_support(shared::AppEnforcement::BestEffort, true).await;

        agent
            .handle
            .set_rules(app_rules(&[], &["/usr/bin/b"]))
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(status.app_rules.stored, 1);
        assert_eq!(
            status.app_rules.active, 0,
            "nothing to keep direct while off"
        );
        let plan = agent.router.last_plan();
        assert!(!plan.app_capture);
        assert!(plan.tun_routes.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn test_connected_in_full_every_app_rule_acts() {
        let agent = with_app_support(shared::AppEnforcement::Exact, true).await;
        agent
            .handle
            .set_rules(app_rules(&["/usr/bin/a"], &["/usr/bin/b"]))
            .await
            .unwrap();

        agent.handle.connect(None).await.unwrap();

        let status = agent.until(is_connected).await;
        assert_eq!(status.app_rules.active, 2);
        let plan = agent.router.last_plan();
        assert_eq!(plan.mode, Mode::Full);
        assert_eq!(plan.entries.len(), 2);
        assert_eq!(plan.entries[0].route, vpn());
        assert_eq!(plan.entries[1].route, Route::Direct);
    }

    #[tokio::test(start_paused = true)]
    async fn test_macos_does_its_best_and_says_off_with_the_active_rules() {
        let agent = on_macos().await;

        agent
            .handle
            .set_rules(app_rules(&["org.mozilla.firefox"], &["/usr/bin/curl"]))
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!(
            status.app_rules.enforcement,
            shared::AppEnforcement::BestEffort
        );
        assert_eq!((status.app_rules.stored, status.app_rules.active), (2, 1));
        assert!(status.app_rules.not_enforceable.is_empty());
        let text = shared::status_text::status(&status, Timestamp::from_unix_seconds(0));
        assert!(text.contains("off, 1 app rule active"), "{text}");
        let plan = agent.router.last_plan();
        assert!(plan.app_capture, "the TUN takes everything in off");
        assert_eq!(plan.unmatched, Route::Direct);
    }

    #[tokio::test(start_paused = true)]
    async fn test_macos_leaves_a_safari_rule_stored_and_listed_but_never_acts_on_it() {
        let agent = on_macos().await;

        agent
            .handle
            .set_rules(app_rules(
                &["com.apple.Safari"],
                &["com.apple.WebKit.Networking"],
            ))
            .await
            .unwrap();

        let status = agent.status();
        let listed: Vec<&str> = status
            .app_rules
            .not_enforceable
            .iter()
            .map(AppId::as_str)
            .collect();
        assert_eq!(listed, ["com.apple.Safari", "com.apple.WebKit.Networking"]);
        assert_eq!((status.app_rules.stored, status.app_rules.active), (2, 0));
        assert_eq!(status.rules.always, 1, "it is still stored");
        let plan = agent.router.last_plan();
        assert!(
            !plan.app_capture,
            "a rule nothing can enforce captures nothing"
        );
        assert!(plan.tun_routes.is_empty());
        assert!(plan.entries.is_empty());
        assert!(
            agent.transport.connects().is_empty(),
            "the exit is not kept up for it"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_macos_acts_on_the_other_rules_next_to_a_safari_rule() {
        let agent = on_macos().await;

        agent
            .handle
            .set_rules(app_rules(&["com.apple.Safari", "org.mozilla.firefox"], &[]))
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(status.app_rules.not_enforceable.len(), 1);
        assert_eq!((status.app_rules.stored, status.app_rules.active), (2, 1));
        let plan = agent.router.last_plan();
        assert!(plan.app_capture);
        assert_eq!(plan.entries.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_safari_rule_is_enforceable_on_no_other_os() {
        let agent = with_app_support(shared::AppEnforcement::Exact, true).await;

        agent
            .handle
            .set_rules(app_rules(&["com.apple.Safari"], &[]))
            .await
            .unwrap();

        let status = agent.status();
        assert!(status.app_rules.not_enforceable.is_empty());
        assert_eq!(status.app_rules.active, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_exit_failure_fails_open_and_a_probe_brings_it_back() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.transport.fail_with(Some(ExitFailure::Refused));

        agent.signal(Signal::ExitFailed(ExitFailure::Refused)).await;

        let down = agent.until(is_down).await;
        assert_eq!(down.routes.internet, Some(RouteState::Waiting));
        assert_eq!(down.routes.always, Some(RouteState::Bypassed));
        assert_eq!(down.routes.lan, Some(RouteState::Unreachable));
        let plan = agent.router.last_plan();
        assert_eq!(plan.tunnel, TunnelState::Down);
        assert_eq!(plan.unmatched, Route::Refuse, "internet waits");
        assert_eq!(plan.entries[0].route, Route::Direct, "always fails open");
        sleep(Duration::from_secs(5)).await;
        let still_down = agent.status();
        assert!(is_down(&still_down));
        let exit = still_down.health.and_then(|health| health.exit).unwrap();
        assert!(exit.failures >= 2, "the probes kept failing: {exit:?}");
        assert_eq!(exit.last_failure, Some(ExitFailure::Refused));

        agent.transport.fail_with(None);

        let back = agent.until(is_connected).await;
        assert_eq!(back.routes.always, Some(RouteState::Through));
        assert_eq!(back.routes.internet, Some(RouteState::Through));
        let plan = agent.router.last_plan();
        assert_eq!(plan.tunnel, TunnelState::Up);
        assert_eq!(plan.unmatched, vpn());
    }

    #[tokio::test(start_paused = true)]
    async fn test_off_with_rules_while_the_exit_is_down_bypasses_them_until_it_returns() {
        let agent = Harness::imported(Profile::Full).await;
        agent.transport.fail_with(Some(ExitFailure::Timeout));

        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();

        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!(status.routes.always, Some(RouteState::Bypassed));
        let plan = agent.router.last_plan();
        assert_eq!((plan.mode, plan.tunnel), (Mode::Off, TunnelState::Down));
        assert_eq!(plan.entries[0].route, Route::Direct);

        agent.transport.fail_with(None);

        agent
            .until(|status| status.routes.always == Some(RouteState::Through))
            .await;
        assert_eq!(agent.router.last_plan().tunnel, TunnelState::Up);
    }

    #[tokio::test(start_paused = true)]
    async fn test_stale_handshake_while_sending_replaces_the_stream_until_traffic_returns() {
        let agent = Harness::imported(Profile::Full).await;
        agent.handle.connect(None).await.unwrap();
        agent.tunnel.set_stats(WireGuardStats {
            up: true,
            mtu: Some(60000),
            latest_handshake: Some(Timestamp::from_unix_seconds(CLOCK_START - 200)),
            received_bytes: 0,
            sent_bytes: 4096,
        });

        let stale = agent
            .until(|status| matches!(status.connection, ConnectionState::Reconnecting { .. }))
            .await;
        let stream = stale
            .health
            .and_then(|health| health.tunnel)
            .unwrap()
            .stream;
        assert!(
            matches!(stream, StreamHealth::SendOnly { .. }),
            "{stream:?}"
        );

        agent.tunnel.set_stats(WireGuardStats {
            up: true,
            mtu: Some(60000),
            latest_handshake: Some(Timestamp::from_unix_seconds(CLOCK_START + 10)),
            received_bytes: 2048,
            sent_bytes: 8192,
        });

        let back = agent.until(is_connected).await;
        let stream = back.health.and_then(|health| health.tunnel).unwrap().stream;
        assert_eq!(stream, StreamHealth::Flowing);
    }

    #[tokio::test(start_paused = true)]
    async fn test_lost_tun_brings_wireguard_and_the_router_back() {
        let agent = Harness::imported(Profile::Lan).await;
        agent.handle.connect(None).await.unwrap();

        agent.signal(Signal::TunLost).await;
        sleep(Duration::from_secs(1)).await;

        assert_eq!(agent.tunnel.ups(), 2);
        assert!(is_connected(&agent.status()));
    }

    fn nas(host: u8) -> shared::Peer {
        shared::Peer::new(
            "nas-04".parse().unwrap(),
            shared::DeviceKind::Node,
            host.try_into().unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    fn service_of(
        peer: &str,
        protocol: shared::Protocol,
        port: u16,
        announced: shared::AccessLevel,
        local: Option<shared::AccessLevel>,
    ) -> contract::ServiceView {
        contract::ServiceView {
            entry: shared::ServiceEntry {
                peer: peer.parse().unwrap(),
                service: shared::ServiceSpec {
                    name: "Service".parse().unwrap(),
                    protocol,
                    port: std::num::NonZeroU16::new(port).unwrap(),
                    level: announced,
                },
                reachability: shared::Reachability::NotChecked,
            },
            local_level: local,
            local_level_for_profile: false,
        }
    }

    /// nas-04 (10.66.0.21) announcing tcp/22 at `level`.
    fn known_at(level: shared::AccessLevel) -> Known {
        Known {
            peers: vec![nas(21)],
            services: vec![service_of("nas-04", shared::Protocol::Tcp, 22, level, None)],
        }
    }

    fn pin_of(address: [u8; 4], protocol: shared::Protocol, port: u16) -> ServicePin {
        ServicePin {
            address: Ipv4Addr::from(address),
            protocol,
            port: std::num::NonZeroU16::new(port).unwrap(),
        }
    }

    fn companion_pin() -> ServicePin {
        pins::companion(Overlay::DEFAULT).unwrap()
    }

    /// The plan's pins that are services: without the agent's own.
    fn service_pins(plan: &RouterPlan) -> Vec<ServicePin> {
        let own = companion_pin();
        plan.pins
            .iter()
            .copied()
            .filter(|pin| *pin != own)
            .collect()
    }

    fn nas_ssh() -> ServicePin {
        pin_of([10, 66, 0, 21], shared::Protocol::Tcp, 22)
    }

    #[tokio::test(start_paused = true)]
    async fn test_off_with_a_full_pin_keeps_the_tunnel_up_for_the_pin_alone() {
        let agent = Harness::imported(Profile::Full).await;

        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(status.connection, ConnectionState::Off);
        assert_eq!(status.services_kept, 1);
        let plan = agent.router.last_plan();
        assert_eq!(plan.mode, Mode::Off);
        assert_eq!(plan.pins, [companion_pin(), nas_ssh()]);
        assert_eq!(plan.tun_routes, ["10.66.0.1/32", "10.66.0.21/32"]);
        assert_eq!(plan.entries[0].route, Route::Pinned);
        assert_eq!(agent.transport.connects(), [Exit::Reality]);
        assert_eq!(agent.tunnel.ups(), 1);
        assert_eq!(
            agent.router.interfaces(),
            [Some(crate::fake::fake_interface())]
        );
        let health = status.health.expect("a health check ran");
        assert!(health.tunnel.is_some_and(|tunnel| tunnel.up));
        assert_eq!(health.processes[0].name, WGFRAME);
    }

    /// The peer `name` as the sample profile's hub lists it, at host `number`.
    fn listed(name: &str, number: u8) -> ProvenPeer {
        let peer = shared::Peer::new(
            name.parse().unwrap(),
            shared::DeviceKind::Node,
            shared::HostNumber::new(number).unwrap(),
            Vec::new(),
        )
        .unwrap();
        ProvenPeer {
            place: shared::device_list::DeviceAddress {
                hub: ProfileId::of(&sample_profile()),
                address: peer.address(Overlay::DEFAULT),
                peer,
                presence: None,
            },
            device: None,
            names: Vec::new(),
        }
    }

    impl Harness {
        async fn list_peers(&self, peers: Vec<ProvenPeer>) {
            let hub = ProfileId::of(&sample_profile());
            self.handle
                .set_peers(BTreeMap::from([(hub, peers)]))
                .await
                .unwrap();
        }

        fn lookup(&self, name: &str) -> Option<NameAnswer> {
            self.router.names().lookup(name)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn test_off_and_internet_answer_only_for_peers_with_a_kept_service() {
        for profile in [None, Some(Profile::Internet)] {
            let agent = Harness::imported(Profile::Internet).await;
            if profile.is_some() {
                agent.handle.connect(None).await.unwrap();
            }
            agent
                .list_peers(vec![listed("nas-04", 21), listed("desk-09", 29)])
                .await;
            assert!(!agent.router.last_plan().peer_names, "{profile:?}");
            assert_eq!(agent.lookup("nas-04"), Some(NameAnswer::NoSuchName));

            agent
                .handle
                .set_services(known_at(shared::AccessLevel::Full))
                .await
                .unwrap();

            assert!(agent.router.last_plan().peer_names, "{profile:?}");
            let nas = NameAnswer::Address(Ipv4Addr::new(10, 66, 0, 21));
            assert_eq!(agent.lookup("nas-04"), Some(nas));
            for other in ["desk-09", "desk-01", "desk-09.groupn.internal"] {
                assert_eq!(agent.lookup(other), Some(NameAnswer::NoSuchName), "{other}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn test_lan_answers_for_every_peer_and_goes_on_without_names_the_router_refuses() {
        let agent = Harness::imported(Profile::Lan).await;
        agent.list_peers(vec![listed("nas-04", 21)]).await;
        agent.router.refuse_name_plans(Some("no resolver"));

        agent.handle.connect(None).await.unwrap();

        assert!(is_connected(&agent.status()));
        let plan = agent.router.last_plan();
        assert!(!plan.peer_names && plan.tun_routes.is_empty());
        assert_eq!(agent.handle.peer_names().borrow().entries(), []);
        assert!(
            texts(&agent)
                .iter()
                .any(|text| text.contains("by name: no resolver"))
        );

        agent.router.refuse_name_plans(None);
        agent
            .handle
            .select(selection(Profile::Lan, Exit::Reality))
            .await
            .unwrap();

        assert!(agent.router.last_plan().peer_names);
        let nas = NameAnswer::Address(Ipv4Addr::new(10, 66, 0, 21));
        assert_eq!(agent.lookup("nas-04"), Some(nas));
        assert!(agent.handle.peer_names().borrow().is_active());
    }

    #[tokio::test(start_paused = true)]
    async fn test_off_without_a_full_pin_is_unchanged() {
        let agent = Harness::imported(Profile::Full).await;

        for level in [shared::AccessLevel::Lan, shared::AccessLevel::Internet] {
            agent.handle.set_services(known_at(level)).await.unwrap();
        }
        agent.handle.set_rules(always("203.0.113.7")).await.unwrap();

        let status = agent.status();
        assert_eq!(status.services_kept, 0);
        assert_eq!(agent.tunnel.ups(), 0);
        assert!(agent.router.interfaces().is_empty());
        let plan = agent.router.last_plan();
        assert_eq!(plan.tun_routes, ["203.0.113.7/32"]);
        assert!(plan.pins.is_empty());
        agent.handle.set_rules(RuleLists::new()).await.unwrap();
        assert!(agent.router.last_plan().tun_routes.is_empty());
        assert_eq!(agent.transport.connects(), [Exit::Reality]);
        assert_eq!(agent.transport.disconnects(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_internet_pin_is_dropped_going_off_and_restored_in_internet() {
        let agent = Harness::imported(Profile::Internet).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Internet))
            .await
            .unwrap();
        assert!(agent.router.plans().iter().all(|plan| plan.pins.is_empty()));
        assert_eq!(agent.tunnel.ups(), 0);

        agent.handle.connect(None).await.unwrap();

        let connected = agent.status();
        assert_eq!(connected.services_kept, 1);
        assert_eq!(agent.tunnel.ups(), 1, "WireGuard is up for the pin alone");
        let plan = agent.router.last_plan();
        assert_eq!(
            (plan.mode, plan.pins.clone()),
            (Mode::Internet, vec![companion_pin(), nas_ssh()])
        );
        assert!(plan.tun_routes.contains(&"10.66.0.21/32".to_owned()));

        agent.handle.disconnect().await.unwrap();

        let off = agent.status();
        assert_eq!(
            (off.connection, off.services_kept),
            (ConnectionState::Off, 0)
        );
        assert!(agent.router.last_plan().pins.is_empty());
        assert!(agent.router.last_plan().tun_routes.is_empty());
        assert_eq!(agent.tunnel.downs(), 1);
        assert_eq!(agent.transport.disconnects(), 1);
        assert_eq!(agent.router.interfaces().last(), Some(&None));

        agent.handle.connect(None).await.unwrap();

        assert_eq!(service_pins(&agent.router.last_plan()), [nas_ssh()]);
        assert_eq!(agent.tunnel.ups(), 2);
        assert_eq!(agent.status().services_kept, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_full_pin_survives_internet_off_internet_without_a_gap() {
        let agent = Harness::imported(Profile::Internet).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        let before = agent.router.plans().len();

        agent.handle.connect(None).await.unwrap();
        agent.handle.disconnect().await.unwrap();
        let off = agent.status();
        assert_eq!(
            (off.connection, off.services_kept),
            (ConnectionState::Off, 1)
        );
        agent.handle.connect(None).await.unwrap();

        let plans = agent.router.plans();
        assert!(plans.len() > before);
        for plan in &plans[before - 1..] {
            assert_eq!(service_pins(plan), [nas_ssh()], "{:?}", plan.mode);
            assert_eq!(plan.entries[0].route, Route::Pinned);
        }
        assert_eq!(agent.tunnel.ups(), 1, "WireGuard stayed up");
        assert_eq!(agent.tunnel.downs(), 0);
        assert_eq!(agent.transport.connects(), [Exit::Reality]);
        assert_eq!(agent.transport.disconnects(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_lan_and_full_profiles_pin_nothing() {
        let agent = Harness::imported(Profile::Lan).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        assert_eq!(agent.status().services_kept, 1, "kept while off");

        assert_eq!(agent.tunnel.routes(), Some(RoutePolicy::PinnedOnly));

        agent.handle.connect(None).await.unwrap();

        assert_eq!(agent.status().services_kept, 0);
        assert!(agent.router.last_plan().pins.is_empty());
        assert_eq!(
            agent.tunnel.up_routes(),
            [RoutePolicy::PinnedOnly, RoutePolicy::Full],
            "a new session: the profile routes the overlay itself"
        );
        assert_eq!(agent.tunnel.routes(), Some(RoutePolicy::Full));

        agent
            .handle
            .select(selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();
        assert_eq!(agent.status().services_kept, 0);
        assert!(agent.router.last_plan().pins.is_empty());
        assert_eq!(agent.tunnel.ups(), 2, "full keeps the session lan made");

        agent
            .handle
            .select(selection(Profile::Internet, Exit::Reality))
            .await
            .unwrap();
        let plan = agent.router.last_plan();
        assert_eq!(service_pins(&plan), [nas_ssh()]);
        assert_eq!(plan.pins.len(), 2, "with the agent's own");
        assert_eq!(agent.status().services_kept, 1);
        assert_eq!(
            agent.tunnel.up_routes(),
            [
                RoutePolicy::PinnedOnly,
                RoutePolicy::Full,
                RoutePolicy::PinnedOnly
            ]
        );
        assert_eq!(agent.tunnel.routes(), Some(RoutePolicy::PinnedOnly));
    }

    #[tokio::test(start_paused = true)]
    async fn test_wireguard_carries_pins_alone_where_pins_are_all_that_needs_it() {
        let agent = Harness::imported(Profile::Internet).await;
        agent.handle.connect(None).await.unwrap();
        assert_eq!(agent.tunnel.routes(), None, "internet with no pins");
        assert_eq!(agent.tunnel.ups(), 0);
        assert!(agent.router.interfaces().is_empty());

        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Internet))
            .await
            .unwrap();
        assert_eq!(agent.tunnel.routes(), Some(RoutePolicy::PinnedOnly));

        agent.handle.disconnect().await.unwrap();
        assert_eq!(
            agent.tunnel.routes(),
            None,
            "an internet pin is not kept off"
        );

        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        assert_eq!(agent.tunnel.routes(), Some(RoutePolicy::PinnedOnly));
        assert_eq!(
            agent.tunnel.up_routes(),
            [RoutePolicy::PinnedOnly, RoutePolicy::PinnedOnly]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_agents_own_pin_is_in_the_plan_only_while_wireguard_carries_pins_alone() {
        let agent = Harness::imported(Profile::Lan).await;
        let companion = companion_pin();
        let own = |agent: &Harness| agent.router.last_plan().pins.contains(&companion);
        assert!(!own(&agent));

        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        assert!(own(&agent), "off with a pin");
        assert_eq!(
            agent.status().services_kept,
            1,
            "the count is services only"
        );

        agent.handle.connect(None).await.unwrap();
        assert!(!own(&agent), "lan routes the overlay");
        agent
            .handle
            .select(selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();
        assert!(!own(&agent), "full routes the overlay");

        agent
            .handle
            .select(selection(Profile::Internet, Exit::Reality))
            .await
            .unwrap();
        assert!(own(&agent), "internet with a pin");
        assert_eq!(agent.status().services_kept, 1);

        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Lan))
            .await
            .unwrap();
        assert!(
            !own(&agent),
            "internet with no pin has no tunnel to carry it"
        );
        assert!(agent.router.last_plan().pins.is_empty());
        assert_eq!(agent.status().services_kept, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_new_profile_while_off_keeps_the_pin_only_policy() {
        let agent = Harness::imported(Profile::Full).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        let mut moved = sample_profile();
        moved.node_mtu = 1280;

        agent.handle.update(moved).await.unwrap();

        assert_eq!(
            agent.tunnel.up_routes(),
            [RoutePolicy::PinnedOnly, RoutePolicy::PinnedOnly]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_lost_tun_brings_wireguard_back_with_the_policy_of_the_mode() {
        let agent = Harness::imported(Profile::Internet).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Internet))
            .await
            .unwrap();
        agent.handle.connect(None).await.unwrap();

        agent.signal(Signal::TunLost).await;
        sleep(Duration::from_secs(1)).await;

        assert_eq!(
            agent.tunnel.up_routes(),
            [RoutePolicy::PinnedOnly, RoutePolicy::PinnedOnly]
        );
        assert!(is_connected(&agent.status()));
    }

    async fn resumed_over(left: RoutePolicy, profile: Profile, connect: bool) -> Harness {
        let agent = Harness::start(Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            ..Settings::default()
        });
        agent
            .tunnel
            .left_up
            .store(true, std::sync::atomic::Ordering::Relaxed);
        *agent.tunnel.left_routes.lock().unwrap() = left;
        agent
            .handle
            .resume(Resumed {
                profile: Some(sample_profile()),
                hub: None,
                others: Vec::new(),
                selection: selection(profile, Exit::Reality),
                rules: RuleLists::new(),
                adapter_rules: AdapterRules::new(),
                adapter_exceptions: AdapterExceptions::new(),
                connect,
                left: Left {
                    tunnel: true,
                    ..Left::default()
                },
                peers: BTreeMap::new(),
                known: known_at(shared::AccessLevel::Full),
            })
            .await
            .unwrap();
        agent
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_tunnel_handed_over_with_the_policy_the_mode_needs_is_taken_over() {
        let agent = resumed_over(RoutePolicy::PinnedOnly, Profile::Full, false).await;

        assert_eq!(agent.tunnel.adopts(), 1);
        assert_eq!(agent.tunnel.ups(), 0, "kept, not made again");
        assert_eq!(agent.tunnel.routes(), Some(RoutePolicy::PinnedOnly));
        assert_eq!(agent.status().services_kept, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_tunnel_handed_over_with_the_other_policy_is_brought_up_again() {
        let agent = resumed_over(RoutePolicy::Full, Profile::Full, false).await;

        assert_eq!(agent.tunnel.adopts(), 1);
        assert_eq!(agent.tunnel.up_routes(), [RoutePolicy::PinnedOnly]);

        let lan = resumed_over(RoutePolicy::Full, Profile::Lan, true).await;
        lan.handle.connect(None).await.unwrap();
        assert_eq!(
            lan.tunnel.ups(),
            0,
            "the full routes it was left with are kept"
        );
        assert_eq!(lan.tunnel.routes(), Some(RoutePolicy::Full));
    }

    #[tokio::test(start_paused = true)]
    async fn test_pinned_services_ignore_the_exit_failing_open() {
        let agent = Harness::imported(Profile::Internet).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        agent.handle.connect(None).await.unwrap();
        agent.transport.fail_with(Some(ExitFailure::Refused));

        agent.signal(Signal::ExitFailed(ExitFailure::Refused)).await;

        agent.until(is_down).await;
        let plan = agent.router.last_plan();
        assert_eq!(plan.tunnel, TunnelState::Down);
        assert_eq!(plan.unmatched, Route::Refuse, "internet waits");
        assert_eq!(plan.entries[0].route, Route::Pinned);
        assert_eq!(service_pins(&plan), [nas_ssh()]);
        assert_eq!(agent.tunnel.downs(), 0);

        agent.handle.disconnect().await.unwrap();
        let plan = agent.router.last_plan();
        assert_eq!(
            (plan.mode, plan.pins.clone()),
            (Mode::Off, vec![companion_pin(), nas_ssh()])
        );
        assert_eq!(plan.entries[0].route, Route::Pinned);
        assert_eq!(agent.status().services_kept, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_withdrawn_service_or_peer_drops_its_pin_and_the_tunnel() {
        let agent = Harness::imported(Profile::Full).await;
        let services = known_at(shared::AccessLevel::Full);
        agent.handle.set_services(services.clone()).await.unwrap();
        assert_eq!(agent.tunnel.ups(), 1);

        agent
            .handle
            .set_services(Known {
                services: Vec::new(),
                ..services.clone()
            })
            .await
            .unwrap();

        assert_eq!(agent.status().services_kept, 0);
        let plan = agent.router.last_plan();
        assert!(plan.pins.is_empty() && plan.tun_routes.is_empty());
        assert_eq!(agent.tunnel.downs(), 1);
        assert_eq!(agent.transport.disconnects(), 1);
        assert_eq!(agent.router.interfaces().last(), Some(&None));

        agent.handle.set_services(services.clone()).await.unwrap();
        assert_eq!(agent.status().services_kept, 1);
        agent
            .handle
            .set_services(Known {
                peers: Vec::new(),
                ..services
            })
            .await
            .unwrap();
        assert_eq!(agent.status().services_kept, 0, "a revoked peer");
        assert_eq!(agent.tunnel.downs(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_peer_that_moves_has_its_pin_moved_without_touching_the_tunnel() {
        let agent = Harness::imported(Profile::Full).await;
        let services = known_at(shared::AccessLevel::Full);
        agent.handle.set_services(services.clone()).await.unwrap();

        agent
            .handle
            .set_services(Known {
                peers: vec![nas(30)],
                ..services
            })
            .await
            .unwrap();

        let plan = agent.router.last_plan();
        assert_eq!(
            service_pins(&plan),
            [pin_of([10, 66, 0, 30], shared::Protocol::Tcp, 22)]
        );
        assert_eq!(plan.tun_routes, ["10.66.0.1/32", "10.66.0.30/32"]);
        assert_eq!((agent.tunnel.ups(), agent.tunnel.downs()), (1, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn test_the_same_services_again_set_nothing() {
        let agent = Harness::imported(Profile::Full).await;
        let services = known_at(shared::AccessLevel::Full);
        agent.handle.set_services(services.clone()).await.unwrap();
        let plans = agent.router.plans().len();

        agent.handle.set_services(services).await.unwrap();
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Lan))
            .await
            .unwrap();
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();

        assert_eq!(
            agent.router.plans().len(),
            plans + 2,
            "only the two changes"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_local_level_decides_over_the_announced_one() {
        let agent = Harness::imported(Profile::Full).await;
        let level = |announced, local| Known {
            peers: vec![nas(21)],
            services: vec![service_of(
                "nas-04",
                shared::Protocol::Tcp,
                22,
                announced,
                local,
            )],
        };
        use shared::AccessLevel::{Full, Lan};

        agent
            .handle
            .set_services(level(Lan, Some(Full)))
            .await
            .unwrap();
        assert_eq!(agent.status().services_kept, 1);

        agent
            .handle
            .set_services(level(Full, Some(Lan)))
            .await
            .unwrap();
        assert_eq!(agent.status().services_kept, 0);

        agent.handle.set_services(level(Full, None)).await.unwrap();
        assert_eq!(agent.status().services_kept, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_pins_cover_tcp_and_udp_and_leave_out_this_devices_own_services() {
        let agent = Harness::imported(Profile::Full).await;
        let full = shared::AccessLevel::Full;
        let known = Known {
            peers: vec![
                nas(21),
                shared::Peer::new(
                    "desk-01".parse().unwrap(),
                    shared::DeviceKind::Node,
                    22.try_into().unwrap(),
                    Vec::new(),
                )
                .unwrap(),
            ],
            services: vec![
                service_of("nas-04", shared::Protocol::Tcp, 53, full, None),
                service_of("nas-04", shared::Protocol::Udp, 53, full, None),
                service_of("desk-01", shared::Protocol::Tcp, 22, full, None),
            ],
        };

        agent.handle.set_services(known).await.unwrap();

        assert_eq!(
            service_pins(&agent.router.last_plan()),
            [
                pin_of([10, 66, 0, 21], shared::Protocol::Tcp, 53),
                pin_of([10, 66, 0, 21], shared::Protocol::Udp, 53),
            ]
        );
        assert_eq!(agent.status().services_kept, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn test_services_set_while_connected_in_internet_bring_the_tunnel_up_in_place() {
        let agent = Harness::imported(Profile::Internet).await;
        agent.handle.connect(None).await.unwrap();
        let ConnectionState::Connected { since, .. } = agent.status().connection else {
            panic!("not connected: {:?}", agent.status().connection);
        };
        assert_eq!(agent.tunnel.ups(), 0);

        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Internet))
            .await
            .unwrap();

        assert_eq!(agent.tunnel.ups(), 1);
        assert_eq!(service_pins(&agent.router.last_plan()), [nas_ssh()]);
        assert_eq!(
            agent.status().connection,
            ConnectionState::Connected {
                selection: selection(Profile::Internet, Exit::Reality),
                since,
            }
        );
        assert_eq!(
            agent.router.interfaces(),
            [Some(crate::fake::fake_interface())]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_lost_tun_while_off_with_a_pin_brings_wireguard_back() {
        let agent = Harness::imported(Profile::Full).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();

        agent.signal(Signal::TunLost).await;
        sleep(Duration::from_secs(1)).await;

        assert_eq!(agent.tunnel.ups(), 2);
        assert_eq!(service_pins(&agent.router.last_plan()), [nas_ssh()]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_network_change_while_off_with_a_pin_redials_the_exit_only() {
        let agent = Harness::imported(Profile::Full).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();

        agent.router.set_physical(path_over("en1", [10, 0, 0, 1]));
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;

        assert_eq!(agent.transport.connects(), [Exit::Reality, Exit::Reality]);
        assert_eq!((agent.tunnel.ups(), agent.tunnel.downs()), (1, 0));
        assert_eq!(service_pins(&agent.router.last_plan()), [nas_ssh()]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_start_that_left_services_kept_brings_them_up_while_off() {
        let agent = Harness::start(Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            ..Settings::default()
        });

        agent
            .handle
            .resume(Resumed {
                profile: Some(sample_profile()),
                hub: None,
                others: Vec::new(),
                selection: selection(Profile::Full, Exit::Reality),
                rules: RuleLists::new(),
                adapter_rules: AdapterRules::new(),
                adapter_exceptions: AdapterExceptions::new(),
                connect: false,
                left: Left::default(),
                peers: BTreeMap::new(),
                known: known_at(shared::AccessLevel::Full),
            })
            .await
            .unwrap();

        assert_eq!(agent.status().services_kept, 1);
        assert_eq!(agent.tunnel.ups(), 1);
        assert_eq!(service_pins(&agent.router.last_plan()), [nas_ssh()]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_importing_a_profile_forgets_the_services() {
        let agent = Harness::imported(Profile::Full).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();

        agent
            .handle
            .import(sample_profile(), selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();

        assert_eq!(agent.status().services_kept, 0);
        assert!(agent.router.last_plan().pins.is_empty());
        assert_eq!(agent.tunnel.downs(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_new_profile_while_off_with_a_pin_restarts_wireguard_for_it() {
        let agent = Harness::imported(Profile::Full).await;
        agent
            .handle
            .set_services(known_at(shared::AccessLevel::Full))
            .await
            .unwrap();
        let mut moved = sample_profile();
        moved.node_mtu = 1280;

        agent.handle.update(moved.clone()).await.unwrap();

        assert_eq!((agent.tunnel.ups(), agent.tunnel.downs()), (2, 1));
        assert_eq!(
            agent.tunnel.link(),
            Some(LinkSpec::hub(&moved, Slot::FIRST))
        );
        assert_eq!(service_pins(&agent.router.last_plan()), [nas_ssh()]);
    }

    #[tokio::test]
    async fn test_one_way_frame_stream_is_reported_as_send_only() {
        let port = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|socket| socket.local_addr())
            .unwrap()
            .port();
        let frame = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let agent = Harness::start(Settings {
            frame_listen: frame,
            frame_stall_timeout: Duration::from_millis(200),
            ..Settings::default()
        });
        agent
            .handle
            .import(sample_profile(), selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();
        agent.handle.connect(None).await.unwrap();
        let wireguard = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut initiation = vec![0; 148];
        initiation[0] = 1;

        let mut status = agent.handle.status();
        let stalled = timeout(WAIT, async {
            loop {
                wireguard.send_to(&initiation, frame).unwrap();
                let reconnecting = status.borrow_and_update().clone();
                if matches!(
                    reconnecting.connection,
                    ConnectionState::Reconnecting { .. }
                ) {
                    return reconnecting;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the one-way stream was reported");

        let stream = stalled
            .health
            .and_then(|health| health.tunnel)
            .unwrap()
            .stream;
        assert!(
            matches!(stream, StreamHealth::SendOnly { .. }),
            "{stream:?}"
        );
    }

    fn adapter_rules(entries: &[(&str, shared::AdapterRule)]) -> AdapterRules {
        let mut rules = AdapterRules::new();
        for (name, rule) in entries {
            rules.set(shared::AdapterRuleEntry::new(
                name.parse().unwrap(),
                *rule,
                None,
            ));
        }
        rules
    }

    fn carrier_of(status: &AgentStatus) -> Vec<String> {
        status
            .adapters
            .iter()
            .filter(|adapter| adapter.carries_tunnel && adapter.carries_direct)
            .map(|adapter| adapter.id.to_string())
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn test_without_an_os_source_the_status_knows_no_adapter() {
        let agent = Harness::imported(Profile::Full).await;

        assert!(agent.status().adapters.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn test_without_an_os_source_a_rule_is_kept_and_shown_for_an_adapter_not_present() {
        let agent = Harness::imported(Profile::Full).await;

        agent
            .handle
            .set_adapter_rules(adapter_rules(&[("{GONE}", shared::AdapterRule::Never)]))
            .await
            .unwrap();

        let adapters = agent.status().adapters;
        assert_eq!(adapters.len(), 1);
        assert!(!adapters[0].present);
        assert_eq!(adapters[0].rule, shared::AdapterRule::Never);
        assert!(carrier_of(&agent.status()).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn test_saved_adapter_rules_are_applied_at_resume_and_the_adapters_are_read() {
        let source = FakeSource::new(vec![wired("eth0", 100), wired("wlan0", 600)]);
        let agent = Harness::start_with(Settings::default(), Some(source));

        agent
            .handle
            .resume(Resumed {
                profile: None,
                hub: None,
                others: Vec::new(),
                selection: selection(Profile::Full, Exit::Reality),
                rules: RuleLists::new(),
                adapter_rules: adapter_rules(&[("eth0", shared::AdapterRule::Never)]),
                adapter_exceptions: AdapterExceptions::new(),
                connect: false,
                left: Left::default(),
                known: Known::default(),
                peers: BTreeMap::new(),
            })
            .await
            .unwrap();

        let status = agent.status();
        assert_eq!(carrier_of(&status), ["wlan0"]);
        let eth0 = status
            .adapters
            .iter()
            .find(|adapter| adapter.id.as_str() == "eth0")
            .unwrap();
        assert_eq!(eth0.skipped, Some(shared::AdapterSkip::Never));
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_rule_edit_moves_the_carrier_live_and_a_network_change_reads_the_adapters_again()
    {
        let source = FakeSource::new(vec![wired("eth0", 100)]);
        let agent = Harness::start_with(
            Settings {
                frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
                ..Settings::default()
            },
            Some(source.clone()),
        );
        agent
            .handle
            .import(sample_profile(), selection(Profile::Full, Exit::Reality))
            .await
            .unwrap();
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;
        assert_eq!(carrier_of(&agent.status()), ["eth0"]);

        source.set(vec![wired("eth0", 100), wired("wlan0", 600)]);
        agent
            .handle
            .set_adapter_rules(adapter_rules(&[("eth0", shared::AdapterRule::Never)]))
            .await
            .unwrap();
        assert!(
            carrier_of(&agent.status()).is_empty(),
            "eth0 is out by its rule and the new adapter is not read until the network changes"
        );
        agent.signal(Signal::NetworkChanged).await;
        sleep(SETTLED).await;

        assert_eq!(carrier_of(&agent.status()), ["wlan0"]);
        assert_eq!(agent.status().adapters.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_replaced_frame_binds_its_port_without_a_restart() {
        let port = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|socket| socket.local_addr())
            .unwrap()
            .port();
        let listen = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let upstream = Arc::new(FakeTransport::default()).upstream();
        let stall = Duration::from_secs(15);
        let mut frame = Frame::start(listen, stall, upstream.clone());
        for replacement in 0..20 {
            sleep(Duration::from_millis(100)).await;
            // As the agent replaces a stream: the new frame starts before the old one is dropped.
            let old = std::mem::replace(&mut frame, Frame::start(listen, stall, upstream.clone()));
            drop(old);
            sleep(Duration::from_millis(200)).await;
            assert_eq!(
                *frame.health.borrow(),
                ProcessHealth::Running { restarts_24h: 0 },
                "replacement {replacement} found the port still held"
            );
        }
    }
}
