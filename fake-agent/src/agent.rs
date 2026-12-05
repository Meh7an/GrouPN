//! The fake agent: the contract's `Agent` service over a scripted state.
//!
//! Connect, Disconnect, SetProfile, SetExit, PreviewBundle and ImportBundle work as the M1.2
//! contract describes them; the shell milestones need those. The admin calls play the server's
//! part (the `admin` module, M3.3), and ListPeers and ListServices answer from a sample LAN
//! (the `lan` module, M5.2). The other calls answer UNIMPLEMENTED, naming the milestone that
//! adds them here.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use contract::{AgentError, BundleSummary, CONTRACT_REVISION, v1};
use shared::{
    AgentStatus, ConnectionState, Exit, Profile, RouteState, Routes, RuleCounts, Selection,
    Timestamp,
    api::{AdminChallengeRequest, ApiError, PeerList, ServiceList, SignedAdminAction},
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
    time,
};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

use crate::{
    Scenario,
    admin::Admin,
    console,
    lan::{Lan, NotOnLan, Probe},
};

/// How many status messages wait for a slow watcher before the agent waits for it.
const STATUS_BUFFER: usize = 16;

/// Builds a unary response from a result: `$ok` is the success case of the response's oneof.
macro_rules! reply {
    ($response:ident, $oneof:ident, $ok:ident, $result:expr) => {
        v1::$response {
            result: Some(match $result {
                Ok(value) => v1::$oneof::Result::$ok(value),
                Err(error) => v1::$oneof::Result::Error(contract::Error::from(error).into()),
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
    device: Option<BundleSummary>,
    selection: Option<Selection>,
    rules: RuleCounts,
    connection: ConnectionState,
    fault: Option<Fault>,
    script: Option<JoinHandle<()>>,
    lan: Lan,
}

impl World {
    /// Refuses a LAN call as the real agent's relay would: `internet` has no path to the
    /// server, and the fake stands for a relay that times out whenever the tunnel is not up.
    fn check_lan(&self) -> Result<(), AgentError> {
        match (self.connection, self.connection.selection()) {
            (_, Some(selection)) if selection.profile == Profile::Internet => {
                Err(AgentError::LanUnavailable {
                    profile: Profile::Internet,
                })
            }
            (ConnectionState::Connected { .. }, _) => Ok(()),
            _ => Err(AgentError::ServerUnreachable),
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
            routes: routes(self.connection, self.selection, self.rules),
            rules: self.rules,
            address: self.device.as_ref().map(|device| device.peer.address()),
            health: None,
        }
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
        let connection = match selection {
            Some(selection) if scenario.starts_connected() => ConnectionState::Connected {
                selection,
                since: Timestamp::now(),
            },
            Some(_) | None => ConnectionState::Off,
        };
        let world = World {
            device,
            selection,
            rules: scenario.rules(),
            connection,
            fault: None,
            script: None,
            lan: Lan::sample(Timestamp::now()),
        };
        let (status, _) = watch::channel(world.status());
        let agent = Self {
            inner: Arc::new(Inner {
                world: Mutex::new(world),
                status,
                options,
                admin: Mutex::new(Admin::default()),
            }),
        };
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

    /// Forgets the profile, as on a device that never imported a bundle.
    pub fn reset(&self) {
        let mut world = self.world();
        world.stop_script();
        world.device = None;
        world.selection = None;
        world.connection = ConnectionState::Off;
        self.publish(&world);
    }

    /// Sets how many rules each list holds.
    pub fn set_rules(&self, rules: RuleCounts) {
        let mut world = self.world();
        world.rules = rules;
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

    /// Brings a peer on the fake LAN online, or takes it offline.
    ///
    /// # Errors
    /// [`NotOnLan`] for a peer the LAN does not hold.
    pub fn set_online(&self, peer: &str, online: bool) -> Result<(), NotOnLan> {
        self.world().lan.set_online(peer, online, Timestamp::now())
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
        self.world().lan = if sample {
            Lan::sample(now)
        } else {
            Lan::empty(now)
        };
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
        self.set(world, Phase::Connecting);
        let script = if options.connect_fails {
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
        let _world = self.begin()?;
        crate::bundle::read(bundle).map(Into::into)
    }

    fn import(
        &self,
        bundle: &[u8],
        start_profile: Profile,
        connect: bool,
    ) -> Result<v1::BundleSummary, AgentError> {
        let mut world = self.begin()?;
        if world.is_changing() {
            return Err(AgentError::Busy);
        }
        let summary = crate::bundle::read(bundle)?;
        world.stop_script();
        world.device = Some(summary.clone());
        world.selection = Some(Selection {
            profile: start_profile,
            exit: Exit::Reality,
        });
        if connect {
            self.start_connecting(&mut world);
        } else {
            self.set(&mut world, Phase::Off);
        }
        Ok(summary.into())
    }

    fn peers(&self) -> Result<PeerList, AgentError> {
        let world = self.begin()?;
        world.check_lan()?;
        Ok(world.lan.peers(Timestamp::now()))
    }

    fn services(&self) -> Result<ServiceList, AgentError> {
        let world = self.begin()?;
        world.check_lan()?;
        Ok(world.lan.services())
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

fn not_served(call: &str, milestone: &str) -> Status {
    Status::unimplemented(format!(
        "the fake agent does not serve {call} yet ({milestone})"
    ))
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
        let result = result.map(v1::PeerList::from);
        Ok(Response::new(reply!(
            ListPeersResponse,
            list_peers_response,
            Peers,
            result
        )))
    }

    async fn list_services(
        &self,
        _request: Request<v1::ListServicesRequest>,
    ) -> Result<Response<v1::ListServicesResponse>, Status> {
        let result = self.services();
        self.log("ListServices", &result);
        let result = result.map(v1::ServiceList::from);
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
        Err(not_served("ListFreeAddresses", "M5.3"))
    }

    async fn request_address(
        &self,
        _request: Request<v1::RequestAddressRequest>,
    ) -> Result<Response<v1::RequestAddressResponse>, Status> {
        Err(not_served("RequestAddress", "M5.3"))
    }

    async fn list_local_services(
        &self,
        _request: Request<v1::ListLocalServicesRequest>,
    ) -> Result<Response<v1::ListLocalServicesResponse>, Status> {
        Err(not_served("ListLocalServices", "M5.3"))
    }

    async fn set_local_services(
        &self,
        _request: Request<v1::SetLocalServicesRequest>,
    ) -> Result<Response<v1::SetLocalServicesResponse>, Status> {
        Err(not_served("SetLocalServices", "M5.3"))
    }

    async fn list_rules(
        &self,
        _request: Request<v1::ListRulesRequest>,
    ) -> Result<Response<v1::ListRulesResponse>, Status> {
        Err(not_served("ListRules", "M5.5"))
    }

    async fn add_rule(
        &self,
        _request: Request<v1::AddRuleRequest>,
    ) -> Result<Response<v1::AddRuleResponse>, Status> {
        Err(not_served("AddRule", "M5.5"))
    }

    async fn update_rule(
        &self,
        _request: Request<v1::UpdateRuleRequest>,
    ) -> Result<Response<v1::UpdateRuleResponse>, Status> {
        Err(not_served("UpdateRule", "M5.5"))
    }

    async fn remove_rule(
        &self,
        _request: Request<v1::RemoveRuleRequest>,
    ) -> Result<Response<v1::RemoveRuleResponse>, Status> {
        Err(not_served("RemoveRule", "M5.5"))
    }

    async fn import_rules(
        &self,
        _request: Request<v1::ImportRulesRequest>,
    ) -> Result<Response<v1::ImportRulesResponse>, Status> {
        Err(not_served("ImportRules", "M5.5"))
    }

    async fn export_rules(
        &self,
        _request: Request<v1::ExportRulesRequest>,
    ) -> Result<Response<v1::ExportRulesResponse>, Status> {
        Err(not_served("ExportRules", "M5.5"))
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
        let start_profile = Profile::try_from(request.start_profile())?;
        let result = self.import(&request.bundle, start_profile, request.connect);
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
        let challenge = self.admin().challenge(request.action);
        let result: Result<_, ApiError> = Ok(challenge.into());
        self.log("CreateAdminChallenge", &result);
        Ok(Response::new(reply!(
            CreateAdminChallengeResponse,
            create_admin_challenge_response,
            Challenge,
            result
        )))
    }

    async fn run_admin_action(
        &self,
        request: Request<v1::RunAdminActionRequest>,
    ) -> Result<Response<v1::RunAdminActionResponse>, Status> {
        let signed = SignedAdminAction::try_from(request.into_inner())?;
        let result = self.admin().run(&signed);
        self.log("RunAdminAction", &result);
        Ok(Response::new(reply!(
            RunAdminActionResponse,
            run_admin_action_response,
            Outcome,
            result
        )))
    }

    async fn get_audit_log(
        &self,
        _request: Request<v1::GetAuditLogRequest>,
    ) -> Result<Response<v1::GetAuditLogResponse>, Status> {
        let result: Result<_, ApiError> = Ok(self.admin().log().into());
        self.log("GetAuditLog", &result);
        Ok(Response::new(reply!(
            GetAuditLogResponse,
            get_audit_log_response,
            Log,
            result
        )))
    }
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
            Err(AgentError::ServerUnreachable.into())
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
        assert!(list.services.is_empty());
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
}
