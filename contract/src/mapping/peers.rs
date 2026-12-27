//! Peers, presence and addresses.

use shared::{
    AddressLease, DeviceKind, HostNumber, Overlay, Peer, PeerStatus, PhoneApp, Presence,
    api::{AddressChangeRequest, FreeAddresses, ListedNames, PeerList},
};

use super::{
    EnumField, convert, convert_all, convert_optional, decode_enums, encode_enums, number,
    optional_timestamp, parse, parse_all, required, required_timestamp, timestamp,
};
use crate::{
    BundleHub, BundleSummary, MappingError,
    v1::{self, presence},
};

enum_mapping!(DeviceKind <=> DeviceKind {
    Node <=> Node,
    App <=> App,
});

/// Reads a host number, 2 to 254.
pub(super) fn host_number(value: u32, field: &'static str) -> Result<HostNumber, MappingError> {
    HostNumber::new(number(value, field)?).map_err(|source| MappingError::Invalid { field, source })
}

/// A value whose host numbers are shown as addresses in `overlay`, the overlay of the hub the
/// agent is on: a message carries each host's address for display, as the apps show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InOverlay<T> {
    pub value: T,
    pub overlay: Overlay,
}

impl<T> InOverlay<T> {
    /// Pairs `value` with the overlay its host numbers live in.
    pub const fn new(value: T, overlay: Overlay) -> Self {
        Self { value, overlay }
    }

    /// The same overlay around another value.
    pub(super) const fn with<U>(&self, value: U) -> InOverlay<U> {
        InOverlay {
            value,
            overlay: self.overlay,
        }
    }
}

impl From<InOverlay<HostNumber>> for v1::OverlayHost {
    fn from(host: InOverlay<HostNumber>) -> Self {
        Self {
            number: u32::from(host.value.get()),
            address: host.value.address(host.overlay).to_string(),
        }
    }
}

/// Reads the host number only: the address is there for display, and ignored on input.
impl TryFrom<v1::OverlayHost> for HostNumber {
    type Error = MappingError;

    fn try_from(host: v1::OverlayHost) -> Result<Self, Self::Error> {
        host_number(host.number, "OverlayHost.number")
    }
}

impl From<InOverlay<Peer>> for v1::Peer {
    fn from(peer: InOverlay<Peer>) -> Self {
        let host = peer.with(peer.value.host());
        let peer = peer.value;
        Self {
            name: peer.name().to_string(),
            kind: peer.kind().encode(),
            host: Some(host.into()),
            subnets: peer.subnets().iter().map(ToString::to_string).collect(),
            groupn_app: peer.is_groupn_phone(),
        }
    }
}

impl TryFrom<v1::Peer> for Peer {
    type Error = MappingError;

    fn try_from(peer: v1::Peer) -> Result<Self, Self::Error> {
        Self::new(
            parse(&peer.name, "Peer.name")?,
            DeviceKind::decode(peer.kind, "Peer.kind")?,
            convert(peer.host, "Peer.host")?,
            parse_all(&peer.subnets, "Peer.subnets")?,
        )
        .map_err(|source| MappingError::Invalid {
            field: "Peer.subnets",
            source,
        })
        .map(|checked| {
            checked.with_phone_app(if peer.groupn_app {
                PhoneApp::Groupn
            } else {
                PhoneApp::SingBox
            })
        })
    }
}

impl From<Presence> for v1::Presence {
    fn from(presence: Presence) -> Self {
        use presence::{Offline, Online, State};

        let state = match presence {
            Presence::Online { last_handshake } => State::Online(Online {
                last_handshake: Some(timestamp(last_handshake)),
            }),
            Presence::Offline { last_seen } => State::Offline(Offline {
                last_seen: last_seen.map(timestamp),
            }),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<v1::Presence> for Presence {
    type Error = MappingError;

    fn try_from(presence: v1::Presence) -> Result<Self, Self::Error> {
        use presence::State;

        Ok(match required(presence.state, "Presence.state")? {
            State::Online(state) => Self::Online {
                last_handshake: required_timestamp(
                    state.last_handshake,
                    "Presence.Online.last_handshake",
                )?,
            },
            State::Offline(state) => Self::Offline {
                last_seen: optional_timestamp(state.last_seen, "Presence.Offline.last_seen")?,
            },
        })
    }
}

impl From<InOverlay<PeerStatus>> for v1::PeerStatus {
    fn from(status: InOverlay<PeerStatus>) -> Self {
        let InOverlay {
            value: status,
            overlay,
        } = status;
        Self {
            peer: Some(InOverlay::new(status.peer, overlay).into()),
            presence: Some(status.presence.into()),
            manual_names: Vec::new(),
        }
    }
}

impl TryFrom<v1::PeerStatus> for PeerStatus {
    type Error = MappingError;

    fn try_from(status: v1::PeerStatus) -> Result<Self, Self::Error> {
        Ok(Self {
            peer: convert(status.peer, "PeerStatus.peer")?,
            presence: convert(status.presence, "PeerStatus.presence")?,
        })
    }
}

impl From<InOverlay<PeerList>> for v1::PeerList {
    /// The hub lists the names set by hand apart from the peers; here each peer has its own.
    fn from(list: InOverlay<PeerList>) -> Self {
        let overlay = list.overlay;
        let names = list.value.names;
        let named = |status: PeerStatus| {
            let host = status.peer.host();
            let given = names.iter().flatten().find(|given| given.host == host);
            let manual_names = given.map(|given| given.names.iter().map(ToString::to_string));
            v1::PeerStatus {
                manual_names: manual_names.into_iter().flatten().collect(),
                ..InOverlay::new(status, overlay).into()
            }
        };
        Self {
            peers: list.value.peers.into_iter().map(named).collect(),
            takes_manual_names: names.is_some(),
        }
    }
}

impl TryFrom<v1::PeerList> for PeerList {
    type Error = MappingError;

    /// The agent checks the peers' device proofs itself and does not pass them on.
    fn try_from(list: v1::PeerList) -> Result<Self, Self::Error> {
        let mut names = Vec::new();
        for status in &list.peers {
            if let (Some(host), false) = (
                status.peer.as_ref().and_then(|peer| peer.host.as_ref()),
                status.manual_names.is_empty(),
            ) {
                names.push(ListedNames {
                    host: host_number(host.number, "OverlayHost.number")?,
                    names: parse_all(&status.manual_names, "PeerStatus.manual_names")?,
                });
            }
        }
        Ok(Self {
            peers: convert_all(list.peers)?,
            devices: Vec::new(),
            names: list.takes_manual_names.then_some(names),
        })
    }
}

impl From<InOverlay<AddressLease>> for v1::AddressLease {
    fn from(lease: InOverlay<AddressLease>) -> Self {
        let host = lease.with(lease.value.host);
        let lease = lease.value;
        Self {
            peer: lease.peer.to_string(),
            host: Some(host.into()),
            since: Some(timestamp(lease.since)),
        }
    }
}

impl TryFrom<v1::AddressLease> for AddressLease {
    type Error = MappingError;

    fn try_from(lease: v1::AddressLease) -> Result<Self, Self::Error> {
        Ok(Self {
            peer: parse(&lease.peer, "AddressLease.peer")?,
            host: convert(lease.host, "AddressLease.host")?,
            since: required_timestamp(lease.since, "AddressLease.since")?,
        })
    }
}

impl From<InOverlay<FreeAddresses>> for v1::FreeAddresses {
    fn from(free: InOverlay<FreeAddresses>) -> Self {
        let overlay = free.overlay;
        Self {
            hosts: free
                .value
                .hosts
                .into_iter()
                .map(|host| InOverlay::new(host, overlay).into())
                .collect(),
        }
    }
}

impl TryFrom<v1::FreeAddresses> for FreeAddresses {
    type Error = MappingError;

    fn try_from(free: v1::FreeAddresses) -> Result<Self, Self::Error> {
        Ok(Self {
            hosts: convert_all(free.hosts)?,
        })
    }
}

impl From<BundleSummary> for v1::BundleSummary {
    fn from(summary: BundleSummary) -> Self {
        Self {
            peer: Some(InOverlay::new(summary.peer, summary.overlay).into()),
            exits: encode_enums(summary.exits),
            hub: summary.hub.map(|hub| v1::BundleHub {
                id: hub.id.to_text(),
                overlay: summary.overlay.to_string(),
                name: hub.name.to_string(),
                replaces: hub.replaces,
            }),
        }
    }
}

impl TryFrom<v1::BundleSummary> for BundleSummary {
    type Error = MappingError;

    /// The overlay is the /24 of the peer's address; a message without one (an older agent's
    /// has it too) is [`Overlay::DEFAULT`].
    fn try_from(summary: v1::BundleSummary) -> Result<Self, Self::Error> {
        let overlay = summary
            .peer
            .as_ref()
            .and_then(|peer| peer.host.as_ref())
            .and_then(|host| host.address.parse().ok())
            .map_or(Overlay::DEFAULT, Overlay::containing);
        Ok(Self {
            peer: convert(summary.peer, "BundleSummary.peer")?,
            exits: decode_enums(summary.exits, "BundleSummary.exits")?,
            overlay,
            hub: convert_optional(summary.hub)?,
        })
    }
}

impl TryFrom<v1::BundleHub> for BundleHub {
    type Error = MappingError;

    /// The overlay is read from the peer's address, as [`BundleSummary`] says.
    fn try_from(hub: v1::BundleHub) -> Result<Self, Self::Error> {
        Ok(Self {
            id: parse(&hub.id, "BundleHub.id")?,
            name: parse(&hub.name, "BundleHub.name")?,
            replaces: hub.replaces,
        })
    }
}

impl From<AddressChangeRequest> for v1::RequestAddressRequest {
    fn from(request: AddressChangeRequest) -> Self {
        Self {
            host: u32::from(request.host.get()),
        }
    }
}

impl TryFrom<v1::RequestAddressRequest> for AddressChangeRequest {
    type Error = MappingError;

    fn try_from(request: v1::RequestAddressRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            host: host_number(request.host, "RequestAddressRequest.host")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use shared::ValidationError;

    use super::*;

    #[test]
    fn test_host_number_outside_the_pool_is_refused() {
        assert!(matches!(
            host_number(1, "field"),
            Err(MappingError::Invalid {
                source: ValidationError::HostNumber(1),
                ..
            })
        ));
        assert!(matches!(
            host_number(300, "field"),
            Err(MappingError::OutOfRange { value: 300, .. })
        ));
        assert_eq!(host_number(254, "field").unwrap().get(), 254);
    }
}
