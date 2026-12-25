//! The devices on every connected hub.

use shared::{
    DeviceKind, Overlay,
    device_list::{Device, DeviceAddress, DeviceList, HubListing, ListedHub},
};

use super::{
    EnumField, InOverlay, convert, convert_all, convert_optional, encode_all, parse, parse_address,
    required,
};
use crate::{MappingError, v1};

enum_mapping!(HubListing <=> HubListing {
    Current <=> Current,
    LastKnown <=> LastKnown,
    Unanswered <=> Unanswered,
    Connecting <=> Connecting,
    Unused <=> Unused,
});

impl From<ListedHub> for v1::ListedHub {
    fn from(hub: ListedHub) -> Self {
        Self {
            id: hub.id.to_text(),
            name: hub.name.to_string(),
            listing: hub.listing.encode(),
        }
    }
}

impl TryFrom<v1::ListedHub> for ListedHub {
    type Error = MappingError;

    fn try_from(hub: v1::ListedHub) -> Result<Self, Self::Error> {
        Ok(Self {
            id: parse(&hub.id, "ListedHub.id")?,
            name: parse(&hub.name, "ListedHub.name")?,
            listing: HubListing::decode(hub.listing, "ListedHub.listing")?,
        })
    }
}

impl From<DeviceAddress> for v1::DeviceAddress {
    fn from(place: DeviceAddress) -> Self {
        let overlay = Overlay::containing(place.address);
        Self {
            hub: place.hub.to_text(),
            peer: Some(InOverlay::new(place.peer, overlay).into()),
            presence: place.presence.map(Into::into),
        }
    }
}

impl TryFrom<v1::DeviceAddress> for DeviceAddress {
    type Error = MappingError;

    /// The hubs' overlays are not in the list, so the address is the one the peer is shown with.
    fn try_from(place: v1::DeviceAddress) -> Result<Self, Self::Error> {
        let host = place.peer.as_ref().and_then(|peer| peer.host.as_ref());
        let address = &required(host, "DeviceAddress.peer.host")?.address;
        Ok(Self {
            hub: parse(&place.hub, "DeviceAddress.hub")?,
            address: parse_address(address, "DeviceAddress.peer.host.address")?,
            peer: convert(place.peer, "DeviceAddress.peer")?,
            presence: convert_optional(place.presence)?,
        })
    }
}

impl From<Device> for v1::Device {
    fn from(device: Device) -> Self {
        Self {
            name: device.name.to_string(),
            kind: device.kind.encode(),
            presence: device.presence.map(Into::into),
            addresses: encode_all(device.addresses),
        }
    }
}

impl TryFrom<v1::Device> for Device {
    type Error = MappingError;

    fn try_from(device: v1::Device) -> Result<Self, Self::Error> {
        if device.addresses.is_empty() {
            return Err(MappingError::Missing {
                field: "Device.addresses",
            });
        }
        Ok(Self {
            name: parse(&device.name, "Device.name")?,
            kind: DeviceKind::decode(device.kind, "Device.kind")?,
            presence: convert_optional(device.presence)?,
            addresses: convert_all(device.addresses)?,
        })
    }
}

impl From<DeviceList> for v1::DeviceList {
    fn from(list: DeviceList) -> Self {
        Self {
            hubs: encode_all(list.hubs),
            devices: encode_all(list.devices),
        }
    }
}

impl TryFrom<v1::DeviceList> for DeviceList {
    type Error = MappingError;

    fn try_from(list: v1::DeviceList) -> Result<Self, Self::Error> {
        Ok(Self {
            hubs: convert_all(list.hubs)?,
            devices: convert_all(list.devices)?,
        })
    }
}
