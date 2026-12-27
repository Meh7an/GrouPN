//! The names peers are reached by.

use shared::{
    PeerName,
    peer_names::{NameEntry, NameList, NameSupport, PEER_ZONE},
};

use super::{EnumField, convert_all, encode_all, parse, parse_address};
use crate::{MappingError, v1};

enum_mapping!(NameSupport <=> NameSupport {
    Unsupported <=> Unsupported,
    FullOnly <=> FullOnly,
    Short <=> Short,
});

impl From<NameEntry> for v1::PeerNameEntry {
    fn from(entry: NameEntry) -> Self {
        Self {
            name: entry.name.to_string(),
            hub: entry.hub.to_text(),
            hub_name: entry.hub_name.to_string(),
            address: entry.address.to_string(),
            active: entry.active,
            short: entry.short,
            peer: entry.peer.to_string(),
            device_address: entry.device_address.to_string(),
        }
    }
}

impl TryFrom<v1::PeerNameEntry> for NameEntry {
    type Error = MappingError;

    /// An agent before revision 30 has peers' own names only, each at the peer's address.
    fn try_from(entry: v1::PeerNameEntry) -> Result<Self, Self::Error> {
        let name: PeerName = parse(&entry.name, "PeerNameEntry.name")?;
        let address = parse_address(&entry.address, "PeerNameEntry.address")?;
        Ok(Self {
            peer: if entry.peer.is_empty() {
                name.clone()
            } else {
                parse(&entry.peer, "PeerNameEntry.peer")?
            },
            device_address: if entry.device_address.is_empty() {
                address
            } else {
                parse_address(&entry.device_address, "PeerNameEntry.device_address")?
            },
            name,
            hub: parse(&entry.hub, "PeerNameEntry.hub")?,
            hub_name: parse(&entry.hub_name, "PeerNameEntry.hub_name")?,
            address,
            active: entry.active,
            short: entry.short,
        })
    }
}

impl From<NameList> for v1::PeerNameList {
    fn from(list: NameList) -> Self {
        Self {
            zone: PEER_ZONE.to_owned(),
            support: list.support.encode(),
            entries: encode_all(list.entries),
        }
    }
}

impl TryFrom<v1::PeerNameList> for NameList {
    type Error = MappingError;

    fn try_from(list: v1::PeerNameList) -> Result<Self, Self::Error> {
        Ok(Self {
            support: NameSupport::decode(list.support, "PeerNameList.support")?,
            entries: convert_all(list.entries)?,
        })
    }
}
