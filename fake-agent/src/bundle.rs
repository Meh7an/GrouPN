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
//!
//! `"hub": { "number": 2, "overlay": "10.67.0.0/24" }` makes it another hub's: the number stands
//! for the hub's key, so two bundles with one number are for the same hub. Without it a bundle is
//! hub 1's, on 10.66.0.0/24.

use contract::{AgentError, BundleHub, BundleSummary};
use serde::Deserialize;
use shared::{DeviceKind, Exit, HostNumber, Overlay, Peer};

use crate::agent::hubs;

/// The `format` value every fake bundle carries.
pub const FORMAT: &str = "groupn-fake-bundle/1";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FakeBundle {
    format: String,
    peer: Peer,
    exits: Vec<Exit>,
    #[serde(default)]
    hub: FakeHub,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FakeHub {
    number: u8,
    overlay: Overlay,
}

impl Default for FakeHub {
    fn default() -> Self {
        Self {
            number: 1,
            overlay: Overlay::DEFAULT,
        }
    }
}

/// The hub a bundle names, with the name a device that holds no other hub gives it.
fn hub(number: u8, overlay: Overlay) -> BundleHub {
    BundleHub {
        id: hubs::hub_id(number),
        name: hubs::default_name(overlay),
        replaces: false,
    }
}

/// The laptop-07 node at `host` on the sample hub `number`, which is called `name`.
pub(crate) fn node(number: u8, name: &str, overlay: &str, host: u8) -> BundleSummary {
    // The samples are fixed in this crate and checked by its tests, so they always parse.
    let overlay: Overlay = overlay.parse().expect("a sample overlay is a /24");
    BundleSummary {
        peer: Peer::new(
            "laptop-07".parse().expect("laptop-07 is a DNS label"),
            DeviceKind::Node,
            HostNumber::new(host).expect("a sample host number is in 2-254"),
            Vec::new(),
        )
        .expect("a sample peer is valid"),
        exits: vec![Exit::Reality],
        overlay,
        hub: Some(BundleHub {
            name: name.parse().expect("a sample hub name is a DNS label"),
            ..hub(number, overlay)
        }),
    }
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
            overlay: bundle.hub.overlay,
            hub: Some(hub(bundle.hub.number, bundle.hub.overlay)),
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
    const OFFICE: &[u8] = include_bytes!("../fixtures/laptop-07-office.groupn");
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
        assert_eq!(summary.hub.unwrap().name.as_str(), "hub-66");
    }

    #[test]
    fn test_read_a_bundle_that_names_its_hub_gives_that_hubs_overlay_and_name() {
        let summary = read(OFFICE).unwrap();
        let hub = summary.hub.clone().unwrap();
        assert_eq!(
            summary.peer.address(summary.overlay),
            Ipv4Addr::new(10, 67, 0, 12)
        );
        assert_eq!(hub.id, hubs::hub_id(2));
        assert_eq!(hub.name.as_str(), "hub-67");
        assert_ne!(hub.id, read(NODE).unwrap().hub.unwrap().id);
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
