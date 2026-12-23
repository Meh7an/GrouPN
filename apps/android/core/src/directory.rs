//! What the app shows of the network and the rules, as UniFFI records: the peers and services
//! the server lists, this phone's own services, and the rule lists. Times are Unix seconds.

use std::num::NonZeroU16;

use agent::{Fault, pins::ServiceView};
use shared::{
    AccessLevel, DeviceKind, DomainMatch, LocalService, Overlay, PeerStatus, Presence, ProfileId,
    Reachability, RoutingRule, RuleListKind, ServiceSpec, api::ApiError,
};

use crate::{CoreError, platform};

/// What kind of device a peer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PeerKind {
    Computer,
    Phone,
}

/// One peer as the server lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PeerRecord {
    pub name: String,
    pub address: String,
    pub kind: PeerKind,
    pub online: bool,
    /// The latest handshake, online or not; `None` when there never was one.
    pub last_seen: Option<i64>,
    /// The subnets a computer publishes, as `address/prefix`.
    pub subnets: Vec<String>,
}

impl PeerRecord {
    /// The record of a peer on the hub's `overlay`.
    pub fn new(status: &PeerStatus, overlay: Overlay) -> Self {
        let peer = &status.peer;
        let (online, last_seen) = match status.presence {
            Presence::Online { last_handshake } => (true, Some(last_handshake)),
            Presence::Offline { last_seen } => (false, last_seen),
        };
        Self {
            name: peer.name().to_string(),
            address: peer.address(overlay).to_string(),
            kind: match peer.kind() {
                DeviceKind::Node => PeerKind::Computer,
                DeviceKind::App => PeerKind::Phone,
            },
            online,
            last_seen: last_seen.map(shared::Timestamp::unix_seconds),
            subnets: peer.subnets().iter().map(ToString::to_string).collect(),
        }
    }
}

/// A service's transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServiceProtocol {
    Tcp,
    Udp,
}

impl From<shared::Protocol> for ServiceProtocol {
    fn from(protocol: shared::Protocol) -> Self {
        match protocol {
            shared::Protocol::Tcp => Self::Tcp,
            shared::Protocol::Udp => Self::Udp,
        }
    }
}

impl From<ServiceProtocol> for shared::Protocol {
    fn from(protocol: ServiceProtocol) -> Self {
        match protocol {
            ServiceProtocol::Tcp => Self::Tcp,
            ServiceProtocol::Udp => Self::Udp,
        }
    }
}

/// When a service is reachable apart from the profile (M3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Level {
    /// Follows the profile.
    Lan,
    /// Also in the Internet profile.
    Internet,
    /// Also while GrouPN is off.
    Full,
}

impl From<AccessLevel> for Level {
    fn from(level: AccessLevel) -> Self {
        match level {
            AccessLevel::Lan => Self::Lan,
            AccessLevel::Internet => Self::Internet,
            AccessLevel::Full => Self::Full,
        }
    }
}

impl From<Level> for AccessLevel {
    fn from(level: Level) -> Self {
        match level {
            Level::Lan => Self::Lan,
            Level::Internet => Self::Internet,
            Level::Full => Self::Full,
        }
    }
}

/// Whether the server's last probe reached a service; only TCP services are probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServiceReach {
    NotChecked,
    Checking,
    Reachable,
    Unreachable,
}

impl From<Reachability> for ServiceReach {
    fn from(reachability: Reachability) -> Self {
        match reachability {
            Reachability::NotChecked => Self::NotChecked,
            Reachability::Checking => Self::Checking,
            Reachability::Reachable { .. } => Self::Reachable,
            Reachability::Unreachable { .. } => Self::Unreachable,
        }
    }
}

/// A peer's announced service, with this phone's level for it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServiceRecord {
    pub peer: String,
    pub name: String,
    pub protocol: ServiceProtocol,
    pub port: u16,
    pub reach: ServiceReach,
    /// The level its peer gives it.
    pub announced: Level,
    /// This phone's own level for it; `None` follows the announced one.
    pub local: Option<Level>,
    /// Whether `local` is for the selected hub alone, and not for every hub.
    #[uniffi(default = false)]
    pub local_for_hub: bool,
}

impl From<&ServiceView> for ServiceRecord {
    fn from(view: &ServiceView) -> Self {
        let spec = &view.entry.service;
        Self {
            peer: view.entry.peer.to_string(),
            name: spec.name.as_str().to_owned(),
            protocol: spec.protocol.into(),
            port: spec.port.get(),
            reach: view.entry.reachability.into(),
            announced: spec.level.into(),
            local: view.local_level.map(Into::into),
            local_for_hub: view.local_level_for_profile,
        }
    }
}

/// The services and when they were read: `None` for now, a time for the list saved at the last
/// sync (off, or in the Internet profile).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServiceList {
    pub services: Vec<ServiceRecord>,
    pub as_of: Option<i64>,
}

/// A service this phone offers, announced to peers or kept hidden.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LocalServiceRecord {
    pub name: String,
    pub protocol: ServiceProtocol,
    pub port: u16,
    /// The level peers start from; each can change it for itself.
    pub level: Level,
    pub announced: bool,
}

impl From<&LocalService> for LocalServiceRecord {
    fn from(local: &LocalService) -> Self {
        Self {
            name: local.service.name.as_str().to_owned(),
            protocol: local.service.protocol.into(),
            port: local.service.port.get(),
            level: local.service.level.into(),
            announced: local.announced,
        }
    }
}

impl TryFrom<LocalServiceRecord> for LocalService {
    type Error = CoreError;

    fn try_from(record: LocalServiceRecord) -> Result<Self, CoreError> {
        Ok(Self {
            service: ServiceSpec {
                name: record.name.parse().map_err(invalid)?,
                protocol: record.protocol.into(),
                port: port(record.port)?,
                level: record.level.into(),
            },
            announced: record.announced,
        })
    }
}

/// Which rule list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RuleList {
    /// Always through the VPN, even while GrouPN is off.
    Always,
    /// Never through the VPN, even while connected.
    Never,
}

impl From<RuleListKind> for RuleList {
    fn from(kind: RuleListKind) -> Self {
        match kind {
            RuleListKind::Always => Self::Always,
            RuleListKind::Never => Self::Never,
        }
    }
}

impl From<RuleList> for RuleListKind {
    fn from(list: RuleList) -> Self {
        match list {
            RuleList::Always => Self::Always,
            RuleList::Never => Self::Never,
        }
    }
}

/// One rule as the Rules tab lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RuleRecord {
    pub list: RuleList,
    /// The domain, address, range, ports (`tcp/443`) or package name, without the `app:` prefix.
    pub value: String,
    /// A domain rule that also matches its subdomains.
    pub subdomains: bool,
    /// An application rule, whose value is a package name.
    pub app: bool,
    /// A rule for ports.
    #[uniffi(default = false)]
    pub port: bool,
    /// The id of the hub an *always* rule goes through, which this phone may no longer have;
    /// `None` for the selected one.
    #[uniffi(default = None)]
    pub hub: Option<String>,
}

impl RuleRecord {
    /// The record of `rule` in `list`, which goes through `via`.
    pub fn new(list: RuleListKind, rule: &RoutingRule, via: Option<ProfileId>) -> Self {
        let value = match rule {
            RoutingRule::App(app) => app.id().to_string(),
            other => other.to_string(),
        };
        Self {
            list: list.into(),
            value,
            subdomains: matches!(rule, RoutingRule::DomainSuffix(_)),
            app: rule.is_app(),
            port: rule.is_port(),
            hub: via.map(|hub| hub.to_text()),
        }
    }

    /// The rule this record names.
    ///
    /// # Errors
    /// [`CoreError::Invalid`] for a value that is no rule.
    pub fn rule(&self) -> Result<RoutingRule, CoreError> {
        parse_rule(&self.value, self.subdomains, self.app)
    }
}

/// Parses a rule as the add sheet gives it.
///
/// # Errors
/// [`CoreError::Invalid`] for a value that is no rule.
pub fn parse_rule(value: &str, subdomains: bool, app: bool) -> Result<RoutingRule, CoreError> {
    let matching = if subdomains {
        DomainMatch::WithSubdomains
    } else {
        DomainMatch::Exact
    };
    let text = if app {
        format!("{}{value}", shared::APP_RULE_PREFIX)
    } else {
        value.trim().to_owned()
    };
    RoutingRule::parse(&text, matching).map_err(invalid)
}

fn port(port: u16) -> Result<NonZeroU16, CoreError> {
    NonZeroU16::new(port).ok_or_else(|| CoreError::Invalid {
        reason: "the port must be 1 to 65535".to_owned(),
    })
}

fn invalid(error: impl std::fmt::Display) -> CoreError {
    CoreError::Invalid {
        reason: error.to_string(),
    }
}

/// Why the server gave no answer. Where the kernel refuses the binding, connecting would not
/// help, so the app must not ask for it.
fn unanswered(reason: String, refuses_binding: bool) -> CoreError {
    if refuses_binding {
        CoreError::Unsupported
    } else {
        CoreError::Offline { reason }
    }
}

impl From<Fault> for CoreError {
    fn from(fault: Fault) -> Self {
        match fault.server_refusal() {
            Some(ApiError::AddressTaken { by, .. }) => {
                return Self::AddressTaken { by: by.to_string() };
            }
            Some(ApiError::AdminOnly) => return Self::AdminOnly,
            _ => {}
        }
        if fault.is_offline() {
            return unanswered(fault.to_string(), platform::refuses_binding());
        }
        Self::Failed {
            reason: fault.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_answer_asks_to_connect_only_where_that_would_help() {
        let answer = |refuses| unanswered("not connected".to_owned(), refuses);

        assert!(matches!(answer(false), CoreError::Offline { .. }));
        assert!(matches!(answer(true), CoreError::Unsupported));
    }
}
