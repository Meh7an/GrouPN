//! The contract between the native apps and the agent, `proto/groupn/agent/v1/agent.proto`.
//!
//! - [`v1`]: the messages and the `Agent` service as tonic and prost generate them, with
//!   `v1::agent_server` for the agent and `v1::agent_client` for Rust callers.
//! - The mapping to and from the `shared` types: `From` toward protobuf, and `TryFrom` back,
//!   which checks every field and returns a [`MappingError`].
//! - [`Error`] and [`AgentError`]: why a call was refused, the `Error` message of every unary
//!   response.
//! - [`BundleSummary`], [`ServiceView`] and [`ServiceLevelChange`]: messages with no `shared`
//!   counterpart. [`RuleImport`] and its skipped lines are `shared`'s, re-exported here.
//!
//! Admin outcomes go one way only. [`admin_outcome_to_proto`] turns an exported bundle into
//! files, which the apps save as they are.

mod error;
mod mapping;
mod types;

pub use error::{AgentError, Error, MappingError};
pub use mapping::{
    InOverlay, admin_outcome_to_proto, rule_import_to_proto, rule_to_proto, service_list_as_of,
    service_list_to_proto, timestamp_to_proto,
};
pub use shared::{RuleImport, SkipReason, SkippedLine};
pub use types::{BundleHub, BundleSummary, PlaceRefusal, ServiceLevelChange, ServiceView};

/// The contract revision this crate serves, which `GetAgentInfo` reports.
///
/// Revision 1 is the first contract (M1.2). Each additive change to the proto raises it by one.
/// Revision 2 adds `AdminChallenge.message`, the text an admin key signs (M0.6).
/// Revision 3 adds `HealthCheck.processes`, `exit` and `router_tun_up`, deprecates `sing_box`,
/// and points `frame_port` at wgframe's UDP endpoint, since nodes run no sing-box (M2.2).
/// Revision 4 adds `AgentError.PortInUse` (M3.1).
/// Revision 5 adds `BundleExported.files`, for a phone's several profiles, and
/// `GetAuditLogRequest.limit` (M3.3).
/// Revision 6 adds `GetServerSettings` and `SettingsChanged.root_step` (M5.4b).
/// Revision 7 adds `ValidationError.RuleListHeader` and `RuleOutsideList`, for rules-file
/// lines an import skips (M5.5).
/// Revision 8 adds `ConnectionState.Reconnecting.cause` and `ExportDiagnostics` (M6.1).
/// Revision 9 removes `HealthCheck.legacy_services` and reserves its number.
/// Revision 10 adds `GetUpdates`, `SetAutoUpdate` and `CheckForUpdates` (v0.2 M1.3).
/// Revision 11 adds service access levels (v0.2 M3.1): `AccessLevel`, `ServiceSpec.level`,
/// `ServiceEntry.announced_level`, `local_level` and `effective_level`, `SetServiceLevel`,
/// `AgentError.ServiceNotFound` and `ValidationError.AccessLevel`.
/// Revision 12 adds `AgentStatus.services_kept`, the services the tunnel keeps by pin: "off, N
/// services kept" (v0.2 M3.1).
/// Revision 13 adds `ServiceList.as_of`: set when `ListServices` answers from the list saved at
/// the last sync, which is what it does while off and in the internet profile (v0.2 M3.1).
/// Revision 14 adds application rules (v0.2 M3.2): `RoutingRule.app` with its optional
/// `profile`, `AppRuleStatus` and `AgentStatus.app_rules`, `ValidationError.AppId`, the optional
/// `profile` of `AddRuleRequest` and `UpdateRuleRequest`, and the rules file `groupn-rules/2`.
/// Revision 15 adds `PlaceCaller` (v0.2 M3.2): the Linux agent places the calling process in the
/// group of an application rule list, which is how `groupn run` starts an application.
/// Revision 16 adds `AgentError.AgentFailure.detail`: what the agent could not do, as a sentence
/// (v0.2 M3.2): a rules change the OS could not apply, with the old rules put back.
/// Revision 17 adds `HealthCheck.router_problem`: why the router's plan is not applied, while the
/// agent retries it (v0.2 M3.2).
/// Revision 18 adds `AppRuleStatus.not_enforceable`: the application rules this agent cannot
/// enforce at all, such as a macOS rule for Safari (v0.2 M3.2).
/// Revision 19 adds adapter rules (v0.2 M3.3): `ListAdapterRules`, `SetAdapterRule` and
/// `ClearAdapterRule` with `AdapterRule`, `AdapterRuleEntry` (its optional `profile`) and
/// `AdapterRules`, `AgentStatus.adapters` with `AdapterStatus`, `RuleImport.adapters_applied`,
/// `ValidationError.AdapterId` and `AdapterLine`, and the rules file `groupn-rules/3`.
/// Revision 20 adds `AgentStatus.adapter_enforcement` with `AdapterEnforcement`: whether the
/// agent acts on adapter rules or only stores them (v0.2 M3.3).
/// Revision 21 adds `Peer.groupn_app`, a phone running GrouPN's Android app, and
/// `BundleExported.qr` with `QrCode`, its bundle as a QR code to scan (v0.2 M4.2).
/// Revision 22 adds `AdminAction.SetPhoneApp` and `AdminOutcome.PhoneAppSet`: a phone switched
/// between the sing-box app and GrouPN's app, its keys and address kept (v0.2 M4.4).
/// Revision 23 adds hub profiles (v0.3 M2.1): `ListProfiles`, `ConnectProfile`,
/// `DisconnectProfile`, `SelectProfile`, `RenameProfile` and `RemoveProfile`,
/// `AgentStatus.profiles` with `ProfileStatus`, `ImportBundleRequest.name`, and
/// `AgentError.ProfileNotFound` and `ProfileConflict`.
/// Revision 24 adds profile rules (v0.3 M2.2): `RoutingRule.port` and `RoutingRule.profile`, a hub
/// profile in `AddRuleRequest`, `UpdateRuleRequest` and `SetServiceLevelRequest`,
/// `PlaceCallerRequest.profile`, `ValidationError.Ports`, and the rules file `groupn-rules/4`.
/// Revision 25 adds what the apps' hub screens need (v0.3 M2.3): `BundleSummary.hub` with
/// `BundleHub`, `ProfileStatus.exit_up`, `ServiceEntry.local_level_for_profile` and
/// `AgentStatus.max_profiles`.
/// Revision 26 adds LAN direct (v0.3 M3.3): `SetLanDirect`, `AgentStatus.lan_direct`, and
/// `ProfileStatus.lan_direct` with `HubLanDirect` and `LanDirectOffer`.
/// Revision 27 adds the peers of every connected hub (v0.3 M3.5): `ListDevices` with `DeviceList`,
/// `Device`, `DeviceAddress`, `ListedHub` and `HubListing`.
/// Revision 28 adds the adapters an application prefers (v0.3 M4.1): `ListAdapterExceptions`,
/// `SetAdapterException` and `ClearAdapterException` with `AdapterException` and
/// `AdapterExceptions`, `AgentStatus.adapter_exceptions` with `AdapterExceptionStatus` and
/// `PreferredAdapter`, `RuleImport.exceptions_applied`, `PlaceCallerRequest.app`, and the rules
/// file `groupn-rules/5`.
/// Revision 29 adds the names peers are reached by (v0.3 M5.1): `ListPeerNames` with
/// `PeerNameList`, `PeerNameEntry` and `NameSupport`.
/// Revision 30 adds names set by hand (v0.3 M5.1): `AdminAction.SetPeerNames` and
/// `AdminOutcome.PeerNamesSet`, `PeerStatus.manual_names`, `PeerList.takes_manual_names`,
/// `PeerNameEntry.peer` and `device_address`; and audit log lines without an action or a reason.
pub const CONTRACT_REVISION: u32 = 30;

/// The code tonic and prost generate from the contract.
pub mod v1 {
    tonic::include_proto!("groupn.agent.v1");
}
