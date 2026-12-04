//! The node bundle file (Mehran, 2026-12-04): one `.groupn` JSON file holding a node's
//! [`ClientProfile`]. The server's signed `ExportBundle` action writes it; the agent imports it.

use serde::{Deserialize, Serialize};

use crate::ClientProfile;

/// The `format` every node bundle carries; a reader refuses any other.
pub const BUNDLE_FORMAT: &str = "groupn-bundle/1";

/// The file extension of a node bundle.
pub const BUNDLE_EXTENSION: &str = "groupn";

/// A node bundle file, as JSON. It holds the node's private key and UUID, which `Debug` redacts.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleFile {
    pub format: String,
    pub profile: ClientProfile,
}

/// The bytes given are not a node bundle of a format this build reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the file is not a GrouPN bundle")]
pub struct NotABundle;

impl BundleFile {
    /// Wraps `profile` in the current bundle format.
    pub fn new(profile: ClientProfile) -> Self {
        Self {
            format: BUNDLE_FORMAT.to_owned(),
            profile,
        }
    }

    /// Writes the file as the server hands it out: pretty JSON with a final newline.
    ///
    /// # Errors
    /// When the profile cannot be encoded.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        Ok(text)
    }

    /// Reads a bundle file and returns its profile.
    ///
    /// # Errors
    /// [`NotABundle`] for anything but a [`BUNDLE_FORMAT`] file holding a valid profile.
    pub fn read(bytes: &[u8]) -> Result<ClientProfile, NotABundle> {
        let file: Self = serde_json::from_slice(bytes).map_err(|_| NotABundle)?;
        if file.format != BUNDLE_FORMAT {
            return Err(NotABundle);
        }
        Ok(file.profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_when_not_json_or_other_format_is_refused() {
        assert_eq!(BundleFile::read(b"not json"), Err(NotABundle));
        assert_eq!(
            BundleFile::read(br#"{"format":"groupn-fake-bundle/1","peer":{}}"#),
            Err(NotABundle)
        );
        assert_eq!(
            BundleFile::read(br#"{"format":"groupn-bundle/2","profile":{}}"#),
            Err(NotABundle)
        );
    }
}
