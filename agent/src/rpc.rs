//! The contract's `Agent` service (M3.1) over a running [`Agent`](crate::Agent): what the apps
//! and the CLI call through the local pipe or socket.
//!
//! Requests that change the agent wait for its answer, so refusals come back typed, and every
//! accepted change is saved ([`Store`]) before the answer goes out. Admin calls are relayed to
//! the server companion, which checks every signature (M3.3). Peers, services and addresses
//! answer UNIMPLEMENTED until M3.4; rules files wait for their format (M5.5).

use std::{io, sync::Arc};

use contract::{
    AgentError, BundleSummary, CONTRACT_REVISION, MappingError, admin_outcome_to_proto, v1,
};
use shared::{
    AdminOutcome, ClientProfile, ConnectionState, DeviceKind, DomainMatch, Exit, Profile,
    RoutingRule, RuleError, RuleListKind, RuleLists, Selection, ValidationError,
    api::{AdminChallengeRequest, SignedAdminAction},
    bundle::{BUNDLE_EXTENSION, BundleFile},
};
use tokio::sync::{Mutex, MutexGuard, mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};
use tracing::{error, info, warn};

use crate::{
    AgentHandle, Error,
    companion::{Companion, CompanionError},
    store::{Saved, Store},
};

/// How many status messages wait for a slow watcher before the stream waits for it.
const STATUS_BUFFER: usize = 16;

/// Why a call did not succeed: refused under the contract, or a fault below it.
#[derive(Debug)]
enum Fault {
    Refused(contract::Error),
    Status(Status),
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
            CompanionError::Malformed(reason) => {
                error!(%reason, "the server companion answered something unexpected");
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
            Error::Stopped => Self::Status(Status::unavailable("the agent is stopping")),
        }
    }
}

/// Builds a unary response from a result: `$ok` is the success case of the response's oneof.
macro_rules! reply {
    ($response:ident, $oneof:ident, $ok:ident, $result:expr) => {
        match $result {
            Ok(value) => Ok(Response::new(v1::$response {
                result: Some(v1::$oneof::Result::$ok(value)),
            })),
            Err(Fault::Refused(error)) => Ok(Response::new(v1::$response {
                result: Some(v1::$oneof::Result::Error(error.into())),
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
}

#[derive(Debug)]
struct Inner {
    handle: AgentHandle,
    store: Store,
    /// The saved state; held across each change so changes are saved in the order made.
    saved: Mutex<Saved>,
    /// Turns true when the server stops, ending the status streams so it can finish.
    stopping: watch::Receiver<bool>,
}

impl AgentService {
    /// Serves `handle`, first giving the agent what `store` saved: the profile and the rules
    /// at once, then a connect in the background when the user left it connected (an exit
    /// that does not answer at boot leaves it down and probing, as any connect). Status
    /// streams end once `stopping` turns true.
    ///
    /// # Errors
    /// When the state file exists but cannot be read.
    pub async fn restore(
        handle: AgentHandle,
        store: Store,
        stopping: watch::Receiver<bool>,
    ) -> io::Result<Self> {
        let saved = store.load()?;
        if let Some(profile) = &saved.profile {
            let selection = saved.selection.unwrap_or(Selection {
                profile: Profile::Lan,
                exit: Exit::Reality,
            });
            if let Err(error) = handle.import(profile.clone(), selection).await {
                warn!(%error, "the saved profile was refused");
            }
        }
        if !saved.rules.is_empty()
            && let Err(error) = handle.set_rules(saved.rules.clone()).await
        {
            warn!(%error, "the saved rules were refused");
        }
        if saved.connected && saved.profile.is_some() {
            let handle = handle.clone();
            tokio::spawn(async move {
                info!("connecting again, as the agent was left connected");
                if let Err(error) = handle.connect(None).await {
                    warn!(%error, "connecting again failed");
                }
            });
        }
        Ok(Self {
            inner: Arc::new(Inner {
                handle,
                store,
                saved: Mutex::new(saved),
                stopping,
            }),
            companion: Companion::default(),
        })
    }

    /// Relays admin calls to `companion` instead of the one on the overlay.
    #[must_use]
    pub fn with_companion(mut self, companion: Companion) -> Self {
        self.companion = companion;
        self
    }

    /// Refuses a call to the companion while connected in `internet`, which has no WireGuard
    /// path to it. Otherwise the call is tried, as the OS routes the overlay.
    fn check_overlay(&self) -> Result<(), Fault> {
        let connection = self.handle().status().borrow().connection;
        let selection = match connection {
            ConnectionState::Off => None,
            ConnectionState::Connecting { selection }
            | ConnectionState::Connected { selection, .. }
            | ConnectionState::Reconnecting { selection, .. }
            | ConnectionState::Down { selection, .. } => Some(selection),
        };
        match selection {
            Some(selection) if selection.profile == Profile::Internet => {
                Err(AgentError::LanUnavailable {
                    profile: Profile::Internet,
                }
                .into())
            }
            _ => Ok(()),
        }
    }

    async fn admin_challenge_now(
        &self,
        request: v1::CreateAdminChallengeRequest,
    ) -> Result<v1::AdminChallenge, Fault> {
        let request = AdminChallengeRequest::try_from(request)?;
        self.check_overlay()?;
        Ok(self.companion.admin_challenge(&request).await?.into())
    }

    async fn run_admin_now(
        &self,
        request: v1::RunAdminActionRequest,
    ) -> Result<v1::AdminOutcome, Fault> {
        let signed = SignedAdminAction::try_from(request)?;
        self.check_overlay()?;
        let outcome = self.companion.run_admin_action(&signed).await?;
        let files = match &outcome {
            AdminOutcome::BundleExported { profile } => exported_files(profile)?,
            _ => Vec::new(),
        };
        Ok(admin_outcome_to_proto(outcome, |_| files))
    }

    async fn audit_log_now(&self, request: v1::GetAuditLogRequest) -> Result<v1::AuditLog, Fault> {
        self.check_overlay()?;
        let limit = (request.limit > 0).then_some(request.limit);
        Ok(self.companion.audit_log(limit).await?.into())
    }

    fn handle(&self) -> &AgentHandle {
        &self.inner.handle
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

    async fn connect_with(&self, selection: Option<Selection>) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        self.handle().connect(selection).await?;
        saved.connected = true;
        saved.selection = self.current_selection().or(saved.selection);
        self.save(&saved);
        Ok(v1::Done {})
    }

    async fn disconnect_now(&self) -> Result<v1::Done, Fault> {
        let mut saved = self.saved().await;
        saved.connected = false;
        self.save(&saved);
        self.handle().disconnect().await?;
        Ok(v1::Done {})
    }

    async fn change_selection(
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
    ) -> Result<v1::BundleSummary, Fault> {
        let (profile, summary) = read_bundle(bundle)?;
        let selection = Selection {
            profile: start,
            exit: Exit::Reality,
        };
        let mut saved = self.saved().await;
        self.handle().import(profile.clone(), selection).await?;
        saved.profile = Some(profile);
        saved.selection = Some(selection);
        saved.connected = false;
        self.save(&saved);
        if connect {
            self.handle().connect(None).await?;
            saved.connected = true;
            self.save(&saved);
        }
        Ok(summary.into())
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
        let mut saved = self.saved().await;
        let mut rules = saved.rules.clone();
        rules.add(list, rule.clone())?;
        self.apply_rules(&mut saved, rules).await?;
        Ok(rule.into())
    }

    async fn update_rule_now(
        &self,
        request: v1::UpdateRuleRequest,
    ) -> Result<v1::RoutingRule, Fault> {
        let list = RuleListKind::try_from(request.list())?;
        let new = parse_rule(&request.value, request.domain_match())?;
        let old = required_rule(request.rule, "UpdateRuleRequest.rule")?;
        let mut saved = self.saved().await;
        let mut rules = saved.rules.clone();
        rules
            .replace(&old, list, new.clone())
            .ok_or(AgentError::RuleNotFound { rule: old })??;
        self.apply_rules(&mut saved, rules).await?;
        Ok(new.into())
    }

    async fn remove_rule_now(&self, request: v1::RemoveRuleRequest) -> Result<i32, Fault> {
        let old = required_rule(request.rule, "RemoveRuleRequest.rule")?;
        let mut saved = self.saved().await;
        let mut rules = saved.rules.clone();
        let list = rules
            .remove(&old)
            .ok_or(AgentError::RuleNotFound { rule: old })?;
        self.apply_rules(&mut saved, rules).await?;
        Ok(v1::RuleList::from(list).into())
    }
}

/// Reads a node bundle; a phone's profile belongs in the sing-box app.
fn read_bundle(bytes: &[u8]) -> Result<(ClientProfile, BundleSummary), Fault> {
    let profile = BundleFile::read(bytes).map_err(|_| AgentError::BundleNotRecognized)?;
    if profile.peer.kind() == DeviceKind::App {
        return Err(AgentError::BundleForPhone {
            name: profile.peer.name().clone(),
        }
        .into());
    }
    let summary = BundleSummary {
        peer: profile.peer.clone(),
        exits: profile.exits(),
    };
    Ok((profile, summary))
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

/// Renders an exported profile as the files to save: a node's `.groupn` bundle, or a phone's
/// sing-box profiles, as the server would make them.
fn exported_files(profile: &ClientProfile) -> Result<Vec<v1::ExportedFile>, Fault> {
    let failed = |error: &dyn std::fmt::Display| {
        error!(%error, "cannot render an exported bundle");
        Fault::from(AgentError::AgentFailure)
    };
    match profile.peer.kind() {
        DeviceKind::Node => {
            let content = BundleFile::new(profile.clone())
                .to_json()
                .map_err(|error| failed(&error))?;
            Ok(vec![v1::ExportedFile {
                name: format!("{}.{BUNDLE_EXTENSION}", profile.peer.name()),
                content: content.into_bytes(),
            }])
        }
        DeviceKind::App => Ok(overlay_core::client_files(profile, &RuleLists::new())
            .map_err(|error| failed(&error))?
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
            .collect()),
    }
}

fn later(call: &str, milestone: &str) -> Status {
    Status::unimplemented(format!("the agent serves {call} from {milestone}"))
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
        reply!(SetProfileResponse, set_profile_response, Done, result)
    }

    async fn set_exit(
        &self,
        request: Request<v1::SetExitRequest>,
    ) -> Result<Response<v1::SetExitResponse>, Status> {
        let exit = Exit::try_from(request.into_inner().exit())?;
        let result = self
            .change_selection(|selection| selection.exit = exit)
            .await;
        reply!(SetExitResponse, set_exit_response, Done, result)
    }

    async fn list_peers(
        &self,
        _request: Request<v1::ListPeersRequest>,
    ) -> Result<Response<v1::ListPeersResponse>, Status> {
        Err(later("ListPeers", "M3.4"))
    }

    async fn list_services(
        &self,
        _request: Request<v1::ListServicesRequest>,
    ) -> Result<Response<v1::ListServicesResponse>, Status> {
        Err(later("ListServices", "M3.4"))
    }

    async fn list_free_addresses(
        &self,
        _request: Request<v1::ListFreeAddressesRequest>,
    ) -> Result<Response<v1::ListFreeAddressesResponse>, Status> {
        Err(later("ListFreeAddresses", "M3.4"))
    }

    async fn request_address(
        &self,
        _request: Request<v1::RequestAddressRequest>,
    ) -> Result<Response<v1::RequestAddressResponse>, Status> {
        Err(later("RequestAddress", "M3.4"))
    }

    async fn list_local_services(
        &self,
        _request: Request<v1::ListLocalServicesRequest>,
    ) -> Result<Response<v1::ListLocalServicesResponse>, Status> {
        Err(later("ListLocalServices", "M3.4"))
    }

    async fn set_local_services(
        &self,
        _request: Request<v1::SetLocalServicesRequest>,
    ) -> Result<Response<v1::SetLocalServicesResponse>, Status> {
        Err(later("SetLocalServices", "M3.4"))
    }

    async fn list_rules(
        &self,
        _request: Request<v1::ListRulesRequest>,
    ) -> Result<Response<v1::ListRulesResponse>, Status> {
        let rules = self.saved().await.rules.clone();
        reply!(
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
        reply!(AddRuleResponse, add_rule_response, Rule, result)
    }

    async fn update_rule(
        &self,
        request: Request<v1::UpdateRuleRequest>,
    ) -> Result<Response<v1::UpdateRuleResponse>, Status> {
        let result = self.update_rule_now(request.into_inner()).await;
        reply!(UpdateRuleResponse, update_rule_response, Rule, result)
    }

    async fn remove_rule(
        &self,
        request: Request<v1::RemoveRuleRequest>,
    ) -> Result<Response<v1::RemoveRuleResponse>, Status> {
        let result = self.remove_rule_now(request.into_inner()).await;
        reply!(
            RemoveRuleResponse,
            remove_rule_response,
            RemovedFrom,
            result
        )
    }

    async fn import_rules(
        &self,
        _request: Request<v1::ImportRulesRequest>,
    ) -> Result<Response<v1::ImportRulesResponse>, Status> {
        Err(later("ImportRules", "M5.5, with the rules file format"))
    }

    async fn export_rules(
        &self,
        _request: Request<v1::ExportRulesRequest>,
    ) -> Result<Response<v1::ExportRulesResponse>, Status> {
        Err(later("ExportRules", "M5.5, with the rules file format"))
    }

    async fn preview_bundle(
        &self,
        request: Request<v1::PreviewBundleRequest>,
    ) -> Result<Response<v1::PreviewBundleResponse>, Status> {
        let result = read_bundle(&request.into_inner().bundle).map(|(_, summary)| summary.into());
        reply!(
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
        let result = self.import(&request.bundle, start, request.connect).await;
        reply!(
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
        reply!(GetAuditLogResponse, get_audit_log_response, Log, result)
    }
}
