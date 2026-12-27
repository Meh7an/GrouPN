//! The fake agent: the contract's `Agent` service over a scripted state.
//!
//! Connect, Disconnect, SetProfile, SetExit, PreviewBundle and ImportBundle work as the M1.2
//! contract describes them; the shell milestones need those. The admin calls play the server's
//! part (the `admin` module, M3.3) and change the sample LAN (M5.4) or the server settings
//! GetServerSettings reads (M5.4b). ListPeers and
//! ListServices answer from that LAN (the `lan` module, M5.2), which also holds the free
//! addresses, this device's address changes and its announced services (M5.3). The rule calls
//! keep real lists, with the rules file of the real agent (M5.5). The profile calls hold several
//! hubs (the `hubs` module, v0.3 M2.3): everything above is the selected one's. ListDevices answers
//! from every connected hub's LAN (v0.3 M3.5). The adapters applications prefer are kept, and shown
//! over the machine's adapters (the `exceptions` module, v0.3 M4.1).

pub(crate) mod exceptions;
pub(crate) mod hubs;

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use contract::{
    AgentError, BundleHub, BundleSummary, CONTRACT_REVISION, InOverlay, ServiceLevelChange,
    ServiceView, v1,
};
use shared::{
    AccessLevel, AdapterEnforcement, AdapterException, AdapterExceptions, AdapterId, AdapterRule,
    AdapterRuleEntry, AdapterRules, AdapterSkip, AdapterStatus, AddressLease, AdminAction,
    AgentStatus, AppEnforcement, AppId, AppPlatform, AppRuleStatus, ConnectionState, DomainMatch,
    Exit, HostNumber, LocalService, Overlay, Peer, PeerName, Profile, ProfileId, ProfileName,
    RULES_FILE_NAME, RouteState, Routes, RoutingRule, RuleCounts, RuleListKind, RuleLists,
    Selection, ServiceEntry, ServiceLevelOverride, ServiceSpec, Timestamp,
    api::{
        AddressChangeRequest, AdminChallengeRequest, ApiError, FreeAddresses, PeerList,
        SignedAdminAction, check_services,
    },
    peer_names::NameSupport,
    tunnel::Slot,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time,
};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

use self::exceptions::ExceptionFault;
use crate::{
    Scenario,
    admin::{self, Admin},
    console,
    health::{self, HealthMode},
    lan,
    lan::{Lan, NotOnLan, Probe},
};

/// How many status messages wait for a slow watcher before the agent waits for it.
const STATUS_BUFFER: usize = 16;

/// Builds a unary response from a result: `$ok` is the success case of the response's oneof. A
/// call whose refusal can name an address gives the `$overlay` it is in.
macro_rules! reply {
    ($response:ident, $oneof:ident, $ok:ident, $result:expr) => {
        reply!($response, $oneof, $ok, $result, Overlay::DEFAULT)
    };
    ($response:ident, $oneof:ident, $ok:ident, $result:expr, $overlay:expr) => {
        v1::$response {
            result: Some(match $result {
                Ok(value) => v1::$oneof::Result::$ok(value),
                Err(error) => v1::$oneof::Result::Error(
                    InOverlay::new(contract::Error::from(error), $overlay).into(),
                ),
            }),
        }
    };
}

/// How long the scripted steps take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timings {
    /// From Connect to connected, or to down when connecting fails.
    pub connect: Duration,
    /// How long a reconnect takes before the tunnel is back.
    pub reconnect: Duration,
    /// How long the flaky scenario stays up between drops.
    pub stay_up: Duration,
    /// How long the flaky scenario stays down.
    pub stay_down: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(2),
            reconnect: Duration::from_secs(3),
            stay_up: Duration::from_secs(10),
            stay_down: Duration::from_secs(6),
        }
    }
}

/// How the fake agent starts and behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub scenario: Scenario,
    /// Every connect ends down instead of connected.
    pub connect_fails: bool,
    pub timings: Timings,
    /// Prints each call and status change to stderr.
    pub log: bool,
}

/// A connection state the scripts and the console move to. Its times are taken when it
/// applies, and it uses the agent's current selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Off,
    Connecting,
    Connected,
    Reconnecting,
    Down,
}

/// An error the next call answers with instead of its result, set from the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// "A change is in progress".
    Busy,
    /// "The agent failed".
    Failure,
}

impl Fault {
    const fn error(self) -> AgentError {
        match self {
            Self::Busy => AgentError::Busy,
            Self::Failure => AgentError::AgentFailure,
        }
    }
}

/// Steps played one after another, each after its wait; then `repeat` in a loop, if any.
#[derive(Debug, Default)]
struct Script {
    steps: Vec<(Duration, Phase)>,
    repeat: Vec<(Duration, Phase)>,
}

#[derive(Debug)]
struct World {
    /// The selected hub's name and link; `None` before a profile is imported, as `device` is.
    hub: Option<hubs::Identity>,
    /// The hubs beside it.
    others: Vec<hubs::Other>,
    device: Option<BundleSummary>,
    selection: Option<Selection>,
    rules: RuleLists,
    connection: ConnectionState,
    fault: Option<Fault>,
    script: Option<JoinHandle<()>>,
    lan: Lan,
    local: Vec<LocalService>,
    /// This device's own levels for services other peers announce.
    level_overrides: Vec<ServiceLevelOverride>,
    /// Whether the status counts the services kept by pin.
    counts_services_kept: bool,
    /// How far the agent enforces application rules; like the real one's on an OS whose lookup
    /// is not there yet, it starts as "not yet".
    app_enforcement: AppEnforcement,
    /// The OS the fake plays, which decides the application rules it cannot enforce at all.
    app_platform: AppPlatform,
    /// Each list a caller was placed for, in order; the fake has no process to move.
    placed: Vec<RuleListKind>,
    /// The machine's adapters as the fake plays them, with the rules the status shows laid over
    /// them; the fake chooses nothing, so which one carries is as scripted.
    machine_adapters: Vec<AdapterStatus>,
    adapter_rules: AdapterRules,
    /// How far the agent says it enforces adapter rules; it starts as "not yet", as the real one
    /// does on an OS that reads no adapters.
    adapter_enforcement: AdapterEnforcement,
    /// When the services were last listed live: the time of the saved list.
    services_synced_at: Option<Timestamp>,
    health: HealthMode,
    /// Automatic updates: on or off, and when the last check ran.
    auto_update: bool,
    last_check: Option<Timestamp>,
    /// LAN direct as the user left it; `None` plays an agent from before it.
    lan_direct: Option<bool>,
    /// Whether it has ListDevices; without it, it plays an agent from before revision 27.
    lists_devices: bool,
    /// Which names of peers work here; `None` plays an agent from before them (revision 29).
    names: Option<NameSupport>,
    /// Whether the selected hub answers an admin's change.
    admin_answers: bool,
    /// The adapters that applications prefer.
    exceptions: AdapterExceptions,
    /// What is wrong with an adapter for the applications that prefer it.
    exception_faults: Vec<(AdapterId, ExceptionFault)>,
    /// Whether it knows adapter exceptions; without them, it plays an agent from before
    /// revision 28.
    has_exceptions: bool,
    /// Each application a caller was placed as, in order.
    placed_apps: Vec<AppId>,
}

impl World {
    /// Refuses an address change as the real agent does: it needs this device's own tunnel up in
    /// a profile that reaches the overlay.
    fn check_own_tunnel(&self) -> Result<(), AgentError> {
        match self.connection {
            state if state.selection().map(|s| s.profile) == Some(Profile::Internet) => {
                Err(AgentError::LanUnavailable {
                    profile: Profile::Internet,
                })
            }
            ConnectionState::Connected { .. } => Ok(()),
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => {
                Err(AgentError::Busy)
            }
            ConnectionState::Off | ConnectionState::Down { .. } => Err(AgentError::NotConnected),
        }
    }

    /// Shows this device on the fake LAN at its address with its announced services.
    fn place_device(&mut self) {
        let announced: Vec<ServiceSpec> = self
            .local
            .iter()
            .filter(|local| local.announced)
            .map(|local| local.service.clone())
            .collect();
        if let Some(device) = self.device.as_ref() {
            self.lan.place(&device.peer, &announced);
        }
    }

    /// Refuses a LAN call as the real agent does: live only while connected in `lan` or `full`.
    /// `internet` has no path to the server, off and down are not connected, and a tunnel that is
    /// coming up is busy. The call is never made on the physical network.
    fn check_lan(&self) -> Result<(), AgentError> {
        match (self.connection, self.connection.selection()) {
            (_, Some(selection)) if selection.profile == Profile::Internet => {
                Err(AgentError::LanUnavailable {
                    profile: Profile::Internet,
                })
            }
            (ConnectionState::Connected { .. }, _) => Ok(()),
            (ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. }, _) => {
                Err(AgentError::Busy)
            }
            _ => Err(AgentError::NotConnected),
        }
    }

    fn status(&self) -> AgentStatus {
        AgentStatus {
            connection: self.connection,
            selection: self.selection,
            exits: self
                .device
                .as_ref()
                .map(|device| device.exits.clone())
                .unwrap_or_default(),
            routes: routes(self.connection, self.selection, self.rules.counts()),
            rules: self.rules.counts(),
            services_kept: self.services_kept(),
            app_rules: self.app_rules(),
            adapters: self.adapters(),
            adapter_enforcement: self.adapter_enforcement,
            adapter_exceptions: self.adapter_exceptions(),
            address: self
                .device
                .as_ref()
                .map(|device| device.peer.address(device.overlay)),
            health: health::check(self.health, self.connection, Timestamp::now()),
            profiles: self.profiles(),
            max_profiles: u32::from(Slot::COUNT),
            lan_direct: self.lan_direct,
        }
    }

    /// The adapters with this device's rules laid over them, preferred ones first by priority as
    /// the real agent tries them, then an entry for each rule that names an adapter that is not
    /// present. A *never* rule leaves the adapter out and so carries nothing.
    fn adapters(&self) -> Vec<AdapterStatus> {
        let mut adapters: Vec<AdapterStatus> = self
            .machine_adapters
            .iter()
            .map(|adapter| {
                let rule = self.adapter_rules.rule_for(&adapter.id, None);
                let never = rule == AdapterRule::Never;
                AdapterStatus {
                    rule,
                    skipped: if never {
                        Some(AdapterSkip::Never)
                    } else {
                        adapter.skipped
                    },
                    carries_tunnel: adapter.carries_tunnel && !never,
                    carries_direct: adapter.carries_direct && !never,
                    ..adapter.clone()
                }
            })
            .collect();
        adapters.sort_by_key(|adapter| match adapter.rule {
            AdapterRule::Prefer { priority } => (0, priority.get()),
            AdapterRule::Automatic | AdapterRule::Never => (1, 0),
        });
        let mut absent: Vec<&AdapterId> = self
            .adapter_rules
            .entries()
            .iter()
            .filter(|entry| entry.profile().is_none())
            .map(AdapterRuleEntry::id)
            .filter(|id| {
                !self
                    .machine_adapters
                    .iter()
                    .any(|adapter| adapter.id == **id)
            })
            .collect();
        absent.sort();
        adapters.extend(absent.into_iter().map(|id| AdapterStatus {
            id: id.clone(),
            name: String::new(),
            kind: None,
            present: false,
            usable: false,
            rule: self.adapter_rules.rule_for(id, None),
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        }));
        adapters
    }

    /// The application rules as the real agent counts them: the *always* ones act while off and
    /// in the LAN profile, all of them in the Internet and Full profiles, and none while
    /// the rules are not enforced. A rule the OS can never enforce (Safari on macOS) is listed
    /// and acts never.
    fn app_rules(&self) -> AppRuleStatus {
        let platform = self.app_platform;
        let apps = self
            .rules
            .filtered(|entry| {
                !matches!(entry.rule, RoutingRule::App(app) if app.id().not_enforceable(platform))
            })
            .app_counts();
        let not_enforceable = [RuleListKind::Always, RuleListKind::Never]
            .into_iter()
            .flat_map(|kind| self.rules.list(kind))
            .filter_map(|rule| match rule {
                RoutingRule::App(app) if app.id().not_enforceable(platform) => {
                    Some(app.id().clone())
                }
                _ => None,
            })
            .collect();
        let everything = self
            .connection
            .selection()
            .is_some_and(|selection| selection.profile.uses_internet());
        let active = match (self.app_enforcement.is_enforced(), self.device.is_some()) {
            (true, true) if everything => apps.total(),
            (true, true) => apps.always,
            _ => 0,
        };
        AppRuleStatus {
            stored: self.rules.app_counts().total(),
            active,
            enforcement: self.app_enforcement,
            not_enforceable,
        }
    }

    /// How many services the tunnel keeps by pin, as the real agent counts them: the ones whose
    /// level is full while off, or internet or higher while connected in the internet profile.
    /// This device's own services are never kept.
    fn services_kept(&self) -> u32 {
        let Some(device) = self.device.as_ref().filter(|_| self.counts_services_kept) else {
            return 0;
        };
        let wanted = match self.connection.selection() {
            None => AccessLevel::Full,
            Some(selection) if selection.profile == Profile::Internet => AccessLevel::Internet,
            Some(_) => return 0,
        };
        let kept = self
            .lan
            .services()
            .services
            .into_iter()
            .filter(|entry| entry.peer != *device.peer.name())
            .filter(|entry| {
                let own = self.own_level(entry);
                own.map_or(entry.service.level, |(level, _)| level) >= wanted
            })
            .count();
        u32::try_from(kept).unwrap_or(u32::MAX)
    }

    /// This device's own level for a service, and whether it is for the selected hub alone: that
    /// one comes before a level for every hub.
    fn own_level(&self, entry: &ServiceEntry) -> Option<(AccessLevel, bool)> {
        let level = |profile: Option<ProfileId>| {
            self.level_overrides
                .iter()
                .find(|set| {
                    set.profile == profile
                        && set.peer == entry.peer
                        && same_service(set, &entry.service)
                })
                .map(|set| set.level)
        };
        self.selected_id()
            .and_then(|id| level(Some(id)))
            .map(|level| (level, true))
            .or_else(|| level(None).map(|level| (level, false)))
    }

    fn is_changing(&self) -> bool {
        matches!(
            self.connection,
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. }
        )
    }

    fn stop_script(&mut self) {
        if let Some(script) = self.script.take() {
            script.abort();
        }
    }
}

#[derive(Debug)]
struct Inner {
    world: Mutex<World>,
    status: watch::Sender<AgentStatus>,
    options: Options,
    admin: Mutex<Admin>,
}

/// The fake agent. Clones share one state.
#[derive(Debug, Clone)]
pub struct FakeAgent {
    inner: Arc<Inner>,
}

impl FakeAgent {
    /// Builds the agent in its scenario's state.
    ///
    /// # Panics
    /// When called outside a Tokio runtime with the flaky scenario, whose script starts at once.
    pub fn new(options: Options) -> Self {
        let scenario = options.scenario;
        let device = scenario.device();
        let selection = device.as_ref().map(|_| Selection {
            profile: Profile::Full,
            exit: Exit::Reality,
        });
        let health = scenario.health();
        let connection = match selection {
            Some(selection) if health == HealthMode::StaleStream => ConnectionState::Reconnecting {
                selection,
                since: Timestamp::now(),
                cause: Some(health.reconnect_cause()),
            },
            Some(selection) if scenario.starts_connected() => ConnectionState::Connected {
                selection,
                since: Timestamp::now(),
            },
            Some(_) | None => ConnectionState::Off,
        };
        let local = if device.is_some() {
            lan::sample_local()
        } else {
            Vec::new()
        };
        let services_synced_at = device.is_some().then(Timestamp::now);
        let hub = device
            .as_ref()
            .and_then(|device| device.hub.clone())
            .map(|hub| hubs::Identity::new(&hub, Slot::FIRST));
        let mut world = World {
            hub,
            others: Vec::new(),
            device,
            selection,
            rules: scenario.rules(),
            connection,
            fault: None,
            script: None,
            lan: Lan::sample(Timestamp::now()),
            local,
            level_overrides: Vec::new(),
            counts_services_kept: scenario.counts_services_kept(),
            app_enforcement: AppEnforcement::default(),
            app_platform: AppPlatform::current(),
            placed: Vec::new(),
            machine_adapters: Vec::new(),
            adapter_enforcement: AdapterEnforcement::default(),
            adapter_rules: AdapterRules::new(),
            services_synced_at,
            health,
            auto_update: true,
            last_check: None,
            lan_direct: Some(true),
            lists_devices: true,
            names: Some(NameSupport::Short),
            admin_answers: true,
            exceptions: AdapterExceptions::new(),
            exception_faults: Vec::new(),
            has_exceptions: true,
            placed_apps: Vec::new(),
        };
        world.place_device();
        let (status, _) = watch::channel(world.status());
        let agent = Self {
            inner: Arc::new(Inner {
                world: Mutex::new(world),
                status,
                options,
                admin: Mutex::new(Admin::default()),
            }),
        };
        if scenario.holds_several_hubs() {
            agent.start_with_sample_hubs();
        }
        if scenario.is_flaky() {
            let script = Script {
                steps: Vec::new(),
                repeat: agent.flaky_cycle(),
            };
            agent.run(&mut agent.world(), script);
        }
        agent
    }

    /// Accepts admin signatures from the OpenSSH public key `line`, as if it were on the
    /// server's admin list. Without one, every signature answers `KeyNotAdmin`.
    ///
    /// # Errors
    /// When `line` is not an OpenSSH public key.
    pub fn with_admin_key(self, line: &str) -> Result<Self, ssh_key::Error> {
        let key = ssh_key::PublicKey::from_openssh(line.trim())?;
        self.admin().set_key(key);
        Ok(self)
    }

    fn admin(&self) -> MutexGuard<'_, Admin> {
        self.inner
            .admin
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the current status.
    pub fn status(&self) -> AgentStatus {
        self.inner.status.borrow().clone()
    }

    /// Watches the status: the receiver sees every change, coalescing quick ones.
    pub fn subscribe(&self) -> watch::Receiver<AgentStatus> {
        self.inner.status.subscribe()
    }

    /// Moves the connection to `phase` at once, stopping any script.
    ///
    /// # Errors
    /// [`AgentError::NoProfile`] for any phase but off before a profile is imported.
    pub fn enter(&self, phase: Phase) -> Result<(), AgentError> {
        let mut world = self.world();
        if world.device.is_none() && phase != Phase::Off {
            return Err(AgentError::NoProfile);
        }
        world.stop_script();
        self.set(&mut world, phase);
        Ok(())
    }

    /// Makes the next unary call answer with `fault`'s error.
    pub fn set_fault(&self, fault: Fault) {
        self.world().fault = Some(fault);
    }

    /// Reports `mode`'s health from now on; the connection stays as it is.
    pub fn set_health(&self, mode: HealthMode) {
        let mut world = self.world();
        world.health = mode;
        self.publish(&world);
    }

    /// Forgets the profile, as on a device that never imported a bundle.
    pub fn reset(&self) {
        let mut world = self.world();
        world.stop_script();
        world.hub = None;
        world.others.clear();
        world.device = None;
        world.selection = None;
        world.connection = ConnectionState::Off;
        self.publish(&world);
    }

    /// Sets how far the agent says it enforces application rules.
    pub fn set_app_enforcement(&self, enforcement: AppEnforcement) {
        let mut world = self.world();
        world.app_enforcement = enforcement;
        self.publish(&world);
    }

    /// Sets the OS the fake plays, which decides which application rules it cannot enforce.
    pub fn set_app_platform(&self, platform: AppPlatform) {
        let mut world = self.world();
        world.app_platform = platform;
        self.publish(&world);
    }

    /// Sets how far the agent says it enforces adapter rules.
    pub fn set_adapter_enforcement(&self, enforcement: AdapterEnforcement) {
        let mut world = self.world();
        world.adapter_enforcement = enforcement;
        self.publish(&world);
    }

    /// Sets the adapters the machine has, as the OS would list them; the fake's adapter rules are
    /// laid over them in the status.
    pub fn set_adapters(&self, adapters: Vec<AdapterStatus>) {
        let mut world = self.world();
        world.machine_adapters = adapters;
        self.publish(&world);
    }

    /// Plays an agent with LAN direct on or off, or with `None` one from before it.
    pub fn set_lan_direct_as(&self, state: Option<bool>) {
        let mut world = self.world();
        world.lan_direct = state;
        self.publish(&world);
    }

    /// Each list a caller was placed for, oldest first.
    pub fn placed(&self) -> Vec<RuleListKind> {
        self.world().placed.clone()
    }

    /// Replaces the lists with `always-N.example` and `never-N.example` rules, as many as
    /// `counts` asks for.
    pub fn set_rules(&self, counts: RuleCounts) {
        let mut file = String::from("[always]\n");
        for number in 1..=counts.always {
            file.push_str(&format!("always-{number}.example\n"));
        }
        file.push_str("[never]\n");
        for number in 1..=counts.never {
            file.push_str(&format!("never-{number}.example\n"));
        }
        let mut world = self.world();
        world.rules = RuleLists::new();
        world.rules.import(file.as_bytes());
        self.publish(&world);
    }

    /// Offers the CDN exit route, or takes it away. Taking it away moves a selection that uses
    /// it back to REALITY.
    ///
    /// # Errors
    /// [`AgentError::NoProfile`] before a profile is imported.
    pub fn set_cdn(&self, offered: bool) -> Result<(), AgentError> {
        let mut world = self.world();
        let device = world.device.as_mut().ok_or(AgentError::NoProfile)?;
        device.exits.retain(|exit| *exit != Exit::Cdn);
        if offered {
            device.exits.push(Exit::Cdn);
        } else if let Some(selection) = world.selection.as_mut() {
            selection.exit = Exit::Reality;
        }
        self.publish(&world);
        Ok(())
    }

    /// Brings a peer on the fake LAN online, or takes it offline; `office/nas-04` names one of
    /// another hub.
    ///
    /// # Errors
    /// [`NotOnLan`] for a peer the LAN does not hold.
    pub fn set_online(&self, peer: &str, online: bool) -> Result<(), NotOnLan> {
        let mut world = self.world();
        let (lan, name) = world.place(peer)?;
        lan.set_online(name, online, Timestamp::now())?;
        self.publish(&world);
        Ok(())
    }

    /// Sets what the hub's last probe of a service found.
    ///
    /// # Errors
    /// [`NotOnLan`] when `peer` announces nothing on `port`.
    pub fn set_reachability(&self, peer: &str, port: u16, probe: Probe) -> Result<(), NotOnLan> {
        self.world()
            .lan
            .set_reachability(peer, port, probe, Timestamp::now())
    }

    /// Fills the fake LAN with the sample peers and services, or empties it (`false`) down to
    /// this device alone.
    pub fn set_sample_lan(&self, sample: bool) {
        let now = Timestamp::now();
        let mut world = self.world();
        world.lan = if sample {
            Lan::sample(now)
        } else {
            Lan::empty(now)
        };
        world.place_device();
    }

    /// Fills this device's services with the design's sample, or empties them (`false`).
    pub fn set_sample_local(&self, sample: bool) {
        let mut world = self.world();
        world.local = if sample {
            lan::sample_local()
        } else {
            Vec::new()
        };
        world.place_device();
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.inner
            .world
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Locks the state for a call, answering a pending fault first.
    fn begin(&self) -> Result<MutexGuard<'_, World>, AgentError> {
        let mut world = self.world();
        match world.fault.take() {
            Some(fault) => Err(fault.error()),
            None => Ok(world),
        }
    }

    fn publish(&self, world: &World) {
        let status = world.status();
        if self.inner.options.log {
            eprintln!("status: {}", console::describe(&status));
        }
        self.inner.status.send_replace(status);
    }

    fn set(&self, world: &mut World, phase: Phase) {
        let now = Timestamp::now();
        world.connection = match (phase, world.selection) {
            (Phase::Off, _) | (_, None) => ConnectionState::Off,
            (Phase::Connecting, Some(selection)) => ConnectionState::Connecting { selection },
            (Phase::Connected, Some(selection)) => ConnectionState::Connected {
                selection,
                since: now,
            },
            (Phase::Reconnecting, Some(selection)) => ConnectionState::Reconnecting {
                selection,
                since: now,
                cause: Some(world.health.reconnect_cause()),
            },
            (Phase::Down, Some(selection)) => ConnectionState::Down {
                selection,
                since: now,
            },
        };
        self.publish(world);
    }

    /// Replaces the running script with `script`.
    fn run(&self, world: &mut World, script: Script) {
        world.stop_script();
        let agent = self.clone();
        world.script = Some(tokio::spawn(async move {
            let steps = script.steps.iter().chain(script.repeat.iter().cycle());
            for &(wait, phase) in steps {
                time::sleep(wait).await;
                let mut world = agent.world();
                agent.set(&mut world, phase);
            }
        }));
    }

    fn flaky_cycle(&self) -> Vec<(Duration, Phase)> {
        let timings = self.inner.options.timings;
        vec![
            (timings.stay_up, Phase::Reconnecting),
            (timings.reconnect, Phase::Connected),
            (timings.stay_up, Phase::Down),
            (timings.stay_down, Phase::Reconnecting),
            (timings.reconnect, Phase::Connected),
        ]
    }

    /// Enters connecting now and plays the rest of the connect.
    fn start_connecting(&self, world: &mut World) {
        let options = self.inner.options;
        world.yield_overlay();
        self.set(world, Phase::Connecting);
        let answers = world.hub.as_ref().is_none_or(|hub| hub.answers);
        let script = if options.connect_fails || !answers {
            Script {
                steps: vec![(options.timings.connect, Phase::Down)],
                repeat: Vec::new(),
            }
        } else {
            Script {
                steps: vec![(options.timings.connect, Phase::Connected)],
                repeat: if options.scenario.is_flaky() {
                    self.flaky_cycle()
                } else {
                    Vec::new()
                },
            }
        };
        self.run(world, script);
    }

    fn connect_with(&self, selection: Option<Selection>) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let device = world.device.as_ref().ok_or(AgentError::NoProfile)?;
        if let Some(selection) = selection
            && !device.exits.contains(&selection.exit)
        {
            return Err(AgentError::ExitUnavailable {
                exit: selection.exit,
            });
        }
        if world.is_changing() {
            return Err(AgentError::Busy);
        }
        let changed = selection.is_some_and(|selection| world.selection != Some(selection));
        if let Some(selection) = selection {
            world.selection = Some(selection);
        }
        let connected = matches!(world.connection, ConnectionState::Connected { .. });
        if !connected || changed {
            self.start_connecting(&mut world);
        }
        Ok(())
    }

    fn disconnect_now(&self) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        world.stop_script();
        self.set(&mut world, Phase::Off);
        Ok(())
    }

    /// Changes the selection the way SetProfile and SetExit do: while up or down the tunnel
    /// restarts with it; while off it is what the next connect uses.
    fn change_selection(
        &self,
        change: impl FnOnce(&mut Selection),
        exit_check: Option<Exit>,
    ) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let device = world.device.as_ref().ok_or(AgentError::NoProfile)?;
        if let Some(exit) = exit_check
            && !device.exits.contains(&exit)
        {
            return Err(AgentError::ExitUnavailable { exit });
        }
        if world.is_changing() {
            return Err(AgentError::Busy);
        }
        let selection = world.selection.as_mut().ok_or(AgentError::NoProfile)?;
        change(selection);
        if matches!(world.connection, ConnectionState::Off) {
            self.publish(&world);
        } else {
            self.start_connecting(&mut world);
        }
        Ok(())
    }

    fn preview(&self, bundle: &[u8]) -> Result<v1::BundleSummary, AgentError> {
        let world = self.begin()?;
        let mut summary = crate::bundle::read(bundle)?;
        summary.hub = summary.hub.map(|hub| world.bundle_hub(&hub));
        Ok(summary.into())
    }

    fn import(&self, bundle: &[u8], start: hubs::Start) -> Result<v1::BundleSummary, AgentError> {
        let mut world = self.begin()?;
        let mut summary = crate::bundle::read(bundle)?;
        let hub = summary
            .hub
            .as_ref()
            .map(|hub| world.bundle_hub(hub))
            .ok_or(AgentError::BundleNotRecognized)?;
        if world.selected_id().is_some_and(|id| id != hub.id) {
            self.import_other(&mut world, summary.clone(), &hub, start)?;
        } else {
            if world.is_changing() {
                return Err(AgentError::Busy);
            }
            self.import_selected(&mut world, summary.clone(), &hub, start);
        }
        let name = world.bundle_hub(&hub).name;
        summary.hub = Some(BundleHub { name, ..hub });
        Ok(summary.into())
    }

    /// Takes the first bundle, or one from the selected hub, which starts off as the real agent
    /// leaves it unless the import connects.
    fn import_selected(
        &self,
        world: &mut World,
        device: BundleSummary,
        hub: &BundleHub,
        start: hubs::Start,
    ) {
        world.stop_script();
        world.name_selected(hub, start.name);
        world.device = Some(device);
        world.place_device();
        world.selection = Some(Selection {
            profile: start.profile,
            exit: Exit::Reality,
        });
        if start.connect {
            self.start_connecting(world);
        } else {
            self.set(world, Phase::Off);
        }
    }

    fn peers(&self) -> Result<PeerList, AgentError> {
        let world = self.begin()?;
        world.check_lan()?;
        Ok(world.lan.peers(Timestamp::now()))
    }

    /// The services, and when the list is the saved one. Connected in `lan` or `full` the list
    /// is live and refreshes the saved one; otherwise the saved list answers, as the real agent
    /// does, with the time of the sync it came from: unset, and empty, before any profile.
    fn services(&self) -> Result<(Vec<ServiceView>, Option<Timestamp>), AgentError> {
        let mut world = self.begin()?;
        let live = world.check_lan().is_ok();
        if live {
            world.services_synced_at = Some(Timestamp::now());
        }
        let never_synced = world.services_synced_at.is_none();
        let (entries, as_of) = if world.device.is_none() || never_synced {
            (Vec::new(), None)
        } else {
            let as_of = if live { None } else { world.services_synced_at };
            (world.lan.services().services, as_of)
        };
        let views = entries
            .into_iter()
            .map(|entry| {
                let own = world.own_level(&entry);
                ServiceView {
                    entry,
                    local_level: own.map(|(level, _)| level),
                    local_level_for_profile: own.is_some_and(|(_, for_profile)| for_profile),
                }
            })
            .collect();
        Ok((views, as_of))
    }

    /// Sets or clears this device's level for a service on the fake LAN, as the real agent
    /// does for a service the hub lists.
    fn override_level(&self, change: ServiceLevelChange) -> Result<(), AgentError> {
        let mut world = self.begin()?;
        let profile = world.named_hub(change.profile.as_deref())?;
        let announced = world.lan.services().services.iter().any(|entry| {
            entry.peer == change.peer
                && entry.service.protocol == change.protocol
                && entry.service.port == change.port
        });
        if !announced {
            return Err(AgentError::ServiceNotFound {
                peer: change.peer,
                protocol: change.protocol,
                port: change.port,
            });
        }
        world.level_overrides.retain(|set| {
            set.profile != profile
                || set.peer != change.peer
                || set.protocol != change.protocol
                || set.port != change.port
        });
        if let Some(level) = change.level {
            world.level_overrides.push(ServiceLevelOverride {
                peer: change.peer,
                protocol: change.protocol,
                port: change.port,
                level,
                profile,
            });
        }
        self.publish(&world);
        Ok(())
    }

    fn free_addresses(&self) -> Result<FreeAddresses, AgentError> {
        let world = self.begin()?;
        world.check_lan()?;
        Ok(FreeAddresses {
            hosts: world.lan.free_hosts(),
        })
    }

    /// Moves this device to `host` as the real agent does: the hub's refusal first, then the
    /// tunnel brought up on the new address while the status stays connected, then the answer.
    async fn move_to(&self, host: HostNumber) -> Result<AddressLease, contract::Error> {
        let (name, moves) = self.check_move(host)?;
        if moves {
            time::sleep(self.inner.options.timings.reconnect).await;
        }
        let mut world = self.world();
        let device = world.device.as_mut().ok_or(AgentError::NoProfile)?;
        let peer = &device.peer;
        device.peer = Peer::new(
            peer.name().clone(),
            peer.kind(),
            host,
            peer.subnets().to_vec(),
        )?;
        world.place_device();
        self.publish(&world);
        Ok(AddressLease {
            peer: name,
            host,
            since: Timestamp::now(),
        })
    }

    /// Answers what the agent and the hub would refuse; otherwise this device's name and whether
    /// `host` differs from its address.
    fn check_move(&self, host: HostNumber) -> Result<(PeerName, bool), contract::Error> {
        let world = self.begin()?;
        world.check_own_tunnel()?;
        let device = world.device.as_ref().ok_or(AgentError::NoProfile)?;
        let name = device.peer.name();
        if let Some(by) = world.lan.used_by(host, name) {
            return Err(ApiError::AddressTaken {
                host,
                by: by.clone(),
            }
            .into());
        }
        Ok((name.clone(), device.peer.host() != host))
    }

    fn local_services(&self) -> Result<Vec<LocalService>, AgentError> {
        Ok(self.begin()?.local.clone())
    }

    /// Checks and keeps this device's services in any state, as the real agent saves them; the
    /// fake LAN shows the announced ones at once.
    fn save_local(
        &self,
        services: Vec<LocalService>,
    ) -> Result<Vec<LocalService>, contract::Error> {
        let mut world = self.begin()?;
        let specs: Vec<ServiceSpec> = services.iter().map(|local| local.service.clone()).collect();
        check_services(&specs)?;
        world.local.clone_from(&services);
        world.place_device();
        Ok(services)
    }

    /// Runs a change on a copy of the lists and keeps it only when it succeeds, as the real
    /// agent keeps its lists only once the router has them.
    fn change_rules<T>(
        &self,
        change: impl FnOnce(&mut RuleLists) -> Result<T, contract::Error>,
    ) -> Result<T, contract::Error> {
        let mut world = self.begin()?;
        let mut rules = world.rules.clone();
        let changed = change(&mut rules)?;
        world.rules = rules;
        self.publish(&world);
        Ok(changed)
    }

    /// Runs a change on a copy of the adapter rules and keeps it only when it succeeds.
    fn change_adapter_rules<T>(
        &self,
        change: impl FnOnce(&mut AdapterRules) -> Result<T, contract::Error>,
    ) -> Result<T, contract::Error> {
        let mut world = self.begin()?;
        let mut rules = world.adapter_rules.clone();
        let changed = change(&mut rules)?;
        world.adapter_rules = rules;
        self.publish(&world);
        Ok(changed)
    }

    /// Imports a rules file into the lists, the adapter rules and the adapter exceptions, as the
    /// real agent does; a dry run changes nothing.
    fn import_rules_file(
        &self,
        content: &[u8],
        dry_run: bool,
    ) -> Result<v1::RuleImport, contract::Error> {
        let mut world = self.begin()?;
        let mut rules = world.rules.clone();
        let mut adapter_rules = world.adapter_rules.clone();
        let mut import = rules.import_with(content, &world.names());
        let adapters = adapter_rules.import(content);
        let mut exceptions = world.exceptions.clone();
        let excepted = exceptions.import(content);
        import.skipped.extend(adapters.skipped);
        import.skipped.extend(excepted.skipped);
        import.skipped.sort_by_key(|skipped| skipped.line);
        if !dry_run {
            world.rules = rules;
            world.adapter_rules = adapter_rules;
            world.exceptions = exceptions;
            self.publish(&world);
        }
        Ok(contract::rule_import_to_proto(
            import,
            adapters.applied,
            excepted.applied,
        ))
    }

    /// Answers a placement of an application that has an adapter exception, as
    /// [`place`](Self::place) does for a list.
    fn place_app(&self, app: AppId) -> Result<Result<(), contract::PlaceRefusal>, contract::Error> {
        let mut world = self.begin()?;
        if !world.app_enforcement.is_enforced() {
            return Ok(Err(contract::PlaceRefusal::NotSupported));
        }
        if world.device.is_none() {
            return Err(AgentError::NoProfile.into());
        }
        let acts = world.adapter_enforcement.is_enforced() && world.exceptions.get(&app).is_some();
        if !acts {
            return Ok(Err(contract::PlaceRefusal::NoRule));
        }
        world.placed_apps.push(app);
        Ok(Ok(()))
    }

    /// Checks an admin's change as the agent and the server do before the challenge. A hub from
    /// before names set by hand is refused by the agent itself, in the real one's words.
    fn check_admin(&self, action: &AdminAction) -> Result<(), contract::Error> {
        let world = self.world();
        if !world.admin_answers {
            return Err(AgentError::ServerUnreachable.into());
        }
        if matches!(action, AdminAction::SetPeerNames { .. }) && !world.lan.takes_names() {
            let hub = world
                .hub
                .as_ref()
                .map_or_else(|| "this hub".to_owned(), |hub| hub.name.to_string());
            return Err(AgentError::ApplyFailed {
                detail: format!(
                    "{hub} is too old for names set by hand; update groupn-server on the hub first"
                ),
            }
            .into());
        }
        world.lan.check_admin(action)?;
        drop(world);
        Ok(self.admin().check(action)?)
    }

    /// Answers as an agent from before revision 28 does while the console has it play one.
    fn check_has_exceptions(&self) -> Result<(), Status> {
        if self.world().has_exceptions {
            Ok(())
        } else {
            Err(Status::unimplemented(
                "this agent knows no adapter exceptions",
            ))
        }
    }

    /// Answers a placement as the real agent does where it enforces by placing: it needs a
    /// profile and an application rule in the list that goes through the hub `via`, and an agent
    /// that enforces nothing yet places nothing.
    fn place(
        &self,
        list: RuleListKind,
        via: Option<ProfileId>,
    ) -> Result<Result<(), contract::PlaceRefusal>, contract::Error> {
        let mut world = self.begin()?;
        if !world.app_enforcement.is_enforced() {
            return Ok(Err(contract::PlaceRefusal::NotSupported));
        }
        if world.device.is_none() {
            return Err(AgentError::NoProfile.into());
        }
        let has_rule = world
            .rules
            .entries()
            .any(|entry| entry.list == list && entry.rule.is_app() && entry.via == via);
        if !has_rule {
            return Ok(Err(contract::PlaceRefusal::NoRule));
        }
        world.placed.push(list);
        Ok(Ok(()))
    }

    fn log<T, E: std::fmt::Display>(&self, call: &str, result: &Result<T, E>) {
        if !self.inner.options.log {
            return;
        }
        match result {
            Ok(_) => eprintln!("call: {call}: done"),
            Err(error) => eprintln!("call: {call}: refused, {error}"),
        }
    }
}

/// Refuses an adapter rule for a named profile, as the real agent does: every profile's sockets
/// use the same adapters.
fn refuse_profile(profile: Option<&str>) -> Result<(), Status> {
    match profile {
        Some(name) if !name.is_empty() => Err(Status::invalid_argument(
            "adapter rules are for every profile in this version: leave profile unset",
        )),
        _ => Ok(()),
    }
}

/// Refuses a hub for a rule on the *never* list, which goes direct and can name none.
fn check_rule_profile(profile: Option<&str>, list: RuleListKind) -> Result<(), Status> {
    let is_named = profile.is_some_and(|name| !name.is_empty());
    if is_named && list == RuleListKind::Never {
        return Err(Status::invalid_argument(
            "a never rule goes direct: only an always rule can name a profile",
        ));
    }
    Ok(())
}

/// Where each kind of traffic goes in a state: the fake's stand-in for M2.2's policy.
fn routes(connection: ConnectionState, selection: Option<Selection>, rules: RuleCounts) -> Routes {
    use RouteState::{Bypassed, Direct, Through, Unreachable, Waiting};

    let Some(profile) = connection.selection().or(selection).map(|s| s.profile) else {
        return Routes::default();
    };
    let overlay = profile.uses_overlay();
    let internet = profile.uses_internet();
    let (lan, internet, always) = match connection {
        ConnectionState::Off => (None, Direct, Through),
        ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => (
            overlay.then_some(Waiting),
            if internet { Waiting } else { Direct },
            Waiting,
        ),
        ConnectionState::Connected { .. } => (
            overlay.then_some(Through),
            if internet { Through } else { Direct },
            Through,
        ),
        ConnectionState::Down { .. } => (
            overlay.then_some(Unreachable),
            if internet { Waiting } else { Direct },
            Bypassed,
        ),
    };
    let connected = !matches!(connection, ConnectionState::Off);
    Routes {
        lan,
        internet: Some(internet),
        always: (rules.always > 0).then_some(always),
        never: (rules.never > 0 && connected).then_some(Direct),
    }
}

#[tonic::async_trait]
impl v1::agent_server::Agent for FakeAgent {
    type WatchStatusStream = ReceiverStream<Result<v1::WatchStatusResponse, Status>>;

    async fn get_agent_info(
        &self,
        _request: Request<v1::GetAgentInfoRequest>,
    ) -> Result<Response<v1::GetAgentInfoResponse>, Status> {
        let info = v1::AgentInfo {
            version: format!("{} (fake)", env!("CARGO_PKG_VERSION")),
            contract_revision: CONTRACT_REVISION,
        };
        Ok(Response::new(v1::GetAgentInfoResponse {
            result: Some(v1::get_agent_info_response::Result::Info(info)),
        }))
    }

    async fn watch_status(
        &self,
        _request: Request<v1::WatchStatusRequest>,
    ) -> Result<Response<Self::WatchStatusStream>, Status> {
        if self.inner.options.log {
            eprintln!("call: WatchStatus: streaming");
        }
        let mut statuses = self.subscribe();
        let (sender, receiver) = mpsc::channel(STATUS_BUFFER);
        tokio::spawn(async move {
            loop {
                let status = statuses.borrow_and_update().clone();
                let message = v1::WatchStatusResponse {
                    status: Some(status.into()),
                };
                // Either side ending ends the stream: the caller cancelled, or the agent stopped.
                if sender.send(Ok(message)).await.is_err() || statuses.changed().await.is_err() {
                    break;
                }
            }
        });
        Ok(Response::new(ReceiverStream::new(receiver)))
    }

    async fn connect(
        &self,
        request: Request<v1::ConnectRequest>,
    ) -> Result<Response<v1::ConnectResponse>, Status> {
        let selection = request
            .into_inner()
            .selection
            .map(Selection::try_from)
            .transpose()?;
        let result = self.connect_with(selection);
        self.log("Connect", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            ConnectResponse,
            connect_response,
            Done,
            result
        )))
    }

    async fn disconnect(
        &self,
        _request: Request<v1::DisconnectRequest>,
    ) -> Result<Response<v1::DisconnectResponse>, Status> {
        let result = self.disconnect_now();
        self.log("Disconnect", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            DisconnectResponse,
            disconnect_response,
            Done,
            result
        )))
    }

    async fn set_profile(
        &self,
        request: Request<v1::SetProfileRequest>,
    ) -> Result<Response<v1::SetProfileResponse>, Status> {
        let profile = Profile::try_from(request.into_inner().profile())?;
        let result = self.change_selection(|selection| selection.profile = profile, None);
        self.log("SetProfile", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            SetProfileResponse,
            set_profile_response,
            Done,
            result
        )))
    }

    async fn set_exit(
        &self,
        request: Request<v1::SetExitRequest>,
    ) -> Result<Response<v1::SetExitResponse>, Status> {
        let exit = Exit::try_from(request.into_inner().exit())?;
        let result = self.change_selection(|selection| selection.exit = exit, Some(exit));
        self.log("SetExit", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            SetExitResponse,
            set_exit_response,
            Done,
            result
        )))
    }

    async fn list_peers(
        &self,
        _request: Request<v1::ListPeersRequest>,
    ) -> Result<Response<v1::ListPeersResponse>, Status> {
        let result = self.peers();
        self.log("ListPeers", &result);
        let result = result.map(|list| v1::PeerList::from(InOverlay::new(list, self.overlay())));
        Ok(Response::new(reply!(
            ListPeersResponse,
            list_peers_response,
            Peers,
            result
        )))
    }

    async fn list_devices(
        &self,
        _request: Request<v1::ListDevicesRequest>,
    ) -> Result<Response<v1::ListDevicesResponse>, Status> {
        if !self.world().lists_devices {
            return Err(Status::unimplemented("this agent lists one hub's peers"));
        }
        let result = self.begin().map(|world| world.devices(Timestamp::now()));
        self.log("ListDevices", &result);
        let result = result.map(v1::DeviceList::from);
        Ok(Response::new(reply!(
            ListDevicesResponse,
            list_devices_response,
            Devices,
            result
        )))
    }

    async fn list_peer_names(
        &self,
        _request: Request<v1::ListPeerNamesRequest>,
    ) -> Result<Response<v1::ListPeerNamesResponse>, Status> {
        let Some(support) = self.world().names else {
            return Err(Status::unimplemented("this agent knows no names of peers"));
        };
        let result = self
            .begin()
            .map(|world| world.peer_names(support, Timestamp::now()));
        self.log("ListPeerNames", &result);
        let result = result.map(v1::PeerNameList::from);
        Ok(Response::new(reply!(
            ListPeerNamesResponse,
            list_peer_names_response,
            Names,
            result
        )))
    }

    async fn list_services(
        &self,
        _request: Request<v1::ListServicesRequest>,
    ) -> Result<Response<v1::ListServicesResponse>, Status> {
        let result = self.services();
        self.log("ListServices", &result);
        let result = result.map(|(views, as_of)| contract::service_list_to_proto(views, as_of));
        Ok(Response::new(reply!(
            ListServicesResponse,
            list_services_response,
            Services,
            result
        )))
    }

    async fn list_free_addresses(
        &self,
        _request: Request<v1::ListFreeAddressesRequest>,
    ) -> Result<Response<v1::ListFreeAddressesResponse>, Status> {
        let result = self.free_addresses();
        self.log("ListFreeAddresses", &result);
        let result =
            result.map(|free| v1::FreeAddresses::from(InOverlay::new(free, self.overlay())));
        Ok(Response::new(reply!(
            ListFreeAddressesResponse,
            list_free_addresses_response,
            Free,
            result
        )))
    }

    async fn request_address(
        &self,
        request: Request<v1::RequestAddressRequest>,
    ) -> Result<Response<v1::RequestAddressResponse>, Status> {
        let request = AddressChangeRequest::try_from(request.into_inner())?;
        let result = self.move_to(request.host).await;
        self.log("RequestAddress", &result);
        let overlay = self.overlay();
        let result = result.map(|lease| v1::AddressLease::from(InOverlay::new(lease, overlay)));
        Ok(Response::new(reply!(
            RequestAddressResponse,
            request_address_response,
            Lease,
            result,
            overlay
        )))
    }

    async fn list_local_services(
        &self,
        _request: Request<v1::ListLocalServicesRequest>,
    ) -> Result<Response<v1::ListLocalServicesResponse>, Status> {
        let result = self.local_services();
        self.log("ListLocalServices", &result);
        let result = result.map(v1::LocalServiceList::from);
        Ok(Response::new(reply!(
            ListLocalServicesResponse,
            list_local_services_response,
            Services,
            result
        )))
    }

    async fn set_local_services(
        &self,
        request: Request<v1::SetLocalServicesRequest>,
    ) -> Result<Response<v1::SetLocalServicesResponse>, Status> {
        let services = request
            .into_inner()
            .services
            .into_iter()
            .map(LocalService::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let result = self.save_local(services);
        self.log("SetLocalServices", &result);
        let result = result.map(v1::LocalServiceList::from);
        Ok(Response::new(reply!(
            SetLocalServicesResponse,
            set_local_services_response,
            Services,
            result
        )))
    }

    async fn list_rules(
        &self,
        _request: Request<v1::ListRulesRequest>,
    ) -> Result<Response<v1::ListRulesResponse>, Status> {
        let result = self
            .begin()
            .map(|world| v1::RuleLists::from(world.rules.clone()));
        self.log("ListRules", &result);
        Ok(Response::new(reply!(
            ListRulesResponse,
            list_rules_response,
            Rules,
            result
        )))
    }

    async fn add_rule(
        &self,
        request: Request<v1::AddRuleRequest>,
    ) -> Result<Response<v1::AddRuleResponse>, Status> {
        let request = request.into_inner();
        let list = RuleListKind::try_from(request.list())?;
        let domain_match = DomainMatch::try_from(request.domain_match()).unwrap_or_default();
        check_rule_profile(request.profile.as_deref(), list)?;
        let result = self.named_hub(request.profile.as_deref()).and_then(|via| {
            self.change_rules(|rules| {
                let rule = RoutingRule::parse(&request.value, domain_match)?;
                rules.add(list, rule.clone())?;
                rules.set_via(&rule, via);
                Ok(contract::rule_to_proto(rule, via))
            })
        });
        self.log("AddRule", &result);
        Ok(Response::new(reply!(
            AddRuleResponse,
            add_rule_response,
            Rule,
            result
        )))
    }

    async fn update_rule(
        &self,
        request: Request<v1::UpdateRuleRequest>,
    ) -> Result<Response<v1::UpdateRuleResponse>, Status> {
        let request = request.into_inner();
        let list = RuleListKind::try_from(request.list())?;
        let domain_match = DomainMatch::try_from(request.domain_match()).unwrap_or_default();
        check_rule_profile(request.profile.as_deref(), list)?;
        let old = RoutingRule::try_from(request.rule.ok_or(contract::MappingError::Missing {
            field: "UpdateRuleRequest.rule",
        })?)?;
        let result = self.named_hub(request.profile.as_deref()).and_then(|via| {
            self.change_rules(|rules| {
                let new = RoutingRule::parse(&request.value, domain_match)?;
                rules
                    .replace(&old, list, new.clone())
                    .ok_or_else(|| AgentError::RuleNotFound { rule: old.clone() })??;
                if request.profile.is_some() {
                    rules.set_via(&new, via);
                }
                let via = rules.via(&new);
                Ok(contract::rule_to_proto(new, via))
            })
        });
        self.log("UpdateRule", &result);
        Ok(Response::new(reply!(
            UpdateRuleResponse,
            update_rule_response,
            Rule,
            result
        )))
    }

    async fn remove_rule(
        &self,
        request: Request<v1::RemoveRuleRequest>,
    ) -> Result<Response<v1::RemoveRuleResponse>, Status> {
        let old = RoutingRule::try_from(request.into_inner().rule.ok_or(
            contract::MappingError::Missing {
                field: "RemoveRuleRequest.rule",
            },
        )?)?;
        let result = self.change_rules(|rules| {
            let list = rules
                .remove(&old)
                .ok_or_else(|| AgentError::RuleNotFound { rule: old.clone() })?;
            Ok(i32::from(v1::RuleList::from(list)))
        });
        self.log("RemoveRule", &result);
        Ok(Response::new(reply!(
            RemoveRuleResponse,
            remove_rule_response,
            RemovedFrom,
            result
        )))
    }

    async fn import_rules(
        &self,
        request: Request<v1::ImportRulesRequest>,
    ) -> Result<Response<v1::ImportRulesResponse>, Status> {
        let request = request.into_inner();
        let result = self.import_rules_file(&request.content, request.dry_run);
        self.log("ImportRules", &result);
        Ok(Response::new(reply!(
            ImportRulesResponse,
            import_rules_response,
            Report,
            result
        )))
    }

    async fn export_rules(
        &self,
        _request: Request<v1::ExportRulesRequest>,
    ) -> Result<Response<v1::ExportRulesResponse>, Status> {
        let result = self.begin().map(|world| v1::ExportedFile {
            name: RULES_FILE_NAME.to_owned(),
            content: world
                .rules
                .to_rules_file_with(&world.adapter_rules, &world.exceptions, &world.names())
                .into_bytes(),
        });
        self.log("ExportRules", &result);
        Ok(Response::new(reply!(
            ExportRulesResponse,
            export_rules_response,
            File,
            result
        )))
    }

    async fn preview_bundle(
        &self,
        request: Request<v1::PreviewBundleRequest>,
    ) -> Result<Response<v1::PreviewBundleResponse>, Status> {
        let result = self.preview(&request.into_inner().bundle);
        self.log("PreviewBundle", &result);
        Ok(Response::new(reply!(
            PreviewBundleResponse,
            preview_bundle_response,
            Summary,
            result
        )))
    }

    async fn import_bundle(
        &self,
        request: Request<v1::ImportBundleRequest>,
    ) -> Result<Response<v1::ImportBundleResponse>, Status> {
        let request = request.into_inner();
        let profile = Profile::try_from(request.start_profile())?;
        let name = request
            .name
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(str::parse::<ProfileName>)
            .transpose();
        let result = name.map_err(contract::Error::from).and_then(|name| {
            let start = hubs::Start {
                profile,
                connect: request.connect,
                name,
            };
            Ok(self.import(&request.bundle, start)?)
        });
        self.log("ImportBundle", &result);
        Ok(Response::new(reply!(
            ImportBundleResponse,
            import_bundle_response,
            Summary,
            result
        )))
    }

    async fn create_admin_challenge(
        &self,
        request: Request<v1::CreateAdminChallengeRequest>,
    ) -> Result<Response<v1::CreateAdminChallengeResponse>, Status> {
        let request = AdminChallengeRequest::try_from(request.into_inner())?;
        let checked = self.check_admin(&request.action);
        let overlay = self.overlay();
        let result = checked
            .map(|()| InOverlay::new(self.admin().challenge(request.action), overlay).into());
        self.log("CreateAdminChallenge", &result);
        Ok(Response::new(reply!(
            CreateAdminChallengeResponse,
            create_admin_challenge_response,
            Challenge,
            result,
            overlay
        )))
    }

    async fn run_admin_action(
        &self,
        request: Request<v1::RunAdminActionRequest>,
    ) -> Result<Response<v1::RunAdminActionResponse>, Status> {
        let signed = SignedAdminAction::try_from(request.into_inner())?;
        let result = self.admin().run(&signed, |action| {
            let mut world = self.world();
            let kind = match action {
                AdminAction::ExportBundle { name } => Some(world.lan.peer(name)?.kind()),
                _ => None,
            };
            world.lan.apply_admin(action)?;
            Ok(admin::outcome_of(action, kind))
        });
        self.log("RunAdminAction", &result);
        Ok(Response::new(reply!(
            RunAdminActionResponse,
            run_admin_action_response,
            Outcome,
            result,
            self.overlay()
        )))
    }

    async fn get_audit_log(
        &self,
        _request: Request<v1::GetAuditLogRequest>,
    ) -> Result<Response<v1::GetAuditLogResponse>, Status> {
        let result: Result<_, ApiError> =
            Ok(InOverlay::new(self.admin().log(), self.overlay()).into());
        self.log("GetAuditLog", &result);
        Ok(Response::new(reply!(
            GetAuditLogResponse,
            get_audit_log_response,
            Log,
            result
        )))
    }

    async fn get_server_settings(
        &self,
        _request: Request<v1::GetServerSettingsRequest>,
    ) -> Result<Response<v1::GetServerSettingsResponse>, Status> {
        let result: Result<_, ApiError> = Ok(self.admin().settings().into());
        self.log("GetServerSettings", &result);
        Ok(Response::new(reply!(
            GetServerSettingsResponse,
            get_server_settings_response,
            Settings,
            result
        )))
    }

    async fn export_diagnostics(
        &self,
        request: Request<v1::ExportDiagnosticsRequest>,
    ) -> Result<Response<v1::ExportDiagnosticsResponse>, Status> {
        let client = request.into_inner().client;
        let result = self
            .begin()
            .map(|world| health::report(&client, &world.status(), Timestamp::now()));
        self.log("ExportDiagnostics", &result);
        Ok(Response::new(reply!(
            ExportDiagnosticsResponse,
            export_diagnostics_response,
            Report,
            result
        )))
    }

    /// The fake is always the newest release: a check finds nothing to install.
    async fn get_updates(
        &self,
        _request: Request<v1::GetUpdatesRequest>,
    ) -> Result<Response<v1::GetUpdatesResponse>, Status> {
        let result = self.begin().map(|world| {
            let version = env!("CARGO_PKG_VERSION").to_owned();
            v1::Updates {
                enabled: world.auto_update,
                installed_version: version.clone(),
                latest_version: world.last_check.map(|_| version.clone()),
                last_check: world.last_check.map(|at| v1::UpdateOutcome {
                    at: Some(contract::timestamp_to_proto(at)),
                    result: v1::UpdateResult::UpToDate.into(),
                    version: Some(version.clone()),
                    detail: format!("GrouPN {version} is the newest release"),
                }),
                last_install: None,
            }
        });
        self.log("GetUpdates", &result);
        Ok(Response::new(reply!(
            GetUpdatesResponse,
            get_updates_response,
            Updates,
            result
        )))
    }

    async fn set_auto_update(
        &self,
        request: Request<v1::SetAutoUpdateRequest>,
    ) -> Result<Response<v1::SetAutoUpdateResponse>, Status> {
        let enabled = request.into_inner().enabled;
        let result = self.begin().map(|mut world| {
            world.auto_update = enabled;
            v1::Done {}
        });
        self.log("SetAutoUpdate", &result);
        Ok(Response::new(reply!(
            SetAutoUpdateResponse,
            set_auto_update_response,
            Done,
            result
        )))
    }

    async fn set_lan_direct(
        &self,
        request: Request<v1::SetLanDirectRequest>,
    ) -> Result<Response<v1::SetLanDirectResponse>, Status> {
        let enabled = request.into_inner().enabled;
        if self.world().lan_direct.is_none() {
            return Err(Status::unimplemented("this agent has no LAN direct"));
        }
        let result = self.begin().map(|mut world| {
            world.lan_direct = Some(enabled);
            self.publish(&world);
            v1::Done {}
        });
        self.log("SetLanDirect", &result);
        Ok(Response::new(reply!(
            SetLanDirectResponse,
            set_lan_direct_response,
            Done,
            result
        )))
    }

    async fn check_for_updates(
        &self,
        _request: Request<v1::CheckForUpdatesRequest>,
    ) -> Result<Response<v1::CheckForUpdatesResponse>, Status> {
        let result = self.begin().map(|mut world| {
            world.last_check = Some(Timestamp::now());
            v1::Done {}
        });
        self.log("CheckForUpdates", &result);
        Ok(Response::new(reply!(
            CheckForUpdatesResponse,
            check_for_updates_response,
            Done,
            result
        )))
    }

    async fn set_service_level(
        &self,
        request: Request<v1::SetServiceLevelRequest>,
    ) -> Result<Response<v1::SetServiceLevelResponse>, Status> {
        let change = ServiceLevelChange::try_from(request.into_inner())?;
        let result = self.override_level(change).map(|()| v1::Done {});
        self.log("SetServiceLevel", &result);
        Ok(Response::new(reply!(
            SetServiceLevelResponse,
            set_service_level_response,
            Done,
            result
        )))
    }

    async fn place_caller(
        &self,
        request: Request<v1::PlaceCallerRequest>,
    ) -> Result<Response<v1::PlaceCallerResponse>, Status> {
        use v1::place_caller_response::Result as Answer;

        let request = request.get_ref();
        let placed = match &request.app {
            Some(app) => app
                .parse()
                .map_err(contract::Error::from)
                .and_then(|app| self.place_app(app)),
            None => {
                let list = RuleListKind::try_from(request.list())?;
                check_rule_profile(request.profile.as_deref(), list)?;
                self.named_hub(request.profile.as_deref())
                    .and_then(|via| self.place(list, via))
            }
        };
        self.log("PlaceCaller", &placed);
        let answer = match placed {
            Ok(Ok(())) => Answer::Placed(v1::Done {}),
            Ok(Err(reason)) => Answer::Refused(v1::PlaceCallerRefused {
                reason: v1::PlaceRefusal::from(reason).into(),
            }),
            Err(error) => Answer::Error(InOverlay::new(error, self.overlay()).into()),
        };
        Ok(Response::new(v1::PlaceCallerResponse {
            result: Some(answer),
        }))
    }

    async fn list_adapter_rules(
        &self,
        _request: Request<v1::ListAdapterRulesRequest>,
    ) -> Result<Response<v1::ListAdapterRulesResponse>, Status> {
        let result = self
            .begin()
            .map(|world| v1::AdapterRules::from(world.adapter_rules.clone()));
        self.log("ListAdapterRules", &result);
        Ok(Response::new(reply!(
            ListAdapterRulesResponse,
            list_adapter_rules_response,
            Rules,
            result
        )))
    }

    async fn set_adapter_rule(
        &self,
        request: Request<v1::SetAdapterRuleRequest>,
    ) -> Result<Response<v1::SetAdapterRuleResponse>, Status> {
        let request = request.into_inner();
        refuse_profile(request.profile.as_deref())?;
        let rule = AdapterRule::try_from(request.rule.ok_or(contract::MappingError::Missing {
            field: "SetAdapterRuleRequest.rule",
        })?)?;
        if rule == AdapterRule::Automatic {
            return Err(Status::invalid_argument(
                "to make an adapter automatic, clear its rule",
            ));
        }
        let result = request
            .id
            .parse::<AdapterId>()
            .map_err(contract::Error::from)
            .and_then(|id| {
                self.change_adapter_rules(|rules| {
                    let entry = AdapterRuleEntry::new(id, rule, None);
                    rules.set(entry.clone());
                    Ok(v1::AdapterRuleEntry::from(entry))
                })
            });
        self.log("SetAdapterRule", &result);
        Ok(Response::new(reply!(
            SetAdapterRuleResponse,
            set_adapter_rule_response,
            Entry,
            result
        )))
    }

    async fn clear_adapter_rule(
        &self,
        request: Request<v1::ClearAdapterRuleRequest>,
    ) -> Result<Response<v1::ClearAdapterRuleResponse>, Status> {
        let request = request.into_inner();
        refuse_profile(request.profile.as_deref())?;
        let result = request
            .id
            .parse::<AdapterId>()
            .map_err(contract::Error::from)
            .and_then(|id| self.change_adapter_rules(|rules| Ok(rules.clear(&id, None))));
        self.log("ClearAdapterRule", &result);
        Ok(Response::new(reply!(
            ClearAdapterRuleResponse,
            clear_adapter_rule_response,
            Cleared,
            result
        )))
    }

    async fn list_adapter_exceptions(
        &self,
        _request: Request<v1::ListAdapterExceptionsRequest>,
    ) -> Result<Response<v1::ListAdapterExceptionsResponse>, Status> {
        self.check_has_exceptions()?;
        let result = self.exceptions();
        self.log("ListAdapterExceptions", &result);
        Ok(Response::new(reply!(
            ListAdapterExceptionsResponse,
            list_adapter_exceptions_response,
            Exceptions,
            result
        )))
    }

    async fn set_adapter_exception(
        &self,
        request: Request<v1::SetAdapterExceptionRequest>,
    ) -> Result<Response<v1::SetAdapterExceptionResponse>, Status> {
        self.check_has_exceptions()?;
        let asked = request
            .into_inner()
            .exception
            .ok_or(contract::MappingError::Missing {
                field: "SetAdapterExceptionRequest.exception",
            })?;
        let read = || -> Result<_, contract::Error> {
            let app: AppId = asked.app.parse()?;
            let adapters = asked.adapters.iter().map(|id| id.parse::<AdapterId>());
            Ok((app, adapters.collect::<Result<Vec<_>, _>>()?))
        };
        let result = match read() {
            Ok((app, adapters)) => {
                let exception = AdapterException::new(app, adapters).ok_or_else(|| {
                    Status::invalid_argument("an application prefers 1 to 4 adapters")
                })?;
                self.set_exception(exception)
            }
            Err(error) => Err(error),
        };
        self.log("SetAdapterException", &result);
        Ok(Response::new(reply!(
            SetAdapterExceptionResponse,
            set_adapter_exception_response,
            Exception,
            result
        )))
    }

    async fn clear_adapter_exception(
        &self,
        request: Request<v1::ClearAdapterExceptionRequest>,
    ) -> Result<Response<v1::ClearAdapterExceptionResponse>, Status> {
        self.check_has_exceptions()?;
        let result = request
            .into_inner()
            .app
            .parse::<AppId>()
            .map_err(contract::Error::from)
            .and_then(|app| self.clear_exception(&app));
        self.log("ClearAdapterException", &result);
        Ok(Response::new(reply!(
            ClearAdapterExceptionResponse,
            clear_adapter_exception_response,
            Cleared,
            result
        )))
    }

    async fn list_profiles(
        &self,
        _request: Request<v1::ListProfilesRequest>,
    ) -> Result<Response<v1::ListProfilesResponse>, Status> {
        let result = self.begin().map(|world| v1::ProfileList {
            profiles: world.profiles().into_iter().map(Into::into).collect(),
        });
        self.log("ListProfiles", &result);
        Ok(Response::new(reply!(
            ListProfilesResponse,
            list_profiles_response,
            Profiles,
            result
        )))
    }

    async fn connect_profile(
        &self,
        request: Request<v1::ConnectProfileRequest>,
    ) -> Result<Response<v1::ConnectProfileResponse>, Status> {
        let result = self.connect_hub(&request.into_inner().profile);
        self.log("ConnectProfile", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            ConnectProfileResponse,
            connect_profile_response,
            Done,
            result
        )))
    }

    async fn disconnect_profile(
        &self,
        request: Request<v1::DisconnectProfileRequest>,
    ) -> Result<Response<v1::DisconnectProfileResponse>, Status> {
        let result = self.disconnect_hub(&request.into_inner().profile);
        self.log("DisconnectProfile", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            DisconnectProfileResponse,
            disconnect_profile_response,
            Done,
            result
        )))
    }

    async fn select_profile(
        &self,
        request: Request<v1::SelectProfileRequest>,
    ) -> Result<Response<v1::SelectProfileResponse>, Status> {
        let result = self.select_hub(&request.into_inner().profile);
        self.log("SelectProfile", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            SelectProfileResponse,
            select_profile_response,
            Done,
            result
        )))
    }

    async fn rename_profile(
        &self,
        request: Request<v1::RenameProfileRequest>,
    ) -> Result<Response<v1::RenameProfileResponse>, Status> {
        let request = request.into_inner();
        let result = self
            .rename_hub(&request.profile, &request.name)
            .map(|name| name.to_string());
        self.log("RenameProfile", &result);
        Ok(Response::new(reply!(
            RenameProfileResponse,
            rename_profile_response,
            Name,
            result
        )))
    }

    async fn remove_profile(
        &self,
        request: Request<v1::RemoveProfileRequest>,
    ) -> Result<Response<v1::RemoveProfileResponse>, Status> {
        let result = self.remove_hub(&request.into_inner().profile);
        self.log("RemoveProfile", &result);
        let result = result.map(|()| v1::Done {});
        Ok(Response::new(reply!(
            RemoveProfileResponse,
            remove_profile_response,
            Done,
            result
        )))
    }
}

fn same_service(set: &ServiceLevelOverride, service: &ServiceSpec) -> bool {
    set.protocol == service.protocol && set.port == service.port
}

#[cfg(test)]
mod tests {
    use v1::agent_server::Agent;

    use super::*;

    const NODE: &[u8] = include_bytes!("../fixtures/laptop-07.groupn");
    const QUICK: Duration = Duration::from_millis(40);

    fn agent(scenario: Scenario, connect_fails: bool) -> FakeAgent {
        FakeAgent::new(Options {
            scenario,
            connect_fails,
            timings: Timings {
                connect: QUICK,
                reconnect: QUICK,
                stay_up: QUICK,
                stay_down: QUICK,
            },
            log: false,
        })
    }

    /// Waits for the next status whose connection matches, failing after a second.
    async fn wait_for(
        statuses: &mut watch::Receiver<AgentStatus>,
        wanted: fn(&ConnectionState) -> bool,
    ) -> AgentStatus {
        let found = time::timeout(
            Duration::from_secs(1),
            statuses.wait_for(|status| wanted(&status.connection)),
        );
        found.await.unwrap().unwrap().clone()
    }

    fn connect_result(response: v1::ConnectResponse) -> Result<(), contract::Error> {
        match response.result.unwrap() {
            v1::connect_response::Result::Done(_) => Ok(()),
            v1::connect_response::Result::Error(error) => Err(error.try_into().unwrap()),
        }
    }

    async fn connect(agent: &FakeAgent) -> Result<(), contract::Error> {
        let request = Request::new(v1::ConnectRequest { selection: None });
        connect_result(agent.connect(request).await.unwrap().into_inner())
    }

    #[tokio::test]
    async fn test_connect_without_profile_is_refused() {
        let agent = agent(Scenario::FirstRun, false);
        assert_eq!(connect(&agent).await, Err(AgentError::NoProfile.into()));
        assert_eq!(agent.status().selection, None);
        assert_eq!(agent.status().address, None);
    }

    #[tokio::test]
    async fn test_connect_goes_connecting_then_connected() {
        let agent = agent(Scenario::Ready, false);
        let mut statuses = agent.subscribe();
        connect(&agent).await.unwrap();
        assert!(matches!(
            agent.status().connection,
            ConnectionState::Connecting { .. }
        ));
        assert_eq!(connect(&agent).await, Err(AgentError::Busy.into()));
        let up = wait_for(&mut statuses, |c| {
            matches!(c, ConnectionState::Connected { .. })
        })
        .await;
        assert_eq!(up.routes.lan, Some(RouteState::Through));
        assert_eq!(up.routes.internet, Some(RouteState::Through));
    }

    #[tokio::test]
    async fn test_connect_fails_ends_down_with_always_rules_bypassed() {
        let agent = agent(Scenario::Rules, true);
        let mut statuses = agent.subscribe();
        connect(&agent).await.unwrap();
        let down = wait_for(&mut statuses, |c| matches!(c, ConnectionState::Down { .. })).await;
        assert_eq!(down.routes.always, Some(RouteState::Bypassed));
        assert_eq!(down.routes.lan, Some(RouteState::Unreachable));
        assert_eq!(down.routes.internet, Some(RouteState::Waiting));
    }

    #[tokio::test]
    async fn test_flaky_scenario_reconnects_and_goes_down() {
        let agent = agent(Scenario::Flaky, false);
        let mut statuses = agent.subscribe();
        wait_for(&mut statuses, |c| {
            matches!(c, ConnectionState::Reconnecting { .. })
        })
        .await;
        wait_for(&mut statuses, |c| matches!(c, ConnectionState::Down { .. })).await;
        wait_for(&mut statuses, |c| {
            matches!(c, ConnectionState::Connected { .. })
        })
        .await;
    }

    #[tokio::test]
    async fn test_fault_answers_the_next_call_only() {
        let agent = agent(Scenario::Ready, false);
        agent.set_fault(Fault::Failure);
        assert_eq!(connect(&agent).await, Err(AgentError::AgentFailure.into()));
        assert_eq!(connect(&agent).await, Ok(()));
    }

    #[tokio::test]
    async fn test_health_scenarios_and_the_console_change_the_reported_health() {
        use shared::{ProcessHealth, ReconnectCause};

        let looping = agent(Scenario::CrashLoop, false);
        let stale = agent(Scenario::StaleStream, false);

        let health = looping.status().health.unwrap();
        assert!(matches!(
            health.processes[0].health,
            ProcessHealth::CrashLoop { .. }
        ));
        assert!(matches!(
            stale.status().connection,
            ConnectionState::Reconnecting {
                cause: Some(ReconnectCause::Stream),
                ..
            }
        ));
        looping.set_health(HealthMode::Healthy);
        let health = looping.status().health.unwrap();
        assert!(matches!(
            health.processes[0].health,
            ProcessHealth::Running { .. }
        ));
    }

    #[tokio::test]
    async fn test_export_diagnostics_answers_a_sample_report() {
        let agent = agent(Scenario::Connected, false);
        let request = Request::new(v1::ExportDiagnosticsRequest {
            client: "GrouPN for tests".to_owned(),
        });

        let answer = agent
            .export_diagnostics(request)
            .await
            .unwrap()
            .into_inner();

        let Some(v1::export_diagnostics_response::Result::Report(report)) = answer.result else {
            panic!("no report");
        };
        assert!(report.text.contains("App         GrouPN for tests"));
        assert!(
            report
                .text
                .contains("connection  connected (full via reality)")
        );
        agent.set_fault(Fault::Busy);
        let request = Request::new(v1::ExportDiagnosticsRequest::default());
        let refused = agent
            .export_diagnostics(request)
            .await
            .unwrap()
            .into_inner();
        assert!(matches!(
            refused.result,
            Some(v1::export_diagnostics_response::Result::Error(_))
        ));
    }

    #[tokio::test]
    async fn test_disconnect_cancels_connecting() {
        let agent = agent(Scenario::Ready, false);
        connect(&agent).await.unwrap();
        let request = Request::new(v1::DisconnectRequest {});
        agent.disconnect(request).await.unwrap();
        time::sleep(QUICK * 3).await;
        assert_eq!(agent.status().connection, ConnectionState::Off);
    }

    #[tokio::test]
    async fn test_import_bundle_sets_profile_and_connects() {
        let agent = agent(Scenario::FirstRun, false);
        let mut statuses = agent.subscribe();
        let request = Request::new(v1::ImportBundleRequest {
            bundle: NODE.to_vec(),
            start_profile: v1::Profile::Lan.into(),
            connect: true,
            name: None,
        });
        let response = agent.import_bundle(request).await.unwrap().into_inner();
        assert!(matches!(
            response.result,
            Some(v1::import_bundle_response::Result::Summary(_))
        ));
        let up = wait_for(&mut statuses, |c| {
            matches!(c, ConnectionState::Connected { .. })
        })
        .await;
        assert_eq!(up.address.unwrap().to_string(), "10.66.0.21");
        assert_eq!(up.selection.unwrap().profile, Profile::Lan);
        assert_eq!(up.routes.internet, Some(RouteState::Direct));
    }

    #[tokio::test]
    async fn test_import_bundle_with_unspecified_profile_is_malformed() {
        let agent = agent(Scenario::FirstRun, false);
        let request = Request::new(v1::ImportBundleRequest {
            bundle: NODE.to_vec(),
            start_profile: v1::Profile::Unspecified.into(),
            connect: false,
            name: None,
        });
        let status = agent.import_bundle(request).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
    }

    #[tokio::test]
    async fn test_set_profile_while_connecting_is_busy() {
        let agent = agent(Scenario::Ready, false);
        connect(&agent).await.unwrap();
        let request = Request::new(v1::SetProfileRequest {
            profile: v1::Profile::Lan.into(),
        });
        let response = agent.set_profile(request).await.unwrap().into_inner();
        let Some(v1::set_profile_response::Result::Error(error)) = response.result else {
            panic!("expected an error");
        };
        let error: contract::Error = error.try_into().unwrap();
        assert_eq!(error, AgentError::Busy.into());
    }

    #[tokio::test]
    async fn test_set_cdn_offers_and_removes_the_exit_route() {
        let agent = agent(Scenario::Ready, false);
        agent.set_cdn(true).unwrap();
        assert_eq!(agent.status().exits, vec![Exit::Reality, Exit::Cdn]);
        agent.set_cdn(false).unwrap();
        assert_eq!(agent.status().exits, vec![Exit::Reality]);
    }

    async fn list_peers(agent: &FakeAgent) -> Result<v1::PeerList, contract::Error> {
        let request = Request::new(v1::ListPeersRequest {});
        match agent
            .list_peers(request)
            .await
            .unwrap()
            .into_inner()
            .result
            .unwrap()
        {
            v1::list_peers_response::Result::Peers(peers) => Ok(peers),
            v1::list_peers_response::Result::Error(error) => Err(error.try_into().unwrap()),
        }
    }

    #[tokio::test]
    async fn test_list_peers_while_connected_answers_the_sample_lan() {
        let agent = agent(Scenario::Connected, false);
        let peers = list_peers(&agent).await.unwrap();
        assert_eq!(peers.peers.len(), 6);
        agent.set_online("phone-05", false).unwrap();
        let peers = list_peers(&agent).await.unwrap();
        let phone = peers
            .peers
            .iter()
            .find(|status| status.peer.as_ref().unwrap().name == "phone-05")
            .unwrap();
        assert!(matches!(
            phone.presence.as_ref().unwrap().state,
            Some(v1::presence::State::Offline(_))
        ));
    }

    #[tokio::test]
    async fn test_list_peers_refuses_without_the_overlay() {
        let agent = agent(Scenario::Ready, false);
        assert_eq!(
            list_peers(&agent).await,
            Err(AgentError::NotConnected.into())
        );
        agent.enter(Phase::Connected).unwrap();
        let request = Request::new(v1::SetProfileRequest {
            profile: v1::Profile::Internet.into(),
        });
        agent.set_profile(request).await.unwrap();
        assert_eq!(
            list_peers(&agent).await,
            Err(AgentError::LanUnavailable {
                profile: Profile::Internet
            }
            .into())
        );
    }

    #[tokio::test]
    async fn test_list_services_follows_the_console() {
        let agent = agent(Scenario::Connected, false);
        agent
            .set_reachability("nas-04", 8080, Probe::Reachable)
            .unwrap();
        let request = Request::new(v1::ListServicesRequest {});
        let response = agent.list_services(request).await.unwrap().into_inner();
        let Some(v1::list_services_response::Result::Services(list)) = response.result else {
            panic!("expected the services");
        };
        let photos = list
            .services
            .iter()
            .find(|entry| entry.service.as_ref().unwrap().port == 8080)
            .unwrap();
        assert!(matches!(
            photos.reachability.as_ref().unwrap().state,
            Some(v1::reachability::State::Reachable(_))
        ));
        agent.set_sample_lan(false);
        let request = Request::new(v1::ListServicesRequest {});
        let response = agent.list_services(request).await.unwrap().into_inner();
        let Some(v1::list_services_response::Result::Services(list)) = response.result else {
            panic!("expected the services");
        };
        assert!(list.services.iter().all(|entry| entry.peer == "laptop-07"));
    }

    async fn set_level(
        agent: &FakeAgent,
        peer: &str,
        port: u32,
        level: Option<v1::AccessLevel>,
    ) -> Result<(), contract::Error> {
        let request = Request::new(v1::SetServiceLevelRequest {
            peer: peer.to_owned(),
            transport: v1::Transport::Tcp.into(),
            port,
            level: level.map(i32::from),
            profile: None,
        });
        let response = agent.set_service_level(request).await.unwrap();
        match response.into_inner().result.unwrap() {
            v1::set_service_level_response::Result::Done(_) => Ok(()),
            v1::set_service_level_response::Result::Error(error) => Err(error.try_into().unwrap()),
        }
    }

    async fn photos_levels(agent: &FakeAgent) -> (i32, Option<i32>, i32) {
        let request = Request::new(v1::ListServicesRequest {});
        let response = agent.list_services(request).await.unwrap().into_inner();
        let Some(v1::list_services_response::Result::Services(list)) = response.result else {
            panic!("expected the services");
        };
        let photos = list
            .services
            .into_iter()
            .find(|entry| entry.service.as_ref().unwrap().port == 8080)
            .unwrap();
        (
            photos.announced_level,
            photos.local_level,
            photos.effective_level,
        )
    }

    #[tokio::test]
    async fn test_set_service_level_overrides_and_clears_the_announced_level() {
        let agent = agent(Scenario::Connected, false);
        let lan = i32::from(v1::AccessLevel::Lan);
        let full = i32::from(v1::AccessLevel::Full);
        assert_eq!(photos_levels(&agent).await, (lan, None, lan));

        set_level(&agent, "nas-04", 8080, Some(v1::AccessLevel::Full))
            .await
            .unwrap();
        assert_eq!(photos_levels(&agent).await, (lan, Some(full), full));

        set_level(&agent, "nas-04", 8080, None).await.unwrap();
        assert_eq!(photos_levels(&agent).await, (lan, None, lan));
    }

    async fn services_list(agent: &FakeAgent) -> v1::ServiceList {
        let request = Request::new(v1::ListServicesRequest {});
        let response = agent.list_services(request).await.unwrap().into_inner();
        let Some(v1::list_services_response::Result::Services(list)) = response.result else {
            panic!("expected the services");
        };
        list
    }

    #[tokio::test]
    async fn test_services_are_live_when_connected_and_saved_otherwise() {
        let agent = agent(Scenario::Connected, false);
        let live = services_list(&agent).await;
        assert!(!live.services.is_empty());
        assert_eq!(live.as_of, None, "read from the server now");

        agent.enter(Phase::Off).unwrap();
        let saved = services_list(&agent).await;
        assert_eq!(saved.services.len(), live.services.len());
        assert!(saved.as_of.is_some(), "the list saved at the last sync");

        agent.enter(Phase::Connected).unwrap();
        let request = Request::new(v1::SetProfileRequest {
            profile: v1::Profile::Internet.into(),
        });
        agent.set_profile(request).await.unwrap();
        let saved = services_list(&agent).await;
        assert_eq!(saved.services.len(), live.services.len());
        assert!(saved.as_of.is_some());
    }

    #[tokio::test]
    async fn test_a_device_that_never_synced_has_an_empty_unstamped_list() {
        let agent = agent(Scenario::FirstRun, false);
        let list = services_list(&agent).await;
        assert!(list.services.is_empty());
        assert_eq!(list.as_of, None);
    }

    #[tokio::test]
    async fn test_kept_scenario_counts_the_services_kept_while_off() {
        let agent = agent(Scenario::Kept, false);
        let kept = |agent: &FakeAgent| agent.status().services_kept;
        assert_eq!(agent.status().connection, ConnectionState::Off);
        assert_eq!(kept(&agent), 1, "desk-01's SSH is announced at full");

        set_level(&agent, "nas-04", 445, Some(v1::AccessLevel::Full))
            .await
            .unwrap();
        assert_eq!(kept(&agent), 2);

        set_level(&agent, "desk-01", 22, Some(v1::AccessLevel::Internet))
            .await
            .unwrap();
        assert_eq!(kept(&agent), 1);

        let ready = self::agent(Scenario::Ready, false);
        assert_eq!(
            ready.status().services_kept,
            0,
            "other scenarios do not count"
        );
    }

    #[tokio::test]
    async fn test_set_service_level_refuses_a_profile_the_device_does_not_have() {
        let agent = agent(Scenario::Connected, false);
        let request = Request::new(v1::SetServiceLevelRequest {
            peer: "nas-04".to_owned(),
            transport: v1::Transport::Tcp.into(),
            port: 8080,
            level: Some(v1::AccessLevel::Full.into()),
            profile: Some("work".to_owned()),
        });
        let answer = agent.set_service_level(request).await.unwrap().into_inner();
        let Some(v1::set_service_level_response::Result::Error(error)) = answer.result else {
            panic!("the fake device has no such profile");
        };
        assert!(matches!(
            contract::Error::try_from(error).unwrap(),
            contract::Error::Agent(AgentError::ProfileNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn test_set_service_level_for_an_unknown_service_is_refused() {
        let agent = agent(Scenario::Connected, false);
        let refused = set_level(&agent, "nas-04", 9, Some(v1::AccessLevel::Full)).await;
        assert!(matches!(
            refused,
            Err(contract::Error::Agent(AgentError::ServiceNotFound { .. }))
        ));
    }

    async fn free_hosts(agent: &FakeAgent) -> Vec<u32> {
        let request = Request::new(v1::ListFreeAddressesRequest {});
        let response = agent.list_free_addresses(request).await.unwrap();
        match response.into_inner().result.unwrap() {
            v1::list_free_addresses_response::Result::Free(free) => {
                free.hosts.iter().map(|host| host.number).collect()
            }
            v1::list_free_addresses_response::Result::Error(error) => {
                panic!("expected the free addresses, got {error:?}")
            }
        }
    }

    async fn request_address(agent: &FakeAgent, host: u32) -> Result<u32, contract::Error> {
        let request = Request::new(v1::RequestAddressRequest { host });
        let response = agent.request_address(request).await.unwrap();
        match response.into_inner().result.unwrap() {
            v1::request_address_response::Result::Lease(lease) => Ok(lease.host.unwrap().number),
            v1::request_address_response::Result::Error(error) => Err(error.try_into().unwrap()),
        }
    }

    #[tokio::test]
    async fn test_free_addresses_leave_out_every_peer() {
        let agent = agent(Scenario::Connected, false);
        let free = free_hosts(&agent).await;
        assert_eq!(free.first(), Some(&2));
        assert!(!free.contains(&21));
        assert!(!free.contains(&22));
        assert_eq!(free.len(), 253 - 6);
    }

    #[tokio::test]
    async fn test_request_address_moves_the_device_and_its_services() {
        let agent = agent(Scenario::Connected, false);
        assert_eq!(request_address(&agent, 30).await, Ok(30));
        assert_eq!(agent.status().address.unwrap().to_string(), "10.66.0.30");
        assert!(matches!(
            agent.status().connection,
            ConnectionState::Connected { .. }
        ));
        let peers = list_peers(&agent).await.unwrap().peers;
        let me = peers
            .iter()
            .map(|status| status.peer.as_ref().unwrap())
            .find(|peer| peer.name == "laptop-07")
            .unwrap();
        assert_eq!(me.host.as_ref().unwrap().number, 30);
        let free = free_hosts(&agent).await;
        assert!(free.contains(&21));
        assert!(!free.contains(&30));
    }

    #[tokio::test]
    async fn test_request_address_taken_names_the_peer_using_it() {
        let agent = agent(Scenario::Connected, false);
        assert_eq!(
            request_address(&agent, 22).await,
            Err(ApiError::AddressTaken {
                host: HostNumber::new(22).unwrap(),
                by: "desk-01".parse().unwrap(),
            }
            .into())
        );
        assert_eq!(agent.status().address.unwrap().to_string(), "10.66.0.21");
    }

    #[tokio::test]
    async fn test_request_address_needs_the_tunnel_up_in_lan_or_full() {
        let agent = agent(Scenario::Ready, false);
        assert_eq!(
            request_address(&agent, 30).await,
            Err(AgentError::NotConnected.into())
        );
        connect(&agent).await.unwrap();
        assert_eq!(
            request_address(&agent, 30).await,
            Err(AgentError::Busy.into())
        );
        agent.enter(Phase::Connected).unwrap();
        let request = Request::new(v1::SetProfileRequest {
            profile: v1::Profile::Internet.into(),
        });
        agent.set_profile(request).await.unwrap();
        agent.enter(Phase::Connected).unwrap();
        assert_eq!(
            request_address(&agent, 30).await,
            Err(AgentError::LanUnavailable {
                profile: Profile::Internet
            }
            .into())
        );
    }

    #[tokio::test]
    async fn test_request_address_outside_the_pool_is_malformed() {
        let agent = agent(Scenario::Connected, false);
        let request = Request::new(v1::RequestAddressRequest { host: 255 });
        let status = agent.request_address(request).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
    }

    fn local(name: &str, transport: v1::Transport, port: u32, announced: bool) -> v1::LocalService {
        v1::LocalService {
            service: Some(v1::ServiceSpec {
                name: name.to_owned(),
                transport: transport.into(),
                port,
                level: v1::AccessLevel::Lan.into(),
            }),
            announced,
        }
    }

    async fn set_local(
        agent: &FakeAgent,
        services: Vec<v1::LocalService>,
    ) -> Result<Vec<v1::LocalService>, contract::Error> {
        let request = Request::new(v1::SetLocalServicesRequest { services });
        let response = agent.set_local_services(request).await.unwrap();
        match response.into_inner().result.unwrap() {
            v1::set_local_services_response::Result::Services(list) => Ok(list.services),
            v1::set_local_services_response::Result::Error(error) => Err(error.try_into().unwrap()),
        }
    }

    #[tokio::test]
    async fn test_local_services_are_kept_while_off_and_announced_on_the_lan() {
        let agent = agent(Scenario::Ready, false);
        let request = Request::new(v1::ListLocalServicesRequest {});
        let response = agent.list_local_services(request).await.unwrap();
        let Some(v1::list_local_services_response::Result::Services(list)) =
            response.into_inner().result
        else {
            panic!("expected the local services");
        };
        assert_eq!(list.services.len(), 2);
        let saved = set_local(
            &agent,
            vec![
                local("File share", v1::Transport::Tcp, 445, true),
                local("Notes", v1::Transport::Tcp, 8080, false),
            ],
        )
        .await
        .unwrap();
        assert_eq!(saved.len(), 2);
        agent.enter(Phase::Connected).unwrap();
        let request = Request::new(v1::ListServicesRequest {});
        let response = agent.list_services(request).await.unwrap().into_inner();
        let Some(v1::list_services_response::Result::Services(list)) = response.result else {
            panic!("expected the services");
        };
        let mine: Vec<u32> = list
            .services
            .iter()
            .filter(|entry| entry.peer == "laptop-07")
            .map(|entry| entry.service.as_ref().unwrap().port)
            .collect();
        assert_eq!(mine, vec![445]);
    }

    #[tokio::test]
    async fn test_set_local_services_refuses_a_port_listed_twice() {
        let agent = agent(Scenario::Ready, false);
        let refused = set_local(
            &agent,
            vec![
                local("File share", v1::Transport::Tcp, 445, true),
                local("Other share", v1::Transport::Tcp, 445, false),
            ],
        )
        .await;
        assert!(matches!(
            refused,
            Err(contract::Error::Server(ApiError::Invalid { .. }))
        ));
        let request = Request::new(v1::SetLocalServicesRequest {
            services: vec![local(" Padded", v1::Transport::Tcp, 80, true)],
        });
        let status = agent.set_local_services(request).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
    }

    async fn add_rule(agent: &FakeAgent, list: v1::RuleList, value: &str) -> v1::AddRuleResponse {
        let request = Request::new(v1::AddRuleRequest {
            list: list.into(),
            value: value.to_owned(),
            domain_match: v1::DomainMatch::WithSubdomains.into(),
            profile: None,
        });
        agent.add_rule(request).await.unwrap().into_inner()
    }

    #[tokio::test]
    async fn test_rules_change_the_lists_and_the_status_counts() {
        let agent = agent(Scenario::Rules, false);
        assert_eq!(agent.subscribe().borrow().rules.total(), 5);
        let added = add_rule(&agent, v1::RuleList::Never, "cdn.example.net").await;
        assert!(matches!(
            added.result,
            Some(v1::add_rule_response::Result::Rule(_))
        ));
        let twice = add_rule(&agent, v1::RuleList::Always, "example.com").await;
        assert!(matches!(
            twice.result,
            Some(v1::add_rule_response::Result::Error(_))
        ));
        let moved = agent
            .update_rule(Request::new(v1::UpdateRuleRequest {
                rule: Some(
                    RoutingRule::parse("example.com", DomainMatch::WithSubdomains)
                        .unwrap()
                        .into(),
                ),
                list: v1::RuleList::Never.into(),
                value: "example.com".to_owned(),
                domain_match: v1::DomainMatch::WithSubdomains.into(),
                profile: None,
            }))
            .await
            .unwrap()
            .into_inner();
        assert!(matches!(
            moved.result,
            Some(v1::update_rule_response::Result::Rule(_))
        ));
        let status = agent.subscribe().borrow().clone();
        assert_eq!(
            status.rules,
            RuleCounts {
                always: 2,
                never: 4
            }
        );
    }

    #[tokio::test]
    async fn test_rules_import_dry_run_changes_nothing_and_export_lists_them() {
        let agent = agent(Scenario::Ready, false);
        let import = |dry_run| {
            Request::new(v1::ImportRulesRequest {
                content: b"[always]\nexample.com\n[never]\nexample.com\n".to_vec(),
                dry_run,
            })
        };
        let preview = agent.import_rules(import(true)).await.unwrap().into_inner();
        let Some(v1::import_rules_response::Result::Report(preview)) = preview.result else {
            panic!("a dry run answers its report");
        };
        assert_eq!(preview.skipped.len(), 1);
        assert_eq!(agent.subscribe().borrow().rules.total(), 0);

        agent.import_rules(import(false)).await.unwrap();
        assert_eq!(agent.subscribe().borrow().rules.total(), 1);
        let exported = agent
            .export_rules(Request::new(v1::ExportRulesRequest {}))
            .await
            .unwrap()
            .into_inner();
        let Some(v1::export_rules_response::Result::File(file)) = exported.result else {
            panic!("rules exported");
        };
        assert!(
            String::from_utf8(file.content)
                .unwrap()
                .ends_with("[always]\nexample.com\n\n[never]\n")
        );
    }

    #[test]
    fn test_routes_off_with_rules_keeps_always_through() {
        let selection = Selection {
            profile: Profile::Full,
            exit: Exit::Reality,
        };
        let rules = RuleCounts {
            always: 3,
            never: 2,
        };
        let routes = routes(ConnectionState::Off, Some(selection), rules);
        assert_eq!(routes.always, Some(RouteState::Through));
        assert_eq!(routes.never, None);
        assert_eq!(routes.lan, None);
        assert_eq!(routes.internet, Some(RouteState::Direct));
    }

    #[test]
    fn test_routes_internet_profile_has_no_overlay() {
        let selection = Selection {
            profile: Profile::Internet,
            exit: Exit::Reality,
        };
        let connected = ConnectionState::Connected {
            selection,
            since: Timestamp::from_unix_seconds(1),
        };
        let routes = routes(connected, Some(selection), RuleCounts::default());
        assert_eq!(routes.lan, None);
        assert_eq!(routes.internet, Some(RouteState::Through));
        assert_eq!(routes.always, None);
    }

    #[test]
    fn test_routes_without_profile_are_empty() {
        let routes = routes(ConnectionState::Off, None, RuleCounts::default());
        assert_eq!(routes, Routes::default());
    }

    async fn add_rule_in_profile(
        agent: &FakeAgent,
        value: &str,
        profile: Option<&str>,
    ) -> Result<v1::AddRuleResponse, Status> {
        let request = v1::AddRuleRequest {
            list: v1::RuleList::Always.into(),
            value: value.to_owned(),
            domain_match: v1::DomainMatch::WithSubdomains.into(),
            profile: profile.map(str::to_owned),
        };
        agent
            .add_rule(Request::new(request))
            .await
            .map(Response::into_inner)
    }

    #[tokio::test]
    async fn test_application_rules_are_stored_listed_and_counted_but_not_enforced() {
        let agent = agent(Scenario::Ready, false);

        let added = add_rule(&agent, v1::RuleList::Always, "app:/usr/bin/firefox").await;
        let Some(v1::add_rule_response::Result::Rule(rule)) = added.result else {
            panic!("{added:?}");
        };
        assert!(matches!(rule.rule, Some(v1::routing_rule::Rule::App(_))));
        add_rule(&agent, v1::RuleList::Never, "app:com.apple.Safari").await;

        let status = agent.status();
        assert_eq!(
            status.rules,
            RuleCounts {
                always: 1,
                never: 1
            }
        );
        assert_eq!(status.app_rules.stored, 2);
        assert_eq!(status.app_rules.active, 0);
        assert_eq!(status.app_rules.enforcement, AppEnforcement::NotYet);
        assert_eq!(agent.world().rules.list(RuleListKind::Always).len(), 1);
    }

    #[tokio::test]
    async fn test_application_rules_act_as_the_enforcement_says() {
        let agent = agent(Scenario::Ready, false);
        add_rule(&agent, v1::RuleList::Always, "app:/a").await;
        add_rule(&agent, v1::RuleList::Never, "app:/b").await;

        agent.set_app_enforcement(AppEnforcement::BestEffort);
        let off = agent.status().app_rules;
        assert_eq!(
            (off.stored, off.active),
            (2, 1),
            "only the always one acts while off"
        );

        agent.enter(Phase::Connected).unwrap();
        let connected = agent.status().app_rules;
        assert_eq!(connected.enforcement, AppEnforcement::BestEffort);
        assert_eq!(connected.active, 2, "in Full the never rule acts too");
    }

    fn fake_adapter(name: &str, carries: bool) -> AdapterStatus {
        AdapterStatus {
            id: name.parse().unwrap(),
            name: name.to_owned(),
            kind: Some(shared::AdapterKind::Wired),
            present: true,
            usable: true,
            rule: AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: carries,
            carries_direct: carries,
        }
    }

    fn prefer(priority: u32) -> v1::AdapterRule {
        v1::AdapterRule {
            kind: v1::AdapterRuleKind::Prefer.into(),
            priority,
        }
    }

    async fn set_adapter_rule(
        agent: &FakeAgent,
        id: &str,
        rule: v1::AdapterRule,
    ) -> v1::SetAdapterRuleResponse {
        agent
            .set_adapter_rule(Request::new(v1::SetAdapterRuleRequest {
                id: id.to_owned(),
                rule: Some(rule),
                profile: None,
            }))
            .await
            .unwrap()
            .into_inner()
    }

    #[tokio::test]
    async fn test_a_new_agent_shows_no_adapters_and_a_rule_for_an_absent_one_is_kept_and_shown() {
        let agent = agent(Scenario::Ready, false);
        assert!(agent.status().adapters.is_empty());

        let stored = set_adapter_rule(&agent, "{GONE}", prefer(2)).await;

        assert!(matches!(
            stored.result,
            Some(v1::set_adapter_rule_response::Result::Entry(_))
        ));
        let adapters = agent.status().adapters;
        assert_eq!(adapters.len(), 1);
        assert!(!adapters[0].present);
        assert_eq!(adapters[0].id.as_str(), "{GONE}");
    }

    #[tokio::test]
    async fn test_adapter_rules_are_laid_over_the_adapters_the_machine_has() {
        let agent = agent(Scenario::Ready, false);
        agent.set_adapters(vec![
            fake_adapter("eth0", true),
            fake_adapter("wlan0", false),
        ]);

        set_adapter_rule(&agent, "wlan0", prefer(1)).await;
        agent
            .set_adapter_rule(Request::new(v1::SetAdapterRuleRequest {
                id: "eth0".to_owned(),
                rule: Some(v1::AdapterRule {
                    kind: v1::AdapterRuleKind::Never.into(),
                    priority: 0,
                }),
                profile: None,
            }))
            .await
            .unwrap();

        let adapters = agent.status().adapters;
        let eth0 = adapters.iter().find(|a| a.id.as_str() == "eth0").unwrap();
        assert_eq!(eth0.rule, AdapterRule::Never);
        assert_eq!(eth0.skipped, Some(AdapterSkip::Never));
        assert!(!eth0.carries_tunnel);
        let wlan0 = adapters.iter().find(|a| a.id.as_str() == "wlan0").unwrap();
        assert!(matches!(wlan0.rule, AdapterRule::Prefer { .. }));

        let cleared = agent
            .clear_adapter_rule(Request::new(v1::ClearAdapterRuleRequest {
                id: "ETH0".to_owned(),
                profile: None,
            }))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            cleared.result,
            Some(v1::clear_adapter_rule_response::Result::Cleared(true))
        );
        let adapters = agent.status().adapters;
        assert_eq!(adapters.len(), 2);
        assert_eq!(adapters[0].id.as_str(), "wlan0");
        let eth0 = adapters.iter().find(|a| a.id.as_str() == "eth0").unwrap();
        assert_eq!(eth0.rule, AdapterRule::Automatic);
        assert!(eth0.carries_tunnel);
    }

    #[tokio::test]
    async fn test_a_bad_or_named_profile_adapter_rule_is_refused_like_the_real_agents() {
        let agent = agent(Scenario::Ready, false);

        let empty = set_adapter_rule(&agent, "", prefer(1)).await;
        let Some(v1::set_adapter_rule_response::Result::Error(error)) = empty.result else {
            panic!("{empty:?}");
        };
        assert!(matches!(
            contract::Error::try_from(error).unwrap(),
            contract::Error::Invalid(shared::ValidationError::AdapterId(_))
        ));
        let automatic = agent
            .set_adapter_rule(Request::new(v1::SetAdapterRuleRequest {
                id: "eth0".to_owned(),
                rule: Some(v1::AdapterRule {
                    kind: v1::AdapterRuleKind::Automatic.into(),
                    priority: 0,
                }),
                profile: None,
            }))
            .await
            .unwrap_err();
        assert_eq!(automatic.code(), tonic::Code::InvalidArgument);
        let named = agent
            .clear_adapter_rule(Request::new(v1::ClearAdapterRuleRequest {
                id: "eth0".to_owned(),
                profile: Some("work".to_owned()),
            }))
            .await
            .unwrap_err();
        assert_eq!(named.code(), tonic::Code::InvalidArgument);
    }

    #[tokio::test]
    async fn test_a_rules_file_sets_adapter_rules_and_the_export_writes_them() {
        let agent = agent(Scenario::Ready, false);
        let import = |dry_run| {
            Request::new(v1::ImportRulesRequest {
                content: b"[always]\nexample.com\n[adapters]\nprefer 1 eth0\nnever wlan0\n"
                    .to_vec(),
                dry_run,
            })
        };

        let preview = agent.import_rules(import(true)).await.unwrap().into_inner();
        assert!(
            agent.status().adapters.is_empty(),
            "a dry run changes nothing"
        );
        let Some(v1::import_rules_response::Result::Report(preview)) = preview.result else {
            panic!("a report");
        };
        assert_eq!(preview.adapters_applied, 2);
        agent.import_rules(import(false)).await.unwrap();

        assert_eq!(agent.status().adapters.len(), 2);
        let exported = agent
            .export_rules(Request::new(v1::ExportRulesRequest {}))
            .await
            .unwrap()
            .into_inner();
        let Some(v1::export_rules_response::Result::File(file)) = exported.result else {
            panic!("a file");
        };
        let text = String::from_utf8(file.content).unwrap();
        assert!(
            text.ends_with("\n[adapters]\nprefer 1 eth0\nnever wlan0\n"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn test_a_safari_rule_is_listed_as_not_enforceable_on_macos_only() {
        let agent = agent(Scenario::Ready, false);
        add_rule(&agent, v1::RuleList::Always, "app:com.apple.Safari").await;
        add_rule(&agent, v1::RuleList::Always, "app:org.mozilla.firefox").await;
        agent.set_app_enforcement(AppEnforcement::BestEffort);

        agent.set_app_platform(AppPlatform::MacOs);
        let macos = agent.status().app_rules;
        agent.set_app_platform(AppPlatform::Linux);
        let linux = agent.status().app_rules;

        assert_eq!((macos.stored, macos.active), (2, 1));
        assert_eq!(macos.not_enforceable.len(), 1);
        assert_eq!(macos.not_enforceable[0].as_str(), "com.apple.Safari");
        assert_eq!((linux.stored, linux.active), (2, 2));
        assert!(linux.not_enforceable.is_empty());
    }

    async fn place(agent: &FakeAgent, list: v1::RuleList) -> v1::place_caller_response::Result {
        agent
            .place_caller(Request::new(v1::PlaceCallerRequest {
                list: list.into(),
                profile: None,
                app: None,
            }))
            .await
            .unwrap()
            .into_inner()
            .result
            .unwrap()
    }

    #[tokio::test]
    async fn test_placing_a_caller_follows_the_enforcement_and_the_rules() {
        use v1::place_caller_response::Result as Answer;

        let agent = agent(Scenario::Ready, false);
        add_rule(&agent, v1::RuleList::Never, "app:/b").await;

        let Answer::Refused(refused) = place(&agent, v1::RuleList::Never).await else {
            panic!("an agent that enforces nothing places nothing");
        };
        assert_eq!(refused.reason(), v1::PlaceRefusal::NotSupported);

        agent.set_app_enforcement(AppEnforcement::Exact);
        let Answer::Refused(refused) = place(&agent, v1::RuleList::Always).await else {
            panic!("no always rule");
        };
        assert_eq!(refused.reason(), v1::PlaceRefusal::NoRule);
        assert!(matches!(
            place(&agent, v1::RuleList::Never).await,
            Answer::Placed(_)
        ));
        assert_eq!(agent.placed(), [RuleListKind::Never]);
    }

    #[tokio::test]
    async fn test_placing_a_caller_needs_a_profile() {
        use v1::place_caller_response::Result as Answer;

        let agent = agent(Scenario::FirstRun, false);
        agent.set_app_enforcement(AppEnforcement::Exact);

        let Answer::Error(error) = place(&agent, v1::RuleList::Never).await else {
            panic!("a device with no profile has no rules acting");
        };
        assert_eq!(
            contract::Error::try_from(error).unwrap(),
            contract::Error::Agent(AgentError::NoProfile)
        );
    }

    #[tokio::test]
    async fn test_a_rule_for_a_named_profile_is_refused_and_an_empty_name_is_not() {
        let agent = agent(Scenario::Ready, false);

        let refused = add_rule_in_profile(&agent, "app:/a", Some("work"))
            .await
            .unwrap();
        let Some(v1::add_rule_response::Result::Error(error)) = refused.result else {
            panic!("the fake device has no such profile");
        };
        assert!(matches!(
            contract::Error::try_from(error).unwrap(),
            contract::Error::Agent(AgentError::ProfileNotFound { .. })
        ));
        assert!(
            add_rule_in_profile(&agent, "app:/a", Some(""))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn test_an_application_rule_with_a_bad_id_is_refused_with_the_validation_error() {
        let agent = agent(Scenario::Ready, false);

        let answer = add_rule(&agent, v1::RuleList::Always, "app:").await;

        assert!(matches!(
            answer.result,
            Some(v1::add_rule_response::Result::Error(_))
        ));
        assert_eq!(agent.status().app_rules.stored, 0);
    }
}
