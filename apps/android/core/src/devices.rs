//! The devices on every connected hub, as UniFFI records. Times are Unix seconds.

use shared::{
    Presence, ProfileId, Timestamp,
    device_list::{self, Device, DeviceAddress, HubListing, ListedHub},
};

use crate::directory::PeerKind;

/// How a hub's part of the list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum HubListState {
    /// Its peers are listed as it has them now.
    Current,
    /// It does not answer: its peers are the last it listed, and whether they are online is not
    /// known.
    LastKnown,
    /// It has not answered since this phone connected to it, so none of its peers are listed.
    Unanswered,
    /// This phone is still connecting to it.
    Connecting,
    /// The selected hub in the Internet profile, which does not use its LAN.
    Unused,
}

impl From<HubListing> for HubListState {
    fn from(listing: HubListing) -> Self {
        match listing {
            HubListing::Current => Self::Current,
            HubListing::LastKnown => Self::LastKnown,
            HubListing::Unanswered => Self::Unanswered,
            HubListing::Connecting => Self::Connecting,
            HubListing::Unused => Self::Unused,
        }
    }
}

/// One of the connected hubs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListedHubRecord {
    /// As in [`HubRecord`](crate::status::HubRecord).
    pub id: String,
    pub name: String,
    pub state: HubListState,
}

/// A device's place on one hub.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceAddressRecord {
    /// The hub's id, one of [`DeviceListRecord::hubs`].
    pub hub: String,
    /// The name the device has there.
    pub name: String,
    pub address: String,
    /// `None` while the hub does not answer.
    pub online: Option<bool>,
    /// The latest handshake there, online or not; `None` when there never was one or the hub does
    /// not answer.
    pub last_seen: Option<i64>,
    /// The subnets a computer publishes there, as `address/prefix`.
    pub subnets: Vec<String>,
}

/// One device, on every hub that lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceRecord {
    /// What the selected hub calls it, or the first hub that lists it. Two devices can have one
    /// name.
    pub name: String,
    pub kind: PeerKind,
    /// Whether it is on any hub; `None` when it is on none and a hub that lists it does not
    /// answer.
    pub online: Option<bool>,
    pub last_seen: Option<i64>,
    /// Never empty. The first is the one to show and copy.
    pub addresses: Vec<DeviceAddressRecord>,
}

/// The other devices on every connected hub, online first, then unknown, then offline, each by
/// name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceListRecord {
    /// The connected hubs, the selected one first.
    pub hubs: Vec<ListedHubRecord>,
    pub devices: Vec<DeviceRecord>,
}

impl From<device_list::DeviceList> for DeviceListRecord {
    fn from(list: device_list::DeviceList) -> Self {
        Self {
            hubs: list.hubs.into_iter().map(Into::into).collect(),
            devices: list.devices.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<ListedHub> for ListedHubRecord {
    fn from(hub: ListedHub) -> Self {
        Self {
            id: ProfileId::to_text(&hub.id),
            name: hub.name.to_string(),
            state: hub.listing.into(),
        }
    }
}

impl From<Device> for DeviceRecord {
    fn from(device: Device) -> Self {
        let (online, last_seen) = seen(device.presence);
        Self {
            name: device.name.to_string(),
            kind: device.kind.into(),
            online,
            last_seen,
            addresses: device.addresses.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<DeviceAddress> for DeviceAddressRecord {
    fn from(place: DeviceAddress) -> Self {
        let (online, last_seen) = seen(place.presence);
        Self {
            hub: place.hub.to_text(),
            name: place.peer.name().to_string(),
            address: place.address.to_string(),
            online,
            last_seen,
            subnets: place
                .peer
                .subnets()
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

/// Whether a device is online and when it was last seen, both unknown while its hub does not
/// answer.
fn seen(presence: Option<Presence>) -> (Option<bool>, Option<i64>) {
    let (online, last_seen) = match presence {
        Some(Presence::Online { last_handshake }) => (Some(true), Some(last_handshake)),
        Some(Presence::Offline { last_seen }) => (Some(false), last_seen),
        None => (None, None),
    };
    (online, last_seen.map(Timestamp::unix_seconds))
}
