//! One read of the peers and services lists, without this device, and the rows built from it.

use std::net::Ipv4Addr;

use contract::ServiceView;
use shared::{AccessLevel, Overlay, PeerStatus, Protocol, ServiceEntry, api::PeerList};

use super::{
    levels::{self, LevelChoice},
    text::{self, LanText, Reach},
};
use crate::strings;

/// A service row's one button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    /// Copies "address:port".
    Copy,
    /// Opens a web service in the browser.
    Open,
    /// Reads the lists again for a service the last check did not reach.
    CheckAgain,
    /// No button: from the saved list, a service not reachable now, or one whose peer's
    /// address is not known.
    None,
}

/// One row of the peers list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRow {
    pub name: String,
    pub address: String,
    pub is_online: bool,
    /// "Node · Online · Local network · 1 subnet · 2 services", as [`text::wrapping_line`] has it.
    pub line: String,
    /// The row as a screen reader says it.
    pub accessible_name: String,
}

/// One announced service, in the Services view or on a peer's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRow {
    pub peer: String,
    pub name: String,
    /// "TCP 445 · Reachable".
    pub detail: String,
    /// "No answer at 09:02" for a service the last check did not reach.
    pub note: Option<String>,
    pub reach: Reach,
    pub action: ServiceAction,
    pub action_label: &'static str,
    pub action_name: String,
    /// "10.66.0.24:445", what Copy puts on the clipboard.
    pub endpoint: String,
    /// The browser link for a web service; `None` otherwise.
    pub link: Option<String>,
    pub accessible_name: String,
    /// "TCP 445": a peer may announce the same port over TCP and UDP.
    pub port: String,
    pub protocol: Protocol,
    pub port_number: u16,
    /// "Access: follows the profile", "· set by you" for this device's own level.
    pub access_line: String,
    /// The level menu's checked choice.
    pub level_choice: LevelChoice,
    /// The menu's first choice: the peer's level, named.
    pub default_choice: String,
    /// The level the peer announces, which the first choice gives.
    pub default_level: AccessLevel,
    /// This device's own level is for the selected hub alone.
    pub is_for_hub: bool,
    /// From the saved list: reachable now by its level.
    pub is_kept: bool,
}

impl ServiceRow {
    /// "Copy 10.66.0.24:445", the row menu's copy item.
    pub fn copy_label(&self) -> String {
        strings::copy_endpoint(&self.endpoint)
    }

    /// The level menu's label for a choice: the default names the peer's level.
    pub fn level_label(&self, choice: LevelChoice) -> String {
        choice
            .level()
            .map_or_else(|| self.default_choice.clone(), levels::choice)
    }

    /// The level a choice gives, mid-sentence: the first choice gives the peer's.
    pub fn level_word(&self, choice: LevelChoice) -> String {
        levels::word(choice.level().unwrap_or(self.default_level))
    }
}

/// A peer's services under its heading, "nas-04 · 10.66.0.24".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceGroup {
    pub peer: String,
    pub heading: String,
    pub rows: Vec<ServiceRow>,
}

/// The lists from one read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanSnapshot {
    /// Every other peer: online first, then by name.
    pub peers: Vec<PeerStatus>,
    /// Every service the other peers announce, in the server's order, with this device's level.
    pub services: Vec<ServiceView>,
    /// The hub's overlay, the /24 of this device's own address.
    pub overlay: Overlay,
}

impl LanSnapshot {
    /// Builds a snapshot. This device is the peer at `own`; it and its own services are left
    /// out, since "my address" and "my services" have their own places.
    pub fn new(peers: PeerList, services: Vec<ServiceView>, own: Option<Ipv4Addr>) -> Self {
        let overlay = own.map_or(Overlay::DEFAULT, Overlay::containing);
        let own_names: Vec<String> = peers
            .peers
            .iter()
            .filter(|status| Some(status.peer.address(overlay)) == own)
            .map(|status| status.peer.name().as_str().to_owned())
            .collect();
        let is_own = |name: &str| own_names.iter().any(|own| own == name);
        let mut others: Vec<PeerStatus> = peers
            .peers
            .into_iter()
            .filter(|status| !is_own(status.peer.name().as_str()))
            .collect();
        others.sort_by(|left, right| {
            text::is_online(right.presence)
                .cmp(&text::is_online(left.presence))
                .then_with(|| left.peer.name().cmp(right.peer.name()))
        });
        let services = services
            .into_iter()
            .filter(|view| !is_own(view.entry.peer.as_str()))
            .collect();
        Self {
            peers: others,
            services,
            overlay,
        }
    }

    pub fn find(&self, name: &str) -> Option<&PeerStatus> {
        self.peers
            .iter()
            .find(|status| status.peer.name().as_str() == name)
    }

    pub fn services_of<'a>(&'a self, peer: &'a str) -> impl Iterator<Item = &'a ServiceView> {
        self.services
            .iter()
            .filter(move |view| view.entry.peer.as_str() == peer)
    }

    /// A peer's row: "Node · Online · 1 subnet · 2 services" and its address, with "Local
    /// network" after "Online" where `is_local`.
    pub fn peer_row(&self, status: &PeerStatus, text: LanText<'_>, is_local: bool) -> PeerRow {
        let peer = &status.peer;
        let name = peer.name().as_str();
        let mut parts = vec![
            text::kind_name(peer.kind()).to_owned(),
            text.presence_line(status.presence),
        ];
        if is_local {
            parts.push(strings::PEER_LOCAL.to_owned());
        }
        if !peer.subnets().is_empty() {
            parts.push(text::count(
                peer.subnets().len(),
                strings::SUBNETS_ONE,
                strings::subnets_many,
            ));
        }
        let services = self.services_of(name).count();
        if services > 0 {
            parts.push(text::count(
                services,
                strings::SERVICES_ONE,
                strings::services_many,
            ));
        }
        let address = peer.address(self.overlay).to_string();
        let mut spoken = vec![name.to_owned()];
        spoken.extend(parts.iter().cloned());
        spoken.push(address.clone());
        PeerRow {
            name: name.to_owned(),
            address,
            is_online: text::is_online(status.presence),
            line: text::wrapping_line(&parts),
            accessible_name: spoken.join(strings::NAME_SEPARATOR),
        }
    }

    /// A service's row, with the one action its state calls for. `hub` names the selected hub
    /// where there are several.
    pub fn service_row(
        &self,
        view: &ServiceView,
        text: LanText<'_>,
        hub: Option<&str>,
    ) -> ServiceRow {
        let entry = &view.entry;
        let service = &entry.service;
        let name = service.name.as_str();
        let address = self.address_of(entry);
        let endpoint = text::endpoint(&address, service.port.get());
        let reach = Reach::of(entry.reachability);
        let link = text::web_link(service, &address);
        let action = if reach == Reach::Unreachable {
            ServiceAction::CheckAgain
        } else if link.is_some() {
            ServiceAction::Open
        } else {
            ServiceAction::Copy
        };
        let (action_label, action_name) = match action {
            ServiceAction::CheckAgain => {
                (strings::ACTION_CHECK_AGAIN, strings::check_again_name(name))
            }
            ServiceAction::Open => (strings::ACTION_OPEN, strings::open_service_name(name)),
            ServiceAction::Copy | ServiceAction::None => {
                (strings::ACTION_COPY, strings::copy_endpoint(&endpoint))
            }
        };
        let port = text::port(service.protocol, service.port.get());
        let state = reach.name();
        let note = text.reach_note(entry.reachability);
        let access = levels::access_line(view, hub);
        let mut spoken = vec![name, port.as_str(), state];
        spoken.extend(note.as_deref());
        spoken.push(&access);
        ServiceRow {
            peer: entry.peer.as_str().to_owned(),
            name: name.to_owned(),
            detail: [port.as_str(), state].join(strings::LINE_SEPARATOR),
            accessible_name: spoken.join(strings::NAME_SEPARATOR),
            note,
            reach,
            action,
            action_label,
            action_name,
            endpoint,
            link,
            port,
            protocol: service.protocol,
            port_number: service.port.get(),
            level_choice: levels::choice_of(view),
            default_choice: levels::default_choice(view),
            default_level: view.announced_level(),
            is_for_hub: view.local_level_for_profile,
            access_line: access,
            is_kept: false,
        }
    }

    /// A service's row from the list saved at the last sync, while off or in the Internet
    /// profile: whether its level keeps it reachable now, and Copy only then, and only with its
    /// peer's address known.
    pub fn saved_row(&self, view: &ServiceView, off: bool, hub: Option<&str>) -> ServiceRow {
        let entry = &view.entry;
        let service = &entry.service;
        let name = service.name.as_str();
        let address = self.address_of(entry);
        let endpoint = text::endpoint(&address, service.port.get());
        let kept = levels::reaches(view.effective_level(), off);
        let port = text::port(service.protocol, service.port.get());
        let not_now = if off {
            strings::service_not_while_off()
        } else {
            strings::SERVICE_NOT_IN_PROFILE.to_owned()
        };
        let state = if kept {
            strings::SERVICE_KEPT
        } else {
            &not_now
        };
        let access = levels::access_line(view, hub);
        let action = if kept && !address.is_empty() {
            ServiceAction::Copy
        } else {
            ServiceAction::None
        };
        ServiceRow {
            peer: entry.peer.as_str().to_owned(),
            name: name.to_owned(),
            detail: [port.as_str(), state].join(strings::LINE_SEPARATOR),
            accessible_name: [name, port.as_str(), state, access.as_str()]
                .join(strings::NAME_SEPARATOR),
            note: None,
            reach: if kept {
                Reach::Reachable
            } else {
                Reach::NotChecked
            },
            action,
            action_label: strings::ACTION_COPY,
            action_name: strings::copy_endpoint(&endpoint),
            endpoint,
            link: None,
            port,
            protocol: service.protocol,
            port_number: service.port.get(),
            level_choice: levels::choice_of(view),
            default_choice: levels::default_choice(view),
            default_level: view.announced_level(),
            is_for_hub: view.local_level_for_profile,
            access_line: access,
            is_kept: kept,
        }
    }

    /// The peer's overlay address, empty when the snapshot does not hold the peer.
    fn address_of(&self, entry: &ServiceEntry) -> String {
        self.find(entry.peer.as_str())
            .map(|status| status.peer.address(self.overlay).to_string())
            .unwrap_or_default()
    }
}
