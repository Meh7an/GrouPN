//! The names a device is reached by (design/screens/ScreenPeerNames.dc.html), from the agent's
//! list of them: which ones a device has, the form that shows and is copied, and what stands
//! under each. A name that does not answer now is left out everywhere.

use std::net::Ipv4Addr;

use shared::{
    ProfileId,
    device_list::{Device, DeviceAddress},
    peer_names::{NameEntry, NameList, NameSupport, PEER_ZONE},
};

use crate::strings;

/// How many names set by hand a row shows before "6 more".
const ROW_NAMES: usize = 2;

/// A name on a peer's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerNameRow {
    /// What shows and is copied: the shortest form that leads to the device.
    pub name: String,
    /// "Its own name", "Its name on office", "Set by hand", or why the full name shows.
    pub note: String,
    /// "Copy bank".
    pub copy_name: String,
}

/// The Names part of a peer's page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DeviceNames {
    /// No name leads to the device now, or the agent is from before there were any.
    #[default]
    None,
    /// No name works with this system.
    Unsupported,
    Names {
        /// What they are for and, with several addresses, where they lead.
        intro: String,
        rows: Vec<PeerNameRow>,
    },
}

/// The line under a row's state for its names: "Also bank, files", or "Also cache, docs, 6 more".
/// `None` without any.
pub fn also_line(names: &[&str]) -> Option<String> {
    let shown = &names[..names.len().min(ROW_NAMES)];
    (!shown.is_empty()).then(|| strings::peer_also(shown, names.len() - shown.len()))
}

/// The agent's names where some of them work with this system.
#[derive(Clone, Copy)]
pub(super) struct Names<'a> {
    list: &'a NameList,
}

impl<'a> Names<'a> {
    /// `None` where no name works.
    pub fn of(list: &'a NameList) -> Option<Self> {
        (list.support != NameSupport::Unsupported).then_some(Self { list })
    }

    /// The form of `entry` that works, the shortest one.
    fn shown(self, entry: &NameEntry) -> String {
        match (entry.short, self.list.support) {
            (true, NameSupport::Short) => entry.name.to_string(),
            (true, _) => format!("{}.{PEER_ZONE}", entry.name),
            (false, _) => entry.full_name(),
        }
    }

    /// The device's names that answer: its own on the first address's hub, its own on the
    /// others, then those set by hand in the list's order. A form shows once.
    fn entries(self, device: &Device) -> Vec<(&'a NameEntry, String)> {
        let active = || self.list.entries.iter().filter(|entry| entry.active);
        let own = device
            .addresses
            .iter()
            .flat_map(|place| active().filter(|entry| !entry.is_manual() && is_at(entry, place)));
        let by_hand = active().filter(|entry| {
            entry.is_manual() && device.addresses.iter().any(|place| is_at(entry, place))
        });
        let mut found: Vec<(&NameEntry, String)> = Vec::new();
        for entry in own.chain(by_hand) {
            let shown = self.shown(entry);
            if found.iter().all(|(_, known)| *known != shown) {
                found.push((entry, shown));
            }
        }
        found
    }

    /// The names a row adds to the device's own: those set by hand. While searching, the ones that
    /// match come first, also a name of its own on another hub.
    pub fn also(self, device: &Device, query: &str) -> Vec<&'a str> {
        let is_match = |name: &str| !query.is_empty() && name.contains(query);
        let mut names: Vec<(&str, bool)> = Vec::new();
        for (entry, _) in self.entries(device) {
            let name = entry.name.as_str();
            let is_new =
                name != device.name.as_str() && names.iter().all(|(known, _)| *known != name);
            if is_new && (entry.is_manual() || is_match(name)) {
                names.push((name, is_match(name)));
            }
        }
        names.sort_by_key(|(_, is_match)| !is_match);
        names.into_iter().map(|(name, _)| name).collect()
    }

    /// Whether a name set by hand holds `query`; its own are on its addresses.
    pub fn matches(self, device: &Device, query: &str) -> bool {
        self.entries(device)
            .iter()
            .any(|(entry, _)| entry.name.as_str().contains(query))
    }

    /// The name the tray copies for the device: the first one.
    pub fn first(self, device: &Device) -> Option<String> {
        let first = self.entries(device).into_iter().next();
        first.map(|(_, shown)| shown)
    }

    /// The name this device has at `address` on the hub `hub`.
    pub fn own(self, hub: ProfileId, address: Ipv4Addr) -> Option<String> {
        self.list
            .entries
            .iter()
            .find(|entry| {
                entry.active && !entry.is_manual() && entry.hub == hub && entry.address == address
            })
            .map(|entry| self.shown(entry))
    }

    pub fn page(self, device: &Device) -> DeviceNames {
        let entries = self.entries(device);
        if entries.is_empty() {
            return DeviceNames::None;
        }
        let has_one_name = device
            .addresses
            .iter()
            .all(|place| *place.peer.name() == device.name);
        let first = device.addresses.first().map(|place| place.address);
        let intro = match first
            .filter(|_| device.addresses.len() > 1 && entries.iter().all(|(entry, _)| entry.short))
        {
            Some(address) => strings::peer_names_lead_to(&address.to_string()),
            None => strings::PEER_NAMES_USE.to_owned(),
        };
        let rows = entries
            .into_iter()
            .map(|(entry, name)| PeerNameRow {
                note: self.note(entry, has_one_name),
                copy_name: strings::copy_peer_name(&name),
                name,
            })
            .collect();
        DeviceNames::Names { intro, rows }
    }

    fn note(self, entry: &NameEntry, has_one_name: bool) -> String {
        let taken_by = self
            .list
            .entries
            .iter()
            .find(|other| !entry.short && other.short && other.name == entry.name);
        match taken_by {
            Some(other) if other.is_manual() => {
                strings::peer_name_short_another(other.hub_name.as_str())
            }
            Some(other) => {
                strings::peer_name_short_elsewhere(other.peer.as_str(), other.hub_name.as_str())
            }
            None if entry.is_manual() => strings::PEER_NAME_BY_HAND.to_owned(),
            None if has_one_name => strings::PEER_NAME_OWN.to_owned(),
            None => strings::peer_name_on(entry.hub_name.as_str()),
        }
    }
}

/// Whether `entry` names the peer that `place` is.
fn is_at(entry: &NameEntry, place: &DeviceAddress) -> bool {
    entry.hub == place.hub && entry.peer == *place.peer.name()
}
