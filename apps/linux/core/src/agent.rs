//! The agent over its Unix socket: which socket to use, the calls the app makes, and the status
//! stream with its retry loop.
//!
//! Every call opens its own channel, as the macOS app does (M0.4), so a restarted agent is found
//! again with no connection backoff in the way.

use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

use contract::{
    BundleSummary, InOverlay, ServiceLevelChange, ServiceView,
    v1::{self, DiagnosticsReport, agent_client::AgentClient},
};
use shared::{
    AdapterId, AdapterRule, AddressLease, AdminAction, AgentStatus, DomainMatch, Exit, HostNumber,
    LocalService, Overlay, Profile, RoutingRule, RuleListKind, RuleLists,
    api::{
        AdminChallenge, AdminChallengeRequest, AdminSettings, AuditLog, FreeAddresses, Nonce,
        PeerList, SignedAdminAction, SshSignature,
    },
    device_list::DeviceList,
};
use tokio::{
    sync::Notify,
    time::{self, Instant},
};
use tonic::{Code, Response, Status, transport::Channel};

use crate::{
    CallFailure,
    admin::{
        AdminAnswer, AdminDone, AdminFailure, AdminRequest,
        ssh::{self, SshAgentClient},
    },
    app_adapters::AppAdaptersCall,
    first_run::ImportRequest,
    hubs::HubCall,
    lan::{LanAnswer, LanRead, NamesAnswer, SavedServices},
    network::AdapterChange,
    rules::{ChangeAnswer, ImportReport, RuleChange},
    updates::{self, UpdatesRead},
};

/// How long opening the socket may take before the agent counts as not there.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a call may take before the agent counts as not answering.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// How long an address change may take: the agent confirms the new address for up to 30 s
/// before it answers (M3.4), so the call gets twice that.
pub const ADDRESS_CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the app waits before asking a missing agent again.
pub const RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// The command-line option that names the socket.
pub const SOCKET_OPTION: &str = "--agent-socket";
/// The environment variable that names the socket.
pub const SOCKET_VARIABLE: &str = "GROUPN_AGENT_SOCKET";
/// The word that stands for the fake agent's socket: `--agent-socket fake`.
pub const FAKE_AGENT_NAME: &str = "fake";
/// The fake agent's socket file in the temporary folder, as `fake-agent` makes it.
pub const FAKE_AGENT_FILE: &str = "groupn-fake-agent.sock";

/// Picks the socket: `--agent-socket PATH`, then `GROUPN_AGENT_SOCKET`, then the agent
/// service's socket. `fake` stands for the fake agent's socket in `temp_dir`.
pub fn resolve_socket(arguments: &[String], variable: Option<&str>, temp_dir: &Path) -> PathBuf {
    let from_arguments = arguments
        .iter()
        .position(|argument| argument == SOCKET_OPTION)
        .and_then(|index| arguments.get(index + 1));
    let named = from_arguments
        .map(String::as_str)
        .or(variable)
        .unwrap_or_default()
        .trim();
    match named {
        "" => PathBuf::from(ipc::DEFAULT_SOCKET),
        FAKE_AGENT_NAME => temp_dir.join(FAKE_AGENT_FILE),
        path => PathBuf::from(path),
    }
}

/// What the status stream reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusEvent {
    Status(Box<AgentStatus>),
    /// The stream ended or could not start: the last status stays while the agent is asked
    /// again within [`GRACE`], as a restarting agent comes back within it.
    Lost,
    /// No status for [`GRACE`]; the agent is asked again every [`RETRY_INTERVAL`].
    Unreachable,
}

/// How long the last status stays on screen after the stream is lost.
pub const GRACE: Duration = Duration::from_secs(5);
/// When the agent is asked again during the grace, counted from the loss: after 0.5, 1 and
/// 2 s, then once more as the grace ends.
const GRACE_RETRIES: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_millis(1500),
    Duration::from_millis(3500),
];

/// How long to wait before asking again: the next grace retry counted from the loss, then
/// [`RETRY_INTERVAL`] once the grace is over. `asked` counts the tries since the loss.
pub fn retry_wait(since_loss: Duration, asked: usize) -> Duration {
    if since_loss >= GRACE {
        return RETRY_INTERVAL;
    }
    GRACE_RETRIES
        .get(asked)
        .copied()
        .unwrap_or(GRACE)
        .saturating_sub(since_loss)
}

/// The calls the app makes to the agent at one socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    socket: PathBuf,
}

impl Gateway {
    pub fn new(socket: PathBuf) -> Self {
        Self { socket }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Connects with the selection the agent keeps.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn connect(&self) -> Result<(), CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent.connect(v1::ConnectRequest { selection: None }).await
            })
            .await?;
        answer(response.result.map(|result| match result {
            v1::connect_response::Result::Done(_) => Ok(()),
            v1::connect_response::Result::Error(error) => Err(error),
        }))
    }

    /// Disconnects, which also cancels a connect in progress.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn disconnect(&self) -> Result<(), CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.disconnect(v1::DisconnectRequest {}).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::disconnect_response::Result::Done(_) => Ok(()),
            v1::disconnect_response::Result::Error(error) => Err(error),
        }))
    }

    /// Asks the agent what a bundle file holds, without importing it.
    ///
    /// # Errors
    /// The agent's refusal (not a bundle, a phone's bundle), or why it did not answer.
    pub async fn preview_bundle(&self, bundle: Vec<u8>) -> Result<BundleSummary, CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent
                    .preview_bundle(v1::PreviewBundleRequest { bundle })
                    .await
            })
            .await?;
        summary(response.result.map(|result| match result {
            v1::preview_bundle_response::Result::Summary(summary) => Ok(summary),
            v1::preview_bundle_response::Result::Error(error) => Err(error),
        }))
    }

    /// Imports a bundle, and connects with its start profile when `connect` is set. The hub to
    /// connect after is a [`HubCall::Connect`] of its own.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn import_bundle(&self, import: ImportRequest) -> Result<BundleSummary, CallFailure> {
        let request = v1::ImportBundleRequest {
            bundle: import.bundle,
            start_profile: profile_value(import.start_profile),
            connect: import.connect,
            name: import.name,
        };
        let response = self
            .unary(|mut agent| async move { agent.import_bundle(request).await })
            .await?;
        summary(response.result.map(|result| match result {
            v1::import_bundle_response::Result::Summary(summary) => Ok(summary),
            v1::import_bundle_response::Result::Error(error) => Err(error),
        }))
    }

    /// Changes one hub: selects, connects, disconnects, renames or removes it.
    ///
    /// # Errors
    /// The agent's refusal (its network is in use, a name that is not one, no such hub), or why
    /// it did not answer.
    pub async fn change_hub(&self, call: HubCall) -> Result<(), CallFailure> {
        let profile = call.hub().to_text();
        match call {
            HubCall::Select(_) => {
                let request = v1::SelectProfileRequest { profile };
                let response = self
                    .unary(|mut agent| async move { agent.select_profile(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::select_profile_response::Result::Done(_) => Ok(()),
                    v1::select_profile_response::Result::Error(error) => Err(error),
                }))
            }
            HubCall::Connect(_) => {
                let request = v1::ConnectProfileRequest { profile };
                let response = self
                    .unary(|mut agent| async move { agent.connect_profile(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::connect_profile_response::Result::Done(_) => Ok(()),
                    v1::connect_profile_response::Result::Error(error) => Err(error),
                }))
            }
            HubCall::Disconnect(_) => {
                let request = v1::DisconnectProfileRequest { profile };
                let response = self
                    .unary(|mut agent| async move { agent.disconnect_profile(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::disconnect_profile_response::Result::Done(_) => Ok(()),
                    v1::disconnect_profile_response::Result::Error(error) => Err(error),
                }))
            }
            HubCall::Rename(_, name) => {
                let request = v1::RenameProfileRequest { profile, name };
                let response = self
                    .unary(|mut agent| async move { agent.rename_profile(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::rename_profile_response::Result::Name(_) => Ok(()),
                    v1::rename_profile_response::Result::Error(error) => Err(error),
                }))
            }
            HubCall::Remove(_) => {
                let request = v1::RemoveProfileRequest { profile };
                let response = self
                    .unary(|mut agent| async move { agent.remove_profile(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::remove_profile_response::Result::Done(_) => Ok(()),
                    v1::remove_profile_response::Result::Error(error) => Err(error),
                }))
            }
        }
    }

    /// Picks the profile. While up or down the tunnel restarts with it; while off it is the one
    /// the next connect uses.
    ///
    /// # Errors
    /// The agent's refusal (busy), or why it did not answer.
    pub async fn set_profile(&self, profile: Profile) -> Result<(), CallFailure> {
        let request = v1::SetProfileRequest {
            profile: v1::Profile::from(profile).into(),
        };
        let response = self
            .unary(|mut agent| async move { agent.set_profile(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::set_profile_response::Result::Done(_) => Ok(()),
            v1::set_profile_response::Result::Error(error) => Err(error),
        }))
    }

    /// Picks the exit route.
    ///
    /// # Errors
    /// The agent's refusal (busy, a route this device cannot use), or why it did not answer.
    pub async fn set_exit(&self, exit: Exit) -> Result<(), CallFailure> {
        let request = v1::SetExitRequest {
            exit: v1::Exit::from(exit).into(),
        };
        let response = self
            .unary(|mut agent| async move { agent.set_exit(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::set_exit_response::Result::Done(_) => Ok(()),
            v1::set_exit_response::Result::Error(error) => Err(error),
        }))
    }

    /// Makes the calls `read` wants and asks for the peers' names, all at once: the agent may wait seconds for a slow hub.
    pub async fn read_lan(&self, read: LanRead) -> LanAnswer {
        let devices = async {
            if read.devices {
                self.list_devices().await.transpose()
            } else {
                None
            }
        };
        let selected = async {
            if read.selected {
                Some(self.list_lan().await)
            } else {
                None
            }
        };
        let (devices, selected, names) = tokio::join!(devices, selected, self.list_peer_names());
        LanAnswer {
            devices,
            selected,
            names: Some(names),
        }
    }

    /// Reads the names of this device and of every hub's peers; `None` from an agent before
    /// contract revision 29, which knows none.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn list_peer_names(&self) -> NamesAnswer {
        let mut agent = self.client().await?;
        let call = agent.list_peer_names(v1::ListPeerNamesRequest {});
        let response = match time::timeout(CALL_TIMEOUT, call).await {
            Ok(Ok(response)) => response.into_inner(),
            Ok(Err(status)) if status.code() == Code::Unimplemented => return Ok(None),
            Ok(Err(status)) => return Err(failure_of(&status)),
            Err(_) => return Err(CallFailure::Unavailable),
        };
        mapped(response.result.map(|result| match result {
            v1::list_peer_names_response::Result::Names(names) => Ok(names),
            v1::list_peer_names_response::Result::Error(error) => Err(error),
        }))
        .map(Some)
    }

    /// Reads the peers of every connected hub, one entry per device; `None` from an agent before
    /// contract revision 27, which lists the selected hub's only.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn list_devices(&self) -> Result<Option<DeviceList>, CallFailure> {
        let mut agent = self.client().await?;
        let call = agent.list_devices(v1::ListDevicesRequest {});
        let response = match time::timeout(CALL_TIMEOUT, call).await {
            Ok(Ok(response)) => response.into_inner(),
            Ok(Err(status)) if status.code() == Code::Unimplemented => return Ok(None),
            Ok(Err(status)) => return Err(failure_of(&status)),
            Err(_) => return Err(CallFailure::Unavailable),
        };
        mapped(response.result.map(|result| match result {
            v1::list_devices_response::Result::Devices(devices) => Ok(devices),
            v1::list_devices_response::Result::Error(error) => Err(error),
        }))
        .map(Some)
    }

    /// Reads every peer with its presence, then every announced service with this device's
    /// level for it; the services are not asked for when the peers were refused.
    ///
    /// # Errors
    /// The first refusal (no LAN in this profile, the server away), or why it did not answer.
    pub async fn list_lan(&self) -> Result<(PeerList, Vec<ServiceView>), CallFailure> {
        let peers = self
            .unary(|mut agent| async move { agent.list_peers(v1::ListPeersRequest {}).await })
            .await?;
        let peers = mapped(peers.result.map(|result| match result {
            v1::list_peers_response::Result::Peers(peers) => Ok(peers),
            v1::list_peers_response::Result::Error(error) => Err(error),
        }))?;
        let services = self.list_services().await?;
        Ok((peers, services.services))
    }

    /// Reads the announced services alone: while off or in the Internet profile the agent
    /// answers with the list saved at its last sync, and says when that was.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn list_services(&self) -> Result<SavedServices, CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.list_services(v1::ListServicesRequest {}).await })
            .await?;
        let list = answer(response.result.map(|result| match result {
            v1::list_services_response::Result::Services(services) => Ok(services),
            v1::list_services_response::Result::Error(error) => Err(error),
        }))?;
        let as_of = contract::service_list_as_of(&list).map_err(|_| CallFailure::Fault)?;
        let services = Vec::<ServiceView>::try_from(list).map_err(|_| CallFailure::Fault)?;
        Ok(SavedServices { services, as_of })
    }

    /// Sets this device's own level for a peer's service, or clears it so the announced one
    /// applies again.
    ///
    /// # Errors
    /// The agent's refusal (no such service), or why it did not answer.
    pub async fn set_service_level(&self, change: ServiceLevelChange) -> Result<(), CallFailure> {
        let request = v1::SetServiceLevelRequest::from(change);
        let response = self
            .unary(|mut agent| async move { agent.set_service_level(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::set_service_level_response::Result::Done(_) => Ok(()),
            v1::set_service_level_response::Result::Error(error) => Err(error),
        }))
    }

    /// Sends a service's level changes in order, stopping at the first refusal.
    ///
    /// # Errors
    /// The first refusal, or why the agent did not answer; the changes before it stay.
    pub async fn set_service_levels(
        &self,
        changes: Vec<ServiceLevelChange>,
    ) -> Result<(), CallFailure> {
        for change in changes {
            self.set_service_level(change).await?;
        }
        Ok(())
    }

    /// Sends an adapter change's rules in order, stopping at the first refusal.
    ///
    /// # Errors
    /// The first refusal, or why the agent did not answer; the rules before it stay set.
    pub async fn change_adapters(&self, change: &AdapterChange) -> Result<(), CallFailure> {
        for write in &change.writes {
            match write.rule {
                Some(rule) => self.set_adapter_rule(&write.id, rule).await?,
                None => self.clear_adapter_rule(&write.id).await?,
            }
        }
        Ok(())
    }

    /// Sets the rule for one adapter, present or not.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn set_adapter_rule(
        &self,
        id: &AdapterId,
        rule: AdapterRule,
    ) -> Result<(), CallFailure> {
        let request = v1::SetAdapterRuleRequest {
            id: id.to_string(),
            rule: Some(rule.into()),
            profile: None,
        };
        let response = self
            .unary(|mut agent| async move { agent.set_adapter_rule(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::set_adapter_rule_response::Result::Entry(_) => Ok(()),
            v1::set_adapter_rule_response::Result::Error(error) => Err(error),
        }))
    }

    /// Clears the rule for one adapter, which makes it automatic.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn clear_adapter_rule(&self, id: &AdapterId) -> Result<(), CallFailure> {
        let request = v1::ClearAdapterRuleRequest {
            id: id.to_string(),
            profile: None,
        };
        let response = self
            .unary(|mut agent| async move { agent.clear_adapter_rule(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::clear_adapter_rule_response::Result::Cleared(_) => Ok(()),
            v1::clear_adapter_rule_response::Result::Error(error) => Err(error),
        }))
    }

    /// Whether the agent knows adapters for apps: not before contract revision 28.
    ///
    /// # Errors
    /// Why the agent did not answer.
    pub async fn knows_app_adapters(&self) -> Result<bool, CallFailure> {
        let mut agent = self.client().await?;
        let call = agent.list_adapter_exceptions(v1::ListAdapterExceptionsRequest {});
        match time::timeout(CALL_TIMEOUT, call).await {
            Ok(Ok(_)) => Ok(true),
            Ok(Err(status)) if status.code() == Code::Unimplemented => Ok(false),
            Ok(Err(status)) => Err(failure_of(&status)),
            Err(_) => Err(CallFailure::Unavailable),
        }
    }

    /// Sends a change to an app's own adapters.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn change_app_adapters(&self, call: AppAdaptersCall) -> Result<(), CallFailure> {
        match call {
            AppAdaptersCall::Set(exception) => {
                let request = v1::SetAdapterExceptionRequest {
                    exception: Some(exception.into()),
                };
                let response = self
                    .unary(|mut agent| async move { agent.set_adapter_exception(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::set_adapter_exception_response::Result::Exception(_) => Ok(()),
                    v1::set_adapter_exception_response::Result::Error(error) => Err(error),
                }))
            }
            AppAdaptersCall::Clear(app) => {
                let request = v1::ClearAdapterExceptionRequest {
                    app: app.to_string(),
                };
                let response = self
                    .unary(|mut agent| async move { agent.clear_adapter_exception(request).await })
                    .await?;
                answer(response.result.map(|result| match result {
                    v1::clear_adapter_exception_response::Result::Cleared(_) => Ok(()),
                    v1::clear_adapter_exception_response::Result::Error(error) => Err(error),
                }))
            }
        }
    }

    /// Reads the host numbers still free in the server's pool.
    ///
    /// # Errors
    /// The agent's or the server's refusal, or why it did not answer.
    pub async fn list_free_addresses(&self) -> Result<FreeAddresses, CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent
                    .list_free_addresses(v1::ListFreeAddressesRequest {})
                    .await
            })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::list_free_addresses_response::Result::Free(free) => Ok(free),
            v1::list_free_addresses_response::Result::Error(error) => Err(error),
        }))
    }

    /// Moves this device to another overlay address. The agent restarts the tunnel on it before
    /// it answers, so this call may take up to [`ADDRESS_CALL_TIMEOUT`].
    ///
    /// # Errors
    /// The server's refusal (the address is taken), the agent's (not connected), or why it did
    /// not answer, which leaves open whether the address changed.
    pub async fn request_address(&self, host: HostNumber) -> Result<AddressLease, CallFailure> {
        let request = v1::RequestAddressRequest {
            host: host.get().into(),
        };
        let response = self
            .unary_within(ADDRESS_CALL_TIMEOUT, |mut agent| async move {
                agent.request_address(request).await
            })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::request_address_response::Result::Lease(lease) => Ok(lease),
            v1::request_address_response::Result::Error(error) => Err(error),
        }))
    }

    /// Reads this device's services, announced or not.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn list_local_services(&self) -> Result<Vec<LocalService>, CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent
                    .list_local_services(v1::ListLocalServicesRequest {})
                    .await
            })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::list_local_services_response::Result::Services(services) => Ok(services),
            v1::list_local_services_response::Result::Error(error) => Err(error),
        }))
    }

    /// Replaces this device's services with `services`, and returns the list as the agent
    /// saved it.
    ///
    /// # Errors
    /// The agent's or the server's refusal, or why it did not answer.
    pub async fn set_local_services(
        &self,
        services: Vec<LocalService>,
    ) -> Result<Vec<LocalService>, CallFailure> {
        let request = v1::SetLocalServicesRequest {
            services: services.into_iter().map(Into::into).collect(),
        };
        let response = self
            .unary(|mut agent| async move { agent.set_local_services(request).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::set_local_services_response::Result::Services(services) => Ok(services),
            v1::set_local_services_response::Result::Error(error) => Err(error),
        }))
    }

    /// Reads both rule lists, each in the order its rules were added.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn list_rules(&self) -> Result<RuleLists, CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.list_rules(v1::ListRulesRequest {}).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::list_rules_response::Result::Rules(rules) => Ok(rules),
            v1::list_rules_response::Result::Error(error) => Err(error),
        }))
    }

    /// Parses `value` as the agent does and adds it to the end of `list`, going through the hub
    /// `through` names, else the selected one; returns the rule as stored.
    ///
    /// # Errors
    /// The value is not a rule, a list holds it already, or why the agent did not answer.
    pub async fn add_rule(
        &self,
        list: RuleListKind,
        value: &str,
        domain_match: DomainMatch,
        through: Option<String>,
    ) -> Result<RoutingRule, CallFailure> {
        let request = v1::AddRuleRequest {
            list: v1::RuleList::from(list).into(),
            value: value.to_owned(),
            domain_match: v1::DomainMatch::from(domain_match).into(),
            profile: through,
        };
        let response = self
            .unary(|mut agent| async move { agent.add_rule(request).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::add_rule_response::Result::Rule(rule) => Ok(rule),
            v1::add_rule_response::Result::Error(error) => Err(error),
        }))
    }

    /// Replaces `rule` with `value` in `list`: in its place when it stays in its list, at the
    /// end of the other list otherwise. `through` names its hub, empty for the selected one;
    /// `None` leaves it. Returns the rule as stored.
    ///
    /// # Errors
    /// No list holds `rule`, the value is not a rule or is in a list already, or why the agent
    /// did not answer.
    pub async fn update_rule(
        &self,
        rule: RoutingRule,
        list: RuleListKind,
        value: &str,
        domain_match: DomainMatch,
        through: Option<String>,
    ) -> Result<RoutingRule, CallFailure> {
        let request = v1::UpdateRuleRequest {
            rule: Some(rule.into()),
            list: v1::RuleList::from(list).into(),
            value: value.to_owned(),
            domain_match: v1::DomainMatch::from(domain_match).into(),
            profile: through,
        };
        let response = self
            .unary(|mut agent| async move { agent.update_rule(request).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::update_rule_response::Result::Rule(rule) => Ok(rule),
            v1::update_rule_response::Result::Error(error) => Err(error),
        }))
    }

    /// Removes `rule` from whichever list holds it.
    ///
    /// # Errors
    /// No list holds `rule`, or why the agent did not answer.
    pub async fn remove_rule(&self, rule: RoutingRule) -> Result<(), CallFailure> {
        let request = v1::RemoveRuleRequest {
            rule: Some(rule.into()),
        };
        let response = self
            .unary(|mut agent| async move { agent.remove_rule(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::remove_rule_response::Result::RemovedFrom(_) => Ok(()),
            v1::remove_rule_response::Result::Error(error) => Err(error),
        }))
    }

    /// Adds a rules file's rules to the end of their lists, or with `dry_run` only says what
    /// it would add and skip.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn import_rules(
        &self,
        content: Vec<u8>,
        dry_run: bool,
    ) -> Result<ImportReport, CallFailure> {
        let request = v1::ImportRulesRequest { content, dry_run };
        let response = self
            .unary(|mut agent| async move { agent.import_rules(request).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::import_rules_response::Result::Report(report) => Ok(report),
            v1::import_rules_response::Result::Error(error) => Err(error),
        }))
    }

    /// Sends a change to the rule lists, then reads them again when the agent kept it.
    pub async fn change_rules(&self, change: RuleChange) -> ChangeAnswer {
        let result = match change {
            RuleChange::Add {
                list,
                value,
                domain_match,
                through,
            } => self
                .add_rule(list, &value, domain_match, through)
                .await
                .map(|_| None),
            RuleChange::Update {
                rule,
                list,
                value,
                domain_match,
                through,
            } => self
                .update_rule(rule, list, &value, domain_match, through)
                .await
                .map(|_| None),
            RuleChange::Remove(rule) => self.remove_rule(rule).await.map(|()| None),
            RuleChange::Import(content) => self.import_rules(content, false).await.map(Some),
        };
        let lists = match result {
            Ok(_) => Some(self.list_rules().await),
            Err(_) => None,
        };
        ChangeAnswer {
            change: result,
            lists,
        }
    }

    /// Returns both lists as a rules file, with the name the agent suggests.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn export_rules(&self) -> Result<v1::ExportedFile, CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.export_rules(v1::ExportRulesRequest {}).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::export_rules_response::Result::File(file) => Ok(file),
            v1::export_rules_response::Result::Error(error) => Err(error),
        }))
    }

    /// Asks the agent for a redacted diagnostics report; `client` names the app and its
    /// version in the report's header.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn export_diagnostics(
        &self,
        client: String,
    ) -> Result<DiagnosticsReport, CallFailure> {
        let request = v1::ExportDiagnosticsRequest { client };
        let response = self
            .unary(|mut agent| async move { agent.export_diagnostics(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::export_diagnostics_response::Result::Report(report) => Ok(report),
            v1::export_diagnostics_response::Result::Error(error) => Err(error),
        }))
    }

    /// Reads the agent's version and the contract revision it serves.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn agent_info(&self) -> Result<v1::AgentInfo, CallFailure> {
        let response = self
            .unary(
                |mut agent| async move { agent.get_agent_info(v1::GetAgentInfoRequest {}).await },
            )
            .await?;
        answer(response.result.map(|result| match result {
            v1::get_agent_info_response::Result::Info(info) => Ok(info),
            v1::get_agent_info_response::Result::Error(error) => Err(error),
        }))
    }

    /// Reads the agent's version, then its update state when it serves
    /// [`updates::UPDATES_REVISION`]; an older agent is not asked.
    ///
    /// # Errors
    /// Why the agent did not answer the version.
    pub async fn read_updates(&self) -> Result<UpdatesRead, CallFailure> {
        let info = self.agent_info().await?;
        let updates = if updates::serves_updates(info.contract_revision) {
            Some(self.get_updates().await)
        } else {
            None
        };
        Ok(UpdatesRead { info, updates })
    }

    /// Reads whether automatic updates are on and how the last check and install went.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn get_updates(&self) -> Result<v1::Updates, CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.get_updates(v1::GetUpdatesRequest {}).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::get_updates_response::Result::Updates(updates) => Ok(updates),
            v1::get_updates_response::Result::Error(error) => Err(error),
        }))
    }

    /// Turns automatic updates on or off for this device.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn set_auto_update(&self, enabled: bool) -> Result<(), CallFailure> {
        let request = v1::SetAutoUpdateRequest { enabled };
        let response = self
            .unary(|mut agent| async move { agent.set_auto_update(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::set_auto_update_response::Result::Done(_) => Ok(()),
            v1::set_auto_update_response::Result::Error(error) => Err(error),
        }))
    }

    /// Lets this device and others on its LAN reach each other without the hub, or not.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn set_lan_direct(&self, enabled: bool) -> Result<(), CallFailure> {
        let request = v1::SetLanDirectRequest { enabled };
        let response = self
            .unary(|mut agent| async move { agent.set_lan_direct(request).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::set_lan_direct_response::Result::Done(_) => Ok(()),
            v1::set_lan_direct_response::Result::Error(error) => Err(error),
        }))
    }

    /// Starts a check for a new release. It answers at once; [`Self::get_updates`] shows how
    /// the check went.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn check_for_updates(&self) -> Result<(), CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent.check_for_updates(v1::CheckForUpdatesRequest {}).await
            })
            .await?;
        answer(response.result.map(|result| match result {
            v1::check_for_updates_response::Result::Done(_) => Ok(()),
            v1::check_for_updates_response::Result::Error(error) => Err(error),
        }))
    }

    /// Reads every peer with its presence, for admin's lists.
    ///
    /// # Errors
    /// The agent's or the server's refusal, or why it did not answer.
    pub async fn list_peers(&self) -> Result<PeerList, CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.list_peers(v1::ListPeersRequest {}).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::list_peers_response::Result::Peers(peers) => Ok(peers),
            v1::list_peers_response::Result::Error(error) => Err(error),
        }))
    }

    /// Asks the server for a challenge to sign for `action`. The server checks the action's
    /// preconditions (a free name and address) here, before anything is signed.
    ///
    /// # Errors
    /// The agent's or the server's refusal, or why it did not answer.
    pub async fn create_admin_challenge(
        &self,
        action: AdminAction,
        overlay: Overlay,
    ) -> Result<AdminChallenge, CallFailure> {
        let request = AdminChallengeRequest { action };
        let request = v1::CreateAdminChallengeRequest::from(InOverlay::new(request, overlay));
        let response = self
            .unary(|mut agent| async move { agent.create_admin_challenge(request).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::create_admin_challenge_response::Result::Challenge(challenge) => Ok(challenge),
            v1::create_admin_challenge_response::Result::Error(error) => Err(error),
        }))
    }

    /// Sends the signature over a challenge; the server then runs the challenge's action.
    ///
    /// # Errors
    /// The server's refusal (a key off the list, a spent challenge, the action's own), or why
    /// the agent did not answer.
    pub async fn run_admin_action(
        &self,
        nonce: Nonce,
        signature: SshSignature,
    ) -> Result<AdminDone, CallFailure> {
        use v1::admin_outcome::Outcome;

        let request = v1::RunAdminActionRequest::from(SignedAdminAction { nonce, signature });
        let response = self
            .unary(|mut agent| async move { agent.run_admin_action(request).await })
            .await?;
        let outcome = answer(response.result.map(|result| match result {
            v1::run_admin_action_response::Result::Outcome(outcome) => Ok(outcome),
            v1::run_admin_action_response::Result::Error(error) => Err(error),
        }))?;
        match outcome.outcome {
            Some(Outcome::PeerAdded(added)) => {
                Ok(AdminDone::PeerAdded(added.peer.map(|peer| peer.name)))
            }
            Some(Outcome::BundleExported(bundle)) => {
                let files = if bundle.files.is_empty() {
                    bundle.file.into_iter().collect()
                } else {
                    bundle.files
                };
                Ok(AdminDone::BundleExported(files, bundle.qr))
            }
            Some(Outcome::SettingsChanged(changed)) => {
                Ok(AdminDone::SettingsChanged(changed.root_step))
            }
            Some(_) => Ok(AdminDone::Done),
            None => Err(CallFailure::Fault),
        }
    }

    /// Reads the server's audit log, newest first; the server answers it only within 15
    /// minutes of this device's Unlock.
    ///
    /// # Errors
    /// The server's refusal (AdminOnly once the Unlock is older), or why the agent did not
    /// answer.
    pub async fn get_audit_log(&self, limit: u32) -> Result<AuditLog, CallFailure> {
        let request = v1::GetAuditLogRequest { limit };
        let response = self
            .unary(|mut agent| async move { agent.get_audit_log(request).await })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::get_audit_log_response::Result::Log(log) => Ok(log),
            v1::get_audit_log_response::Result::Error(error) => Err(error),
        }))
    }

    /// Reads the server settings an admin changes; the server answers them only within 15
    /// minutes of this device's Unlock, as the audit log.
    ///
    /// # Errors
    /// The server's refusal (AdminOnly once the Unlock is older), or why the agent did not
    /// answer.
    pub async fn get_server_settings(&self) -> Result<AdminSettings, CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent
                    .get_server_settings(v1::GetServerSettingsRequest {})
                    .await
            })
            .await?;
        mapped(response.result.map(|result| match result {
            v1::get_server_settings_response::Result::Settings(settings) => Ok(settings),
            v1::get_server_settings_response::Result::Error(error) => Err(error),
        }))
    }

    /// Runs an admin action: a challenge from the server, the SSH agent's signature over its
    /// text, and the signed action sent back. Nothing is sent when the agent does not sign.
    pub async fn admin(&self, ssh: &SshAgentClient, request: AdminRequest) -> AdminAnswer {
        let challenge = self
            .create_admin_challenge(request.action, request.overlay)
            .await
            .map_err(AdminFailure::Call)?;
        let data = ssh::signed_data(&challenge.message).map_err(|_| AdminFailure::NotSigned)?;
        let blob = ssh
            .sign(&request.key, &data)
            .await
            .map_err(|_| AdminFailure::NotSigned)?;
        let signature = ssh::armor(&request.key, &blob).map_err(|_| AdminFailure::NotSigned)?;
        self.run_admin_action(challenge.nonce, signature)
            .await
            .map_err(AdminFailure::Call)
    }

    /// Hands every status of the agent's stream to `on_status` until the stream ends, and
    /// returns why it ended.
    pub async fn watch_status(&self, mut on_status: impl FnMut(AgentStatus)) -> CallFailure {
        let mut agent = match self.client().await {
            Ok(agent) => agent,
            Err(failure) => return failure,
        };
        let started =
            time::timeout(CALL_TIMEOUT, agent.watch_status(v1::WatchStatusRequest {})).await;
        let mut stream = match started {
            Ok(Ok(response)) => response.into_inner(),
            Ok(Err(status)) => return failure_of(&status),
            Err(_) => return CallFailure::Unavailable,
        };
        loop {
            match stream.message().await {
                Ok(Some(message)) => match message.status.map(AgentStatus::try_from) {
                    Some(Ok(status)) => on_status(status),
                    Some(Err(_)) | None => return CallFailure::Fault,
                },
                // The agent ends the stream when it stops (M3.1).
                Ok(None) => return CallFailure::Unavailable,
                Err(status) => return failure_of(&status),
            }
        }
    }

    async fn client(&self) -> Result<AgentClient<Channel>, CallFailure> {
        match time::timeout(CONNECT_TIMEOUT, ipc::uds::channel(&self.socket)).await {
            Ok(Ok(channel)) => Ok(AgentClient::new(channel)),
            Ok(Err(_)) | Err(_) => Err(CallFailure::Unavailable),
        }
    }

    async fn unary<T, F, Fut>(&self, call: F) -> Result<T, CallFailure>
    where
        F: FnOnce(AgentClient<Channel>) -> Fut,
        Fut: Future<Output = Result<Response<T>, Status>>,
    {
        self.unary_within(CALL_TIMEOUT, call).await
    }

    async fn unary_within<T, F, Fut>(&self, limit: Duration, call: F) -> Result<T, CallFailure>
    where
        F: FnOnce(AgentClient<Channel>) -> Fut,
        Fut: Future<Output = Result<Response<T>, Status>>,
    {
        let agent = self.client().await?;
        match time::timeout(limit, call(agent)).await {
            Ok(Ok(response)) => Ok(response.into_inner()),
            Ok(Err(status)) => Err(failure_of(&status)),
            Err(_) => Err(CallFailure::Unavailable),
        }
    }
}

/// Follows the agent's status for as long as the future runs. When the stream ends it reports
/// [`StatusEvent::Lost`] and asks again on [`retry_wait`]'s schedule; a try that fails once
/// [`GRACE`] has passed reports [`StatusEvent::Unreachable`]. `retry` (Try Again) asks at once.
pub async fn follow_status(gateway: &Gateway, retry: &Notify, mut sink: impl FnMut(StatusEvent)) {
    let mut lost: Option<(Instant, usize)> = None;
    loop {
        let mut answered = false;
        gateway
            .watch_status(|status| {
                answered = true;
                sink(StatusEvent::Status(Box::new(status)));
            })
            .await;
        if answered {
            lost = None;
        }
        let (since, asked) = lost.get_or_insert_with(|| {
            sink(StatusEvent::Lost);
            (Instant::now(), 0)
        });
        let since_loss = since.elapsed();
        if since_loss >= GRACE {
            sink(StatusEvent::Unreachable);
        }
        let wait = retry_wait(since_loss, *asked);
        *asked += 1;
        tokio::select! {
            () = time::sleep(wait) => {}
            () = retry.notified() => {}
        }
    }
}

/// Reads a failure below the contract: the agent away, or a fault.
pub fn failure_of(status: &Status) -> CallFailure {
    match status.code() {
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled => CallFailure::Unavailable,
        _ => CallFailure::Fault,
    }
}

fn answer<T>(result: Option<Result<T, v1::Error>>) -> Result<T, CallFailure> {
    match result {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => {
            Err(contract::Error::try_from(error).map_or(CallFailure::Fault, CallFailure::Refused))
        }
        None => Err(CallFailure::Fault),
    }
}

/// Reads an answer into its `shared` type; a message this build cannot read is a fault.
fn mapped<P, T: TryFrom<P>>(result: Option<Result<P, v1::Error>>) -> Result<T, CallFailure> {
    answer(result).and_then(|value| T::try_from(value).map_err(|_| CallFailure::Fault))
}

fn summary(
    result: Option<Result<v1::BundleSummary, v1::Error>>,
) -> Result<BundleSummary, CallFailure> {
    mapped(result)
}

fn profile_value(profile: Profile) -> i32 {
    v1::Profile::from(profile).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(items: &[&str]) -> Vec<String> {
        items.iter().map(|&item| item.to_owned()).collect()
    }

    #[test]
    fn test_resolve_socket_defaults_to_the_agent_service() {
        let socket = resolve_socket(&arguments(&["groupn-linux"]), None, Path::new("/tmp"));

        assert_eq!(socket, Path::new(ipc::DEFAULT_SOCKET));
    }

    #[test]
    fn test_resolve_socket_option_wins_over_variable() {
        let socket = resolve_socket(
            &arguments(&["groupn-linux", "--agent-socket", "/run/a.sock"]),
            Some("/run/b.sock"),
            Path::new("/tmp"),
        );

        assert_eq!(socket, Path::new("/run/a.sock"));
    }

    #[test]
    fn test_resolve_socket_variable_and_fake_name() {
        let temp = Path::new("/tmp/x");

        assert_eq!(
            resolve_socket(&arguments(&["app"]), Some(" /run/b.sock "), temp),
            Path::new("/run/b.sock")
        );
        assert_eq!(
            resolve_socket(&arguments(&["app", "--agent-socket", "fake"]), None, temp),
            Path::new("/tmp/x/groupn-fake-agent.sock")
        );
        assert_eq!(
            resolve_socket(&arguments(&["app", "--agent-socket"]), Some("  "), temp),
            Path::new(ipc::DEFAULT_SOCKET)
        );
    }

    #[test]
    fn test_failure_of_reads_away_codes_as_unavailable() {
        assert_eq!(
            failure_of(&Status::unavailable("gone")),
            CallFailure::Unavailable
        );
        assert_eq!(
            failure_of(&Status::deadline_exceeded("slow")),
            CallFailure::Unavailable
        );
        assert_eq!(failure_of(&Status::internal("bug")), CallFailure::Fault);
        assert_eq!(
            failure_of(&Status::unimplemented("M5.2")),
            CallFailure::Fault
        );
    }

    #[test]
    fn test_retry_wait_asks_at_half_one_and_a_half_three_and_a_half_then_five_seconds() {
        let ms = Duration::from_millis;

        assert_eq!(retry_wait(ms(0), 0), ms(500));
        assert_eq!(retry_wait(ms(520), 1), ms(980));
        assert_eq!(retry_wait(ms(1510), 2), ms(1990));
        assert_eq!(retry_wait(ms(3600), 3), ms(1400));
        assert_eq!(retry_wait(ms(5000), 4), RETRY_INTERVAL);
        assert_eq!(
            retry_wait(ms(4000), 2),
            ms(0),
            "a slow try asks again at once"
        );
    }

    #[test]
    fn test_answer_without_a_result_is_a_fault() {
        assert_eq!(answer::<()>(None), Err(CallFailure::Fault));
    }
}
