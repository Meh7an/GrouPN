//! The fake bundle format: a JSON file that names a device and holds no keys of any kind.
//!
//! The real bundle format waits for the enrollment decision (M2.6). Until then the fake agent
//! accepts only this shape, as the files in `fake-agent/fixtures/` show:
//!
//! ```json
//! {
//!   "format": "groupn-fake-bundle/1",
//!   "peer": { "name": "laptop-07", "kind": "node", "host": 21, "subnets": [] },
//!   "exits": ["reality"]
//! }
//! ```

use contract::{AgentError, BundleSummary};
use serde::Deserialize;
use shared::{DeviceKind, Exit, Overlay, Peer};

/// The `format` value every fake bundle carries.
pub const FORMAT: &str = "groupn-fake-bundle/1";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FakeBundle {
    format: String,
    peer: Peer,
    exits: Vec<Exit>,
}

/// Reads a fake bundle file, as `PreviewBundle` and `ImportBundle` receive it.
///
/// # Errors
/// [`AgentError::BundleNotRecognized`] for anything that is not a fake bundle for a node, and
/// [`AgentError::BundleForPhone`] for a phone's bundle, which belongs in the sing-box app.
pub fn read(bytes: &[u8]) -> Result<BundleSummary, AgentError> {
    let bundle: FakeBundle =
        serde_json::from_slice(bytes).map_err(|_| AgentError::BundleNotRecognized)?;
    if bundle.format != FORMAT || bundle.exits.is_empty() {
        return Err(AgentError::BundleNotRecognized);
    }
    match bundle.peer.kind() {
        DeviceKind::Node => Ok(BundleSummary {
            peer: bundle.peer,
            exits: bundle.exits,
            overlay: Overlay::DEFAULT,
        }),
        DeviceKind::App => Err(AgentError::BundleForPhone {
            name: bundle.peer.name().clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    const NODE: &[u8] = include_bytes!("../fixtures/laptop-07.groupn");
    const PHONE: &[u8] = include_bytes!("../fixtures/phone-03.groupn");
    const NOT_A_BUNDLE: &[u8] = include_bytes!("../fixtures/not-a-bundle.groupn");

    #[test]
    fn test_read_node_fixture_describes_the_device() {
        let summary = read(NODE).unwrap();
        assert_eq!(summary.peer.name().as_str(), "laptop-07");
        assert_eq!(summary.peer.kind(), DeviceKind::Node);
        assert_eq!(
            summary.peer.address(summary.overlay),
            Ipv4Addr::new(10, 66, 0, 21)
        );
        assert_eq!(summary.exits, vec![Exit::Reality]);
    }

    #[test]
    fn test_read_phone_fixture_is_refused_by_name() {
        let error = read(PHONE).unwrap_err();
        let AgentError::BundleForPhone { name } = error else {
            panic!("expected BundleForPhone, got {error:?}");
        };
        assert_eq!(name.as_str(), "phone-03");
    }

    #[test]
    fn test_read_other_files_are_not_recognized() {
        assert_eq!(read(NOT_A_BUNDLE), Err(AgentError::BundleNotRecognized));
        assert_eq!(read(b""), Err(AgentError::BundleNotRecognized));
        let other_format = String::from_utf8(NODE.to_vec())
            .unwrap()
            .replace(FORMAT, "groupn-fake-bundle/2");
        assert_eq!(
            read(other_format.as_bytes()),
            Err(AgentError::BundleNotRecognized)
        );
    }
}
