//! The contract's `Agent` service (M3.1) over a running [`Agent`](crate::Agent): what the apps
//! and the CLI call through the local pipe or socket.
//!
//! Requests that change the agent wait for its answer, so refusals come back typed, and every
//! accepted change is saved ([`Store`]) before the answer goes out. Admin calls are relayed to
//! the server companion, which checks every signature (M3.3); so are peers, services and
//! address changes, and the [`sync`] task keeps the profile current (M3.4). Rules files wait
//! for their format (M5.5).

use std::{collections::BTreeMap, fmt, io, num::NonZeroU16, sync::Arc, time::Duration};

use contract::{
    AgentError, BundleHub, BundleSummary, CONTRACT_REVISION, InOverlay, MappingError, PlaceRefusal,
    ServiceLevelChange, ServiceView, admin_outcome_to_proto, rule_to_proto, v1,
};
use ipc::PeerInfo;
use router::{AppGroup, PeerNaming, PhysicalPath};
use shared::{
    AccessLevel, AdapterException, AdapterExceptions, AdapterId, AdapterRule, AdapterRuleEntry,
    AdapterRules, AddressLease, AdminAction, AdminOutcome, AgentStatus, AppId, ClientProfile,
    ConnectionState, DeviceKind, DomainMatch, Exit, HubProfile, LocalService,
    MAX_EXCEPTION_ADAPTERS, Overlay, Peer, PeerName, PeerStatus, Profile, ProfileConflict,
    ProfileId, ProfileName, ProfileStatus, Protocol, RULES_FILE_NAME, RoutingRule, RuleError,
    RuleImport, RuleListKind, RuleLists, Selection, ServiceLevelOverride, ServiceSpec, Timestamp,
    ValidationError,
    api::{
        AddressChangeRequest, AdminChallengeRequest, ApiError, Exits, FreeAddresses, PeerList,
        ServiceList, SetServices, SignedAdminAction, check_services,
    },
    bundle::{BUNDLE_EXTENSION, BundleFile},
    device_list::{DeviceList, ProvenPeer},
    direct::LanAddress,
    peer_names::{NameList, NameSupport},
};
use tokio::sync::{Mutex, MutexGuard, Notify, mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};
use tracing::{error, info, warn};

use crate::{
    AgentHandle, Caller, Error, Place, Resumed, Scoped, SelectedHub,
    agent::mode_of,
    companion::{Companion, CompanionError},
    diagnostics::{self, DiagnosticsSources},
    direct::{self, Candidates},
    identity::{self, Identity},
    parts::{SystemClock, TunnelBackend},
    peers::{self, HubPeers},
    pins::{self, Known},
    resume::Start,
    store::{Directory, Imported, Saved, Store},
    sync,
    update::{
        UpdateView, Updates,
        state::{Outcome, Verdict},
    },
};

/// How many status messages wait for a slow watcher before the stream waits for it.
const STATUS_BUFFER: usize = 16;

/// How often a moved device calls from its new address to confirm the hub followed; the hub
/// moves about 2 s after its answer.
const CONFIRM_EVERY: Duration = Duration::from_secs(2);
/// How many confirming calls a move makes before it gives up on them.
const CONFIRM_TRIES: u32 = 15;

/// What an import of a rules file did, or would do with a dry run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedFile {
    /// The rules added to the lists, and the lines skipped in every section.
    pub rules: RuleImport,
    /// How many adapters' rules changed.
    pub adapters_applied: u32,
    /// How many applications' exceptions changed.
    pub exceptions_applied: u32,
}

/// Why a call did not succeed: refused under the contract, or a fault below it.
#[derive(Debug)]
pub enum Fault {
    Refused(contract::Error),
    Status(Status),
}

impl Fault {
    /// The companion's refusal, when the companion is what refused.
    pub fn server_refusal(&self) -> Option<&ApiError> {
        match self {
            Self::Refused(contract::Error::Server(refusal)) => Some(refusal),
            _ => None,
        }
    }

    /// Whether the call needed the server and this device could not reach it now: off, in the
    /// internet profile, between connections, or no answer.
    pub fn is_offline(&self) -> bool {
        matches!(
            self,
            Self::Refused(contract::Error::Agent(
                AgentError::NotConnected
                    | AgentError::LanUnavailable { .. }
                    | AgentError::Busy
                    | AgentError::ServerUnreachable
            ))
        )
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(error) => error.fmt(f),
            Self::Status(status) => f.write_str(status.message()),
        }
    }
}

impl From<AgentError> for Fault {
    fn from(error: AgentError) -> Self {
        Self::Refused(error.into())
    }
}

impl From<ValidationError> for Fault {
    fn from(error: ValidationError) -> Self {
        Self::Refused(error.into())
    }
}

impl From<RuleError> for Fault {
    fn from(error: RuleError) -> Self {
        Self::Refused(error.into())
    }
}

impl From<MappingError> for Fault {
    fn from(error: MappingError) -> Self {
        Self::Status(error.into())
    }
}

impl From<CompanionError> for Fault {
    fn from(error: CompanionError) -> Self {
        match error {
            CompanionError::Refused(refusal) => Self::Refused(refusal.into()),
            CompanionError::Unreachable(reason) => {
                warn!(%reason, "the server companion did not answer");
                AgentError::ServerUnreachable.into()
            }
            error @ (CompanionError::Malformed(_) | CompanionError::NotOffered) => {
                error!(%error, "the server companion answered something unexpected");
                AgentError::AgentFailure.into()
            }
        }
    }
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::NoProfile => AgentError::NoProfile.into(),
            Error::ExitUnavailable { exit } => AgentError::ExitUnavailable { exit }.into(),
            Error::PortInUse { port, by } => AgentError::PortInUse { port, by }.into(),
            Error::Backend(error) => {
                error!(%error, "the tunnel refused a request");
                AgentError::AgentFailure.into()
            }
            error @ Error::RulesNotApplied { .. } => AgentError::ApplyFailed {
                detail: error.to_string(),
            }
            .into(),
            // Placement refusals have their own answer; one that gets here is a fault.
            Error::Placement(_) => AgentError::AgentFailure.into(),
            Error::Stopped => Self::Status(Status::unavailable("the agent is stopping")),
            Error::Resting => Self::Status(Status::unavailable(error.to_string())),
            Error::UnknownProfile(profile) => AgentError::ProfileNotFound { profile }.into(),
            error @ (Error::Conflict(_) | Error::OneProfileOnly) => AgentError::ProfileConflict {
                detail: error.to_string(),
            }
            .into(),
        }
    }
}

impl From<ProfileConflict> for Fault {
    fn from(conflict: ProfileConflict) -> Self {
        Error::Conflict(conflict).into()
    }
}

/// Builds a unary response from a result: `$ok` is the success case of the response's oneof.
macro_rules! reply {
    ($service:expr, $response:ident, $oneof:ident, $ok:ident, $result:expr) => {
        match $result {
            Ok(value) => Ok(Response::new(v1::$response {
                result: Some(v1::$oneof::Result::$ok(value)),
            })),
            Err(Fault::Refused(error)) => Ok(Response::new(v1::$response {
                result: Some(v1::$oneof::Result::Error(
                    InOverlay::new(error, $service.overlay()).into(),
                )),
            })),
            Err(Fault::Status(status)) => Err(status),
        }
    };
}

/// The `Agent` service. Clones share one agent and one saved state.
#[derive(Debug, Clone)]
pub struct AgentService {
    inner: Arc<Inner>,
    companion: Companion,
    /// What each connected hub last listed.
    hub_peers: HubPeers,
    diagnostics: DiagnosticsSources,
    updates: Option<Updates>,
}

#[derive(Debug)]
struct Inner {
    handle: AgentHandle,
    store: Store,
    /// The saved state; held across each change so changes are saved in the order made.
    saved: Mutex<Saved>,
    /// Turns true when the server stops, ending the status streams so it can finish.
    stopping: watch::Receiver<bool>,
    /// Runs the next sync round now: after a services change or an address change.
    wake: Notify,
}

impl AgentService {
    /// Serves `handle`, first giving the agent what `store` saved and what the run before left
    /// (`start`): the profile and the rules at once, then a connect in the background when the
    /// user left it connected (an exit that does not answer at boot leaves it down and probing,
    /// as any connect). Once that is done the run is marked ready in `start`'s folder. Status
    /// streams end once `stopping` turns true.
    ///
    /// # Errors
    /// When the state file exists but cannot be read.
    pub async fn restore(
        handle: AgentHandle,
        store: Store,
        stopping: watch::Receiver<bool>,
        start: Start,
    ) -> io::Result<Self> {
        let saved = store.load()?;
        let connect = saved.connected && saved.profile.is_some();
        let others = saved.profiles.clone();
        let resumed = Resumed {
            profile: saved.profile.clone(),
            hub: saved.hub.clone(),
            others: others.clone(),
            selection: saved.selection.unwrap_or(Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            }),
            rules: saved.rules.clone(),
            adapter_rules: saved.adapter_rules.clone(),
            adapter_exceptions: saved.adapter_exceptions.clone(),
            connect,
            left: start.left,
            known: saved.known(),
            peers: saved.listed_peers(),
        };
        if let Err(error) = handle.resume(resumed).await {
            warn!(%error, "the saved state was refused");
        }
        handle.lan_direct().set_enabled(saved.lan_direct_on());
        let connecting = handle.clone();
        tokio::spawn(async move {
            if connect && let Err(error) = connecting.connect(None).await {
                warn!(%error, "connecting again failed");
            }
            if let Err(error) = connecting.set_profiles(None, others).await {
                warn!(%error, "connecting the other profiles again failed");
            }
            if let Some(run_dir) = start.run_dir {
                run_dir.mark_ready();
            }
        });
        Ok(Self {
            inner: Arc::new(Inner {
                handle,
                store,
                saved: Mutex::new(saved),
                stopping,
                wake: Notify::new(),
            }),
            companion: Companion::default(),
            hub_peers: HubPeers::default(),
            diagnostics: DiagnosticsSources::default(),
            updates: None,
        })
    }

    /// Serves `handle` inside an app that embeds the agent and calls these methods itself, with
    /// no server and no status stream (mobile-core). The caller has already given the agent what
    /// `saved` holds.
    #[must_use]
    pub fn embedded(handle: AgentHandle, store: Store, saved: Saved) -> Self {
        let (_never_stopping, stopping) = watch::channel(false);
        handle.lan_direct().set_enabled(saved.lan_direct_on());
        Self {
            inner: Arc::new(Inner {
                handle,
                store,
                saved: Mutex::new(saved),
                stopping,
                wake: Notify::new(),
            }),
            companion: Companion::default(),
            hub_peers: HubPeers::default(),
            diagnostics: DiagnosticsSources::default(),
            updates: None,
        }
    }

    /// Answers the update calls with `updates`; without it they are unavailable.
    #[must_use]
    pub fn with_updates(mut self, updates: Option<Updates>) -> Self {
        self.updates = updates;
        self
    }

    fn updates(&self) -> Result<&Updates, Fault> {
        self.updates.as_ref().ok_or_else(|| {
            Fault::Status(Status::unavailable(
                "automatic updates do not run in this agent",
            ))
        })
    }

    /// Relays admin calls to `companion` instead of the one on the overlay.
    #[must_use]
    pub fn with_companion(mut self, companion: Companion) -> Self {
        self.companion = companion;
        self
    }

    /// Reads the diagnostics export's logs from `sources`.
    #[must_use]
    pub fn with_diagnostics(mut self, sources: DiagnosticsSources) -> Self {
        self.diagnostics = sources;
        self
    }

    /// Starts keeping this device current with the companion of each connected hub ([`sync`]); it
    /// stops when the returned task is dropped.
    #[must_use]
    pub fn spawn_sync(&self) -> Scoped {
        let (selected, others) = (self.clone(), self.clone());
        Scoped::spawn(async move {
            tokio::join!(sync::run(selected), sync::run_others(others));
        })
    }

    /// Starts telling this device's hubs which device it is while it has several ([`identity`]);
    /// it stops when the returned task is dropped.
    #[must_use]
    pub fn spawn_identity(&self) -> Scoped {
        Scoped::spawn(identity::run(self.clone(), self.companion.clone()))
    }

    /// What this device tells its hubs, with the hubs it has. With a second hub it gets the key
    /// to prove itself with.
    pub(crate) async fn identity(&self) -> (Identity, Vec<HubProfile>) {
        let mut saved = self.saved().await;
        let hubs = saved.hubs();
        let identity = match (saved.device_key.clone(), hubs.len()) {
            (Some(key), 2..) => Identity::Proven(key),
            (Some(_), _) => Identity::Withdrawn,
            (None, 2..) => match overlay_core::device_key() {
                Ok(key) => {
                    saved.device_key = Some(key.clone());
                    self.save(&saved);
                    Identity::Proven(key)
                }
                Err(error) => {
                    warn!(%error, "no key could be made for this device");
                    Identity::Untold
                }
            },
            (None, _) => Identity::Untold,
        };
        (identity, hubs)
    }

    /// Forgets this device's key once no hub lists a proof made with it, unless a second hub was
    /// added meanwhile.
    pub(crate) async fn forget_device_key(&self) {
        let mut saved = self.saved().await;
        if saved.hubs().len() < 2 && saved.device_key.take().is_some() {
            self.save(&saved);
        }
    }

    /// Starts announcing `lans`, this device's addresses, to the hubs it is connected to while
    /// LAN direct is on, and returns the peers each names ([`direct`]); it stops when the
    /// returned task is dropped.
    #[must_use]
    pub fn spawn_direct(
        &self,
        lans: watch::Receiver<Vec<LanAddress>>,
    ) -> (Scoped, watch::Receiver<Candidates>) {
        let (sender, candidates) = watch::channel(Candidates::new());
        let run = direct::run(
            self.status(),
            lans,
            self.companion.clone(),
            SystemClock,
            sender,
            self.handle().lan_direct().clone(),
        );
        (Scoped::spawn(run), candidates)
    }

    /// Starts keeping a LAN direct link to each of `candidates` that answers, opened with
    /// `tunnel` and tried anew whenever `paths` changes ([`direct`]). It closes the links and
    /// ends by itself once `candidates` ends; one that is dropped before may leave links up.
    #[must_use]
    pub fn spawn_direct_links(
        &self,
        tunnel: impl TunnelBackend,
        paths: watch::Receiver<PhysicalPath>,
        candidates: watch::Receiver<Candidates>,
    ) -> Scoped {
        let service = self.clone();
        let hubs = move || {
            let service = service.clone();
            async move { service.saved_hubs().await }
        };
        let board = self.handle().lan_direct().clone();
        Scoped::spawn(direct::links::run(tunnel, candidates, paths, hubs, board))
    }

    pub(crate) fn status(&self) -> watch::Receiver<AgentStatus> {
        self.handle().status()
    }

    /// The overlay of the hub this device's profile is on: the /24 of its own address, the
    /// default before a profile is imported.
    pub fn overlay(&self) -> Overlay {
        self.status()
            .borrow()
            .address
            .map_or(Overlay::DEFAULT, Overlay::containing)
    }

    /// The companion of the hub this device's profile is on.
    fn companion(&self) -> Companion {
        self.companion.on(self.overlay())
    }

    /// Completes when a change asks for a sync round now.
    pub(crate) async fn woken(&self) {
        self.inner.wake.notified().await;
    }

    /// One sync round: the exits, the peers and the services read; the profile follows them,
    /// and this device's services are announced again when the server's copy differs.
    ///
    /// Only where the sync can reach the server: on the overlay, or through the agent's own pin
    /// while kept services keep WireGuard up. Otherwise no call is made, so nothing that is not
    /// the server can answer and replace the saved lists.
    pub(crate) async fn sync_round(&self) -> Result<(), CompanionError> {
        if !sync::reaches_server(&self.status().borrow()) {
            return Err(CompanionError::Unreachable(
                "this device is not connected to the server's network".to_owned(),
            ));
        }
        let exits = self.companion().exits().await?;
        let hub = self.selected_hub_now();
        let peers = self.companion().peers().await?;
        let services = self.companion().services().await?;
        self.refresh(Some(&exits), Some(&peers.peers)).await;
        self.learn(Some(&peers.peers), Some(&services)).await;
        self.learn_names(hub, peers).await;
        self.announce(Some(&services)).await
    }

    /// The selected hub as the status has it now.
    fn selected_hub_now(&self) -> Option<ProfileStatus> {
        let status = self.status();
        let hub = status
            .borrow()
            .profiles
            .iter()
            .find(|hub| hub.selected)?
            .clone();
        Some(hub)
    }

    /// Takes the names of the peers in `list`, which `hub` gave, unless this device selected
    /// another hub or got another address there meanwhile.
    async fn learn_names(&self, hub: Option<ProfileStatus>, list: PeerList) {
        let now = self.selected_hub_now();
        let place = |hub: &ProfileStatus| (hub.id, hub.address);
        let Some((id, own)) = hub.as_ref().map(place) else {
            return;
        };
        if now.as_ref().map(place) != Some((id, own)) {
            return;
        }
        let peers = peers::proven(id, Overlay::containing(own), list);
        self.keep_names(BTreeMap::from([(id, peers)])).await;
    }

    /// Saves the peers each hub lists now, and gives the agent their names.
    async fn keep_names(&self, listed: BTreeMap<ProfileId, Vec<ProvenPeer>>) {
        if listed.is_empty() {
            return;
        }
        let mut saved = self.saved().await;
        if saved.keep_peers(&listed) {
            self.save(&saved);
        }
        if let Err(error) = self.handle().set_peers(listed).await {
            warn!(%error, "the peers' names were not taken");
        }
    }

    /// Keeps the peers and services the server listed, and gives the agent the services with
    /// this device's levels applied, so the pins follow a peer that moved or left and a service
    /// that was withdrawn.
    async fn learn(&self, peers: Option<&[PeerStatus]>, services: Option<&ServiceList>) {
        let mut saved = self.saved().await;
        let mut directory = saved.directory.clone();
        if let Some(peers) = peers {
            directory.peers = peers.iter().map(|status| status.peer.clone()).collect();
        }
        if let Some(services) = services {
            directory.services.clone_from(&services.services);
            directory.services_as_of = Some(Timestamp::now());
        }
        let changed = directory.peers != saved.directory.peers
            || directory.services != saved.directory.services;
        if !changed && services.is_none() {
            return;
        }
        saved.directory = directory;
        self.save(&saved);
        if !changed {
            return;
        }
        if let Err(error) = self.handle().set_services(saved.known()).await {
            warn!(%error, "the router refused the plan for the services kept");
        }
    }

    /// Hands the agent the profile with the server's exits and routes, and saves it, when they
    /// changed anything.
    async fn refresh(&self, exits: Option<&Exits>, peers: Option<&[PeerStatus]>) {
        let mut saved = self.saved().await;
        let Some(profile) = saved.profile.clone() else {
            return;
        };
        let refreshed = sync::refreshed(&profile, exits, peers);
        if refreshed == profile {
            return;
        }
        match self.handle().update(refreshed.clone()).await {
            Ok(()) => {
                info!("the profile follows the server's exits and peers");
                saved.profile = Some(refreshed);
                saved.selection = self.current_selection().or(saved.selection);
                self.save(&saved);
            }
            Err(error) => warn!(%error, "the profile from the server was refused"),
        }
    }

    /// Gives the hubs that are not the selected one the routes their peers imply now, and saves
    /// them, when that changed any. A hub that does not answer keeps its routes.
    pub(crate) async fn refresh_others(&self) {
        let status = self.status().borrow().clone();
        let listed = self.hub_peers.of_others(&status, &self.companion).await;
        self.keep_names(self.hub_peers.current()).await;
        let mut saved = self.saved().await;
        let mut others = saved.profiles.clone();
        for hub in &mut others {
            if let Some((overlay, peers)) = listed.get(&hub.id())
                && *overlay == hub.profile.overlay
            {
                hub.profile = sync::routed(&hub.profile, peers);
            }
        }
        if others == saved.profiles {
            return;
        }
        match self.handle().set_profiles(None, others.clone()).await {
            Ok(()) => {
                info!("another hub's routes follow its peers");
                saved.profiles = others;
                self.save(&saved);
            }
            Err(error) => warn!(%error, "another hub's routes were refused"),
        }
    }

    /// Announces this device's services unless `server` already lists exactly them.
    async fn announce(&self, server: Option<&ServiceList>) -> Result<(), CompanionError> {
        let saved = self.saved().await;
        let Some(me) = saved
            .profile
            .as_ref()
            .map(|profile| profile.peer.name().clone())
        else {
            return Ok(());
        };
        let wanted = sync::announced(&saved.services);
        if server.is_some_and(|server| sync::listed(&wanted, server, &me)) {
            return Ok(());
        }
        let count = wanted.len();
        self.companion()
            .set_services(&SetServices { services: wanted })
            .await?;
        info!(count, "announced this device's services");
        Ok(())
    }

    /// Refuses a call to the companion unless the agent is connected in `lan` or `full`: the
    /// only states where the overlay is routed through this device's own tunnel. While off
    /// (kept services or not) the answer is `NotConnected`, in the internet profile
    /// `LanUnavailable`, and while connecting or reconnecting `Busy`; the call is never made, so
    /// it can never go out on the physical network. A move of this device's own address needs
    /// the same, as a legacy tunnel would lose the hub once it moves.
    fn check_overlay(&self) -> Result<(), Fault> {
        let connection = self.handle().status().borrow().connection;
        if sync::on_overlay(connection) {
            return Ok(());
        }
        Err(match connection {
            state
                if state
                    .selection()
                    .is_some_and(|s| s.profile == Profile::Internet) =>
            {
                AgentError::LanUnavailable {
                    profile: Profile::Internet,
                }
            }
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => {
                AgentError::Busy
            }
            _ => AgentError::NotConnected,
        }
        .into())
    }

    async fn admin_challenge_now(
        &self,
        request: v1::CreateAdminChallengeRequest,
    ) -> Result<v1::AdminChallenge, Fault> {
        let request = AdminChallengeRequest::try_from(request)?;
        self.check_overlay()?;
        if matches!(request.action, AdminAction::SetPeerNames { .. }) {
            self.check_hub_takes_names().await?;
        }
        let challenge = self.companion().admin_challenge(&request).await?;
        Ok(InOverlay::new(challenge, self.overlay()).into())
    }

    /// Refuses names set by hand on a hub from before them, whose own answer to the action is a
    /// parser's message.
    async fn check_hub_takes_names(&self) -> Result<(), Fault> {
        if self.companion().peers().await?.names.is_some() {
            return Ok(());
        }
        let hub = self.selected_hub_now();
        let hub = hub.map_or_else(|| "this hub".to_owned(), |hub| hub.name.to_string());
        Err(AgentError::ApplyFailed {
            detail: format!(
                "{hub} is too old for names set by hand; update groupn-server on the hub first"
            ),
        }
        .into())
    }

    async fn run_admin_now(
        &self,
        request: v1::RunAdminActionRequest,
    ) -> Result<v1::AdminOutcome, Fault> {
        let signed = SignedAdminAction::try_from(request)?;
        self.check_overlay()?;
        let outcome = self.companion().run_admin_action(&signed).await?;
        if matches!(outcome, AdminOutcome::PeerNamesSet { .. }) {
            // The next round reads the peers again, so the new names answer here at once.
            self.inner.wake.notify_one();
        }
        let (files, qr) = match &outcome {
            AdminOutcome::BundleExported { profile } => {
                (exported_files(profile)?, exported_qr(profile)?)
            }
            _ => (Vec::new(), None),
        };
        let mut proto = admin_outcome_to_proto(outcome, self.overlay(), |_| files);
        if let Some(v1::admin_outcome::Outcome::BundleExported(exported)) = &mut proto.outcome {
            exported.qr = qr;
        }
        Ok(proto)
    }

    async fn audit_log_now(&self, request: v1::GetAuditLogRequest) -> Result<v1::AuditLog, Fault> {
        self.check_overlay()?;
        let limit = (request.limit > 0).then_some(request.limit);
        let log = self.companion().audit_log(limit).await?;
        Ok(InOverlay::new(log, self.overlay()).into())
    }

    async fn server_settings_now(&self) -> Result<v1::ServerSettings, Fault> {
        self.check_overlay()?;
        Ok(self.companion().admin_settings().await?.into())
    }

    async fn list_peers_now(&self) -> Result<v1::PeerList, Fault> {
        Ok(InOverlay::new(self.peers().await?, self.overlay()).into())
    }

    /// The peers as the server lists them now; the profile and the saved directory follow.
    ///
    /// # Errors
    /// Without the overlay, or when the server does not answer.
    pub async fn peers(&self) -> Result<PeerList, Fault> {
        self.check_overlay()?;
        let hub = self.selected_hub_now();
        let peers = self.companion().peers().await?;
        self.refresh(None, Some(&peers.peers)).await;
        self.learn(Some(&peers.peers), None).await;
        self.learn_names(hub, peers.clone()).await;
        Ok(peers)
    }

    /// The other devices on every connected hub, as the hubs list them now. A hub that is slow or
    /// does not answer is in the list with how it stands, so this never fails.
    pub async fn devices(&self) -> DeviceList {
        let status = self.status().borrow().clone();
        let devices = self.hub_peers.list(&status, &self.companion).await;
        self.keep_names(self.hub_peers.current()).await;
        devices
    }

    /// The names this device and its hubs' peers are reached by, as they answer now.
    pub fn peer_names(&self) -> NameList {
        let handle = self.handle();
        let naming = handle.peer_naming();
        NameList {
            support: match naming {
                PeerNaming::Unsupported => NameSupport::Unsupported,
                _ if naming.has_short_names() => NameSupport::Short,
                _ => NameSupport::FullOnly,
            },
            entries: handle.peer_names().borrow().entries().to_vec(),
        }
    }

    async fn list_services_now(&self) -> Result<v1::ServiceList, Fault> {
        let (views, as_of) = self.services().await?;
        Ok(contract::service_list_to_proto(views, as_of))
    }

    /// The services, each with this device's level for it. Connected in `lan` or `full` they
    /// are read from the server now, and the saved list follows. In any other state, off or in
    /// the internet profile included, no call is made: the list saved at the last sync answers,
    /// with the time of that sync, and an empty one for a device that never synced.
    ///
    /// # Errors
    /// When the server is reachable in principle but does not answer.
    pub async fn services(&self) -> Result<(Vec<ServiceView>, Option<Timestamp>), Fault> {
        if self.check_overlay().is_ok() {
            let services = self.companion().services().await?;
            self.learn(None, Some(&services)).await;
            let saved = self.saved().await;
            let (levels, selected) = (&saved.service_levels, saved.selected_id());
            return Ok((pins::views(&services.services, levels, selected), None));
        }
        let saved = self.saved().await;
        Ok((saved.known().services, saved.directory.services_as_of))
    }

    async fn set_service_level_now(
        &self,
        request: v1::SetServiceLevelRequest,
    ) -> Result<v1::Done, Fault> {
        let change = ServiceLevelChange::try_from(request)?;
        self.change_level(change).await?;
        Ok(v1::Done {})
    }

    /// Sets, or with no level clears, this device's level for one announced service under every
    /// profile.
    ///
    /// # Errors
    /// For a service the saved directory does not hold, or a plan the agent refuses.
    pub async fn set_level_for(
        &self,
        peer: PeerName,
        protocol: Protocol,
        port: NonZeroU16,
        level: Option<AccessLevel>,
    ) -> Result<(), Fault> {
        self.set_level_under(peer, protocol, port, level, None)
            .await
    }

    /// As [`set_level_for`](Self::set_level_for), under the profile `profile` names alone, or
    /// under every profile for `None`.
    ///
    /// # Errors
    /// As [`set_level_for`](Self::set_level_for), and for a profile this device does not have.
    pub async fn set_level_under(
        &self,
        peer: PeerName,
        protocol: Protocol,
        port: NonZeroU16,
        level: Option<AccessLevel>,
        profile: Option<String>,
    ) -> Result<(), Fault> {
        self.change_level(ServiceLevelChange {
            peer,
            protocol,
            port,
            level,
            profile,
        })
        .await
    }

    /// Sets, or with no level clears, this device's level for one announced service, and
    /// applies it at once: the pins follow without a reconnect. A level for a named hub profile
    /// acts while that profile is the selected one (v0.3 M2.2).
    ///
    /// # Errors
    /// For a profile this device does not have, a service the saved directory does not hold
    /// (which it can only tell for the selected profile's hub), or a plan the agent refuses.
    async fn change_level(&self, change: ServiceLevelChange) -> Result<(), Fault> {
        let ServiceLevelChange {
            peer,
            protocol,
            port,
            level,
            profile,
        } = change;
        let mut saved = self.saved().await;
        let profile = profile
            .map(|key| Self::find_profile(&saved, &key))
            .transpose()?;
        let of_selected = profile.is_none() || profile == saved.selected_id();
        if of_selected && !saved.directory.announces(&peer, protocol, port) {
            return Err(AgentError::ServiceNotFound {
                peer,
                protocol,
                port,
            }
            .into());
        }
        let mut levels = saved.service_levels.clone();
        levels.retain(|over| {
            over.profile != profile
                || over.peer != peer
                || over.protocol != protocol
                || over.port != port
        });
        if let Some(level) = level {
            levels.push(ServiceLevelOverride {
                peer,
                protocol,
                port,
                level,
                profile,
            });
        }
        let known = Known::new(&saved.directory, &levels, saved.selected_id());
        self.handle().set_services(known).await?;
        saved.service_levels = levels;
        self.save(&saved);
        Ok(())
    }

    async fn free_addresses_now(&self) -> Result<v1::FreeAddresses, Fault> {
        Ok(InOverlay::new(self.free_addresses().await?, self.overlay()).into())
    }

    /// The host numbers the server has free.
    ///
    /// # Errors
    /// Without the overlay, or when the server does not answer.
    pub async fn free_addresses(&self) -> Result<FreeAddresses, Fault> {
        self.check_overlay()?;
        Ok(self.companion().free_addresses().await?)
    }

    async fn request_address_now(
        &self,
        request: v1::RequestAddressRequest,
    ) -> Result<v1::AddressLease, Fault> {
        let request = AddressChangeRequest::try_from(request)?;
        let lease = self.move_to_address(&request).await?;
        Ok(InOverlay::new(lease, self.overlay()).into())
    }

    /// Moves this device: the server's lease, the profile saved with the new address, WireGuard
    /// up on it, then a call from it to confirm the hub followed. The lease is committed on the
    /// server, so it stands even when the confirmation fails; the sync keeps trying.
    ///
    /// # Errors
    /// Without the overlay or a profile, or when the server refuses the address.
    pub async fn move_to_address(
        &self,
        request: &AddressChangeRequest,
    ) -> Result<AddressLease, Fault> {
        self.check_overlay()?;
        let mut saved = self.saved().await;
        let profile = saved.profile.clone().ok_or(AgentError::NoProfile)?;
        let lease = self.companion().request_address(request).await?;
        if lease.host == profile.peer.host() {
            return Ok(lease);
        }
        let peer = &profile.peer;
        let moved = Peer::new(
            peer.name().clone(),
            peer.kind(),
            lease.host,
            peer.subnets().to_vec(),
        )?;
        let moved = ClientProfile {
            peer: moved,
            ..profile
        };
        self.handle().update(moved.clone()).await?;
        saved.profile = Some(moved);
        self.save(&saved);
        drop(saved);
        info!(host = %lease.host, "moved to a new address");
        if self.confirm_address().await {
            info!("the server answers at the new address");
        } else {
            warn!("the server did not answer at the new address yet; the sync keeps trying");
        }
        self.inner.wake.notify_one();
        Ok(lease)
    }

    /// Calls the companion from the new address until it answers or the tries run out.
    async fn confirm_address(&self) -> bool {
        for _ in 0..CONFIRM_TRIES {
            tokio::time::sleep(CONFIRM_EVERY).await;
            if self.companion().peers().await.is_ok() {
                return true;
            }
        }
        false
    }

    /// The services this device announces, as saved.
    pub async fn local_services(&self) -> Vec<LocalService> {
        self.saved().await.services.clone()
    }

    async fn set_local_services_now(
        &self,
        request: v1::SetLocalServicesRequest,
    ) -> Result<v1::LocalServiceList, Fault> {
        let services = request
            .services
            .into_iter()
            .map(LocalService::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.replace_local_services(services).await?.into())
    }

    /// Checks and saves this device's services, then announces them when the server can be
    /// reached; otherwise the next sync round does.
    ///
    /// # Errors
    /// For services the server would refuse (a port twice, a name too long).
    pub async fn replace_local_services(
        &self,
        services: Vec<LocalService>,
    ) -> Result<Vec<LocalService>, Fault> {
        let specs: Vec<ServiceSpec> = services.iter().map(|local| local.service.clone()).collect();
        check_services(&specs).map_err(|refusal| Fault::Refused(refusal.into()))?;
        let mut saved = self.saved().await;
        saved.services = services.clone();
        self.save(&saved);
        drop(saved);
        if self.check_overlay().is_ok()
            && let Err(error) = self.announce(None).await
        {
            warn!(%error, "the services are saved; the next sync announces them");
        }
        self.inner.wake.notify_one();
        Ok(services)
    }

    fn handle(&self) -> &AgentHandle {
        &self.inner.handle
    }

    /// The diagnostics report, redacted with the saved profile's values. The profile itself
    /// never goes into it.
    pub async fn diagnostics_report(&self, client: &str) -> diagnostics::Report {
        let (profile, kept) = {
            let saved = self.saved().await;
            (saved.profile.clone(), self.kept_lines(&saved))
        };
        let handle = self.handle();
        let status = handle.status().borrow().clone();
        let sources = &self.diagnostics;
        let child_logs = sources.read_child_logs();
        let updates = self
            .updates
            .as_ref()
            .map(|updates| updates.view().describe());
        let input = diagnostics::ReportInput {
            client,
            now: Timestamp::now(),
            started: handle.events().started(),
            system: &diagnostics::system_text(),
            status: &status,
            events: &handle.events().snapshot(),
            path: &handle.physical(),
            kept: &kept,
            updates: updates.as_deref(),
            agent_log: &sources.log_ring.lines(),
            child_logs: &child_logs,
        };
        diagnostics::build(&input, &diagnostics::Redactor::new(profile.as_ref()))
    }

    /// The services pinned in the current mode as the diagnostics lists them: the peer, the
    /// protocol and port, and the level that pins it.
    fn kept_lines(&self, saved: &Saved) -> Vec<String> {
        let Some(profile) = &saved.profile else {
            return Vec::new();
        };
        let status = self.handle().status().borrow().clone();
        let mode = mode_of(status.connection, status.selection);
        let known = saved.known();
        let mut lines: Vec<String> = pins::kept(
            mode,
            profile.overlay,
            profile.peer.name(),
            &known.peers,
            &known.services,
        )
        .into_iter()
        .map(|kept| {
            format!(
                "{}  {}/{}  {}",
                kept.peer, kept.pin.protocol, kept.pin.port, kept.level
            )
        })
        .collect();
        if !lines.is_empty()
            && pins::carries_pins_alone(mode)
            && let Some(own) = pins::companion(profile.overlay)
        {
            lines.push(format!(
                "the agent's own  {}/{}  its sync with the hub, not a service",
                own.protocol, own.port
            ));
        }
        lines
    }

    /// This device's own peer name, once it has a profile.
    pub async fn own_name(&self) -> Option<PeerName> {
        self.saved()
            .await
            .profile
            .as_ref()
            .map(|profile| profile.peer.name().clone())
    }

    async fn saved(&self) -> MutexGuard<'_, Saved> {
        self.inner.saved.lock().await
    }

    /// Saves `saved`. The change itself has happened, so a failed save is logged, not refused.
    fn save(&self, saved: &Saved) {
        if let Err(error) = self.inner.store.save(saved) {
            error!("cannot save {}: {error}", self.inner.store.path().display());
        }
    }

    fn current_selection(&self) -> Option<Selection> {
        self.handle().status().borrow().selection
    }

    /// Connects with `selection`, or with the one saved, and saves that it is connected.
    ///
    /// # Errors
    /// The agent's refusal: no profile, an exit the profile lacks, a plan not applied.
    pub async fn connect_with(&self, selection: Option<Selection>) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        self.handle().connect(selection).await?;
        saved.connected = true;
        saved.selection = self.current_selection().or(saved.selection);
        self.save(&saved);
        Ok(v1::Done {})
    }

    /// Disconnects and saves that it is off; *always* rules and kept services may stay up.
    ///
    /// # Errors
    /// The agent's refusal.
    pub async fn disconnect_now(&self) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        saved.connected = false;
        self.save(&saved);
        self.handle().disconnect().await?;
        Ok(v1::Done {})
    }

    /// Changes the profile or the exit, in place while connected, and saves the choice.
    ///
    /// # Errors
    /// Without a profile, or the agent's refusal.
    pub async fn change_selection(
        &self,
        change: impl FnOnce(&mut Selection),
    ) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        let mut selection = self.current_selection().ok_or(AgentError::NoProfile)?;
        change(&mut selection);
        self.handle().select(selection).await?;
        saved.selection = Some(selection);
        self.save(&saved);
        Ok(v1::Done {})
    }

    async fn import(
        &self,
        bundle: &[u8],
        start: Profile,
        connect: bool,
        name: Option<ProfileName>,
    ) -> Result<v1::BundleSummary, Fault> {
        let profile = read_bundle(bundle)?;
        let selection = Selection {
            profile: start,
            exit: Exit::Reality,
        };
        let replaces = self.saved().await.bundle_hub(&profile).replaces;
        let imported = self
            .import_profile(profile.clone(), selection, name)
            .await?;
        let hub = BundleHub {
            replaces,
            ..self.saved().await.bundle_hub(&profile)
        };
        if connect {
            match imported {
                Imported::First | Imported::Selected => {
                    self.connect_with(None).await?;
                }
                Imported::Updated(id) | Imported::Added(id) => {
                    self.connect_profile(&id.to_text()).await?;
                }
            }
        }
        Ok(bundle_summary(&profile, hub).into())
    }

    /// What `bundle` holds and what importing it would do, without importing it.
    async fn preview(&self, bundle: &[u8]) -> Result<v1::BundleSummary, Fault> {
        let profile = read_bundle(bundle)?;
        let hub = self.saved().await.bundle_hub(&profile);
        Ok(bundle_summary(&profile, hub).into())
    }

    /// Takes a bundle's `profile` (v0.3 M2.1): the first becomes the selected profile, one from
    /// the selected profile's hub replaces it, off, and forgets the directory of the one before;
    /// one from another hub already here replaces that profile, in place while it is connected;
    /// any other is added beside them, off.
    ///
    /// # Errors
    /// Every slot taken, or the agent's refusal.
    pub async fn import_profile(
        &self,
        profile: ClientProfile,
        selection: Selection,
        name: Option<ProfileName>,
    ) -> Result<Imported, Fault> {
        let mut saved = self.saved().await;
        let mut next = saved.clone();
        let imported = next.import(profile.clone(), name, selection)?;
        match imported {
            Imported::First | Imported::Selected => {
                self.handle().import(profile, selection).await?;
                next.selection = Some(selection);
                next.connected = false;
                next.directory = Directory::default();
                self.handle()
                    .set_profiles(selected_hub(&next), next.profiles.clone())
                    .await?;
            }
            Imported::Updated(_) | Imported::Added(_) => {
                self.handle()
                    .set_profiles(selected_hub(&next), next.profiles.clone())
                    .await?;
            }
        }
        *saved = next;
        self.save(&saved);
        Ok(imported)
    }

    /// Replaces the selected profile with `profile`, off, and forgets the directory of the one
    /// before, as every import did before several hubs: for a device that holds one hub at a
    /// time (Android until v0.3 M2.4).
    ///
    /// # Errors
    /// The agent's refusal.
    pub async fn replace_profile(
        &self,
        profile: ClientProfile,
        selection: Selection,
    ) -> Result<(), Fault> {
        let mut saved = self.saved().await;
        self.handle().import(profile.clone(), selection).await?;
        saved.profile = Some(profile);
        saved.hub = None;
        saved.selection = Some(selection);
        saved.connected = false;
        saved.directory = Directory::default();
        self.save(&saved);
        Ok(())
    }

    /// Every hub profile as the status has it, the selected one first.
    pub fn profiles(&self) -> Vec<ProfileStatus> {
        self.status().borrow().profiles.clone()
    }

    /// Every hub profile as saved, the selected one first: `connected` is how the user left it,
    /// whatever runs now.
    pub async fn saved_hubs(&self) -> Vec<HubProfile> {
        self.saved().await.hubs()
    }

    /// Turns LAN direct on or off for this device and saves it. Off, every peer goes back to its
    /// hub at once. This happens before the saved state is free, which a dialling agent can hold
    /// for seconds; what is saved is then the last of several calls.
    pub async fn switch_lan_direct(&self, on: bool) {
        let board = self.handle().lan_direct();
        board.set_enabled(on);
        let mut saved = self.saved().await;
        saved.lan_direct = Some(board.is_enabled());
        self.save(&saved);
    }

    /// Saves that the user left the selected profile connected, without connecting it: for a
    /// device whose VPN waits for something first, as an Android phone's does for a network it
    /// may run on.
    pub async fn leave_connected(&self) {
        let mut saved = self.saved().await;
        saved.connected = true;
        self.save(&saved);
    }

    /// The hub `profile` is from, as an import that gives no name would take it.
    pub async fn bundle_hub(&self, profile: &ClientProfile) -> BundleHub {
        self.saved().await.bundle_hub(profile)
    }

    /// The id of the profile `key` names, its name or its id.
    fn find_profile(saved: &Saved, key: &str) -> Result<ProfileId, Fault> {
        saved
            .find(key)
            .ok_or_else(|| Error::UnknownProfile(key.to_owned()).into())
    }

    /// Connects the profile `key` names and saves that it is connected (v0.3 M2.1). The selected
    /// one connects as Connect does; another is refused while its overlay overlaps a connected
    /// profile's.
    ///
    /// # Errors
    /// No such profile, an overlap, or the agent's refusal.
    pub async fn connect_profile(&self, key: &str) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        let id = Self::find_profile(&saved, key)?;
        if saved.selected_hub().is_some_and(|hub| hub.id() == id) {
            drop(saved);
            return self.connect_with(None).await;
        }
        let mut next = saved.clone();
        let hub = next
            .mark(id, true)
            .ok_or_else(|| Error::UnknownProfile(key.to_owned()))?;
        let connected = next.hubs().into_iter().filter(|other| other.connected);
        shared::check_overlay(&hub, connected.collect::<Vec<_>>().iter())?;
        self.handle()
            .set_profiles(None, next.profiles.clone())
            .await?;
        *saved = next;
        self.save(&saved);
        Ok(v1::Done {})
    }

    /// Disconnects the profile `key` names and saves that it is off (v0.3 M2.1); the selected
    /// one disconnects as Disconnect does.
    ///
    /// # Errors
    /// No such profile, or the agent's refusal.
    pub async fn disconnect_profile(&self, key: &str) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        let id = Self::find_profile(&saved, key)?;
        if saved.selected_hub().is_some_and(|hub| hub.id() == id) {
            drop(saved);
            return self.disconnect_now().await;
        }
        saved.mark(id, false);
        self.save(&saved);
        self.handle()
            .set_profiles(None, saved.profiles.clone())
            .await?;
        Ok(v1::Done {})
    }

    /// Makes the profile `key` names the selected one, and saves it (v0.3 M2.1).
    ///
    /// # Errors
    /// No such profile, or the agent's refusal to connect it.
    pub async fn select_profile(&self, key: &str) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        let id = Self::find_profile(&saved, key)?;
        if saved.selected_hub().is_some_and(|hub| hub.id() == id) {
            return Ok(v1::Done {});
        }
        let to = saved
            .select(id)
            .ok_or_else(|| Error::UnknownProfile(key.to_owned()))?;
        self.save(&saved);
        self.handle().switch(to, saved.profiles.clone()).await?;
        Ok(v1::Done {})
    }

    /// Renames the profile `key` names; returns the name given (v0.3 M2.1).
    ///
    /// # Errors
    /// No such profile, a name that is not one DNS label, or the agent's refusal.
    pub async fn rename_profile(&self, key: &str, name: &str) -> Result<ProfileName, Fault> {
        let name: ProfileName = name.parse()?;
        let mut saved = self.saved().await;
        let id = Self::find_profile(&saved, key)?;
        let given = saved
            .rename(id, name)
            .ok_or_else(|| Error::UnknownProfile(key.to_owned()))?;
        self.handle()
            .set_profiles(selected_hub(&saved), saved.profiles.clone())
            .await?;
        self.save(&saved);
        Ok(given)
    }

    /// Disconnects and forgets the profile `key` names, which must not be the selected one
    /// (v0.3 M2.1).
    ///
    /// # Errors
    /// No such profile, the selected one, or the agent's refusal.
    pub async fn remove_profile(&self, key: &str) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        let id = Self::find_profile(&saved, key)?;
        if saved.selected_hub().is_some_and(|hub| hub.id() == id) {
            return Err(AgentError::ProfileConflict {
                detail: "the selected profile cannot be removed; select another first".to_owned(),
            }
            .into());
        }
        saved.remove(id);
        self.save(&saved);
        self.handle()
            .set_profiles(None, saved.profiles.clone())
            .await?;
        Ok(v1::Done {})
    }

    /// The rule lists as saved.
    pub async fn rule_lists(&self) -> RuleLists {
        self.saved().await.rules.clone()
    }

    /// The rule lists, adapter rules and adapter exceptions as a rules file.
    pub async fn rules_file(&self) -> String {
        let saved = self.saved().await;
        saved.rules.to_rules_file_with(
            &saved.adapter_rules,
            &saved.adapter_exceptions,
            &saved.names(),
        )
    }

    /// Changes the rule lists with `change`, then hands the result to the agent and saves it,
    /// as one change: a refusal anywhere leaves the lists as they were.
    ///
    /// # Errors
    /// What `change` returns, or the agent's refusal of the new plan.
    pub async fn edit_rules<T>(
        &self,
        change: impl FnOnce(&mut RuleLists) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let mut saved = self.saved().await;
        let mut rules = saved.rules.clone();
        let value = change(&mut rules)?;
        self.apply_rules(&mut saved, rules).await?;
        Ok(value)
    }

    /// Hands `rules` to the agent, then keeps and saves them.
    async fn apply_rules(&self, saved: &mut Saved, rules: RuleLists) -> Result<(), Fault> {
        self.handle().set_rules(rules.clone()).await?;
        saved.rules = rules;
        self.save(saved);
        Ok(())
    }

    async fn add_rule_now(&self, request: v1::AddRuleRequest) -> Result<v1::RoutingRule, Fault> {
        let list = RuleListKind::try_from(request.list())?;
        let rule = parse_rule(&request.value, request.domain_match())?;
        let via = self.rule_profile(request.profile.as_deref(), list).await?;
        self.edit_rules(|rules| {
            rules.add(list, rule.clone())?;
            rules.set_via(&rule, via);
            Ok(())
        })
        .await?;
        Ok(rule_to_proto(rule, via))
    }

    /// Places `caller` in the group of the application rules `request` names; returns why not,
    /// when the agent does not.
    async fn place_now(
        &self,
        caller: Option<Caller>,
        request: &v1::PlaceCallerRequest,
    ) -> Result<Option<PlaceRefusal>, Fault> {
        let place = match &request.app {
            Some(app) => Place::App(app.parse()?),
            None => {
                let list = RuleListKind::try_from(request.list())?;
                let via = self.rule_profile(request.profile.as_deref(), list).await?;
                Place::Group(AppGroup::from(overlay_core::Verdict { list, via }))
            }
        };
        match self.handle().place(caller, place).await {
            Ok(()) => Ok(None),
            Err(Error::Placement(reason)) => Ok(Some(reason)),
            Err(error) => Err(error.into()),
        }
    }

    /// The hub profile a rule on `list` is asked to go through; `None` when `key` is unset or
    /// empty, which is the selected profile. A *never* rule goes direct and can name none.
    async fn rule_profile(
        &self,
        key: Option<&str>,
        list: RuleListKind,
    ) -> Result<Option<ProfileId>, Fault> {
        let Some(key) = key.filter(|key| !key.is_empty()) else {
            return Ok(None);
        };
        if list == RuleListKind::Never {
            return Err(Fault::Status(Status::invalid_argument(
                "a never rule goes direct: only an always rule can name a profile",
            )));
        }
        let saved = self.saved().await;
        Self::find_profile(&saved, key).map(Some)
    }

    async fn update_rule_now(
        &self,
        request: v1::UpdateRuleRequest,
    ) -> Result<v1::RoutingRule, Fault> {
        let list = RuleListKind::try_from(request.list())?;
        let new = parse_rule(&request.value, request.domain_match())?;
        let old = required_rule(request.rule, "UpdateRuleRequest.rule")?;
        let changed = request.profile.is_some();
        let via = self.rule_profile(request.profile.as_deref(), list).await?;
        let via = self
            .edit_rules(|rules| {
                rules
                    .replace(&old, list, new.clone())
                    .ok_or(AgentError::RuleNotFound { rule: old })??;
                if changed {
                    rules.set_via(&new, via);
                }
                Ok(rules.via(&new))
            })
            .await?;
        Ok(rule_to_proto(new, via))
    }

    async fn remove_rule_now(&self, request: v1::RemoveRuleRequest) -> Result<i32, Fault> {
        let old = required_rule(request.rule, "RemoveRuleRequest.rule")?;
        let list = self
            .edit_rules(|rules| {
                Ok(rules
                    .remove(&old)
                    .ok_or(AgentError::RuleNotFound { rule: old })?)
            })
            .await?;
        Ok(v1::RuleList::from(list).into())
    }

    async fn import_rules_now(
        &self,
        request: v1::ImportRulesRequest,
    ) -> Result<v1::RuleImport, Fault> {
        let imported = self
            .import_rules_file(&request.content, request.dry_run)
            .await?;
        Ok(contract::rule_import_to_proto(
            imported.rules,
            imported.adapters_applied,
            imported.exceptions_applied,
        ))
    }

    /// Adds a rules file's rules, adapter rules and adapter exceptions to those kept (a dry run
    /// only reports what it would add), and returns what it took and skipped.
    ///
    /// # Errors
    /// The agent's refusal of the new plan.
    pub async fn import_rules_file(
        &self,
        content: &[u8],
        dry_run: bool,
    ) -> Result<ImportedFile, Fault> {
        let mut saved = self.saved().await;
        let mut rules = saved.rules.clone();
        let mut adapter_rules = saved.adapter_rules.clone();
        let mut exceptions = saved.adapter_exceptions.clone();
        let mut import = rules.import_with(content, &saved.names());
        let adapters = adapter_rules.import(content);
        let excepted = exceptions.import(content);
        import.skipped.extend(adapters.skipped);
        import.skipped.extend(excepted.skipped);
        import.skipped.sort_by_key(|skipped| skipped.line);
        if !dry_run && import.added.total() > 0 {
            self.apply_rules(&mut saved, rules).await?;
        }
        if !dry_run && adapters.applied > 0 {
            self.apply_adapter_rules(&mut saved, adapter_rules).await?;
        }
        if !dry_run && excepted.applied > 0 {
            self.apply_exceptions(&mut saved, exceptions).await?;
        }
        Ok(ImportedFile {
            rules: import,
            adapters_applied: adapters.applied,
            exceptions_applied: excepted.applied,
        })
    }

    /// Hands `exceptions` to the agent, then keeps and saves them.
    async fn apply_exceptions(
        &self,
        saved: &mut Saved,
        exceptions: AdapterExceptions,
    ) -> Result<(), Fault> {
        self.handle()
            .set_adapter_exceptions(exceptions.clone())
            .await?;
        saved.adapter_exceptions = exceptions;
        self.save(saved);
        Ok(())
    }

    async fn set_adapter_exception_now(
        &self,
        request: v1::SetAdapterExceptionRequest,
    ) -> Result<v1::AdapterException, Fault> {
        let asked = request.exception.ok_or(MappingError::Missing {
            field: "SetAdapterExceptionRequest.exception",
        })?;
        let app: AppId = asked.app.parse()?;
        let adapters: Vec<AdapterId> = asked
            .adapters
            .iter()
            .map(|id| id.parse())
            .collect::<Result<_, ValidationError>>()?;
        let exception = AdapterException::new(app, adapters).ok_or_else(|| {
            Fault::Status(Status::invalid_argument(format!(
                "an application prefers 1 to {MAX_EXCEPTION_ADAPTERS} adapters"
            )))
        })?;
        let mut saved = self.saved().await;
        let mut exceptions = saved.adapter_exceptions.clone();
        if exceptions.set(exception.clone()) {
            self.apply_exceptions(&mut saved, exceptions).await?;
        }
        Ok(exception.into())
    }

    async fn clear_adapter_exception_now(
        &self,
        request: v1::ClearAdapterExceptionRequest,
    ) -> Result<bool, Fault> {
        let app: AppId = request.app.parse()?;
        let mut saved = self.saved().await;
        let mut exceptions = saved.adapter_exceptions.clone();
        let cleared = exceptions.clear(&app);
        if cleared {
            self.apply_exceptions(&mut saved, exceptions).await?;
        }
        Ok(cleared)
    }

    /// Hands `rules` to the agent, then keeps and saves them.
    async fn apply_adapter_rules(
        &self,
        saved: &mut Saved,
        rules: AdapterRules,
    ) -> Result<(), Fault> {
        self.handle().set_adapter_rules(rules.clone()).await?;
        saved.adapter_rules = rules;
        self.save(saved);
        Ok(())
    }

    async fn set_adapter_rule_now(
        &self,
        request: v1::SetAdapterRuleRequest,
    ) -> Result<v1::AdapterRuleEntry, Fault> {
        refuse_profile(request.profile.as_deref())?;
        let id: AdapterId = request.id.parse()?;
        let rule = AdapterRule::try_from(request.rule.ok_or(MappingError::Missing {
            field: "SetAdapterRuleRequest.rule",
        })?)?;
        if rule == AdapterRule::Automatic {
            return Err(Fault::Status(Status::invalid_argument(
                "to make an adapter automatic, clear its rule",
            )));
        }
        let entry = AdapterRuleEntry::new(id, rule, None);
        let mut saved = self.saved().await;
        let mut rules = saved.adapter_rules.clone();
        if rules.set(entry.clone()) {
            self.apply_adapter_rules(&mut saved, rules).await?;
        }
        Ok(entry.into())
    }

    async fn clear_adapter_rule_now(
        &self,
        request: v1::ClearAdapterRuleRequest,
    ) -> Result<bool, Fault> {
        refuse_profile(request.profile.as_deref())?;
        let id: AdapterId = request.id.parse()?;
        let mut saved = self.saved().await;
        let mut rules = saved.adapter_rules.clone();
        let cleared = rules.clear(&id, None);
        if cleared {
            self.apply_adapter_rules(&mut saved, rules).await?;
        }
        Ok(cleared)
    }
}

/// Reads a node bundle; a phone's profile belongs in the sing-box app.
/// The selected profile's name and slot as `saved` has them; `None` without a profile.
fn selected_hub(saved: &Saved) -> Option<SelectedHub> {
    saved.selected_hub().map(|hub| SelectedHub {
        name: hub.name,
        slot: hub.slot,
    })
}

fn bundle_summary(profile: &ClientProfile, hub: BundleHub) -> BundleSummary {
    BundleSummary {
        peer: profile.peer.clone(),
        exits: profile.exits(),
        overlay: profile.overlay,
        hub: Some(hub),
    }
}

/// Reads a bundle for this kind of device.
fn read_bundle(bytes: &[u8]) -> Result<ClientProfile, Fault> {
    let profile = BundleFile::read(bytes).map_err(|_| AgentError::BundleNotRecognized)?;
    if profile.peer.kind() == DeviceKind::App {
        return Err(AgentError::BundleForPhone {
            name: profile.peer.name().clone(),
        }
        .into());
    }
    Ok(profile)
}

/// Refuses an adapter rule for a named profile: every profile's sockets use the same adapters.
fn refuse_profile(profile: Option<&str>) -> Result<(), Fault> {
    match profile {
        Some(name) if !name.is_empty() => Err(Fault::Status(Status::invalid_argument(
            "adapter rules are for every profile in this version: leave profile unset",
        ))),
        _ => Ok(()),
    }
}

/// Parses a rule as the add form sends it. The match matters for domains only, so an address
/// or a range is accepted with the match left unspecified.
fn parse_rule(value: &str, matching: v1::DomainMatch) -> Result<RoutingRule, Fault> {
    let decoded = DomainMatch::try_from(matching);
    let rule = RoutingRule::parse(value, decoded.clone().unwrap_or_default())?;
    match (rule, decoded) {
        (RoutingRule::Domain(_) | RoutingRule::DomainSuffix(_), Err(error)) => Err(error.into()),
        (rule, _) => Ok(rule),
    }
}

fn required_rule(rule: Option<v1::RoutingRule>, field: &'static str) -> Result<RoutingRule, Fault> {
    let rule = rule.ok_or(MappingError::Missing { field })?;
    Ok(RoutingRule::try_from(rule)?)
}

fn export_failed(error: &dyn std::fmt::Display) -> Fault {
    error!(%error, "cannot render an exported bundle");
    Fault::from(AgentError::AgentFailure)
}

/// Renders an exported profile as the files to save: a `.groupn` bundle for a node or a GrouPN
/// phone, or a sing-box phone's profiles, as the server would make them.
fn exported_files(profile: &ClientProfile) -> Result<Vec<v1::ExportedFile>, Fault> {
    if profile.peer.kind() == DeviceKind::Node || profile.peer.is_groupn_phone() {
        let content = BundleFile::new(profile.clone())
            .to_json()
            .map_err(|error| export_failed(&error))?;
        return Ok(vec![v1::ExportedFile {
            name: format!("{}.{BUNDLE_EXTENSION}", profile.peer.name()),
            content: content.into_bytes(),
        }]);
    }
    Ok(overlay_core::client_files(profile, &RuleLists::new())
        .map_err(|error| export_failed(&error))?
        .into_iter()
        .map(|file| v1::ExportedFile {
            name: file
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&file.path)
                .to_owned(),
            content: file.contents.into_bytes(),
        })
        .collect())
}

/// A GrouPN phone's bundle as a QR code for its app to scan; `None` for any other peer.
fn exported_qr(profile: &ClientProfile) -> Result<Option<v1::QrCode>, Fault> {
    if !profile.peer.is_groupn_phone() {
        return Ok(None);
    }
    crate::qr::bundle_qr(&BundleFile::new(profile.clone()))
        .map(Some)
        .map_err(|error| export_failed(&error))
}

#[tonic::async_trait]
impl v1::agent_server::Agent for AgentService {
    type WatchStatusStream = ReceiverStream<Result<v1::WatchStatusResponse, Status>>;

    async fn get_agent_info(
        &self,
        _request: Request<v1::GetAgentInfoRequest>,
    ) -> Result<Response<v1::GetAgentInfoResponse>, Status> {
        let info = v1::AgentInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            contract_revision: CONTRACT_REVISION,
        };
        reply!(
            self,
            GetAgentInfoResponse,
            get_agent_info_response,
            Info,
            Ok::<_, Fault>(info)
        )
    }

    async fn watch_status(
        &self,
        _request: Request<v1::WatchStatusRequest>,
    ) -> Result<Response<Self::WatchStatusStream>, Status> {
        let mut statuses = self.handle().status();
        let mut stopping = self.inner.stopping.clone();
        let (sender, receiver) = mpsc::channel(STATUS_BUFFER);
        tokio::spawn(async move {
            loop {
                let status = statuses.borrow_and_update().clone();
                let message = v1::WatchStatusResponse {
                    status: Some(status.into()),
                };
                if sender.send(Ok(message)).await.is_err() {
                    break;
                }
                // The caller cancelled (above), the agent stopped, or the server is stopping.
                let changed = tokio::select! {
                    changed = statuses.changed() => changed.is_ok(),
                    _ = stopping.wait_for(|stop| *stop) => false,
                };
                if !changed {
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
        reply!(
            self,
            ConnectResponse,
            connect_response,
            Done,
            self.connect_with(selection).await
        )
    }

    async fn disconnect(
        &self,
        _request: Request<v1::DisconnectRequest>,
    ) -> Result<Response<v1::DisconnectResponse>, Status> {
        reply!(
            self,
            DisconnectResponse,
            disconnect_response,
            Done,
            self.disconnect_now().await
        )
    }

    async fn set_profile(
        &self,
        request: Request<v1::SetProfileRequest>,
    ) -> Result<Response<v1::SetProfileResponse>, Status> {
        let profile = Profile::try_from(request.into_inner().profile())?;
        let result = self
            .change_selection(|selection| selection.profile = profile)
            .await;
        reply!(self, SetProfileResponse, set_profile_response, Done, result)
    }

    async fn set_exit(
        &self,
        request: Request<v1::SetExitRequest>,
    ) -> Result<Response<v1::SetExitResponse>, Status> {
        let exit = Exit::try_from(request.into_inner().exit())?;
        let result = self
            .change_selection(|selection| selection.exit = exit)
            .await;
        reply!(self, SetExitResponse, set_exit_response, Done, result)
    }

    async fn list_peers(
        &self,
        _request: Request<v1::ListPeersRequest>,
    ) -> Result<Response<v1::ListPeersResponse>, Status> {
        let result = self.list_peers_now().await;
        reply!(self, ListPeersResponse, list_peers_response, Peers, result)
    }

    async fn list_devices(
        &self,
        _request: Request<v1::ListDevicesRequest>,
    ) -> Result<Response<v1::ListDevicesResponse>, Status> {
        let devices = self.devices().await;
        Ok(Response::new(v1::ListDevicesResponse {
            result: Some(v1::list_devices_response::Result::Devices(devices.into())),
        }))
    }

    async fn list_peer_names(
        &self,
        _request: Request<v1::ListPeerNamesRequest>,
    ) -> Result<Response<v1::ListPeerNamesResponse>, Status> {
        let names = self.peer_names();
        Ok(Response::new(v1::ListPeerNamesResponse {
            result: Some(v1::list_peer_names_response::Result::Names(names.into())),
        }))
    }

    async fn list_services(
        &self,
        _request: Request<v1::ListServicesRequest>,
    ) -> Result<Response<v1::ListServicesResponse>, Status> {
        let result = self.list_services_now().await;
        reply!(
            self,
            ListServicesResponse,
            list_services_response,
            Services,
            result
        )
    }

    async fn list_free_addresses(
        &self,
        _request: Request<v1::ListFreeAddressesRequest>,
    ) -> Result<Response<v1::ListFreeAddressesResponse>, Status> {
        let result = self.free_addresses_now().await;
        reply!(
            self,
            ListFreeAddressesResponse,
            list_free_addresses_response,
            Free,
            result
        )
    }

    async fn request_address(
        &self,
        request: Request<v1::RequestAddressRequest>,
    ) -> Result<Response<v1::RequestAddressResponse>, Status> {
        let result = self.request_address_now(request.into_inner()).await;
        reply!(
            self,
            RequestAddressResponse,
            request_address_response,
            Lease,
            result
        )
    }

    async fn list_local_services(
        &self,
        _request: Request<v1::ListLocalServicesRequest>,
    ) -> Result<Response<v1::ListLocalServicesResponse>, Status> {
        let services = self.local_services().await;
        reply!(
            self,
            ListLocalServicesResponse,
            list_local_services_response,
            Services,
            Ok::<_, Fault>(services.into())
        )
    }

    async fn set_local_services(
        &self,
        request: Request<v1::SetLocalServicesRequest>,
    ) -> Result<Response<v1::SetLocalServicesResponse>, Status> {
        let result = self.set_local_services_now(request.into_inner()).await;
        reply!(
            self,
            SetLocalServicesResponse,
            set_local_services_response,
            Services,
            result
        )
    }

    async fn list_rules(
        &self,
        _request: Request<v1::ListRulesRequest>,
    ) -> Result<Response<v1::ListRulesResponse>, Status> {
        let rules = self.rule_lists().await;
        reply!(
            self,
            ListRulesResponse,
            list_rules_response,
            Rules,
            Ok::<_, Fault>(rules.into())
        )
    }

    async fn add_rule(
        &self,
        request: Request<v1::AddRuleRequest>,
    ) -> Result<Response<v1::AddRuleResponse>, Status> {
        let result = self.add_rule_now(request.into_inner()).await;
        reply!(self, AddRuleResponse, add_rule_response, Rule, result)
    }

    async fn update_rule(
        &self,
        request: Request<v1::UpdateRuleRequest>,
    ) -> Result<Response<v1::UpdateRuleResponse>, Status> {
        let result = self.update_rule_now(request.into_inner()).await;
        reply!(self, UpdateRuleResponse, update_rule_response, Rule, result)
    }

    async fn remove_rule(
        &self,
        request: Request<v1::RemoveRuleRequest>,
    ) -> Result<Response<v1::RemoveRuleResponse>, Status> {
        let result = self.remove_rule_now(request.into_inner()).await;
        reply!(
            self,
            RemoveRuleResponse,
            remove_rule_response,
            RemovedFrom,
            result
        )
    }

    async fn import_rules(
        &self,
        request: Request<v1::ImportRulesRequest>,
    ) -> Result<Response<v1::ImportRulesResponse>, Status> {
        let result = self.import_rules_now(request.into_inner()).await;
        reply!(
            self,
            ImportRulesResponse,
            import_rules_response,
            Report,
            result
        )
    }

    async fn export_rules(
        &self,
        _request: Request<v1::ExportRulesRequest>,
    ) -> Result<Response<v1::ExportRulesResponse>, Status> {
        let file = v1::ExportedFile {
            name: RULES_FILE_NAME.to_owned(),
            content: self.rules_file().await.into_bytes(),
        };
        reply!(
            self,
            ExportRulesResponse,
            export_rules_response,
            File,
            Ok::<_, Fault>(file)
        )
    }

    async fn preview_bundle(
        &self,
        request: Request<v1::PreviewBundleRequest>,
    ) -> Result<Response<v1::PreviewBundleResponse>, Status> {
        let result = self.preview(&request.into_inner().bundle).await;
        reply!(
            self,
            PreviewBundleResponse,
            preview_bundle_response,
            Summary,
            result
        )
    }

    async fn import_bundle(
        &self,
        request: Request<v1::ImportBundleRequest>,
    ) -> Result<Response<v1::ImportBundleResponse>, Status> {
        let request = request.into_inner();
        let start = Profile::try_from(request.start_profile())?;
        let name = request
            .name
            .as_deref()
            .map(str::parse::<ProfileName>)
            .transpose()
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let result = self
            .import(&request.bundle, start, request.connect, name)
            .await;
        reply!(
            self,
            ImportBundleResponse,
            import_bundle_response,
            Summary,
            result
        )
    }

    async fn create_admin_challenge(
        &self,
        request: Request<v1::CreateAdminChallengeRequest>,
    ) -> Result<Response<v1::CreateAdminChallengeResponse>, Status> {
        let result = self.admin_challenge_now(request.into_inner()).await;
        reply!(
            self,
            CreateAdminChallengeResponse,
            create_admin_challenge_response,
            Challenge,
            result
        )
    }

    async fn run_admin_action(
        &self,
        request: Request<v1::RunAdminActionRequest>,
    ) -> Result<Response<v1::RunAdminActionResponse>, Status> {
        let result = self.run_admin_now(request.into_inner()).await;
        reply!(
            self,
            RunAdminActionResponse,
            run_admin_action_response,
            Outcome,
            result
        )
    }

    async fn get_audit_log(
        &self,
        request: Request<v1::GetAuditLogRequest>,
    ) -> Result<Response<v1::GetAuditLogResponse>, Status> {
        let result = self.audit_log_now(request.into_inner()).await;
        reply!(
            self,
            GetAuditLogResponse,
            get_audit_log_response,
            Log,
            result
        )
    }

    async fn get_server_settings(
        &self,
        _request: Request<v1::GetServerSettingsRequest>,
    ) -> Result<Response<v1::GetServerSettingsResponse>, Status> {
        let result = self.server_settings_now().await;
        reply!(
            self,
            GetServerSettingsResponse,
            get_server_settings_response,
            Settings,
            result
        )
    }

    async fn export_diagnostics(
        &self,
        request: Request<v1::ExportDiagnosticsRequest>,
    ) -> Result<Response<v1::ExportDiagnosticsResponse>, Status> {
        let report = self.diagnostics_report(&request.into_inner().client).await;
        info!(bytes = report.text.len(), "diagnostics exported");
        let report = v1::DiagnosticsReport {
            file_name: report.file_name,
            text: report.text,
        };
        reply!(
            self,
            ExportDiagnosticsResponse,
            export_diagnostics_response,
            Report,
            Ok::<_, Fault>(report)
        )
    }

    async fn get_updates(
        &self,
        _request: Request<v1::GetUpdatesRequest>,
    ) -> Result<Response<v1::GetUpdatesResponse>, Status> {
        let result = self
            .updates()
            .map(|updates| updates_to_proto(&updates.view()));
        reply!(
            self,
            GetUpdatesResponse,
            get_updates_response,
            Updates,
            result
        )
    }

    async fn set_auto_update(
        &self,
        request: Request<v1::SetAutoUpdateRequest>,
    ) -> Result<Response<v1::SetAutoUpdateResponse>, Status> {
        let enabled = request.into_inner().enabled;
        let result = self.updates().map(|updates| {
            updates.set_enabled(enabled);
            v1::Done {}
        });
        reply!(
            self,
            SetAutoUpdateResponse,
            set_auto_update_response,
            Done,
            result
        )
    }

    async fn set_lan_direct(
        &self,
        request: Request<v1::SetLanDirectRequest>,
    ) -> Result<Response<v1::SetLanDirectResponse>, Status> {
        self.switch_lan_direct(request.into_inner().enabled).await;
        reply!(
            self,
            SetLanDirectResponse,
            set_lan_direct_response,
            Done,
            Ok::<_, Fault>(v1::Done {})
        )
    }

    async fn check_for_updates(
        &self,
        _request: Request<v1::CheckForUpdatesRequest>,
    ) -> Result<Response<v1::CheckForUpdatesResponse>, Status> {
        let result = self.updates().map(|updates| {
            updates.check_now();
            v1::Done {}
        });
        reply!(
            self,
            CheckForUpdatesResponse,
            check_for_updates_response,
            Done,
            result
        )
    }

    async fn set_service_level(
        &self,
        request: Request<v1::SetServiceLevelRequest>,
    ) -> Result<Response<v1::SetServiceLevelResponse>, Status> {
        let result = self.set_service_level_now(request.into_inner()).await;
        reply!(
            self,
            SetServiceLevelResponse,
            set_service_level_response,
            Done,
            result
        )
    }

    async fn place_caller(
        &self,
        request: Request<v1::PlaceCallerRequest>,
    ) -> Result<Response<v1::PlaceCallerResponse>, Status> {
        use v1::place_caller_response::Result as Answer;

        let caller = caller_of(request.extensions().get::<PeerInfo>());
        let answer = match self.place_now(caller, request.get_ref()).await {
            Ok(None) => Answer::Placed(v1::Done {}),
            Ok(Some(reason)) => Answer::Refused(v1::PlaceCallerRefused {
                reason: v1::PlaceRefusal::from(reason).into(),
            }),
            Err(Fault::Refused(error)) => {
                Answer::Error(InOverlay::new(error, self.overlay()).into())
            }
            Err(Fault::Status(status)) => return Err(status),
        };
        Ok(Response::new(v1::PlaceCallerResponse {
            result: Some(answer),
        }))
    }

    async fn list_adapter_rules(
        &self,
        _request: Request<v1::ListAdapterRulesRequest>,
    ) -> Result<Response<v1::ListAdapterRulesResponse>, Status> {
        let rules = self.saved().await.adapter_rules.clone();
        reply!(
            self,
            ListAdapterRulesResponse,
            list_adapter_rules_response,
            Rules,
            Ok::<_, Fault>(rules.into())
        )
    }

    async fn set_adapter_rule(
        &self,
        request: Request<v1::SetAdapterRuleRequest>,
    ) -> Result<Response<v1::SetAdapterRuleResponse>, Status> {
        let result = self.set_adapter_rule_now(request.into_inner()).await;
        reply!(
            self,
            SetAdapterRuleResponse,
            set_adapter_rule_response,
            Entry,
            result
        )
    }

    async fn clear_adapter_rule(
        &self,
        request: Request<v1::ClearAdapterRuleRequest>,
    ) -> Result<Response<v1::ClearAdapterRuleResponse>, Status> {
        let result = self.clear_adapter_rule_now(request.into_inner()).await;
        reply!(
            self,
            ClearAdapterRuleResponse,
            clear_adapter_rule_response,
            Cleared,
            result
        )
    }

    async fn list_adapter_exceptions(
        &self,
        _request: Request<v1::ListAdapterExceptionsRequest>,
    ) -> Result<Response<v1::ListAdapterExceptionsResponse>, Status> {
        let exceptions = self.saved().await.adapter_exceptions.clone();
        reply!(
            self,
            ListAdapterExceptionsResponse,
            list_adapter_exceptions_response,
            Exceptions,
            Ok::<_, Fault>(exceptions.into())
        )
    }

    async fn set_adapter_exception(
        &self,
        request: Request<v1::SetAdapterExceptionRequest>,
    ) -> Result<Response<v1::SetAdapterExceptionResponse>, Status> {
        let result = self.set_adapter_exception_now(request.into_inner()).await;
        reply!(
            self,
            SetAdapterExceptionResponse,
            set_adapter_exception_response,
            Exception,
            result
        )
    }

    async fn clear_adapter_exception(
        &self,
        request: Request<v1::ClearAdapterExceptionRequest>,
    ) -> Result<Response<v1::ClearAdapterExceptionResponse>, Status> {
        let result = self.clear_adapter_exception_now(request.into_inner()).await;
        reply!(
            self,
            ClearAdapterExceptionResponse,
            clear_adapter_exception_response,
            Cleared,
            result
        )
    }

    async fn list_profiles(
        &self,
        _request: Request<v1::ListProfilesRequest>,
    ) -> Result<Response<v1::ListProfilesResponse>, Status> {
        let list = v1::ProfileList {
            profiles: self.profiles().into_iter().map(Into::into).collect(),
        };
        reply!(
            self,
            ListProfilesResponse,
            list_profiles_response,
            Profiles,
            Ok::<_, Fault>(list)
        )
    }

    async fn connect_profile(
        &self,
        request: Request<v1::ConnectProfileRequest>,
    ) -> Result<Response<v1::ConnectProfileResponse>, Status> {
        let result = self.connect_profile(&request.into_inner().profile).await;
        reply!(
            self,
            ConnectProfileResponse,
            connect_profile_response,
            Done,
            result
        )
    }

    async fn disconnect_profile(
        &self,
        request: Request<v1::DisconnectProfileRequest>,
    ) -> Result<Response<v1::DisconnectProfileResponse>, Status> {
        let result = self.disconnect_profile(&request.into_inner().profile).await;
        reply!(
            self,
            DisconnectProfileResponse,
            disconnect_profile_response,
            Done,
            result
        )
    }

    async fn select_profile(
        &self,
        request: Request<v1::SelectProfileRequest>,
    ) -> Result<Response<v1::SelectProfileResponse>, Status> {
        let result = self.select_profile(&request.into_inner().profile).await;
        reply!(
            self,
            SelectProfileResponse,
            select_profile_response,
            Done,
            result
        )
    }

    async fn rename_profile(
        &self,
        request: Request<v1::RenameProfileRequest>,
    ) -> Result<Response<v1::RenameProfileResponse>, Status> {
        let request = request.into_inner();
        let result = self
            .rename_profile(&request.profile, &request.name)
            .await
            .map(|name| name.to_string());
        reply!(
            self,
            RenameProfileResponse,
            rename_profile_response,
            Name,
            result
        )
    }

    async fn remove_profile(
        &self,
        request: Request<v1::RemoveProfileRequest>,
    ) -> Result<Response<v1::RemoveProfileResponse>, Status> {
        let result = self.remove_profile(&request.into_inner().profile).await;
        reply!(
            self,
            RemoveProfileResponse,
            remove_profile_response,
            Done,
            result
        )
    }
}

/// The process behind a request, from the credentials the transport read when the connection
/// was accepted: only a Unix socket gives a pid and a numeric user, so any other caller, and a
/// pid the OS did not say, is unknown. The agent places that process and no other, so a caller
/// can only place itself.
fn caller_of(peer: Option<&PeerInfo>) -> Option<Caller> {
    let peer = peer?;
    let uid = peer.user.parse().ok()?;
    (peer.pid != 0).then_some(Caller { pid: peer.pid, uid })
}

fn updates_to_proto(view: &UpdateView) -> v1::Updates {
    let outcome = |outcome: &Option<Outcome>| {
        outcome.as_ref().map(|outcome| v1::UpdateOutcome {
            at: Some(contract::timestamp_to_proto(outcome.at)),
            result: update_result(outcome.result) as i32,
            version: outcome.version.clone(),
            detail: outcome.detail.clone(),
        })
    };
    v1::Updates {
        enabled: view.enabled,
        installed_version: view.installed.clone(),
        latest_version: view.latest.clone(),
        last_check: outcome(&view.last_check),
        last_install: outcome(&view.last_install),
    }
}

fn update_result(verdict: Verdict) -> v1::UpdateResult {
    match verdict {
        Verdict::UpToDate => v1::UpdateResult::UpToDate,
        Verdict::Available => v1::UpdateResult::Available,
        Verdict::Installing => v1::UpdateResult::Installing,
        Verdict::Installed => v1::UpdateResult::Installed,
        Verdict::RolledBack => v1::UpdateResult::RolledBack,
        Verdict::Failed => v1::UpdateResult::Failed,
        Verdict::Refused => v1::UpdateResult::Refused,
        Verdict::NoBuild => v1::UpdateResult::NoBuild,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(user: &str, pid: u32) -> PeerInfo {
        PeerInfo {
            user: user.to_owned(),
            pid,
            admin: false,
            detail: String::new(),
        }
    }

    #[test]
    fn test_the_caller_is_the_pid_and_user_the_socket_gave() {
        assert_eq!(
            caller_of(Some(&peer("1000", 4242))),
            Some(Caller {
                pid: 4242,
                uid: 1000
            })
        );
    }

    #[test]
    fn test_a_caller_the_transport_could_not_identify_is_unknown() {
        assert_eq!(caller_of(None), None, "a request with no connection info");
        assert_eq!(caller_of(Some(&peer("1000", 0))), None, "no pid");
        assert_eq!(
            caller_of(Some(&peer("S-1-5-21-1-2-3-1001", 4242))),
            None,
            "a Windows SID is no user id"
        );
    }
}
