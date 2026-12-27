//! The fake agent's admin calls (M3.3): it plays the server's part in memory. A challenge's
//! text is signed as the server's is, and a signature counts only when it is valid SSHSIG from
//! the one admin key given with [`FakeAgent::with_admin_key`](crate::FakeAgent::with_admin_key).
//! A signed action plays on the fake LAN, so ListPeers shows it; a settings action changes the
//! settings GetServerSettings reads. Bundles it exports are fake, as its imports are.

use contract::v1;
use shared::{
    AddressLease, AdminAction, AdminKeyAlgorithm, AdminKeyRef, AdminOutcome, AuditEntry,
    AuditOutcome, DeviceKind, KeyFingerprint, LoggedEntry, Overlay, PeerName, Timestamp,
    api::{
        ADMIN_SIGNATURE_NAMESPACE, AdminChallenge, AdminSettings, ApiError, AuditLog, Nonce,
        SignedAdminAction, cdn_root_step, check_cdn,
    },
};
use ssh_key::{Algorithm, HashAlg, PublicKey, SshSig};

/// How long a challenge can be answered, as on the server.
const CHALLENGE_LIFETIME_SECONDS: i64 = 60;

/// The profiles a phone's fake bundle holds one sing-box file for.
const PHONE_PROFILES: [&str; 3] = ["lan", "internet", "full"];

/// The site REALITY borrows before an admin changes it.
const SAMPLE_SNI: &str = "www.example.com";

/// The admin side of the fake: its key, open challenges, audit log and the server settings.
#[derive(Debug)]
pub(crate) struct Admin {
    key: Option<PublicKey>,
    signer: Option<AdminKeyRef>,
    open: Vec<AdminChallenge>,
    log: Vec<AuditEntry>,
    issued: u64,
    settings: AdminSettings,
}

impl Default for Admin {
    fn default() -> Self {
        Self {
            key: None,
            signer: None,
            open: Vec::new(),
            log: Vec::new(),
            issued: 0,
            settings: AdminSettings {
                reality_sni: SAMPLE_SNI.parse().expect("the sample SNI is a domain name"),
                cdn: None,
            },
        }
    }
}

impl Admin {
    pub(crate) fn set_key(&mut self, key: PublicKey) {
        self.signer = key_ref(&key);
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

    /// Checks a settings action against the settings, as the server does before it issues a
    /// challenge and again before it runs one.
    ///
    /// # Errors
    /// As [`check_cdn`].
    pub(crate) fn check(&self, action: &AdminAction) -> Result<(), ApiError> {
        match action {
            AdminAction::SetCdn { cdn } => check_cdn(self.settings.cdn.as_ref(), cdn.as_ref()),
            _ => Ok(()),
        }
    }

    /// The server settings as they are now.
    pub(crate) fn settings(&self) -> AdminSettings {
        self.settings.clone()
    }

    /// Spends the challenge and checks the signature, then runs a settings action itself or
    /// plays any other with `play`, and audits the result.
    pub(crate) fn run(
        &mut self,
        signed: &SignedAdminAction,
        play: impl FnOnce(&AdminAction) -> Result<v1::AdminOutcome, ApiError>,
    ) -> Result<v1::AdminOutcome, ApiError> {
        let index = self
            .open
            .iter()
            .position(|challenge| challenge.nonce == signed.nonce)
            .ok_or(ApiError::ChallengeUnknown)?;
        let challenge = self.open.remove(index);
        let proof = self.verify(&challenge.message, signed);
        let signer = proof.as_ref().ok().and_then(|()| self.signer.clone());
        let result = proof
            .and_then(|()| self.check(&challenge.action))
            .and_then(|()| match self.change_settings(&challenge.action) {
                Some(outcome) => Ok(contract::admin_outcome_to_proto(
                    outcome,
                    Overlay::DEFAULT,
                    |_| Vec::new(),
                )),
                None => play(&challenge.action),
            });
        let outcome = match &result {
            Ok(_) => AuditOutcome::Done,
            Err(reason) => AuditOutcome::Refused {
                reason: reason.clone(),
            },
        };
        self.log.push(AuditEntry {
            at: Timestamp::now(),
            action: challenge.action,
            signer,
            outcome,
        });
        result
    }

    /// The audit log, newest first.
    pub(crate) fn log(&self) -> AuditLog {
        AuditLog {
            entries: self
                .log
                .iter()
                .rev()
                .cloned()
                .map(LoggedEntry::Known)
                .collect(),
        }
    }

    /// Changes the settings for a settings action and answers it with the root step the hub
    /// would need; `None` for any other action.
    fn change_settings(&mut self, action: &AdminAction) -> Option<AdminOutcome> {
        let root_step = match action {
            AdminAction::SetRealitySni { sni } => {
                self.settings.reality_sni = sni.clone();
                None
            }
            AdminAction::SetCdn { cdn } => {
                let step = cdn_root_step(self.settings.cdn.is_some(), cdn.is_some());
                self.settings.cdn = cdn.clone();
                step
            }
            _ => return None,
        };
        Some(AdminOutcome::SettingsChanged {
            root_step: root_step.map(str::to_owned),
        })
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

/// The answer to an action the fake LAN has played. A bundle goes to a peer of `kind`: one
/// fake `.groupn` file for a node, or one fake sing-box profile per profile for a phone.
pub(crate) fn outcome_of(action: &AdminAction, kind: Option<DeviceKind>) -> v1::AdminOutcome {
    let outcome = match action.clone() {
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
        AdminAction::ExportBundle { name } => return bundle_of(&name, kind),
        AdminAction::SetPeerServices { name, .. } => AdminOutcome::PeerServicesSet { name },
        AdminAction::SetPhoneApp { name, app } => AdminOutcome::PhoneAppSet { name, app },
        AdminAction::SetPeerNames { name, .. } => AdminOutcome::PeerNamesSet { name },
        AdminAction::SetRealitySni { .. } | AdminAction::SetCdn { .. } => {
            AdminOutcome::SettingsChanged { root_step: None }
        }
    };
    contract::admin_outcome_to_proto(outcome, Overlay::DEFAULT, |_| Vec::new())
}

fn bundle_of(name: &PeerName, kind: Option<DeviceKind>) -> v1::AdminOutcome {
    let fake_file = |file_name: String| v1::ExportedFile {
        content: format!("{{\"fake bundle\": \"{file_name}\"}}\n").into_bytes(),
        name: file_name,
    };
    let bundle = match kind {
        Some(DeviceKind::App) => v1::admin_outcome::BundleExported {
            file: None,
            files: PHONE_PROFILES
                .iter()
                .map(|profile| fake_file(format!("{name}-{profile}.json")))
                .collect(),
            qr: None,
        },
        Some(DeviceKind::Node) | None => {
            let file = fake_file(format!("{name}.groupn"));
            v1::admin_outcome::BundleExported {
                file: Some(file.clone()),
                files: vec![file],
                qr: None,
            }
        }
    };
    v1::AdminOutcome {
        outcome: Some(v1::admin_outcome::Outcome::BundleExported(bundle)),
    }
}

/// The key's reference as the server would audit it, for the two kinds an admin key can be.
fn key_ref(key: &PublicKey) -> Option<AdminKeyRef> {
    let algorithm = match key.algorithm() {
        Algorithm::Ed25519 => AdminKeyAlgorithm::Ed25519,
        Algorithm::SkEd25519 => AdminKeyAlgorithm::SkEd25519,
        _ => return None,
    };
    let digest = key.fingerprint(HashAlg::Sha256).sha256()?;
    Some(AdminKeyRef {
        fingerprint: KeyFingerprint::from_digest(digest),
        algorithm,
        comment: key.comment().to_owned(),
    })
}
