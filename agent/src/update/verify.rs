//! The signature over `SHA256SUMS` and the checksums it lists. The release workflow signs with
//! minisign (Ed25519, pre-hashed) and a trusted comment naming the version; only a key built
//! into the agent is trusted.

use minisign_verify::{PublicKey, Signature};
use sha2::{Digest as _, Sha256};

use crate::update::release::{self, ReleaseError, Version};

/// Why a release was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VerifyError {
    #[error("the release key built into this agent cannot be read")]
    Key,
    #[error("the release has no readable signature")]
    Unsigned,
    #[error("the signature does not match SHA256SUMS and the release key")]
    BadSignature,
    #[error(transparent)]
    Release(#[from] ReleaseError),
}

/// The release key, from its base64 line as `minisign -G` prints it.
///
/// # Errors
/// [`VerifyError::Key`].
pub fn release_key(base64: &str) -> Result<PublicKey, VerifyError> {
    PublicKey::from_base64(base64.trim()).map_err(|_| VerifyError::Key)
}

/// Checks `signature` (a `.minisig` file) over `sums` with `key` and returns the version its
/// trusted comment names. Legacy signatures, which the workflow never makes, are refused.
///
/// # Errors
/// [`VerifyError::Unsigned`], [`VerifyError::BadSignature`] or the comment's
/// [`VerifyError::Release`].
pub fn verify_sums(key: &PublicKey, sums: &[u8], signature: &str) -> Result<Version, VerifyError> {
    let signature = Signature::decode(signature).map_err(|_| VerifyError::Unsigned)?;
    key.verify(sums, &signature, false)
        .map_err(|_| VerifyError::BadSignature)?;
    Ok(release::signed_version(signature.trusted_comment())?)
}

/// A running SHA-256 over a file as it downloads.
#[derive(Debug, Default)]
pub struct Checksum(Sha256);

impl Checksum {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// Whether the bytes seen match `expected`.
    pub fn matches(self, expected: &release::Digest) -> bool {
        self.0.finalize().as_slice() == expected
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use blake2::Blake2b512;
    use ed25519_dalek::{Signer as _, SigningKey};

    use super::*;

    /// Standard base64 with padding, as minisign writes it.
    fn base64(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = String::new();
        for chunk in bytes.chunks(3) {
            let block = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let bits = u32::from_be_bytes([0, block[0], block[1], block[2]]);
            for index in 0..4 {
                if index <= chunk.len() {
                    let six = (bits >> (18 - 6 * index)) & 0x3f;
                    text.push(char::from(ALPHABET[six as usize]));
                } else {
                    text.push('=');
                }
            }
        }
        text
    }

    /// Made by minisign 2.0.1 (`-G -E -W`, `-S -t "groupn-release 0.2.0"`) with a throwaway
    /// key whose secret half was never kept.
    const FIXTURE_KEY: &str = "RWQSLX64Z0vynNBaJxkT9Jw0DHJ/bHcRqBGEetxQkUwCQshNK9AGTwF7";
    const OTHER_KEY: &str = "RWRGm0i2S8uRlqmHWFRX4gxcLNMDM/xHRxVUkLMaR9ybGOOdovLSw/AW";
    const FIXTURE_SIG: &str = "\
untrusted comment: signature from minisign secret key
RUQSLX64Z0vynAXqN1n+2yIzAUw71rRYozDyJuZtKuoubBhqPVx+b38md0Pmcf3d+O9SGCmvXO0eq66FwQoBxT5LvYeiwCGwWQ0=
trusted comment: groupn-release 0.2.0
BhygTjvb6f5ZRJArIuboWqjWz1huQlrF8fBqccgwve44Tl4b60mmu989DeXjtJW1J+mlLtKDAsUyhblHV5a0DQ==
";

    fn fixture_sums() -> String {
        [
            ("1", "GrouPN-0.2.0-arm64.msi"),
            ("2", "GrouPN-0.2.0-x64.msi"),
            ("3", "GrouPN-0.2.0.pkg"),
            ("4", "groupn-0.2.0-1.aarch64.rpm"),
            ("5", "groupn-0.2.0-1.x86_64.rpm"),
            ("6", "groupn-desktop-0.2.0-1.x86_64.rpm"),
            ("7", "groupn-desktop_0.2.0-1_amd64.deb"),
            ("8", "groupn_0.2.0-1_amd64.deb"),
            ("9", "groupn_0.2.0-1_arm64.deb"),
        ]
        .iter()
        .map(|(digit, name)| format!("{}  {name}\n", digit.repeat(64)))
        .collect()
    }

    /// A release key made for one test, signing the way minisign does.
    pub(crate) struct TestKey {
        signing: SigningKey,
        id: [u8; 8],
    }

    impl TestKey {
        pub(crate) fn new(seed: u8) -> Self {
            Self {
                signing: SigningKey::from_bytes(&[seed; 32]),
                id: [seed; 8],
            }
        }

        pub(crate) fn public(&self) -> String {
            let mut bytes = b"Ed".to_vec();
            bytes.extend_from_slice(&self.id);
            bytes.extend_from_slice(self.signing.verifying_key().as_bytes());
            base64(&bytes)
        }

        pub(crate) fn sign(&self, file: &[u8], comment: &str) -> String {
            let signature = self.signing.sign(&Blake2b512::digest(file)).to_bytes();
            let mut line = b"ED".to_vec();
            line.extend_from_slice(&self.id);
            line.extend_from_slice(&signature);
            let mut global = signature.to_vec();
            global.extend_from_slice(comment.as_bytes());
            let global = self.signing.sign(&global).to_bytes();
            format!(
                "untrusted comment: test\n{}\ntrusted comment: {comment}\n{}\n",
                base64(&line),
                base64(&global)
            )
        }
    }

    #[test]
    fn test_minisign_fixture_verifies() {
        let key = release_key(FIXTURE_KEY).unwrap();
        let version = verify_sums(&key, fixture_sums().as_bytes(), FIXTURE_SIG);
        assert_eq!(version, Ok(Version::new(0, 2, 0)));
    }

    #[test]
    fn test_tampered_sums_are_refused() {
        let key = release_key(FIXTURE_KEY).unwrap();
        let tampered = fixture_sums().replacen('1', "0", 1);
        assert_eq!(
            verify_sums(&key, tampered.as_bytes(), FIXTURE_SIG),
            Err(VerifyError::BadSignature)
        );
    }

    #[test]
    fn test_a_changed_trusted_comment_is_refused() {
        let key = release_key(FIXTURE_KEY).unwrap();
        let signature = FIXTURE_SIG.replace("groupn-release 0.2.0", "groupn-release 9.9.9");
        assert_eq!(
            verify_sums(&key, fixture_sums().as_bytes(), &signature),
            Err(VerifyError::BadSignature)
        );
    }

    #[test]
    fn test_the_wrong_key_is_refused() {
        let key = release_key(OTHER_KEY).unwrap();
        assert_eq!(
            verify_sums(&key, fixture_sums().as_bytes(), FIXTURE_SIG),
            Err(VerifyError::BadSignature)
        );
    }

    #[test]
    fn test_a_missing_signature_is_refused() {
        let key = release_key(FIXTURE_KEY).unwrap();
        for signature in ["", "not a signature", "<html>Not Found</html>"] {
            assert_eq!(
                verify_sums(&key, fixture_sums().as_bytes(), signature),
                Err(VerifyError::Unsigned)
            );
        }
    }

    #[test]
    fn test_a_bad_key_is_reported() {
        assert_eq!(release_key("").err(), Some(VerifyError::Key));
    }

    #[test]
    fn test_test_key_signs_as_minisign_does() {
        let key = TestKey::new(7);
        let sums = fixture_sums();
        let signature = key.sign(sums.as_bytes(), "groupn-release 0.3.1");
        let public = release_key(&key.public()).unwrap();
        assert_eq!(
            verify_sums(&public, sums.as_bytes(), &signature),
            Ok(Version::new(0, 3, 1))
        );
    }

    #[test]
    fn test_a_signed_comment_without_a_version_is_refused() {
        let key = TestKey::new(7);
        let sums = fixture_sums();
        let signature = key.sign(sums.as_bytes(), "timestamp:1 file:SHA256SUMS hashed");
        let public = release_key(&key.public()).unwrap();
        assert!(matches!(
            verify_sums(&public, sums.as_bytes(), &signature),
            Err(VerifyError::Release(ReleaseError::Comment(_)))
        ));
    }

    #[test]
    fn test_checksum_matches_only_its_bytes() {
        let expected: [u8; 32] = Sha256::digest(b"file").into();
        let mut good = Checksum::default();
        good.update(b"fi");
        good.update(b"le");
        assert!(good.matches(&expected));
        let mut bad = Checksum::default();
        bad.update(b"filf");
        assert!(!bad.matches(&expected));
    }
}
