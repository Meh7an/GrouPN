//! The fake agent's admin calls (M3.3): it plays the server's part in memory. A challenge's
//! text is signed as the server's is, and a signature counts only when it is valid SSHSIG from
//! the one admin key given with [`FakeAgent::with_admin_key`](crate::FakeAgent::with_admin_key).
//! Bundles it exports are fake, as its imports are.

use contract::v1;
use shared::{
    AddressLease, AdminAction, AdminOutcome, AuditEntry, AuditOutcome, Timestamp,
    api::{
        ADMIN_SIGNATURE_NAMESPACE, AdminChallenge, ApiError, AuditLog, Nonce, SignedAdminAction,
    },
};
use ssh_key::{PublicKey, SshSig};

/// How long a challenge can be answered, as on the server.
const CHALLENGE_LIFETIME_SECONDS: i64 = 60;

/// The admin side of the fake: its key, open challenges and audit log.
#[derive(Debug, Default)]
pub(crate) struct Admin {
    key: Option<PublicKey>,
    open: Vec<AdminChallenge>,
    log: Vec<AuditEntry>,
    issued: u64,
}

impl Admin {
    pub(crate) fn set_key(&mut self, key: PublicKey) {
        self.key = Some(key);
    }

    /// Issues a challenge for `action`, with the server's text to sign.
    pub(crate) fn challenge(&mut self, action: AdminAction) -> AdminChallenge {
        self.issued += 1;
        let mut bytes = [0; 32];
        bytes[24..].copy_from_slice(&self.issued.to_be_bytes());
        let nonce = Nonce::from_bytes(bytes);
        let issued_at = Timestamp::now();
        let expires_at =
            Timestamp::from_unix_seconds(issued_at.unix_seconds() + CHALLENGE_LIFETIME_SECONDS);
        let message = format!(
            "GrouPN admin challenge v1\nnonce: {nonce}\ncaller: 10.66.0.21\nissued: {}\n\
             expires: {}\naction: {}\n",
            issued_at.unix_seconds(),
            expires_at.unix_seconds(),
            serde_json::to_string(&action).unwrap_or_default(),
        );
        let challenge = AdminChallenge {
            nonce,
            action,
            issued_at,
            expires_at,
            message,
        };
        self.open.push(challenge.clone());
        challenge
    }

    /// Spends the challenge and checks the signature, then plays the action and audits it.
    pub(crate) fn run(&mut self, signed: &SignedAdminAction) -> Result<v1::AdminOutcome, ApiError> {
        let index = self
            .open
            .iter()
            .position(|challenge| challenge.nonce == signed.nonce)
            .ok_or(ApiError::ChallengeUnknown)?;
        let challenge = self.open.remove(index);
        let proof = self.verify(&challenge.message, signed);
        let outcome = match proof {
            Ok(()) => AuditOutcome::Done,
            Err(ref reason) => AuditOutcome::Refused {
                reason: reason.clone(),
            },
        };
        self.log.push(AuditEntry {
            at: Timestamp::now(),
            action: challenge.action.clone(),
            signer: None,
            outcome,
        });
        proof?;
        Ok(outcome_of(challenge.action))
    }

    /// The audit log, newest first.
    pub(crate) fn log(&self) -> AuditLog {
        AuditLog {
            entries: self.log.iter().rev().cloned().collect(),
        }
    }

    fn verify(&self, message: &str, signed: &SignedAdminAction) -> Result<(), ApiError> {
        let signature =
            SshSig::from_pem(signed.signature.as_str()).map_err(|_| ApiError::SignatureInvalid)?;
        let key = self
            .key
            .as_ref()
            .filter(|key| key.key_data() == signature.public_key())
            .ok_or(ApiError::KeyNotAdmin)?;
        key.verify(ADMIN_SIGNATURE_NAMESPACE, message.as_bytes(), &signature)
            .map_err(|_| ApiError::SignatureInvalid)
    }
}

/// What the action would have done; nothing changes in the fake.
fn outcome_of(action: AdminAction) -> v1::AdminOutcome {
    let outcome = match action {
        AdminAction::Unlock => AdminOutcome::Unlocked,
        AdminAction::AddPeer { peer } => AdminOutcome::PeerAdded { peer },
        AdminAction::RevokePeer { name } => AdminOutcome::PeerRevoked { name },
        AdminAction::ReaddressPeer { name, host } => AdminOutcome::PeerReaddressed {
            lease: AddressLease {
                peer: name,
                host,
                since: Timestamp::now(),
            },
        },
        AdminAction::ExportBundle { name } => {
            let file = v1::ExportedFile {
                name: format!("{name}.groupn"),
                content: format!("{{\"fake bundle\": \"{name}\"}}\n").into_bytes(),
            };
            return v1::AdminOutcome {
                outcome: Some(v1::admin_outcome::Outcome::BundleExported(
                    v1::admin_outcome::BundleExported {
                        file: Some(file.clone()),
                        files: vec![file],
                    },
                )),
            };
        }
        AdminAction::SetPeerServices { name, .. } => AdminOutcome::PeerServicesSet { name },
        AdminAction::SetRealitySni { .. } | AdminAction::SetCdn { .. } => {
            AdminOutcome::SettingsChanged
        }
    };
    contract::admin_outcome_to_proto(outcome, |_| Vec::new())
}
