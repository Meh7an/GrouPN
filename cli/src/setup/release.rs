//! The release a setup installs: its `SHA256SUMS`, checked on this machine against the release
//! key built into this CLI before anything reaches the host. The host downloads the files
//! itself and checks each against these sums; a lab release comes from a local folder, signed
//! with a key of its own, and is uploaded.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use minisign_verify::{PublicKey, Signature};

use super::plan::ReleaseIndex;

/// The release key's public half, as `minisign -G` writes it.
const PUBLISHED_KEY: &str = include_str!("../../../packaging/release/minisign.pub");

/// Where the releases are published.
pub const RELEASES: &str = "https://github.com/meh7an/GrouPN/releases/download";

/// The signature's trusted comment names the version after this.
const TRUSTED_PREFIX: &str = "groupn-release ";

/// Where a release's files come from.
#[derive(Debug, Clone)]
pub enum Source {
    /// The published release; the host downloads the files from it.
    Published,
    /// A local folder signed with `key`, for a lab; the files are uploaded.
    Folder { dir: PathBuf, key: PathBuf },
}

impl Source {
    /// The URL a published file is downloaded from.
    pub fn url(version: &str, file: &str) -> String {
        format!("{RELEASES}/v{version}/{file}")
    }
}

/// Reads the release's `SHA256SUMS` and checks its signature and the version it signs.
///
/// # Errors
/// When a file cannot be fetched or read, or the signature does not hold.
pub fn index(source: &Source, version: &str) -> Result<ReleaseIndex> {
    let (sums, signature, key) = match source {
        Source::Published => (
            fetch(&Source::url(version, "SHA256SUMS"))?,
            fetch(&Source::url(version, "SHA256SUMS.minisig"))?,
            PUBLISHED_KEY.to_owned(),
        ),
        Source::Folder { dir, key } => (
            read(&dir.join("SHA256SUMS"))?,
            read(&dir.join("SHA256SUMS.minisig"))?,
            read(key)?,
        ),
    };
    verify(&key, &sums, &signature, version)?;
    Ok(ReleaseIndex::parse(version, &sums))
}

/// Checks `signature` over `sums` with the key in `key_file` (as `minisign -G` writes it) and
/// that its trusted comment names `version`.
///
/// # Errors
/// When the key or the signature cannot be read, does not hold, or signs another version.
pub fn verify(key_file: &str, sums: &str, signature: &str, version: &str) -> Result<()> {
    let base64 = key_file
        .lines()
        .find(|line| !line.trim().is_empty() && !line.starts_with("untrusted comment:"))
        .context("the release key file holds no key")?;
    let key = PublicKey::from_base64(base64.trim()).context("the release key is not a key")?;
    let signature =
        Signature::decode(signature).context("SHA256SUMS.minisig is not a minisign signature")?;
    key.verify(sums.as_bytes(), &signature, false)
        .context("the signature does not match SHA256SUMS and the release key")?;
    let signed = signature
        .trusted_comment()
        .trim()
        .strip_prefix(TRUSTED_PREFIX)
        .context("the signature does not name a GrouPN release")?;
    if signed != version {
        bail!("the signature is for release {signed}, not {version}");
    }
    Ok(())
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

/// Downloads a small text file with the system `curl`, as the host's downloads do.
fn fetch(url: &str) -> Result<String> {
    let output = Command::new("curl")
        .args(["-fsSL", "--max-time", "60", url])
        .output()
        .context("cannot run curl")?;
    if !output.status.success() {
        bail!(
            "cannot download {url}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout).with_context(|| format!("{url} is not text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_key_file_without_a_key_or_a_bad_signature_is_refused() {
        let error = verify("untrusted comment: nothing\n", "", "", "0.2.7").unwrap_err();
        assert!(error.to_string().contains("holds no key"));
        let error = verify(PUBLISHED_KEY, "", "not a signature", "0.2.7").unwrap_err();
        assert!(error.to_string().contains("not a minisign signature"));
    }

    #[test]
    fn test_a_signed_release_verifies_only_for_its_version_and_bytes() {
        let key = include_str!("fixtures/lab.pub");
        let sums = include_str!("fixtures/lab-SHA256SUMS");
        let signature = include_str!("fixtures/lab-SHA256SUMS.minisig");
        verify(key, sums, signature, "0.2.7").unwrap();
        let error = verify(key, sums, signature, "0.2.8").unwrap_err();
        assert!(error.to_string().contains("for release 0.2.7, not 0.2.8"));
        let changed = sums.replacen('a', "b", 1);
        assert!(verify(key, &changed, signature, "0.2.7").is_err());
        assert!(verify(PUBLISHED_KEY, sums, signature, "0.2.7").is_err());
    }

    #[test]
    fn test_published_urls_name_the_version_tag() {
        assert_eq!(
            Source::url("0.2.7", "SHA256SUMS"),
            "https://github.com/meh7an/GrouPN/releases/download/v0.2.7/SHA256SUMS"
        );
    }
}
