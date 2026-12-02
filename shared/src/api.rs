//! Messages between the agent and the server companion: JSON over WireGuard to 10.66.0.1.
//!
//! The server knows the caller by its own overlay source address (decision 5), so no request
//! names the caller. Readers ignore unknown fields, so either side can gain fields first.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    admin::{AdminAction, AuditEntry},
    encoding::{self, serde_via_text},
    error::{EncodedKind, ValidationError},
    net::HostNumber,
    peer::{PeerName, PeerStatus},
    service::{ServiceEntry, ServiceSpec},
    time::Timestamp,
};

/// Every peer, with presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerList {
    pub peers: Vec<PeerStatus>,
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

/// The host numbers still free in the pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreeAddresses {
    pub hosts: Vec<HostNumber>,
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
    pub entries: Vec<AuditEntry>,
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
