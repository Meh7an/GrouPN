//! The node bundle file (Mehran, 2026-12-04): one `.groupn` JSON file holding a node's
//! [`ClientProfile`]. The server's signed `ExportBundle` action writes it; the agent imports it.

use serde::{Deserialize, Serialize};

use crate::{ClientProfile, Overlay, method::REALITY_PORT};

/// The `format` of a bundle from a hub on 10.66.0.0/24 and port 443, as every 0.2.x hub.
pub const BUNDLE_FORMAT: &str = "groupn-bundle/1";

/// The `format` of a bundle from a hub with its own overlay or REALITY port (v0.3 M1.2). A
/// 0.2.x agent refuses it, rather than reading it as a 10.66.0.0/24 hub on 443.
pub const BUNDLE_FORMAT_OWN_HUB: &str = "groupn-bundle/2";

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
    /// Wraps `profile` in the oldest bundle format that carries it: [`BUNDLE_FORMAT`] for a
    /// hub on the default overlay and port, else [`BUNDLE_FORMAT_OWN_HUB`].
    pub fn new(profile: ClientProfile) -> Self {
        let default_hub =
            profile.overlay == Overlay::DEFAULT && profile.server.reality_port == REALITY_PORT;
        let format = if default_hub {
            BUNDLE_FORMAT
        } else {
            BUNDLE_FORMAT_OWN_HUB
        };
        Self {
            format: format.to_owned(),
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
    /// [`NotABundle`] for anything but a [`BUNDLE_FORMAT`] or [`BUNDLE_FORMAT_OWN_HUB`] file
    /// holding a valid profile.
    pub fn read(bytes: &[u8]) -> Result<ClientProfile, NotABundle> {
        let file: Self = serde_json::from_slice(bytes).map_err(|_| NotABundle)?;
        if ![BUNDLE_FORMAT, BUNDLE_FORMAT_OWN_HUB].contains(&file.format.as_str()) {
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
        assert_eq!(
            BundleFile::read(br#"{"format":"groupn-bundle/3","profile":{}}"#),
            Err(NotABundle)
        );
    }
}
