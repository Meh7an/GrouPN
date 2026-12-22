//! Challenges: issued for one action to one caller, and spent on their first use.

use std::{collections::HashMap, mem};

use shared::{
    AdminAction, AdminKeyRef, HostNumber, PRODUCT_NAME, Timestamp,
    api::{AdminChallenge, ApiError, Nonce, SshSignature},
};
use ssh_key::rand_core::{OsRng, RngCore};

use crate::AdminKeys;

/// How long a challenge can be answered, by the server's clock.
pub const CHALLENGE_LIFETIME_SECONDS: i64 = 60;

/// Writes the text an admin key signs for a challenge.
///
/// # Errors
///
/// Fails only if the action cannot be written as JSON.
pub fn challenge_message(
    nonce: &Nonce,
    caller: HostNumber,
    issued_at: Timestamp,
    expires_at: Timestamp,
    action: &AdminAction,
) -> Result<String, serde_json::Error> {
    Ok(format!(
        "{PRODUCT_NAME} admin challenge v1\n\
         nonce: {nonce}\n\
         caller: {caller_address}\n\
         issued: {issued}\n\
         expires: {expires}\n\
         action: {action}\n",
        caller_address = caller.address(shared::Overlay::DEFAULT),
        issued = issued_at.unix_seconds(),
        expires = expires_at.unix_seconds(),
        action = serde_json::to_string(action)?,
    ))
}

/// An action whose challenge was answered by an admin key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemed {
    pub action: AdminAction,
    pub signer: AdminKeyRef,
}

#[derive(Debug)]
enum Entry {
    Open {
        challenge: AdminChallenge,
        caller: HostNumber,
    },
    Spent {
        caller: HostNumber,
        expires_at: Timestamp,
    },
}

impl Entry {
    fn caller(&self) -> HostNumber {
        match self {
            Self::Open { caller, .. } | Self::Spent { caller, .. } => *caller,
        }
    }

    fn expires_at(&self) -> Timestamp {
        match self {
            Self::Open { challenge, .. } => challenge.expires_at,
            Self::Spent { expires_at, .. } => *expires_at,
        }
    }
}

/// The challenges the server has issued, in memory. Entries are dropped once expired.
#[derive(Debug, Default)]
pub struct ChallengeStore {
    entries: HashMap<Nonce, Entry>,
}

impl ChallengeStore {
    /// Issues a challenge for `action` to the peer at `caller`, valid for
    /// [`CHALLENGE_LIFETIME_SECONDS`] from `now`.
    ///
    /// # Errors
    ///
    /// [`ApiError::Internal`] if the system has no randomness or the action cannot be written.
    pub fn issue(
        &mut self,
        action: AdminAction,
        caller: HostNumber,
        now: Timestamp,
    ) -> Result<AdminChallenge, ApiError> {
        self.entries.retain(|_, entry| now < entry.expires_at());
        let nonce = random_nonce()?;
        let expires_at = Timestamp::from_unix_seconds(
            now.unix_seconds()
                .saturating_add(CHALLENGE_LIFETIME_SECONDS),
        );
        let message = challenge_message(&nonce, caller, now, expires_at, &action)
            .map_err(|_| ApiError::Internal)?;
        let challenge = AdminChallenge {
            nonce,
            action,
            issued_at: now,
            expires_at,
            message,
        };
        self.entries.insert(
            nonce,
            Entry::Open {
                challenge: challenge.clone(),
                caller,
            },
        );
        Ok(challenge)
    }

    /// Spends the challenge `nonce` and checks `signature` over the message it was issued
    /// with. The challenge is spent even when the check fails.
    ///
    /// # Errors
    ///
    /// - [`ApiError::ChallengeUnknown`]: never issued, already dropped, or issued to another
    ///   caller (which leaves it open for its own caller).
    /// - [`ApiError::ChallengeUsed`], [`ApiError::ChallengeExpired`].
    /// - Any refusal of [`AdminKeys::verify`].
    pub fn redeem(
        &mut self,
        keys: &AdminKeys,
        caller: HostNumber,
        nonce: &Nonce,
        signature: &SshSignature,
        now: Timestamp,
    ) -> Result<Redeemed, ApiError> {
        let entry = self
            .entries
            .get_mut(nonce)
            .filter(|entry| entry.caller() == caller)
            .ok_or(ApiError::ChallengeUnknown)?;
        let spent = Entry::Spent {
            caller,
            expires_at: entry.expires_at(),
        };
        let Entry::Open { challenge, .. } = mem::replace(entry, spent) else {
            return Err(ApiError::ChallengeUsed);
        };
        if now >= challenge.expires_at {
            return Err(ApiError::ChallengeExpired);
        }
        let signer = keys.verify(challenge.message.as_bytes(), signature)?;
        Ok(Redeemed {
            action: challenge.action,
            signer,
        })
    }
}

fn random_nonce() -> Result<Nonce, ApiError> {
    let mut bytes = [0; 32];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| ApiError::Internal)?;
    Ok(Nonce::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use shared::api::ADMIN_SIGNATURE_NAMESPACE;

    use super::*;
    use crate::test_keys::{Ed25519Key, admin_keys};

    const ISSUED: Timestamp = Timestamp::from_unix_seconds(1_764_400_000);

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn revoke() -> AdminAction {
        AdminAction::RevokePeer {
            name: "laptop-02".parse().unwrap(),
        }
    }

    fn after(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(ISSUED.unix_seconds() + seconds)
    }

    struct Setup {
        store: ChallengeStore,
        key: Ed25519Key,
        keys: AdminKeys,
        challenge: AdminChallenge,
    }

    fn setup() -> Setup {
        let key = Ed25519Key::new("you@laptop-07");
        let keys = admin_keys(&[key.public()]);
        let mut store = ChallengeStore::default();
        let challenge = store.issue(revoke(), host(12), ISSUED).unwrap();
        Setup {
            store,
            key,
            keys,
            challenge,
        }
    }

    impl Setup {
        fn signed(&self) -> SshSignature {
            self.key
                .sign(ADMIN_SIGNATURE_NAMESPACE, self.challenge.message.as_bytes())
        }

        fn redeem(
            &mut self,
            caller: u8,
            signature: &SshSignature,
            now: Timestamp,
        ) -> Result<Redeemed, ApiError> {
            self.store.redeem(
                &self.keys,
                host(caller),
                &self.challenge.nonce,
                signature,
                now,
            )
        }
    }

    #[test]
    fn test_challenge_message_names_every_bound_field() {
        let nonce = Nonce::from_bytes([0xab; 32]);
        let message = challenge_message(&nonce, host(12), ISSUED, after(60), &revoke()).unwrap();
        assert_eq!(
            message,
            format!(
                "GrouPN admin challenge v1\nnonce: {}\ncaller: 10.66.0.12\n\
                 issued: 1764400000\nexpires: 1764400060\n\
                 action: {{\"action\":\"revoke_peer\",\"name\":\"laptop-02\"}}\n",
                "ab".repeat(32)
            )
        );
    }

    #[test]
    fn test_issued_challenge_lasts_its_lifetime_and_carries_its_message() {
        let Setup { challenge, .. } = setup();
        assert_eq!(challenge.issued_at, ISSUED);
        assert_eq!(challenge.expires_at, after(CHALLENGE_LIFETIME_SECONDS));
        assert_eq!(
            challenge.message,
            challenge_message(
                &challenge.nonce,
                host(12),
                ISSUED,
                challenge.expires_at,
                &revoke()
            )
            .unwrap()
        );
    }

    #[test]
    fn test_fresh_signature_is_accepted_with_its_action() {
        let mut setup = setup();
        let signature = setup.signed();
        let redeemed = setup.redeem(12, &signature, after(5)).unwrap();
        assert_eq!(redeemed.action, revoke());
        assert_eq!(redeemed.signer.comment, "you@laptop-07");
    }

    #[test]
    fn test_replayed_signature_is_refused() {
        let mut setup = setup();
        let signature = setup.signed();
        setup.redeem(12, &signature, after(5)).unwrap();
        assert_eq!(
            setup.redeem(12, &signature, after(6)),
            Err(ApiError::ChallengeUsed)
        );
    }

    #[test]
    fn test_stale_signature_is_refused_and_spends_the_challenge() {
        let mut setup = setup();
        let signature = setup.signed();
        let expired = after(CHALLENGE_LIFETIME_SECONDS);
        assert_eq!(
            setup.redeem(12, &signature, expired),
            Err(ApiError::ChallengeExpired)
        );
        assert_eq!(
            setup.redeem(12, &signature, after(1)),
            Err(ApiError::ChallengeUsed)
        );
    }

    #[test]
    fn test_failed_attempt_spends_the_challenge() {
        let mut setup = setup();
        let wrong = Ed25519Key::new("someone@desk-01").sign(
            ADMIN_SIGNATURE_NAMESPACE,
            setup.challenge.message.as_bytes(),
        );
        assert_eq!(
            setup.redeem(12, &wrong, after(5)),
            Err(ApiError::KeyNotAdmin)
        );
        let signature = setup.signed();
        assert_eq!(
            setup.redeem(12, &signature, after(6)),
            Err(ApiError::ChallengeUsed)
        );
    }

    #[test]
    fn test_wrong_namespace_signature_is_refused() {
        let mut setup = setup();
        let signature = setup.key.sign("file", setup.challenge.message.as_bytes());
        assert_eq!(
            setup.redeem(12, &signature, after(5)),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_signature_over_another_challenge_is_refused() {
        let mut setup = setup();
        let other = setup
            .store
            .issue(AdminAction::Unlock, host(12), ISSUED)
            .unwrap();
        let signature = setup
            .key
            .sign(ADMIN_SIGNATURE_NAMESPACE, other.message.as_bytes());
        assert_eq!(
            setup.redeem(12, &signature, after(5)),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_challenge_of_another_caller_is_unknown_and_stays_open() {
        let mut setup = setup();
        let signature = setup.signed();
        assert_eq!(
            setup.redeem(13, &signature, after(5)),
            Err(ApiError::ChallengeUnknown)
        );
        assert!(setup.redeem(12, &signature, after(6)).is_ok());
    }

    #[test]
    fn test_expired_challenges_are_dropped_at_the_next_issue() {
        let mut setup = setup();
        let signature = setup.signed();
        setup
            .store
            .issue(
                AdminAction::Unlock,
                host(12),
                after(CHALLENGE_LIFETIME_SECONDS),
            )
            .unwrap();
        assert_eq!(setup.store.entries.len(), 1);
        assert_eq!(
            setup.redeem(12, &signature, after(1)),
            Err(ApiError::ChallengeUnknown)
        );
    }

    #[test]
    fn test_nonces_differ_between_challenges() {
        let mut store = ChallengeStore::default();
        let first = store.issue(AdminAction::Unlock, host(12), ISSUED).unwrap();
        let second = store.issue(AdminAction::Unlock, host(12), ISSUED).unwrap();
        assert_ne!(first.nonce, second.nonce);
    }
}
