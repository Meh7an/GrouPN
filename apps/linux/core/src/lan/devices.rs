//! The peers of every connected hub (design/screens/ScreenAllPeers.dc.html): the rows, a peer's
//! page and the tray's lines, built from the agent's list of devices. A list with one hub in it
//! names no hub, so it reads as it did before a device could join several.

use std::net::Ipv4Addr;

use shared::{
    DeviceKind, Ipv4Network, PeerName, Presence, ProfileId, WgPublicKey,
    device_list::{Device, DeviceAddress, DeviceList, HubListing, ListedHub},
    peer_names::NameList,
};

use super::{
    Phase, TrayName, TrayPeer,
    peer_names::{DeviceNames, Names, also_line},
    rows::{LanSnapshot, ServiceRow},
    text::{self, LanText},
};
use crate::strings;

/// How many of a device's addresses its row shows.
const ROW_ADDRESSES: usize = 2;

/// Which device a row or a page is about: a hub that lists it and its name there. A hub gives a
/// name to one peer, and two hubs can give one name to two devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKey {
    pub hub: ProfileId,
    pub name: PeerName,
}

impl DeviceKey {
    fn of(place: &DeviceAddress) -> Self {
        Self {
            hub: place.hub,
            name: place.peer.name().clone(),
        }
    }

    fn is_for(&self, device: &Device) -> bool {
        device
            .addresses
            .iter()
            .any(|place| place.hub == self.hub && *place.peer.name() == self.name)
    }
}

/// A row's dot: filled, a dotted ring or a solid ring. The row's text says it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Online,
    /// No hub that answers has the device online, and one that lists it does not answer.
    Unknown,
    Offline,
}

impl Dot {
    fn of(presence: Option<Presence>) -> Self {
        match presence {
            Some(Presence::Online { .. }) => Self::Online,
            None => Self::Unknown,
            Some(Presence::Offline { .. }) => Self::Offline,
        }
    }
}

/// One of the addresses a row shows, with its hub's name where several hubs list peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowAddress {
    pub address: String,
    pub hub: Option<String>,
}

/// One row of the peers list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRow {
    pub key: DeviceKey,
    pub name: String,
    pub addresses: Vec<RowAddress>,
    /// "2 more", for the addresses the row leaves out.
    pub more: Option<String>,
    pub dot: Dot,
    /// "Node · Online · Local network · 1 subnet · 2 services", as [`text::wrapping_line`] has it.
    pub line: String,
    /// "Also bank, files", for a device with names set by hand.
    pub also: Option<String>,
    /// The row as a screen reader says it.
    pub accessible_name: String,
}

/// What the Peers view says about a hub whose peers are not listed as they are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubNotice {
    pub title: String,
    pub body: String,
    /// The hub does not answer; otherwise its peers are left out on purpose.
    pub is_warning: bool,
}

/// One address on the page of a peer, where several hubs list peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressEntry {
    /// "On office", or "On office, as work-phone" under another name there.
    pub label: String,
    pub address: String,
    /// "Online · Through office", "Unknown · office can't be reached" or "Last seen 2 h ago".
    pub state: String,
    /// "Copy 10.67.0.24, On office".
    pub copy_name: String,
}

/// The subnets a peer publishes on one hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubnetGroup {
    /// "Published Subnet", with "on home" where several hubs list peers.
    pub label: String,
    /// "Devices on nas-04's network, reached through nas-04".
    pub hint: String,
    pub subnets: Vec<String>,
}

/// A peer's page: its presence, addresses, published subnets and services.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeerDetail {
    pub name: String,
    /// "Node · Online · seen 48 s ago"; without the time where each address has its own state.
    pub subtitle: String,
    pub address: String,
    /// "Local network, encrypted" or "Through home"; `None` from an agent that names no hub and
    /// for a peer whose hub does not answer.
    pub path: Option<String>,
    /// An entry per address where several hubs list peers, in place of `address` and `path`.
    pub entries: Vec<AddressEntry>,
    pub names: DeviceNames,
    pub subnets: Vec<SubnetGroup>,
    /// "Services", or "Services on home" where several hubs list peers.
    pub services_title: String,
    pub services: Vec<ServiceRow>,
    pub is_services_visible: bool,
    pub is_no_services_visible: bool,
    pub no_services_text: String,
    /// "Services show for the selected hub, home.", for a device that is not on it.
    pub services_note: Option<String>,
    /// A phone with the sing-box app gets a note about it.
    pub is_phone_note_visible: bool,
    /// The latest read no longer lists the peer. Without a read (not connected), the page shows
    /// the LAN's own message instead.
    pub is_gone: bool,
    pub gone_text: String,
}

/// A hub as the last status has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HubNow {
    pub id: ProfileId,
    pub name: String,
    pub is_selected: bool,
    pub phase: Phase,
    /// In the Internet profile, which does not use the hub's LAN.
    pub is_internet: bool,
    /// The peers it reaches over the local network now, by overlay address. The status says it as
    /// it changes, and the lists are up to [`super::REFRESH_INTERVAL`] old.
    pub local: Vec<Ipv4Addr>,
}

/// The selected hub's services, for the counts in the rows and a peer's page.
#[derive(Clone, Copy)]
pub(super) struct SelectedServices<'a> {
    pub snapshot: &'a LanSnapshot,
    /// The hub's name where there are several, for a level of its own.
    pub hub: Option<&'a str>,
}

/// A list of devices with what the pages need around it.
#[derive(Clone, Copy)]
pub(super) struct Devices<'a> {
    pub list: &'a DeviceList,
    pub hubs: &'a [HubNow],
    pub services: Option<SelectedServices<'a>>,
    /// The names of every hub's peers; `None` from an agent before there were any.
    pub names: Option<&'a NameList>,
    pub text: LanText<'a>,
}

/// The selected hub's peers as a list of devices: what an agent that lists one hub answers, and
/// what every agent answers while only that hub is connected.
pub(super) fn selected_only(snapshot: &LanSnapshot, hub: Option<&HubNow>) -> DeviceList {
    let id = hub.map_or_else(unnamed_hub, |hub| hub.id);
    let hubs = hub
        .and_then(|hub| hub.name.parse().ok())
        .map(|name| ListedHub {
            id,
            name,
            listing: HubListing::Current,
        })
        .into_iter()
        .collect();
    let devices = snapshot
        .peers
        .iter()
        .map(|status| Device {
            name: status.peer.name().clone(),
            kind: status.peer.kind(),
            presence: Some(status.presence),
            addresses: vec![DeviceAddress {
                hub: id,
                peer: status.peer.clone(),
                address: status.peer.address(snapshot.overlay),
                presence: Some(status.presence),
            }],
        })
        .collect();
    DeviceList { hubs, devices }
}

/// Stands for the hub of an agent that names none; no hub has this key.
fn unnamed_hub() -> ProfileId {
    ProfileId::from_hub_key(WgPublicKey::from_bytes([0; 32]))
}

/// Whether some of a hub's peers are in the list.
fn lists_peers(listing: HubListing) -> bool {
    matches!(listing, HubListing::Current | HubListing::LastKnown)
}

/// The device the first of `keys` that is still listed stands for.
pub(super) fn find<'a>(list: &'a DeviceList, keys: &[DeviceKey]) -> Option<&'a Device> {
    keys.iter()
        .find_map(|key| list.devices.iter().find(|device| key.is_for(device)))
}

/// Every key of `device`.
pub(super) fn keys(device: &Device) -> Vec<DeviceKey> {
    device.addresses.iter().map(DeviceKey::of).collect()
}

impl<'a> Devices<'a> {
    fn hub(&self, id: ProfileId) -> Option<&'a HubNow> {
        self.hubs.iter().find(|hub| hub.id == id)
    }

    fn selected(&self) -> Option<&'a HubNow> {
        self.hubs.iter().find(|hub| hub.is_selected)
    }

    /// The status's name for a hub, which follows a rename at once, else the list's.
    fn hub_name(&self, id: ProfileId) -> Option<&'a str> {
        self.hub(id).map(|hub| hub.name.as_str()).or_else(|| {
            self.list
                .hubs
                .iter()
                .find(|hub| hub.id == id)
                .map(|hub| hub.name.as_str())
        })
    }

    fn listing_hubs(&self) -> impl Iterator<Item = &'a ListedHub> {
        self.list.hubs.iter().filter(|hub| lists_peers(hub.listing))
    }

    /// Hub names stand beside addresses once two hubs list peers.
    fn names_hubs(&self) -> bool {
        self.listing_hubs().nth(1).is_some()
    }

    /// The hub's name for an address, where hubs are named.
    fn named_hub(&self, id: ProfileId) -> Option<&'a str> {
        self.hub_name(id).filter(|_| self.names_hubs())
    }

    fn is_local(&self, place: &DeviceAddress) -> bool {
        place.presence.is_some_and(text::is_online)
            && self
                .hub(place.hub)
                .is_some_and(|hub| hub.local.contains(&place.address))
    }

    /// "7 peers on 2 hubs · 6 online", "5 peers on home · 4 online", or "5 peers · 4 online" on a
    /// device with one hub. Empty while no hub lists its peers.
    pub fn count_line(&self) -> String {
        let devices = &self.list.devices;
        let peers = text::count(devices.len(), strings::PEERS_ONE, strings::peers_many);
        let listing: Vec<&ListedHub> = self.listing_hubs().collect();
        let peers = match listing.as_slice() {
            [] if !self.list.hubs.is_empty() => return String::new(),
            [one] if self.hubs.len() > 1 => match self.hub_name(one.id) {
                Some(hub) => strings::on_hub(&peers, hub),
                None => peers,
            },
            [] | [_] => peers,
            several => strings::on_hubs(&peers, several.len()),
        };
        let online = devices
            .iter()
            .filter(|device| Dot::of(device.presence) == Dot::Online)
            .count();
        strings::peers_count(&peers, &strings::online_count(online))
    }

    /// One notice per hub whose peers are not listed as they are now, in the hubs' order. A hub
    /// this device is still connecting to is about to answer and gets none.
    pub fn notices(&self) -> Vec<HubNotice> {
        self.list
            .hubs
            .iter()
            .filter_map(|hub| {
                let name = self.hub_name(hub.id)?;
                let (title, body, is_warning) = match hub.listing {
                    HubListing::Current | HubListing::Connecting => return None,
                    HubListing::LastKnown => (
                        strings::hub_unreachable(name),
                        strings::HUB_PEERS_UNKNOWN.to_owned(),
                        true,
                    ),
                    HubListing::Unanswered => (
                        strings::hub_unreachable(name),
                        strings::HUB_PEERS_LATER.to_owned(),
                        true,
                    ),
                    HubListing::Unused => (
                        strings::hub_peers_unused_title(name),
                        strings::hub_peers_unused_body(name),
                        false,
                    ),
                };
                Some(HubNotice {
                    title,
                    body,
                    is_warning,
                })
            })
            .collect()
    }

    pub fn rows(&self, query: &str) -> Vec<PeerRow> {
        let query = query.to_lowercase();
        self.list
            .devices
            .iter()
            .filter(|device| self.matches(device, &query))
            .filter_map(|device| self.row(device, &query))
            .collect()
    }

    /// The names that work with this system.
    fn working_names(&self) -> Option<Names<'a>> {
        self.names.and_then(Names::of)
    }

    /// By any name, ignoring case, by any address, and by a hub where hubs are named. `query` is
    /// in lower case.
    fn matches(&self, device: &Device, query: &str) -> bool {
        let names = device
            .addresses
            .iter()
            .flat_map(|place| [Some(place.peer.name().as_str()), self.named_hub(place.hub)])
            .flatten();
        query.is_empty()
            || std::iter::once(device.name.as_str())
                .chain(names)
                .any(|name| name.to_lowercase().contains(query))
            || device
                .addresses
                .iter()
                .any(|place| place.address.to_string().contains(query))
            || self
                .working_names()
                .is_some_and(|names| names.matches(device, query))
    }

    fn row(&self, device: &Device, query: &str) -> Option<PeerRow> {
        let first = device.addresses.first()?;
        let mut parts = vec![
            text::kind_name(device.kind).to_owned(),
            self.text.device_presence_line(device.presence),
        ];
        if self.is_local(first) {
            parts.push(strings::PEER_LOCAL.to_owned());
        }
        let subnets = subnet_count(device);
        if subnets > 0 {
            parts.push(text::count(
                subnets,
                strings::SUBNETS_ONE,
                strings::subnets_many,
            ));
        }
        let services = self.service_count(device);
        if services > 0 {
            parts.push(text::count(
                services,
                strings::SERVICES_ONE,
                strings::services_many,
            ));
        }
        let addresses: Vec<RowAddress> = device
            .addresses
            .iter()
            .take(ROW_ADDRESSES)
            .map(|place| RowAddress {
                address: place.address.to_string(),
                hub: self.named_hub(place.hub).map(str::to_owned),
            })
            .collect();
        let left_out = device.addresses.len() - addresses.len();
        let name = device.name.to_string();
        let also = self
            .working_names()
            .and_then(|names| also_line(&names.also(device, query)));
        let mut spoken = vec![name.clone()];
        spoken.extend(also.clone());
        spoken.extend(parts.iter().cloned());
        spoken.extend(addresses.iter().map(|shown| match &shown.hub {
            Some(hub) => strings::on_hub(&shown.address, hub),
            None => shown.address.clone(),
        }));
        spoken.extend((left_out > 0).then(|| strings::more_addresses_spoken(left_out)));
        Some(PeerRow {
            key: DeviceKey::of(first),
            name,
            addresses,
            more: (left_out > 0).then(|| strings::more_addresses(left_out)),
            dot: Dot::of(device.presence),
            line: text::wrapping_line(&parts),
            also,
            accessible_name: spoken.join(strings::NAME_SEPARATOR),
        })
    }

    /// How many services the device announces on the selected hub, by its name there.
    fn service_count(&self, device: &Device) -> usize {
        let Some((services, place)) = self.services.zip(self.selected_place(device)) else {
            return 0;
        };
        services
            .snapshot
            .services_of(place.peer.name().as_str())
            .count()
    }

    /// The device's place on the selected hub. A list from an agent that names no hub is that
    /// hub's.
    fn selected_place<'d>(&self, device: &'d Device) -> Option<&'d DeviceAddress> {
        match self.selected() {
            Some(selected) => device
                .addresses
                .iter()
                .find(|place| place.hub == selected.id),
            None => device.addresses.first(),
        }
    }

    /// "nas-04 · Online · Local network · 10.66.0.24 on home", which copies the first address.
    pub fn tray_peer(&self, device: &Device) -> Option<TrayPeer> {
        let first = device.addresses.first()?;
        let address = first.address.to_string();
        let mut parts = vec![
            device.name.to_string(),
            self.text.device_presence_line(device.presence),
        ];
        if self.is_local(first) {
            parts.push(strings::PEER_LOCAL.to_owned());
        }
        parts.push(match self.named_hub(first.hub) {
            Some(hub) => strings::on_hub(&address, hub),
            None => address.clone(),
        });
        Some(TrayPeer {
            label: parts.join(strings::LINE_SEPARATOR),
            address,
        })
    }

    /// "nas-04 · Online", which copies the name; `None` for a device without one that answers.
    pub fn tray_name(&self, device: &Device) -> Option<TrayName> {
        let name = self.working_names()?.first(device)?;
        let presence = self.text.device_presence_line(device.presence);
        Some(TrayName {
            label: [name.as_str(), &presence].join(strings::LINE_SEPARATOR),
            name,
        })
    }

    // A peer's page

    pub fn detail(&self, device: &Device) -> PeerDetail {
        let name = device.name.to_string();
        let names_hubs = self.names_hubs();
        let first = device.addresses.first();
        let presence = if names_hubs {
            self.text.device_presence_line(device.presence)
        } else {
            self.text.device_detail_line(device.presence)
        };
        let is_phone = device.kind == DeviceKind::App;
        let is_groupn_phone = device
            .addresses
            .iter()
            .any(|place| place.peer.is_groupn_phone());
        let place = self.selected_place(device);
        let services = self.service_rows(place);
        let is_services_visible = self.services.is_some()
            && place.is_some()
            && (!is_phone || (is_groupn_phone && !services.is_empty()));
        let selected = self.selected().map(|hub| hub.name.as_str());
        PeerDetail {
            subtitle: [text::kind_name(device.kind).to_owned(), presence]
                .join(strings::LINE_SEPARATOR),
            address: first
                .map(|place| place.address.to_string())
                .unwrap_or_default(),
            path: first
                .filter(|place| place.presence.is_some())
                .and_then(|place| self.path(place)),
            entries: if names_hubs {
                device
                    .addresses
                    .iter()
                    .map(|place| self.entry(device, place))
                    .collect()
            } else {
                Vec::new()
            },
            names: match (self.names, self.working_names()) {
                (_, Some(names)) => names.page(device),
                (Some(_), None) => DeviceNames::Unsupported,
                (None, None) => DeviceNames::None,
            },
            subnets: self.subnets(device),
            services_title: match selected.filter(|_| names_hubs && place.is_some()) {
                Some(hub) => strings::on_hub(strings::PEER_SERVICES, hub),
                None => strings::PEER_SERVICES.to_owned(),
            },
            is_no_services_visible: is_services_visible && services.is_empty(),
            no_services_text: match selected.filter(|_| names_hubs) {
                Some(hub) => strings::no_services_announced_on(&name, hub),
                None => strings::no_services_announced(&name),
            },
            services,
            is_services_visible,
            services_note: selected
                .filter(|_| place.is_none() && !is_phone)
                .map(strings::services_of_selected),
            is_phone_note_visible: is_phone && !is_groupn_phone,
            is_gone: false,
            gone_text: String::new(),
            name,
        }
    }

    fn service_rows(&self, place: Option<&DeviceAddress>) -> Vec<ServiceRow> {
        let Some((services, place)) = self.services.zip(place) else {
            return Vec::new();
        };
        services
            .snapshot
            .services_of(place.peer.name().as_str())
            .map(|view| services.snapshot.service_row(view, self.text, services.hub))
            .collect()
    }

    fn path(&self, place: &DeviceAddress) -> Option<String> {
        if self.is_local(place) {
            Some(strings::PEER_PATH_LOCAL.to_owned())
        } else {
            self.hub_name(place.hub).map(strings::peer_path_hub)
        }
    }

    fn entry(&self, device: &Device, place: &DeviceAddress) -> AddressEntry {
        let hub = self.hub_name(place.hub).unwrap_or_default();
        let label = if *place.peer.name() == device.name {
            strings::address_on(hub)
        } else {
            strings::address_on_as(hub, place.peer.name().as_str())
        };
        let presence = self.text.device_presence_line(place.presence);
        let reason = match place.presence {
            Some(Presence::Online { .. }) => self.path(place),
            Some(Presence::Offline { .. }) => None,
            None => Some(strings::hub_unreachable(hub)),
        };
        let address = place.address.to_string();
        AddressEntry {
            copy_name: strings::copy_address_named(&address, &label),
            label,
            address,
            state: std::iter::once(presence)
                .chain(reason)
                .collect::<Vec<_>>()
                .join(strings::LINE_SEPARATOR),
        }
    }

    fn subnets(&self, device: &Device) -> Vec<SubnetGroup> {
        device
            .addresses
            .iter()
            .filter(|place| !place.peer.subnets().is_empty())
            .map(|place| {
                let subnets = place.peer.subnets();
                let label = if subnets.len() == 1 {
                    strings::PUBLISHED_SUBNET_ONE
                } else {
                    strings::PUBLISHED_SUBNET_MANY
                };
                SubnetGroup {
                    label: match self.named_hub(place.hub) {
                        Some(hub) => strings::on_hub(label, hub),
                        None => label.to_owned(),
                    },
                    hint: strings::subnet_hint(place.peer.name().as_str()),
                    subnets: subnets.iter().map(ToString::to_string).collect(),
                }
            })
            .collect()
    }
}

/// How many subnets the device publishes, one it publishes on two hubs counted once.
fn subnet_count(device: &Device) -> usize {
    let mut seen: Vec<&Ipv4Network> = Vec::new();
    for subnet in device
        .addresses
        .iter()
        .flat_map(|place| place.peer.subnets())
    {
        if !seen.contains(&subnet) {
            seen.push(subnet);
        }
    }
    seen.len()
}
