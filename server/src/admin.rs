//! The admin proof (decision 6): a single-use challenge bound to one action and one caller,
//! answered by an SSHSIG signature from a key on the admin list (M0.6's spike, on the
//! database's `admin_keys` and `admin_nonces`).

#[cfg(test)]
pub(crate) mod test_keys;

use diesel::SqliteConnection;
use shared::{
    AdminAction, AdminKeyAlgorithm, AdminKeyRef, HostNumber, KeyFingerprint, Overlay, PRODUCT_NAME,
    Timestamp,
    api::{ADMIN_SIGNATURE_NAMESPACE, AdminChallenge, ApiError, Nonce, SshSignature},
};
use ssh_key::{
    Algorithm, HashAlg, PublicKey, Signature, SshSig,
    rand_core::{OsRng, RngCore},
};

use crate::{
    db::{
        DbError,
        models::ChallengeRow,
        repo::{self, StoredAdminKey},
    },
    error::Error,
};

/// How long a challenge can be answered, by the server's clock.
pub const CHALLENGE_LIFETIME_SECONDS: i64 = 60;

/// How long a successful `Unlock` lets its caller read the audit log (Mehran, 2026-12-04).
pub const UNLOCK_WINDOW_SECONDS: i64 = 15 * 60;

/// The FIDO flag a security key sets when it was touched for this signature.
const USER_PRESENT: u8 = 0x01;

/// The bytes a security key appends to its Ed25519 signature: flags, then a u32 counter.
const SK_TRAILER_LEN: usize = 5;

/// The line of a challenge message that carries the action.
const ACTION_LINE: &str = "action: ";

/// Why an admin key line was refused.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("not an OpenSSH public key: {0}")]
    Unreadable(ssh_key::Error),
    #[error("{0} keys cannot sign admin actions; use ssh-ed25519 or sk-ssh-ed25519@openssh.com")]
    Algorithm(String),
    #[error("cannot compute the key's SHA256 fingerprint")]
    Fingerprint,
}

/// An action whose challenge was answered by an admin key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemed {
    pub action: AdminAction,
    pub signer: AdminKeyRef,
}

/// Writes the text an admin key signs for a challenge: one field per line, LF only.
///
/// # Errors
/// Fails only if the action cannot be written as JSON.
pub fn challenge_message(
    nonce: &Nonce,
    overlay: Overlay,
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
         {ACTION_LINE}{action}\n",
        caller_address = caller.address(overlay),
        issued = issued_at.unix_seconds(),
        expires = expires_at.unix_seconds(),
        action = serde_json::to_string(action)?,
    ))
}

/// Issues a challenge for `action` to the peer at `caller`, valid for
/// [`CHALLENGE_LIFETIME_SECONDS`] from `now`, and stores the exact message to verify against.
///
/// # Errors
/// [`Error::Random`], [`Error::Render`] if the action cannot be written, or [`Error::Db`].
pub fn issue_challenge(
    conn: &mut SqliteConnection,
    action: AdminAction,
    caller: HostNumber,
    now: Timestamp,
) -> Result<AdminChallenge, Error> {
    let mut bytes = [0; 32];
    OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| Error::Random)?;
    let nonce = Nonce::from_bytes(bytes);
    let expires_at = Timestamp::from_unix_seconds(
        now.unix_seconds()
            .saturating_add(CHALLENGE_LIFETIME_SECONDS),
    );
    let overlay = repo::load_overlay(conn)?;
    let message = challenge_message(&nonce, overlay, caller, now, expires_at, &action)
        .map_err(overlay_core::Error::Json)?;
    repo::issue_challenge(
        conn,
        &ChallengeRow {
            nonce,
            caller,
            message: message.clone(),
            issued_at: now,
            expires_at,
            spent_at: None,
        },
    )?;
    Ok(AdminChallenge {
        nonce,
        action,
        issued_at: now,
        expires_at,
        message,
    })
}

/// Spends the challenge `nonce` and checks `signature` over the message it was issued with.
/// The challenge is spent by the first attempt, even one that fails.
///
/// # Errors
/// As [`Error::Refused`]:
/// - [`ApiError::ChallengeUnknown`]: never issued, pruned, or issued to another caller (which
///   leaves it open for its own caller);
/// - [`ApiError::ChallengeUsed`], then [`ApiError::ChallengeExpired`];
/// - any refusal of [`verify`].
///
/// Otherwise [`Error::Db`].
pub fn redeem_challenge(
    conn: &mut SqliteConnection,
    caller: HostNumber,
    nonce: &Nonce,
    signature: &SshSignature,
    now: Timestamp,
) -> Result<Redeemed, Error> {
    let attempt = attempt_challenge(conn, caller, nonce, signature, now)?;
    Ok(Redeemed {
        signer: attempt.proof?,
        action: attempt.action,
    })
}

/// An attempt on a challenge the caller holds: its action, known even when the proof fails,
/// so the attempt can be audited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub action: AdminAction,
    /// The admin key that signed, or why the proof was refused.
    pub proof: Result<AdminKeyRef, ApiError>,
}

/// Spends the challenge `nonce` and judges `signature` over it, as [`redeem_challenge`] does,
/// but returns the action with a refused proof.
///
/// # Errors
/// [`ApiError::ChallengeUnknown`] as [`Error::Refused`], since such a nonce names no action;
/// otherwise [`Error::Db`].
pub fn attempt_challenge(
    conn: &mut SqliteConnection,
    caller: HostNumber,
    nonce: &Nonce,
    signature: &SshSignature,
    now: Timestamp,
) -> Result<Attempt, Error> {
    let challenge = repo::find_challenge(conn, *nonce)?
        .filter(|challenge| challenge.caller == caller)
        .ok_or(ApiError::ChallengeUnknown)?;
    let action = message_action(&challenge.message)?;
    let proof = if !repo::spend_challenge(conn, *nonce, now)? {
        Err(ApiError::ChallengeUsed)
    } else if now >= challenge.expires_at {
        Err(ApiError::ChallengeExpired)
    } else {
        verify(
            &repo::admin_keys(conn)?,
            challenge.message.as_bytes(),
            signature,
        )
    };
    Ok(Attempt { action, proof })
}

/// Whether `caller` unlocked admin in the last [`UNLOCK_WINDOW_SECONDS`] with a key that is
/// still on the admin list. The audit log is the record, so this survives a restart.
///
/// # Errors
/// [`Error::Db`].
pub fn unlocked(
    conn: &mut SqliteConnection,
    caller: HostNumber,
    now: Timestamp,
) -> Result<bool, Error> {
    let since =
        Timestamp::from_unix_seconds(now.unix_seconds().saturating_sub(UNLOCK_WINDOW_SECONDS));
    let keys = repo::admin_keys(conn)?;
    Ok(repo::unlocks_since(conn, caller, since)?
        .iter()
        .filter_map(|unlock| unlock.entry.signer.as_ref())
        .any(|signer| {
            keys.iter()
                .any(|admin| admin.key.fingerprint == signer.fingerprint)
        }))
}

/// Reads the action back from the server's own copy of a challenge message.
fn message_action(message: &str) -> Result<AdminAction, Error> {
    let corrupt = || DbError::Corrupt {
        table: "admin_nonces",
        column: "message",
    };
    let json = message
        .lines()
        .find_map(|line| line.strip_prefix(ACTION_LINE))
        .ok_or_else(corrupt)?;
    Ok(serde_json::from_str(json).map_err(|_| corrupt())?)
}

/// Checks an armored SSHSIG signature over `message` in [`ADMIN_SIGNATURE_NAMESPACE`] and
/// returns the admin key that made it.
///
/// # Errors
/// - [`ApiError::KeyNotAdmin`]: the signing key is not on the list.
/// - [`ApiError::SignatureInvalid`]: the signature does not parse, is in another namespace,
///   does not verify over `message`, or a security key signed without a touch.
pub fn verify(
    keys: &[StoredAdminKey],
    message: &[u8],
    signature: &SshSignature,
) -> Result<AdminKeyRef, ApiError> {
    let signature = SshSig::from_pem(signature.as_str()).map_err(|_| ApiError::SignatureInvalid)?;
    let (admin, key) = keys
        .iter()
        .find_map(|admin| {
            let key = PublicKey::from_openssh(&admin.public_key).ok()?;
            (key.key_data() == signature.public_key()).then_some((admin, key))
        })
        .ok_or(ApiError::KeyNotAdmin)?;
    key.verify(ADMIN_SIGNATURE_NAMESPACE, message, &signature)
        .map_err(|_| ApiError::SignatureInvalid)?;
    if admin.key.algorithm == AdminKeyAlgorithm::SkEd25519
        && !user_was_present(signature.signature())
    {
        return Err(ApiError::SignatureInvalid);
    }
    Ok(admin.key.clone())
}

/// Reads one OpenSSH public key line, as a `.pub` file holds it, and returns the key's
/// reference and its canonical line.
///
/// # Errors
/// [`KeyError`] for a line that is not a public key, or a key other than ssh-ed25519 or
/// sk-ssh-ed25519@openssh.com.
pub fn read_admin_key(line: &str) -> Result<(AdminKeyRef, String), KeyError> {
    let key = PublicKey::from_openssh(line.trim()).map_err(KeyError::Unreadable)?;
    let algorithm = match key.algorithm() {
        Algorithm::Ed25519 => AdminKeyAlgorithm::Ed25519,
        Algorithm::SkEd25519 => AdminKeyAlgorithm::SkEd25519,
        other => return Err(KeyError::Algorithm(other.as_str().to_owned())),
    };
    let digest = key
        .fingerprint(HashAlg::Sha256)
        .sha256()
        .ok_or(KeyError::Fingerprint)?;
    let canonical = key.to_openssh().map_err(KeyError::Unreadable)?;
    Ok((
        AdminKeyRef {
            fingerprint: KeyFingerprint::from_digest(digest),
            algorithm,
            comment: key.comment().to_owned(),
        },
        canonical,
    ))
}

/// Puts a key on the admin list.
///
/// # Errors
/// [`ApiError::Invalid`] as [`Error::Refused`] for a refused key line; [`Error::Db`],
/// including a unique violation for a key listed already.
pub fn add_admin_key(
    conn: &mut SqliteConnection,
    line: &str,
    now: Timestamp,
) -> Result<AdminKeyRef, Error> {
    let (key, canonical) = read_admin_key(line).map_err(|error| ApiError::Invalid {
        message: error.to_string(),
    })?;
    repo::insert_admin_key(conn, &key, &canonical, now)?;
    Ok(key)
}

/// Reads the flags byte of a security key's signature. The `ssh-key` crate verifies the
/// signature over those flags but leaves their meaning to the caller.
fn user_was_present(signature: &Signature) -> bool {
    let bytes = signature.as_bytes();
    bytes
        .len()
        .checked_sub(SK_TRAILER_LEN)
        .and_then(|index| bytes.get(index))
        .is_some_and(|flags| flags & USER_PRESENT != 0)
}

#[cfg(test)]
mod tests {
    use test_keys::{Ed25519Key, SkKey, rsa_public};

    use super::*;
    use crate::testing::{NOW, TestDb, test_db};

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn revoke() -> AdminAction {
        AdminAction::RevokePeer {
            name: "laptop-02".parse().unwrap(),
        }
    }

    fn after(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(NOW.unix_seconds() + seconds)
    }

    struct Setup {
        db: TestDb,
        key: Ed25519Key,
        challenge: AdminChallenge,
    }

    fn setup() -> Setup {
        let mut db = test_db();
        let key = Ed25519Key::new("you@laptop-07");
        add_admin_key(&mut db.conn, &key.public(), NOW).unwrap();
        let challenge = issue_challenge(&mut db.conn, revoke(), host(11), NOW).unwrap();
        Setup { db, key, challenge }
    }

    fn redeem(
        setup: &mut Setup,
        caller: u8,
        signature: &SshSignature,
        at: i64,
    ) -> Result<Redeemed, ApiError> {
        redeem_challenge(
            &mut setup.db.conn,
            host(caller),
            &setup.challenge.nonce,
            signature,
            after(at),
        )
        .map_err(|error| error.api_error())
    }

    fn signed(setup: &Setup) -> SshSignature {
        setup.key.sign(
            ADMIN_SIGNATURE_NAMESPACE,
            setup.challenge.message.as_bytes(),
        )
    }

    #[test]
    fn test_challenge_message_has_every_field_one_per_line() {
        let setup = setup();
        let challenge = &setup.challenge;
        let expected = format!(
            "GrouPN admin challenge v1\nnonce: {}\ncaller: 10.66.0.11\nissued: {}\nexpires: {}\n\
             action: {{\"action\":\"revoke_peer\",\"name\":\"laptop-02\"}}\n",
            challenge.nonce,
            NOW.unix_seconds(),
            NOW.unix_seconds() + CHALLENGE_LIFETIME_SECONDS,
        );
        assert_eq!(challenge.message, expected);
        assert_eq!(challenge.expires_at, after(CHALLENGE_LIFETIME_SECONDS));
    }

    #[test]
    fn test_ed25519_signature_is_accepted_once() {
        let mut setup = setup();
        let signature = signed(&setup);
        let redeemed = redeem(&mut setup, 11, &signature, 5).unwrap();
        assert_eq!(redeemed.action, revoke());
        assert_eq!(redeemed.signer.algorithm, AdminKeyAlgorithm::Ed25519);
        assert_eq!(redeemed.signer.comment, "you@laptop-07");
        assert_eq!(
            redeemed.signer.fingerprint.to_string(),
            setup.key.fingerprint()
        );
        assert_eq!(
            redeem(&mut setup, 11, &signature, 6),
            Err(ApiError::ChallengeUsed)
        );
    }

    #[test]
    fn test_challenge_answered_at_expiry_is_expired() {
        let mut setup = setup();
        let signature = signed(&setup);
        assert_eq!(
            redeem(&mut setup, 11, &signature, CHALLENGE_LIFETIME_SECONDS),
            Err(ApiError::ChallengeExpired)
        );
    }

    #[test]
    fn test_another_caller_is_unknown_and_leaves_it_open() {
        let mut setup = setup();
        let signature = signed(&setup);
        assert_eq!(
            redeem(&mut setup, 12, &signature, 5),
            Err(ApiError::ChallengeUnknown)
        );
        assert!(redeem(&mut setup, 11, &signature, 6).is_ok());
    }

    #[test]
    fn test_failed_attempt_spends_the_challenge() {
        let mut setup = setup();
        let other = Ed25519Key::new("someone@desk-01");
        let foreign = other.sign(
            ADMIN_SIGNATURE_NAMESPACE,
            setup.challenge.message.as_bytes(),
        );
        assert_eq!(
            redeem(&mut setup, 11, &foreign, 5),
            Err(ApiError::KeyNotAdmin)
        );
        let signature = signed(&setup);
        assert_eq!(
            redeem(&mut setup, 11, &signature, 6),
            Err(ApiError::ChallengeUsed)
        );
    }

    #[test]
    fn test_wrong_namespace_or_message_is_signature_invalid() {
        let mut setup = setup();
        let message = setup.challenge.message.as_bytes();
        let git = setup.key.sign("git", message);
        assert_eq!(
            redeem(&mut setup, 11, &git, 5),
            Err(ApiError::SignatureInvalid)
        );

        let mut setup = self::setup();
        let other = setup
            .key
            .sign(ADMIN_SIGNATURE_NAMESPACE, b"action: unlock\n");
        assert_eq!(
            redeem(&mut setup, 11, &other, 5),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_unknown_nonce_is_unknown() {
        let mut setup = setup();
        let signature = signed(&setup);
        setup.challenge.nonce = Nonce::from_bytes([7; 32]);
        assert_eq!(
            redeem(&mut setup, 11, &signature, 5),
            Err(ApiError::ChallengeUnknown)
        );
    }

    #[test]
    fn test_security_key_needs_a_touch() {
        let mut db = test_db();
        let key = SkKey::new("you@yubikey");
        let added = add_admin_key(&mut db.conn, &key.public(), NOW).unwrap();
        assert_eq!(added.algorithm, AdminKeyAlgorithm::SkEd25519);
        let keys = repo::admin_keys(&mut db.conn).unwrap();
        let message = b"GrouPN admin challenge v1\naction: {\"action\":\"unlock\"}\n";
        let touched = key.sign(ADMIN_SIGNATURE_NAMESPACE, message, USER_PRESENT);
        assert_eq!(
            verify(&keys, message, &touched).unwrap().comment,
            "you@yubikey"
        );
        let untouched = key.sign(ADMIN_SIGNATURE_NAMESPACE, message, 0x04);
        assert_eq!(
            verify(&keys, message, &untouched),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_admin_key_list_refuses_rsa_and_garbage() {
        let mut db = test_db();
        for line in [rsa_public(), "ssh-ed25519 not-base64".to_owned()] {
            assert!(matches!(
                add_admin_key(&mut db.conn, &line, NOW),
                Err(Error::Refused(ApiError::Invalid { .. }))
            ));
        }
        assert!(repo::admin_keys(&mut db.conn).unwrap().is_empty());
    }
}
