//! GrouPN's releases as its devices read them, for the desktop agent and the Android core: where
//! the newest one is, whether it is signed with the release key built in, and its files, checked
//! against the signed checksums.
//!
//! What to do with a release (when to look, when to install, what to remember) is each device's
//! own.

pub mod fetch;
pub mod release;
pub mod verify;

use std::collections::BTreeMap;

use tracing::warn;
use transport::WebRoots;

use crate::{
    fetch::{FetchError, Fetcher, SMALL_LIMIT},
    release::{Digest, Version},
    verify::VerifyError,
};

/// Where releases are read; a lab build points it at its own server.
pub const RELEASES: &str = match option_env!("GROUPN_UPDATE_URL") {
    Some(url) => url,
    None => "https://github.com/Meh7an/GrouPN/releases",
};

/// The release key's public half as `minisign -G -E` writes it, which the release workflow also
/// checks its signature against. A build from before the key existed never installs anything.
const PUBLISHED_KEY: &str = include_str!("../../packaging/release/minisign.pub");

/// The key this build trusts, as minisign's base64 line; a lab build brings its own.
pub fn release_key() -> &'static str {
    option_env!("GROUPN_UPDATE_KEY").unwrap_or_else(|| {
        PUBLISHED_KEY
            .lines()
            .find(|line| !line.trim().is_empty() && !line.starts_with("untrusted comment:"))
            .unwrap_or_default()
    })
}

/// A lab server's certificate authority, in PEM, trusted instead of the public web's.
const LAB_ROOTS: Option<&str> = option_env!("GROUPN_UPDATE_CA");

/// The certificate authorities a [`Fetcher`] trusts for the release server.
pub fn web_roots() -> WebRoots {
    match LAB_ROOTS.map(WebRoots::from_pem) {
        Some(Ok(roots)) => roots,
        Some(Err(error)) => {
            warn!(%error, "the lab roots built in cannot be read; using the public ones");
            WebRoots::public()
        }
        None => WebRoots::public(),
    }
}

/// A release whose signature was checked: its version and its files' checksums.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub sums: BTreeMap<String, Digest>,
}

/// Why the newest release cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NewestError {
    #[error("cannot read the latest release: {0}")]
    Sums(FetchError),
    #[error("cannot read the release's signature: {0}")]
    Signature(FetchError),
    #[error("the latest release is not signed")]
    Unsigned,
    #[error("SHA256SUMS is not text")]
    NotText,
    #[error(transparent)]
    Refused(#[from] VerifyError),
}

impl NewestError {
    /// Whether the release itself was refused, rather than not read: a later try reads the same.
    pub fn is_refusal(&self) -> bool {
        !matches!(self, Self::Sums(_) | Self::Signature(_))
    }
}

/// The latest published release, with its signature checked against [`release_key`].
///
/// # Errors
/// [`NewestError`].
pub async fn newest(fetcher: &Fetcher) -> Result<Release, NewestError> {
    let latest = format!("{RELEASES}/latest/download/SHA256SUMS");
    let sums = fetcher
        .bytes(&latest, SMALL_LIMIT)
        .await
        .map_err(NewestError::Sums)?;
    let signature = fetcher
        .bytes(&format!("{latest}.minisig"), SMALL_LIMIT)
        .await
        .map_err(|error| match error {
            FetchError::Status { status: 404, .. } => NewestError::Unsigned,
            error => NewestError::Signature(error),
        })?;
    checked(release_key(), &sums, &signature)
}

fn checked(key: &str, sums: &[u8], signature: &[u8]) -> Result<Release, NewestError> {
    let key = verify::release_key(key)?;
    let version = verify::verify_sums(&key, sums, &String::from_utf8_lossy(signature))?;
    let text = std::str::from_utf8(sums).map_err(|_| NewestError::NotText)?;
    let sums = release::parse_sums(text).map_err(VerifyError::from)?;
    Ok(Release { version, sums })
}

/// Where release `version` keeps its file `name`.
pub fn file_url(version: Version, name: &str) -> String {
    format!("{RELEASES}/download/v{version}/{name}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{release::ReleaseError, verify::tests::TestKey};

    const COMMENT: &str = "groupn-release 0.3.1";

    fn sums() -> String {
        format!("{}  GrouPN-0.3.1-arm64.apk\n", "ab".repeat(32))
    }

    #[test]
    fn test_a_signed_release_gives_its_version_and_checksums() {
        let key = TestKey::new(7);
        let signature = key.sign(sums().as_bytes(), COMMENT);
        let release = checked(&key.public(), sums().as_bytes(), signature.as_bytes()).unwrap();
        assert_eq!(release.version, Version::new(0, 3, 1));
        assert_eq!(release.sums["GrouPN-0.3.1-arm64.apk"], [0xab; 32]);
    }

    #[test]
    fn test_what_is_wrong_with_the_release_itself_is_a_refusal() {
        let key = TestKey::new(7);
        let good = key.sign(sums().as_bytes(), COMMENT);
        let other = TestKey::new(8).sign(sums().as_bytes(), COMMENT);
        let binary = [0xff, 0xfe];
        let binary_signature = key.sign(&binary, COMMENT);
        let bad_line = "not a checksum\n";
        let bad_line_signature = key.sign(bad_line.as_bytes(), COMMENT);
        let cases = [
            (sums().into_bytes(), other, VerifyError::BadSignature.into()),
            (b"changed".to_vec(), good, VerifyError::BadSignature.into()),
            (binary.to_vec(), binary_signature, NewestError::NotText),
            (
                bad_line.into(),
                bad_line_signature,
                VerifyError::from(ReleaseError::Line(1)).into(),
            ),
        ];
        for (sums, signature, expected) in cases {
            let error = checked(&key.public(), &sums, signature.as_bytes()).unwrap_err();
            assert_eq!(error, expected);
            assert!(error.is_refusal());
        }
        assert!(NewestError::Unsigned.is_refusal());
    }

    #[test]
    fn test_a_release_that_was_not_read_is_no_refusal() {
        let error = FetchError::Broken("the answer went silent".to_owned());
        assert!(!NewestError::Sums(error.clone()).is_refusal());
        assert!(!NewestError::Signature(error).is_refusal());
    }

    #[test]
    fn test_the_published_key_file_holds_at_most_one_key_line() {
        let lines: Vec<&str> = PUBLISHED_KEY
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with("untrusted comment:"))
            .collect();
        assert!(lines.len() <= 1, "{lines:?}");
        if let [key] = lines.as_slice() {
            assert!(verify::release_key(key).is_ok(), "{key} is no minisign key");
        }
    }

    #[test]
    fn test_release_urls_point_at_the_repository() {
        if option_env!("GROUPN_UPDATE_URL").is_none() {
            assert_eq!(RELEASES, "https://github.com/Meh7an/GrouPN/releases");
            assert_eq!(
                file_url(Version::new(0, 3, 1), "GrouPN-0.3.1-arm64.apk"),
                "https://github.com/Meh7an/GrouPN/releases/download/v0.3.1/GrouPN-0.3.1-arm64.apk"
            );
        }
    }
}
