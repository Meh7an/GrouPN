//! Messages between the agent and the server companion: JSON over WireGuard to the hub's
//! overlay address (`.1`, 10.66.0.1 on every 0.2.x hub).
//!
//! The server knows the caller by its own overlay source address (decision 5), so no request
//! names the caller. Readers ignore unknown fields, so either side can gain fields first.

use std::{collections::HashSet, fmt, net::SocketAddrV4, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    admin::{AdminAction, LoggedEntry},
    device::ListedDevice,
    encoding::{self, serde_via_text},
    error::{EncodedKind, ValidationError},
    net::{DomainName, HostNumber, Overlay},
    peer::{PeerName, PeerStatus},
    peer_names::is_reserved,
    profile::{CdnEndpoint, CdnSettings, ServerEndpoint},
    service::{ServiceEntry, ServiceSpec},
    time::Timestamp,
};

/// The companion's TCP port. It listens on the hub's overlay address only, in plain HTTP:
/// WireGuard already encrypts the traffic and proves the caller (Mehran, 2026-12-04).
pub const SERVER_PORT: u16 = 8066;

/// Returns the companion's address on `overlay`.
pub const fn server_socket(overlay: Overlay) -> SocketAddrV4 {
    SocketAddrV4::new(overlay.server_address(), SERVER_PORT)
}

/// The companion's routes. Every one answers only a peer calling from its own overlay
/// address.
pub mod paths {
    /// `GET`: [`PeerList`](super::PeerList).
    pub const PEERS: &str = "/v1/peers";
    /// `GET`: [`ServiceList`](super::ServiceList); `PUT`: [`SetServices`](super::SetServices),
    /// answered with the caller's services as a [`ServiceList`](super::ServiceList).
    pub const SERVICES: &str = "/v1/services";
    /// `GET`: [`FreeAddresses`](super::FreeAddresses).
    pub const FREE_ADDRESSES: &str = "/v1/addresses";
    /// `POST`: [`AddressChangeRequest`](super::AddressChangeRequest), answered with an
    /// [`AddressLease`](crate::AddressLease).
    pub const ADDRESS: &str = "/v1/address";
    /// `GET`: [`Exits`](super::Exits).
    pub const EXITS: &str = "/v1/exits";
    /// `PUT`: [`DirectAnnouncement`](crate::direct::DirectAnnouncement), answered with
    /// [`DirectPeers`](crate::direct::DirectPeers) (v0.3 M3.1). An older hub answers 404 with no
    /// [`ErrorBody`](super::ErrorBody).
    pub const DIRECT: &str = "/v1/direct";
    /// `PUT`: [`DeviceAnnouncement`](crate::device::DeviceAnnouncement), answered with what the hub
    /// keeps of it (v0.3 M3.5). An older hub answers 404 as for [`DIRECT`].
    pub const DEVICE: &str = "/v1/device";
    /// `POST`: [`AdminChallengeRequest`](super::AdminChallengeRequest), answered with an
    /// [`AdminChallenge`](super::AdminChallenge).
    pub const ADMIN_CHALLENGE: &str = "/v1/admin/challenge";
    /// `POST`: [`SignedAdminAction`](super::SignedAdminAction), answered with an
    /// [`AdminOutcome`](crate::AdminOutcome).
    pub const ADMIN_ACTION: &str = "/v1/admin/action";
    /// `GET`, with an optional `limit` query: [`AuditLog`](super::AuditLog), for a caller that
    /// unlocked admin recently.
    pub const AUDIT_LOG: &str = "/v1/admin/audit";
    /// `GET`: [`AdminSettings`](super::AdminSettings), for a caller that unlocked admin
    /// recently.
    pub const ADMIN_SETTINGS: &str = "/v1/admin/settings";
}

/// Every peer, with presence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerList {
    pub peers: Vec<PeerStatus>,
    /// The peers that prove which device they are, for a device that knows them from another hub
    /// too (v0.3 M3.5). None from an older hub.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<ListedDevice>,
    /// The peers with names an admin gave them, the caller among them (v0.3 M5.1); `None` from an
    /// older hub, which takes no such names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<ListedNames>>,
}

/// The names an admin gave a peer besides its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedNames {
    /// The peer's host number, which names it in the same list.
    pub host: HostNumber,
    pub names: Vec<PeerName>,
}

/// The most names an admin may give one peer.
pub const MAX_MANUAL_NAMES: usize = 8;

/// Refuses more than [`MAX_MANUAL_NAMES`] names, one listed twice, or one that programs look up by
/// themselves.
///
/// # Errors
/// [`ApiError::Invalid`], as the companion answers a list it refuses.
pub fn check_manual_names(names: &[PeerName]) -> Result<(), ApiError> {
    if names.len() > MAX_MANUAL_NAMES {
        return Err(ApiError::Invalid {
            message: format!("a peer can have at most {MAX_MANUAL_NAMES} names set by hand"),
        });
    }
    let mut seen = HashSet::new();
    for name in names {
        if is_reserved(name) {
            return Err(ApiError::Invalid {
                message: format!("{name} is a name programs look up by themselves"),
            });
        }
        if !seen.insert(name) {
            return Err(ApiError::Invalid {
                message: format!("the name {name} is listed twice"),
            });
        }
    }
    Ok(())
}

/// Every announced service, with reachability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceList {
    pub services: Vec<ServiceEntry>,
}

/// Replaces the services the caller announces; an empty list withdraws them all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetServices {
    pub services: Vec<ServiceSpec>,
}

/// The most services one peer may announce.
pub const MAX_SERVICES: usize = 64;

/// Refuses more than [`MAX_SERVICES`] services, or one protocol and port listed twice.
///
/// # Errors
/// [`ApiError::Invalid`], as the companion answers a list it refuses.
pub fn check_services(services: &[ServiceSpec]) -> Result<(), ApiError> {
    if services.len() > MAX_SERVICES {
        return Err(ApiError::Invalid {
            message: format!("at most {MAX_SERVICES} services can be announced"),
        });
    }
    let mut seen = HashSet::new();
    for spec in services {
        if !seen.insert((spec.protocol, spec.port)) {
            return Err(ApiError::Invalid {
                message: format!("port {} is listed twice for one protocol", spec.port),
            });
        }
    }
    Ok(())
}

/// The host numbers still free in the pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreeAddresses {
    pub hosts: Vec<HostNumber>,
}

/// The exit routes as the server has them set up now, so an agent picks up a change (the CDN
/// set up later) without a new bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exits {
    pub reality: ServerEndpoint,
    pub cdn: Option<CdnEndpoint>,
}

/// Asks to move the caller to a free address. The server answers with an
/// [`AddressLease`](crate::AddressLease), or [`ApiError::AdminOnly`] if its policy keeps
/// address changes to admins (decided before M2.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressChangeRequest {
    pub host: HostNumber,
}

/// Asks for a challenge to sign for one admin action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminChallengeRequest {
    pub action: AdminAction,
}

/// The SSHSIG namespace of every admin signature, as `ssh-keygen -Y sign -n` takes it.
pub const ADMIN_SIGNATURE_NAMESPACE: &str = "groupn-admin-v1";

/// A single-use challenge bound to one action and to the peer that asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminChallenge {
    pub nonce: Nonce,
    pub action: AdminAction,
    pub issued_at: Timestamp,
    pub expires_at: Timestamp,
    /// The text the admin key signs, unchanged, in [`ADMIN_SIGNATURE_NAMESPACE`]. The server
    /// wrote it from the fields above and verifies against its own copy, never against one a
    /// client sends back.
    pub message: String,
}

/// A signed answer to a challenge; the server then runs the challenge's action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedAdminAction {
    pub nonce: Nonce,
    pub signature: SshSignature,
}

/// The audit log, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLog {
    pub entries: Vec<LoggedEntry>,
}

/// The server settings an admin changes, as they are now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminSettings {
    pub reality_sni: DomainName,
    pub cdn: Option<CdnSettings>,
}

/// The root step on the hub once the CDN fallback is on: the companion's hardened unit cannot
/// write `/etc/systemd/system`, and it never touches the firewall (Mehran, 2026-12-04). Until
/// it runs, the unit is missing, so the companion refuses further changes to the hub.
pub const CDN_ON_STEP: &str = "sudo groupn-server install-cdn-unit && sudo systemctl \
     daemon-reload && sudo systemctl enable --now cdn-firewall.service";

/// The root step on the hub once the CDN fallback is off. The firewall script keeps the old
/// port, so its `down` removes the right rules.
pub const CDN_OFF_STEP: &str = "sudo systemctl disable --now cdn-firewall.service";

/// Refuses moving a running CDN fallback to another port: the firewall script would lose the
/// old port's rules, so it is turned off and on again instead.
///
/// # Errors
/// [`ApiError::Invalid`], as the companion answers it.
pub fn check_cdn(current: Option<&CdnSettings>, cdn: Option<&CdnSettings>) -> Result<(), ApiError> {
    match (current, cdn) {
        (Some(old), Some(new)) if old.origin_port != new.origin_port => Err(ApiError::Invalid {
            message: format!(
                "turn the CDN fallback off before moving it from port {} to {}",
                old.origin_port.get(),
                new.origin_port.get()
            ),
        }),
        _ => Ok(()),
    }
}

/// The root step a CDN change leaves for the hub: [`CDN_ON_STEP`] when it turns the fallback
/// on, [`CDN_OFF_STEP`] when it turns it off. A change while it stays on needs none, since the
/// unit never changes and its port cannot move while on.
pub fn cdn_root_step(was_on: bool, is_on: bool) -> Option<&'static str> {
    match (was_on, is_on) {
        (false, true) => Some(CDN_ON_STEP),
        (true, false) => Some(CDN_OFF_STEP),
        _ => None,
    }
}

/// The query of [`paths::AUDIT_LOG`]: at most `limit` entries, or the server's default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditQuery {
    pub limit: Option<u32>,
    /// Whether the caller copes with entries it does not know, as every agent does since v0.3
    /// M5.1. The hub leaves out of its answer to any other what
    /// [`AdminAction::is_read_by_every_agent`] says it could not read.
    #[serde(default)]
    pub newer: bool,
}

/// A challenge's nonce: 32 random bytes as 64 lowercase hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Binary)
)]
pub struct Nonce([u8; 32]);

impl Nonce {
    /// Wraps 32 random bytes.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl FromStr for Nonce {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        encoding::decode_lower_hex::<32>(text)
            .map(Self)
            .ok_or(ValidationError::Encoding(EncodedKind::Nonce))
    }
}

impl fmt::Display for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&encoding::encode_lower_hex(&self.0))
    }
}

serde_via_text!(Nonce, to_string);

/// An armored SSH signature, as `ssh-keygen -Y sign` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SshSignature(String);

impl SshSignature {
    const BEGIN: &'static str = "-----BEGIN SSH SIGNATURE-----\n";
    const END: &'static str = "\n-----END SSH SIGNATURE-----\n";

    /// Returns the armored text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for SshSignature {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let armored = text.is_ascii()
            && text.len() > Self::BEGIN.len() + Self::END.len()
            && text.starts_with(Self::BEGIN)
            && text.ends_with(Self::END);
        if armored {
            Ok(Self(text.to_owned()))
        } else {
            Err(ValidationError::Encoding(EncodedKind::SshSignature))
        }
    }
}

serde_via_text!(SshSignature, as_str);

/// The body of every error response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ApiError,
}

/// Why the server refused a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum ApiError {
    /// The source address is not a peer's own overlay address (decision 5).
    #[error("the caller is not a peer on the overlay")]
    NotAPeer,
    #[error("there is no peer named {name}")]
    PeerNotFound { name: PeerName },
    #[error("the peer name {name} is taken")]
    NameTaken { name: PeerName },
    #[error("host {host} is used by {by}")]
    AddressTaken { host: HostNumber, by: PeerName },
    #[error("no free address is left")]
    PoolFull,
    #[error("only an admin can make this change")]
    AdminOnly,
    #[error("the request is not valid: {message}")]
    Invalid { message: String },
    #[error("the challenge is unknown")]
    ChallengeUnknown,
    #[error("the challenge was used already")]
    ChallengeUsed,
    #[error("the challenge expired")]
    ChallengeExpired,
    #[error("the signature does not verify")]
    SignatureInvalid,
    #[error("the key is not on the admin list")]
    KeyNotAdmin,
    /// The server failed; the details are in its log, never in the response.
    #[error("the server failed")]
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_api_error_serde_carries_the_code_and_fields() {
        let error = ApiError::AddressTaken {
            host: HostNumber::new(22).unwrap(),
            by: "desk-01".parse().unwrap(),
        };
        let body = ErrorBody {
            error: error.clone(),
        };
        let json = serde_json::to_string(&body).unwrap();
        assert_eq!(
            json,
            r#"{"error":{"code":"address_taken","host":22,"by":"desk-01"}}"#
        );
        assert_eq!(serde_json::from_str::<ErrorBody>(&json).unwrap(), body);
        assert_eq!(error.to_string(), "host 22 is used by desk-01");
    }

    #[test]
    fn test_check_manual_names_refuses_too_many_twice_and_reserved() {
        let names = |texts: &[&str]| -> Vec<PeerName> {
            texts.iter().map(|text| text.parse().unwrap()).collect()
        };
        let numbered: Vec<String> = (0..=MAX_MANUAL_NAMES).map(|n| format!("nas-{n}")).collect();
        let numbered: Vec<&str> = numbered.iter().map(String::as_str).collect();

        assert_eq!(check_manual_names(&[]), Ok(()));
        assert_eq!(
            check_manual_names(&names(&numbered[..MAX_MANUAL_NAMES])),
            Ok(())
        );
        for refused in [
            &numbered[..],
            &["bank", "files", "bank"],
            &["localhost"],
            &["bank", "wpad"],
            &["isatap"],
        ] {
            assert!(
                matches!(
                    check_manual_names(&names(refused)),
                    Err(ApiError::Invalid { .. })
                ),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn test_peer_list_reads_with_and_without_names() {
        let older: PeerList = serde_json::from_str(r#"{"peers":[]}"#).unwrap();
        assert_eq!(older.names, None, "an older hub takes no names");
        assert_eq!(serde_json::to_string(&older).unwrap(), r#"{"peers":[]}"#);

        let newer = r#"{"peers":[],"names":[{"host":24,"names":["bank","files"]}]}"#;
        let list: PeerList = serde_json::from_str(newer).unwrap();
        assert_eq!(list.names.as_ref().unwrap()[0].names.len(), 2);
        assert_eq!(serde_json::to_string(&list).unwrap(), newer);

        let none_set = PeerList {
            names: Some(Vec::new()),
            ..PeerList::default()
        };
        assert_eq!(
            serde_json::to_string(&none_set).unwrap(),
            r#"{"peers":[],"names":[]}"#
        );
    }

    #[test]
    fn test_audit_query_without_newer_is_an_older_agents() {
        let query: AuditQuery = serde_json::from_str(r#"{"limit":5}"#).unwrap();
        assert!(!query.newer);
    }

    #[test]
    fn test_check_cdn_refuses_only_a_port_move_while_on() {
        let cdn = |port| CdnSettings {
            domain: "cdn.example.com".parse().unwrap(),
            origin_port: crate::CdnPort::new(port).unwrap(),
            edge: None,
        };
        assert!(matches!(
            check_cdn(Some(&cdn(2053)), Some(&cdn(8443))),
            Err(ApiError::Invalid { .. })
        ));
        assert!(check_cdn(Some(&cdn(2053)), Some(&cdn(2053))).is_ok());
        assert!(check_cdn(None, Some(&cdn(8443))).is_ok());
        assert!(check_cdn(Some(&cdn(2053)), None).is_ok());
    }

    #[test]
    fn test_cdn_root_step_only_when_the_fallback_turns_on_or_off() {
        assert_eq!(cdn_root_step(false, true), Some(CDN_ON_STEP));
        assert_eq!(cdn_root_step(true, false), Some(CDN_OFF_STEP));
        assert_eq!(cdn_root_step(true, true), None);
        assert_eq!(cdn_root_step(false, false), None);
    }

    #[test]
    fn test_settings_changed_reads_an_answer_without_a_root_step() {
        let outcome: crate::AdminOutcome =
            serde_json::from_str(r#"{"outcome":"settings_changed"}"#).unwrap();
        assert_eq!(
            outcome,
            crate::AdminOutcome::SettingsChanged { root_step: None }
        );
    }

    #[test]
    fn test_nonce_round_trips() {
        let text = "0f".repeat(32);
        let nonce: Nonce = text.parse().unwrap();
        assert_eq!(nonce.as_bytes(), &[0x0f; 32]);
        assert_eq!(
            serde_json::to_string(&nonce).unwrap(),
            format!("\"{text}\"")
        );
        assert!("0F".repeat(32).parse::<Nonce>().is_err());
    }

    #[test]
    fn test_ssh_signature_needs_its_armor() {
        let text = "-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n";
        assert_eq!(text.parse::<SshSignature>().unwrap().as_str(), text);
        assert!(text.trim_end().parse::<SshSignature>().is_err());
        assert!("U1NIU0lH".parse::<SshSignature>().is_err());
    }

    #[test]
    fn test_signed_admin_action_ignores_unknown_fields() {
        let json = serde_json::json!({
            "nonce": "0f".repeat(32),
            "signature": "-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n",
            "added_later": 1,
        });
        assert!(serde_json::from_value::<SignedAdminAction>(json).is_ok());
    }
}
