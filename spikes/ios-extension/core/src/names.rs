//! The names the hubs' peers are reached by, as UniFFI records.

use shared::peer_names::{self, NameEntry, PEER_ZONE};

/// Which names work, as far as the core knows; Android's Private DNS setting can still stop them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NameSupport {
    /// None.
    Unsupported,
    /// Those that end in the zone.
    FullOnly,
    /// Every form.
    Short,
}

impl From<peer_names::NameSupport> for NameSupport {
    fn from(support: peer_names::NameSupport) -> Self {
        match support {
            peer_names::NameSupport::Unsupported => Self::Unsupported,
            peer_names::NameSupport::FullOnly => Self::FullOnly,
            peer_names::NameSupport::Short => Self::Short,
        }
    }
}

/// One peer's name on one hub.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PeerNameRecord {
    pub name: String,
    /// The peer's own name on this hub, which `name` is unless an admin gave it.
    pub peer: String,
    /// The hub's id, as in [`HubRecord`](crate::status::HubRecord).
    pub hub: String,
    pub hub_name: String,
    /// The name with its hub and the zone, which holds whatever other hubs call their peers.
    pub full_name: String,
    /// Whether the name answers now.
    pub active: bool,
    /// Whether the short name leads to this device.
    pub short: bool,
}

impl From<&NameEntry> for PeerNameRecord {
    fn from(entry: &NameEntry) -> Self {
        Self {
            name: entry.name.to_string(),
            peer: entry.peer.to_string(),
            hub: entry.hub.to_text(),
            hub_name: entry.hub_name.to_string(),
            full_name: entry.full_name(),
            active: entry.active,
            short: entry.short,
        }
    }
}

/// The names of this phone and its hubs' peers, hub by hub, the selected one's first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PeerNameList {
    pub support: NameSupport,
    /// What a short name ends in when it is written out.
    pub zone: String,
    pub entries: Vec<PeerNameRecord>,
}

impl From<peer_names::NameList> for PeerNameList {
    fn from(list: peer_names::NameList) -> Self {
        Self {
            support: list.support.into(),
            zone: PEER_ZONE.to_owned(),
            entries: list.entries.iter().map(Into::into).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::{ProfileId, WgPublicKey};

    use super::*;

    #[test]
    fn test_a_name_set_by_hand_keeps_its_peer_and_hub() {
        let hub = ProfileId::from_hub_key(WgPublicKey::from_bytes([201; 32]));
        let list = peer_names::NameList {
            support: peer_names::NameSupport::Short,
            entries: vec![NameEntry {
                name: "bank".parse().unwrap(),
                peer: "nas-04".parse().unwrap(),
                hub,
                hub_name: "home".parse().unwrap(),
                address: "10.201.0.24".parse().unwrap(),
                device_address: "10.201.0.24".parse().unwrap(),
                active: true,
                short: false,
            }],
        };

        assert_eq!(
            PeerNameList::from(list),
            PeerNameList {
                support: NameSupport::Short,
                zone: "groupn.internal".to_owned(),
                entries: vec![PeerNameRecord {
                    name: "bank".to_owned(),
                    peer: "nas-04".to_owned(),
                    hub: hub.to_text(),
                    hub_name: "home".to_owned(),
                    full_name: "bank.home.groupn.internal".to_owned(),
                    active: true,
                    short: false,
                }],
            }
        );
    }
}
