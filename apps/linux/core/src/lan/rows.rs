//! One read of the peers and services lists, without this device, and the rows built from it.

use std::net::Ipv4Addr;

use shared::{
    PeerStatus, ServiceEntry,
    api::{PeerList, ServiceList},
};

use super::text::{self, LanText, Reach};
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
}

/// One row of the peers list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRow {
    pub name: String,
    pub address: String,
    pub is_online: bool,
    /// "Node · Online · 1 subnet · 2 services".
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
}

impl ServiceRow {
    /// "Copy 10.66.0.24:445", the row menu's copy item.
    pub fn copy_label(&self) -> String {
        strings::copy_endpoint(&self.endpoint)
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
    /// Every service the other peers announce, in the server's order.
    pub services: Vec<ServiceEntry>,
}

impl LanSnapshot {
    /// Builds a snapshot. This device is the peer at `own`; it and its own services are left
    /// out, since "my address" and "my services" have their own places.
    pub fn new(peers: PeerList, services: ServiceList, own: Option<Ipv4Addr>) -> Self {
        let own_names: Vec<String> = peers
            .peers
            .iter()
            .filter(|status| Some(status.peer.address()) == own)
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
            .services
            .into_iter()
            .filter(|entry| !is_own(entry.peer.as_str()))
            .collect();
        Self {
            peers: others,
            services,
        }
    }

    pub fn find(&self, name: &str) -> Option<&PeerStatus> {
        self.peers
            .iter()
            .find(|status| status.peer.name().as_str() == name)
    }

    pub fn services_of<'a>(&'a self, peer: &'a str) -> impl Iterator<Item = &'a ServiceEntry> {
        self.services
            .iter()
            .filter(move |entry| entry.peer.as_str() == peer)
    }

    /// A peer's row: "Node · Online · 1 subnet · 2 services" and its address.
    pub fn peer_row(&self, status: &PeerStatus, text: LanText<'_>) -> PeerRow {
        let peer = &status.peer;
        let name = peer.name().as_str();
        let mut parts = vec![
            text::kind_name(peer.kind()).to_owned(),
            text.presence_line(status.presence),
        ];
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
        let address = peer.address().to_string();
        let mut spoken = vec![name.to_owned()];
        spoken.extend(parts.iter().cloned());
        spoken.push(address.clone());
        PeerRow {
            name: name.to_owned(),
            address,
            is_online: text::is_online(status.presence),
            line: parts.join(strings::LINE_SEPARATOR),
            accessible_name: spoken.join(strings::NAME_SEPARATOR),
        }
    }

    /// A service's row, with the one action its state calls for.
    pub fn service_row(&self, entry: &ServiceEntry, text: LanText<'_>) -> ServiceRow {
        let service = &entry.service;
        let name = service.name.as_str();
        let address = self
            .find(entry.peer.as_str())
            .map(|status| status.peer.address().to_string())
            .unwrap_or_default();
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
            ServiceAction::Copy => (strings::ACTION_COPY, strings::copy_endpoint(&endpoint)),
        };
        let port = text::port(service.protocol, service.port.get());
        let state = reach.name();
        let note = text.reach_note(entry.reachability);
        let mut spoken = vec![name, port.as_str(), state];
        spoken.extend(note.as_deref());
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
        }
    }
}
