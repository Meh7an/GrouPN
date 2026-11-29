//! The keys allowed to sign admin actions, and the check of one signature.

use shared::{
    AdminKeyAlgorithm, AdminKeyRef, KeyFingerprint,
    api::{ADMIN_SIGNATURE_NAMESPACE, ApiError, SshSignature},
};
use ssh_key::{Algorithm, HashAlg, PublicKey, Signature, SshSig};

/// The FIDO flag a security key sets when it was touched for this signature.
const USER_PRESENT: u8 = 0x01;

/// The bytes a security key appends to its Ed25519 signature: flags, then a u32 counter.
const SK_TRAILER_LEN: usize = 5;

/// Why a key list could not be read.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("line {line} is not an OpenSSH public key")]
    Unreadable {
        line: usize,
        #[source]
        source: ssh_key::Error,
    },
    #[error("line {line} holds a {algorithm} key, which cannot sign admin actions")]
    Algorithm { line: usize, algorithm: String },
}

/// One key on the admin list.
#[derive(Debug, Clone)]
struct AdminKey {
    key: PublicKey,
    algorithm: AdminKeyAlgorithm,
}

/// The SSH public keys allowed to sign admin actions.
#[derive(Debug, Clone, Default)]
pub struct AdminKeys {
    keys: Vec<AdminKey>,
}

impl AdminKeys {
    /// Reads one OpenSSH public key per line, as a `.pub` file or `authorized_keys` holds them.
    /// Blank lines and lines starting with `#` are skipped.
    ///
    /// # Errors
    ///
    /// [`KeyError`] names the first line that is not a public key, or that holds a key other
    /// than ssh-ed25519 or sk-ssh-ed25519@openssh.com.
    pub fn from_openssh_lines(text: &str) -> Result<Self, KeyError> {
        let keys = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line.trim()))
            .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
            .map(|(line, text)| read_key(line, text))
            .collect::<Result<_, _>>()?;
        Ok(Self { keys })
    }

    /// Checks an armored SSHSIG signature over `message` in [`ADMIN_SIGNATURE_NAMESPACE`] and
    /// returns the admin key that made it.
    ///
    /// # Errors
    ///
    /// - [`ApiError::KeyNotAdmin`]: the signing key is not on the list.
    /// - [`ApiError::SignatureInvalid`]: the signature does not parse, is in another namespace,
    ///   does not verify over `message`, or a security key signed without a touch.
    /// - [`ApiError::Internal`]: the key's fingerprint could not be computed.
    pub fn verify(
        &self,
        message: &[u8],
        signature: &SshSignature,
    ) -> Result<AdminKeyRef, ApiError> {
        let signature =
            SshSig::from_pem(signature.as_str()).map_err(|_| ApiError::SignatureInvalid)?;
        let admin = self
            .keys
            .iter()
            .find(|admin| admin.key.key_data() == signature.public_key())
            .ok_or(ApiError::KeyNotAdmin)?;
        admin
            .key
            .verify(ADMIN_SIGNATURE_NAMESPACE, message, &signature)
            .map_err(|_| ApiError::SignatureInvalid)?;
        if admin.algorithm == AdminKeyAlgorithm::SkEd25519
            && !user_was_present(signature.signature())
        {
            return Err(ApiError::SignatureInvalid);
        }
        let fingerprint = admin
            .key
            .fingerprint(HashAlg::Sha256)
            .sha256()
            .map(KeyFingerprint::from_digest)
            .ok_or(ApiError::Internal)?;
        Ok(AdminKeyRef {
            fingerprint,
            algorithm: admin.algorithm,
            comment: admin.key.comment().to_owned(),
        })
    }
}

fn read_key(line: usize, text: &str) -> Result<AdminKey, KeyError> {
    let key =
        PublicKey::from_openssh(text).map_err(|source| KeyError::Unreadable { line, source })?;
    let algorithm = match key.algorithm() {
        Algorithm::Ed25519 => AdminKeyAlgorithm::Ed25519,
        Algorithm::SkEd25519 => AdminKeyAlgorithm::SkEd25519,
        other => {
            return Err(KeyError::Algorithm {
                line,
                algorithm: other.as_str().to_owned(),
            });
        }
    };
    Ok(AdminKey { key, algorithm })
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
    use super::*;
    use crate::test_keys::{Ed25519Key, SkKey, admin_keys, rsa_public};

    const MESSAGE: &[u8] = b"GrouPN admin challenge v1\naction: {\"action\":\"unlock\"}\n";

    #[test]
    fn test_ed25519_signature_from_an_admin_key_is_accepted() {
        let key = Ed25519Key::new("you@laptop-07");
        let signer = admin_keys(&[key.public()])
            .verify(MESSAGE, &key.sign(ADMIN_SIGNATURE_NAMESPACE, MESSAGE))
            .unwrap();
        assert_eq!(signer.algorithm, AdminKeyAlgorithm::Ed25519);
        assert_eq!(signer.comment, "you@laptop-07");
        assert_eq!(signer.fingerprint.to_string(), key.fingerprint());
    }

    #[test]
    fn test_sk_ed25519_signature_with_a_touch_is_accepted() {
        let key = SkKey::new("you@yubikey");
        let signature = key.sign(ADMIN_SIGNATURE_NAMESPACE, MESSAGE, USER_PRESENT);
        let signer = admin_keys(&[key.public()])
            .verify(MESSAGE, &signature)
            .unwrap();
        assert_eq!(signer.algorithm, AdminKeyAlgorithm::SkEd25519);
        assert_eq!(signer.comment, "you@yubikey");
    }

    #[test]
    fn test_sk_ed25519_signature_without_a_touch_is_refused() {
        let key = SkKey::new("you@yubikey");
        let signature = key.sign(ADMIN_SIGNATURE_NAMESPACE, MESSAGE, 0x04);
        assert_eq!(
            admin_keys(&[key.public()]).verify(MESSAGE, &signature),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_signature_from_a_key_not_on_the_list_is_refused() {
        let admin = Ed25519Key::new("you@laptop-07");
        let other = Ed25519Key::new("someone@desk-01");
        assert_eq!(
            admin_keys(&[admin.public()])
                .verify(MESSAGE, &other.sign(ADMIN_SIGNATURE_NAMESPACE, MESSAGE)),
            Err(ApiError::KeyNotAdmin)
        );
    }

    #[test]
    fn test_signature_in_another_namespace_is_refused() {
        let key = Ed25519Key::new("you@laptop-07");
        assert_eq!(
            admin_keys(&[key.public()]).verify(MESSAGE, &key.sign("git", MESSAGE)),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_signature_over_another_message_is_refused() {
        let key = Ed25519Key::new("you@laptop-07");
        let signature = key.sign(ADMIN_SIGNATURE_NAMESPACE, MESSAGE);
        assert_eq!(
            admin_keys(&[key.public()]).verify(b"action: revoke_peer\n", &signature),
            Err(ApiError::SignatureInvalid)
        );
    }

    #[test]
    fn test_key_list_skips_comments_and_refuses_other_algorithms() {
        let key = Ed25519Key::new("you@laptop-07");
        let text = format!("# admins\n\n{}\n", key.public());
        assert_eq!(AdminKeys::from_openssh_lines(&text).unwrap().keys.len(), 1);
        let text = format!("{}\n{}\n", key.public(), rsa_public());
        assert!(matches!(
            AdminKeys::from_openssh_lines(&text),
            Err(KeyError::Algorithm { line: 2, .. })
        ));
        assert!(matches!(
            AdminKeys::from_openssh_lines("ssh-ed25519 not-base64"),
            Err(KeyError::Unreadable { line: 1, .. })
        ));
    }
}
