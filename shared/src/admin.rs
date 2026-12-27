//! Admin actions, the keys that sign them, and the audit log (decision 6).

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    api::ApiError,
    encoding::{self, serde_via_text},
    error::{EncodedKind, ValidationError},
    net::{DomainName, HostNumber},
    peer::{AddressLease, Peer, PeerName, PhoneApp},
    profile::{CdnSettings, ClientProfile},
    service::ServiceSpec,
    time::Timestamp,
};

/// A change only an admin may make. Each one needs a fresh signature from an admin key, and
/// each one is written to the audit log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum AdminAction {
    /// Proves an admin key and changes nothing; audited like any action.
    Unlock,
    /// Adds a peer at a free address.
    AddPeer { peer: Peer },
    /// Removes a peer's access for good; its keys cannot be restored.
    RevokePeer { name: PeerName },
    /// Moves a peer to another free address.
    ReaddressPeer { name: PeerName, host: HostNumber },
    /// Hands out a peer's profile, private key included.
    ExportBundle { name: PeerName },
    /// Replaces the services a peer announces.
    SetPeerServices {
        name: PeerName,
        services: Vec<ServiceSpec>,
    },
    /// Changes the site REALITY borrows.
    SetRealitySni { sni: DomainName },
    /// Sets up, changes or removes the CDN fallback.
    SetCdn { cdn: Option<CdnSettings> },
    /// Switches a phone between the sing-box app and GrouPN's app; its keys and address stay.
    SetPhoneApp { name: PeerName, app: PhoneApp },
    /// Replaces the names a peer has besides its own (v0.3 M5.1); none takes them all away.
    SetPeerNames {
        name: PeerName,
        names: Vec<PeerName>,
    },
}

impl AdminAction {
    /// Whether every released agent can read this action in an audit log. Those up to 0.3.4 lose
    /// the whole log over one they do not know, so a hub leaves it out of what it answers them.
    pub const fn is_read_by_every_agent(&self) -> bool {
        match self {
            Self::Unlock
            | Self::AddPeer { .. }
            | Self::RevokePeer { .. }
            | Self::ReaddressPeer { .. }
            | Self::ExportBundle { .. }
            | Self::SetPeerServices { .. }
            | Self::SetRealitySni { .. }
            | Self::SetCdn { .. }
            | Self::SetPhoneApp { .. } => true,
            Self::SetPeerNames { .. } => false,
        }
    }
}

/// What an admin action did, as the server answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AdminOutcome {
    Unlocked,
    PeerAdded {
        peer: Peer,
    },
    PeerRevoked {
        name: PeerName,
    },
    PeerReaddressed {
        lease: AddressLease,
    },
    BundleExported {
        profile: Box<ClientProfile>,
    },
    PeerServicesSet {
        name: PeerName,
    },
    PhoneAppSet {
        name: PeerName,
        app: PhoneApp,
    },
    PeerNamesSet {
        name: PeerName,
    },
    SettingsChanged {
        /// The root step the hub needs next, from [`cdn_root_step`](crate::api::cdn_root_step).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root_step: Option<String>,
    },
}

/// The kind of SSH key that signs admin actions, by its SSH algorithm name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Text)
)]
pub enum AdminKeyAlgorithm {
    #[serde(rename = "ssh-ed25519")]
    Ed25519,
    /// A hardware security key.
    #[serde(rename = "sk-ssh-ed25519@openssh.com")]
    SkEd25519,
}

impl AdminKeyAlgorithm {
    /// The SSH algorithm name, as a `.pub` line starts.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ed25519 => "ssh-ed25519",
            Self::SkEd25519 => "sk-ssh-ed25519@openssh.com",
        }
    }
}

/// An SSH key's SHA256 fingerprint, as `ssh-keygen -l` prints it: `SHA256:` and 43 characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::AsExpression, diesel::FromSqlRow),
    diesel(sql_type = diesel::sql_types::Binary)
)]
pub struct KeyFingerprint([u8; 32]);

impl KeyFingerprint {
    const PREFIX: &'static str = "SHA256:";

    /// Wraps the SHA-256 digest of a public key blob.
    pub const fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    /// Returns the SHA-256 digest.
    pub const fn digest(&self) -> &[u8; 32] {
        &self.0
    }
}

impl FromStr for KeyFingerprint {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.strip_prefix(Self::PREFIX)
            .and_then(encoding::decode_std_no_pad_base64_32)
            .map(Self)
            .ok_or(ValidationError::Encoding(EncodedKind::KeyFingerprint))
    }
}

impl fmt::Display for KeyFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}",
            Self::PREFIX,
            encoding::encode_std_no_pad_base64(&self.0)
        )
    }
}

serde_via_text!(KeyFingerprint, to_string);

/// Which admin key signed an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminKeyRef {
    pub fingerprint: KeyFingerprint,
    pub algorithm: AdminKeyAlgorithm,
    /// The key's comment, such as `you@laptop-07`.
    pub comment: String,
}

/// How an admin action ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum AuditOutcome {
    Done,
    Refused { reason: ApiError },
}

/// One line of the audit log: every admin action, who signed it, and the result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub at: Timestamp,
    pub action: AdminAction,
    /// The key that signed, when the server could tell.
    pub signer: Option<AdminKeyRef>,
    pub outcome: AuditOutcome,
}

/// A line of the audit log as a device reads it. A hub newer than the device may log an action,
/// or a reason to refuse one, that this build does not know; the other lines must not go with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LoggedEntry {
    Known(AuditEntry),
    Newer(NewerEntry),
}

/// What can still be told of an audit log line this build does not know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewerEntry {
    pub at: Timestamp,
    pub signer: Option<AdminKeyRef>,
    pub outcome: NewerOutcome,
}

/// How an action ended, without the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum NewerOutcome {
    Done,
    Refused,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer::DeviceKind;

    fn fingerprint_text() -> String {
        format!("SHA256:{}8", "/".repeat(42))
    }

    #[test]
    fn test_admin_action_serde_is_tagged() {
        let host = HostNumber::new(26).unwrap();
        let peer = Peer::new("phone-05".parse().unwrap(), DeviceKind::App, host, vec![]).unwrap();
        let action = AdminAction::AddPeer { peer };
        let json = serde_json::to_string(&action).unwrap();
        assert_eq!(
            json,
            r#"{"action":"add_peer","peer":{"name":"phone-05","kind":"app","host":26,"subnets":[]}}"#
        );
        assert_eq!(serde_json::from_str::<AdminAction>(&json).unwrap(), action);
        assert_eq!(
            serde_json::to_string(&AdminAction::Unlock).unwrap(),
            r#"{"action":"unlock"}"#
        );
        let switch = AdminAction::SetPhoneApp {
            name: "phone-05".parse().unwrap(),
            app: PhoneApp::Groupn,
        };
        let json = serde_json::to_string(&switch).unwrap();
        assert_eq!(
            json,
            r#"{"action":"set_phone_app","name":"phone-05","app":"groupn"}"#
        );
        assert_eq!(serde_json::from_str::<AdminAction>(&json).unwrap(), switch);
    }

    #[test]
    fn test_key_fingerprint_round_trips() {
        let text = fingerprint_text();
        let fingerprint: KeyFingerprint = text.parse().unwrap();
        assert_eq!(fingerprint.digest(), &[0xff; 32]);
        assert_eq!(fingerprint.to_string(), text);
        assert!(
            text.replace("SHA256:", "MD5:")
                .parse::<KeyFingerprint>()
                .is_err()
        );
    }

    #[test]
    fn test_audit_entry_serde_round_trips() {
        let entry = AuditEntry {
            at: Timestamp::from_unix_seconds(1_764_262_500),
            action: AdminAction::Unlock,
            signer: Some(AdminKeyRef {
                fingerprint: fingerprint_text().parse().unwrap(),
                algorithm: AdminKeyAlgorithm::SkEd25519,
                comment: "you@laptop-07".to_owned(),
            }),
            outcome: AuditOutcome::Refused {
                reason: ApiError::KeyNotAdmin,
            },
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains(r#""algorithm":"sk-ssh-ed25519@openssh.com""#));
        assert!(
            json.contains(r#""outcome":{"result":"refused","reason":{"code":"key_not_admin"}}"#)
        );
        assert_eq!(serde_json::from_str::<AuditEntry>(&json).unwrap(), entry);
        assert_eq!(
            serde_json::from_str::<LoggedEntry>(&json).unwrap(),
            LoggedEntry::Known(entry)
        );
    }

    #[test]
    fn test_set_peer_names_serde_is_tagged() {
        let action = AdminAction::SetPeerNames {
            name: "nas-04".parse().unwrap(),
            names: vec!["bank".parse().unwrap(), "files".parse().unwrap()],
        };
        let json = serde_json::to_string(&action).unwrap();
        assert_eq!(
            json,
            r#"{"action":"set_peer_names","name":"nas-04","names":["bank","files"]}"#
        );
        assert_eq!(serde_json::from_str::<AdminAction>(&json).unwrap(), action);
        assert!(!action.is_read_by_every_agent());
        assert!(AdminAction::Unlock.is_read_by_every_agent());
    }

    #[test]
    fn test_logged_entry_from_a_newer_hub_keeps_what_can_be_read() {
        let signer = serde_json::json!({
            "fingerprint": fingerprint_text(),
            "algorithm": "ssh-ed25519",
            "comment": "you@laptop-07",
        });
        let unknown_action = serde_json::json!({
            "at": 5,
            "action": {"action": "added_later", "name": "nas-04"},
            "signer": signer,
            "outcome": {"result": "done"},
        });
        let unknown_reason = serde_json::json!({
            "at": 6,
            "action": {"action": "unlock"},
            "signer": null,
            "outcome": {"result": "refused", "reason": {"code": "added_later"}},
        });
        let read = |line| match serde_json::from_value(line).unwrap() {
            LoggedEntry::Newer(entry) => entry,
            LoggedEntry::Known(entry) => panic!("{entry:?}"),
        };

        let action = read(unknown_action);
        assert_eq!(action.at, Timestamp::from_unix_seconds(5));
        assert_eq!(action.signer.unwrap().comment, "you@laptop-07");
        assert_eq!(action.outcome, NewerOutcome::Done);
        assert_eq!(read(unknown_reason).outcome, NewerOutcome::Refused);
    }
}
