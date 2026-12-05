//! Results the contract carries that have no `shared` counterpart.

use shared::{Exit, Peer};

/// What a bundle file holds, for the review step before import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    /// The device the bundle is for.
    pub peer: Peer,
    /// The exit routes it can use.
    pub exits: Vec<Exit>,
}
