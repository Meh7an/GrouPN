//! Results the contract carries that have no `shared` counterpart.

use std::num::NonZeroU16;

use shared::{
    AccessLevel, Exit, Overlay, Peer, PeerName, ProfileId, ProfileName, Protocol, ServiceEntry,
};

/// What a bundle file holds, for the review step before import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    /// The device the bundle is for.
    pub peer: Peer,
    /// The exit routes it can use.
    pub exits: Vec<Exit>,
    /// The overlay of the bundle's hub. The message carries it as the peer's address.
    pub overlay: Overlay,
    /// The hub, and what an import does with it; `None` from an agent before revision 25.
    pub hub: Option<BundleHub>,
}

/// The hub a bundle is from, as this device would take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleHub {
    pub id: ProfileId,
    /// The name the hub profile gets when the import gives none: the name it has already, or a
    /// new hub's default.
    pub name: ProfileName,
    /// Whether this device already has the hub, so an import replaces its keys and address.
    pub replaces: bool,
}

/// An announced service as this device lists it: the announced entry and this device's own
/// override of its level, if it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceView {
    /// The service as its peer announces it; `entry.service.level` is the announced level.
    pub entry: ServiceEntry,
    /// This device's own level for the service; `None` when it has no override.
    pub local_level: Option<AccessLevel>,
    /// Whether `local_level` is for the selected hub profile alone, and not for every profile.
    pub local_level_for_profile: bool,
}

impl ServiceView {
    /// Returns the level the announcer set.
    pub fn announced_level(&self) -> AccessLevel {
        self.entry.service.level
    }

    /// Returns the level that applies on this device: the override if there is one, else the
    /// announced level.
    pub fn effective_level(&self) -> AccessLevel {
        self.local_level.unwrap_or(self.announced_level())
    }
}

/// Why the agent did not place a process in the group of an application rule list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlaceRefusal {
    /// Only the Linux agent places processes.
    #[error("this device's agent does not place applications; `groupn run` is for Linux")]
    NotSupported,
    /// No application rule is in the list, so nothing marks the group's traffic.
    #[error("no application rule is in that list; add one first")]
    NoRule,
    /// The call did not come from a process the agent could identify as the caller.
    #[error("the agent could not tell which process called")]
    UnknownCaller,
}

/// A request to set, or with `level` unset to clear, this device's level for one service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceLevelChange {
    pub peer: PeerName,
    pub protocol: Protocol,
    pub port: NonZeroU16,
    /// The new override; `None` clears it, so the announced level applies again.
    pub level: Option<AccessLevel>,
    /// The hub profile the change is for, by its name or its id; `None` for every profile.
    pub profile: Option<String>,
}
