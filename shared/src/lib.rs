//! Types and constants shared by every crate in the workspace.
//!
//! - [`method`]: the method's fixed ports; [`Overlay`], a hub's own overlay network.
//! - Peers, profiles and exit routes, and [`ClientProfile`], everything one device needs;
//!   [`HubProfile`], one of the hubs a device has joined (v0.3), and [`tunnel`], what one of its
//!   WireGuard links is made of.
//! - Routing rules (decision 9): [`RoutingRule`] and [`RuleLists`], and their rules file.
//! - Adapter rules (v0.2 M3.3): [`AdapterRules`], and [`AdapterStatus`] for the status; the
//!   adapters one application prefers over them, [`AdapterExceptions`] (v0.3 M4.1).
//! - The agent's status ([`AgentStatus`]), services, and admin actions with their audit log;
//!   [`status_text`] writes the status as plain text.
//! - [`ServerState`], the exact contents of gen.py's `out/state.json`.
//! - [`api`]: the messages between the agent and the server companion.
//! - [`direct`]: what devices announce of their LANs, and the peers to try there (v0.3 M3.1).
//! - [`device`]: how a device proves to be the same one on several hubs; [`device_list`], the
//!   peers of every connected hub as one list of devices (v0.3 M3.5); [`peer_names`], the names
//!   they are reached by (v0.3 M5.1).
//! - [`bundle`]: the `.groupn` file that carries a node's profile from the server to the agent.
//! - [`hub`]: the hub server's config file, which the companion renders for `groupn-hub`.
//! - [`survey`]: the report of a VPS's survey over SSH (v0.3 M1.1), which the planner reads;
//!   [`setup`]: the plan made from it and what applying it did (v0.3 M1.2).
//!
//! Secret values (private keys, the short_id, VLESS UUIDs, the CDN's TLS key) have their own
//! types: `Debug` and `Display` print [`REDACTED`], memory is wiped on drop, and only their
//! `expose_*` methods give the value.
//!
//! With the `diesel` feature, these types also map to the server's SQLite columns.

mod adapter;
mod adapter_exception;
mod admin;
pub mod api;
mod app;
pub mod bundle;
pub mod device;
pub mod device_list;
pub mod direct;
mod encoding;
mod error;
pub mod hub;
mod hub_profile;
mod keys;
pub mod lan_packet;
pub mod method;
mod net;
mod peer;
pub mod peer_names;
mod port_rule;
mod profile;
mod rules;
mod rules_file;
mod rules_saved;
mod secret;
mod service;
pub mod setup;
#[cfg(feature = "diesel")]
mod sql;
mod state_json;
mod status;
pub mod status_text;
pub mod survey;
mod time;
pub mod tunnel;
mod version;

pub use adapter::{
    AdapterId, AdapterKind, AdapterRule, AdapterRuleEntry, AdapterRules, AdapterSkip,
    AdapterStatus, MAX_ADAPTER_ID_CHARS,
};
pub use adapter_exception::{
    AdapterException, AdapterExceptionStatus, AdapterExceptions, MAX_EXCEPTION_ADAPTERS,
    PreferredAdapter,
};
pub use admin::{
    AdminAction, AdminKeyAlgorithm, AdminKeyRef, AdminOutcome, AuditEntry, AuditOutcome,
    KeyFingerprint, LoggedEntry, NewerEntry, NewerOutcome,
};
pub use app::{AppId, AppPlatform, AppRule, MAX_APP_ID_CHARS};
pub use encoding::encode_std_base64;
pub use error::{DomainProblem, EncodedKind, LabelProblem, TextProblem, ValidationError};
pub use hub_profile::{
    HubProfile, ProfileConflict, ProfileId, ProfileName, ProfileNames, check_overlay,
};
pub use keys::{
    CertificatePem, RealityPrivateKey, RealityPublicKey, ShortId, TlsPrivateKeyPem, VlessUuid,
    WgPrivateKey, WgPublicKey,
};
pub use net::{DomainName, Host, HostNumber, Ipv4Network, Overlay};
pub use peer::{
    AddressLease, DeviceKind, GROUPN_PHONE_MTU, ONLINE_WINDOW_SECONDS, Peer, PeerName, PeerStatus,
    PhoneApp, Presence, check_outside_overlay,
};
pub use port_rule::PortRule;
pub use profile::{
    CdnEndpoint, CdnPath, CdnPort, CdnSettings, ClientProfile, Exit, Profile, ServerEndpoint,
    ServerSettings,
};
pub use rules::{
    APP_RULE_PREFIX, DomainMatch, RoutingRule, RuleCounts, RuleEntry, RuleError, RuleListKind,
    RuleLists, most_specific_first,
};
pub use rules_file::{
    AdapterImport, RULES_FILE_FORMAT, RULES_FILE_FORMAT_V1, RULES_FILE_FORMAT_V2,
    RULES_FILE_FORMAT_V3, RULES_FILE_FORMAT_V4, RULES_FILE_NAME, RuleImport, SkipReason,
    SkippedLine,
};
pub use secret::REDACTED;
pub use service::{
    AccessLevel, LocalService, Protocol, Reachability, ServiceEntry, ServiceLevelOverride,
    ServiceName, ServiceSpec,
};
pub use state_json::{CdnKeys, ClientKeys, ServerKeys, ServerState, StateError};
pub use status::{
    AdapterEnforcement, AgentStatus, AppEnforcement, AppRuleStatus, ConnectionState, ExitFailure,
    ExitHealth, HealthCheck, PortHealth, ProcessEntry, ProcessHealth, ProfileStatus,
    ReconnectCause, RouteState, Routes, Selection, StreamHealth, TunnelHealth,
};
pub use time::Timestamp;
pub use version::is_older_version;

/// The product's display name.
///
/// "GrouPN" is a working name and may change, so Rust code reads it from here and nowhere else.
pub const PRODUCT_NAME: &str = "GrouPN";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_product_name_when_trimmed_is_unchanged_and_not_empty() {
        assert!(!PRODUCT_NAME.is_empty());
        assert_eq!(PRODUCT_NAME.trim(), PRODUCT_NAME);
    }
}
