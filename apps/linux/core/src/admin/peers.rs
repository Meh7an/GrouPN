//! Admin's Peers and Bundles pages (design/screens/ScreenAdmin.dc.html): every peer, the Add a
//! Peer and Move dialogs, and the checks they make before anything is signed.

use shared::{DeviceKind, HostNumber, Ipv4Network, Overlay, Peer, PeerName, PeerStatus};

use crate::{
    address,
    lan::{peer_names::also_line, text::kind_name},
    strings,
};

/// A peer on the admin lists, this device included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminPeerRow {
    pub name: String,
    pub kind: DeviceKind,
    pub host: HostNumber,
    /// The hub's overlay, which the address is in.
    pub overlay: Overlay,
    /// "192.168.50.0/24, 10.1.0.0/16"; empty for a peer that routes none.
    pub subnets: String,
    /// The names an admin gave it besides its own, in their order.
    pub names: Vec<PeerName>,
    /// A phone that runs GrouPN's Android app: its bundle is also shown as a code to scan.
    pub groupn_app: bool,
}

impl AdminPeerRow {
    /// The row of a peer in the hub's `overlay`, with the names the hub has for it.
    pub fn from_status(status: &PeerStatus, names: Vec<PeerName>, overlay: Overlay) -> Self {
        let peer = &status.peer;
        Self {
            names,
            name: peer.name().to_string(),
            kind: peer.kind(),
            host: peer.host(),
            overlay,
            subnets: peer
                .subnets()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            groupn_app: peer.is_groupn_phone(),
        }
    }

    pub fn address(&self) -> String {
        self.host.address(self.overlay).to_string()
    }

    pub fn kind_label(&self) -> &'static str {
        if self.groupn_app {
            return strings::KIND_ANDROID_PHONE;
        }
        kind_name(self.kind)
    }

    /// "10.66.0.24 · 192.168.50.0/24", the row's second line.
    pub fn detail(&self) -> String {
        if self.subnets.is_empty() {
            self.address()
        } else {
            format!("{} · {}", self.address(), self.subnets)
        }
    }

    /// "Also bank, files", the row's last line; `None` for a peer with its own name only.
    pub fn also(&self) -> Option<String> {
        let names: Vec<&str> = self.names.iter().map(PeerName::as_str).collect();
        also_line(&names)
    }

    pub fn accessible_name(&self) -> String {
        strings::admin_peer_row_name(
            &self.name,
            self.also().as_deref(),
            self.kind_label(),
            &self.detail(),
        )
    }

    /// The Revoke confirmation's text, with what happens to the names it was given.
    pub fn revoke_body(&self) -> String {
        let body = strings::admin_revoke_body(&self.name);
        if self.names.is_empty() {
            return body;
        }
        let names: Vec<&str> = self.names.iter().map(PeerName::as_str).collect();
        format!("{body} {}", strings::admin_revoke_names(&names))
    }
}

/// A host number field with the server's free numbers as suggestions. A number another peer
/// holds is not refused here: the server names that peer when it refuses it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostField {
    input: String,
    current: Option<HostNumber>,
    free: Vec<HostNumber>,
    /// The server's refusal of the number; cleared once the number changes.
    refused: Option<String>,
}

impl HostField {
    /// A field for a peer at `current`, which it refuses as no move; `None` for a new peer.
    pub fn new(current: Option<HostNumber>) -> Self {
        Self {
            current,
            ..Self::default()
        }
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn set_input(&mut self, input: &str) {
        if self.input != input {
            input.clone_into(&mut self.input);
            self.refused = None;
        }
    }

    /// The number to use; `None` while the field is empty or not valid.
    pub fn host(&self) -> Option<HostNumber> {
        address::parse_host(&self.input).filter(|host| Some(*host) != self.current)
    }

    /// Why the number cannot be used; `None` while it can or the field is empty.
    pub fn error(&self) -> Option<String> {
        if self.input.trim().is_empty() {
            return None;
        }
        match address::parse_host(&self.input) {
            None => Some(strings::ADDRESS_NOT_A_NUMBER.to_owned()),
            Some(host) if Some(host) == self.current => {
                Some(strings::ADMIN_MOVE_SAME_ADDRESS.to_owned())
            }
            Some(_) => self.refused.clone(),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.host().is_some() && self.error().is_none()
    }

    /// Free numbers that start with what is typed.
    pub fn suggestions(&self) -> Vec<String> {
        address::suggest(&self.free, &self.input)
    }

    /// Takes the server's free numbers; with `fill_lowest`, an empty field gets the lowest one.
    pub fn set_free(&mut self, free: Vec<HostNumber>, fill_lowest: bool) {
        if fill_lowest
            && self.input.is_empty()
            && let Some(lowest) = free.iter().min()
        {
            self.input = lowest.get().to_string();
        }
        self.free = free;
    }

    pub(super) fn refuse(&mut self, reason: String) {
        self.refused = Some(reason);
    }
}

/// The Add a Peer dialog: a name, a kind, an address from the free ones and, for a node, the
/// real subnets it routes. Everything the agent would refuse as malformed is checked here first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddPeerForm {
    name: String,
    kind: DeviceKind,
    subnets: String,
    pub host: HostField,
    /// The server's refusal of the name; cleared once the name changes.
    name_refused: Option<String>,
    /// The server's refusal of the rest, or a failed read of the free addresses.
    pub(super) error: Option<String>,
    pub(super) busy: bool,
    /// The hub's overlay, which no subnet may overlap.
    overlay: Overlay,
}

impl AddPeerForm {
    /// An empty form for a peer on the hub's `overlay`.
    pub fn new(overlay: Overlay) -> Self {
        Self {
            name: String::new(),
            kind: DeviceKind::Node,
            subnets: String::new(),
            host: HostField::new(None),
            name_refused: None,
            error: None,
            busy: false,
            overlay,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn overlay(&self) -> Overlay {
        self.overlay
    }

    pub fn set_name(&mut self, name: &str) {
        if self.name != name {
            name.clone_into(&mut self.name);
            self.name_refused = None;
        }
    }

    pub fn kind(&self) -> DeviceKind {
        self.kind
    }

    pub fn set_kind(&mut self, kind: DeviceKind) {
        self.kind = kind;
    }

    pub fn is_node(&self) -> bool {
        self.kind == DeviceKind::Node
    }

    pub fn subnets(&self) -> &str {
        &self.subnets
    }

    pub fn set_subnets(&mut self, subnets: &str) {
        subnets.clone_into(&mut self.subnets);
    }

    pub fn name_error(&self) -> Option<String> {
        if self.name.is_empty() {
            return None;
        }
        match self.name.parse::<PeerName>() {
            Ok(_) => self.name_refused.clone(),
            Err(_) => Some(strings::ADMIN_NAME_INVALID.to_owned()),
        }
    }

    /// A phone's subnets are ignored, so only a node's are checked.
    pub fn subnets_error(&self) -> Option<String> {
        if !self.is_node() {
            return None;
        }
        check_subnets(&split_subnets(&self.subnets), self.overlay).err()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn can_add(&self) -> bool {
        self.to_peer().is_some()
    }

    /// The peer to add; `None` while a field is empty or not valid, or a change is in flight.
    pub fn to_peer(&self) -> Option<Peer> {
        if self.busy || self.name_error().is_some() || !self.host.is_valid() {
            return None;
        }
        let name = self.name.parse().ok()?;
        let host = self.host.host()?;
        let subnets = if self.is_node() {
            check_subnets(&split_subnets(&self.subnets), self.overlay).ok()?
        } else {
            Vec::new()
        };
        Peer::new(name, self.kind, host, subnets).ok()
    }

    pub(super) fn refuse_name(&mut self, reason: String) {
        self.name_refused = Some(reason);
    }
}

/// The Move dialog: a peer and the number to move it to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveForm {
    pub row: AdminPeerRow,
    pub host: HostField,
    pub(super) error: Option<String>,
    pub(super) busy: bool,
}

impl MoveForm {
    pub fn new(row: AdminPeerRow) -> Self {
        let host = HostField::new(Some(row.host));
        Self {
            row,
            host,
            error: None,
            busy: false,
        }
    }

    pub fn title(&self) -> String {
        strings::admin_move_title(&self.row.name)
    }

    pub fn intro(&self) -> String {
        strings::admin_move_intro(&self.row.name, &self.row.address())
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn can_move(&self) -> bool {
        !self.busy && self.host.is_valid()
    }
}

/// Splits a node's subnets at commas, semicolons and spaces.
pub fn split_subnets(text: &str) -> Vec<&str> {
    text.split([',', ';', ' '])
        .filter(|part| !part.is_empty())
        .collect()
}

/// Each subnet is a network address with its prefix, outside the hub's `overlay`, listed once.
///
/// # Errors
/// The first subnet that is not, worded for the field.
pub fn check_subnets(subnets: &[&str], overlay: Overlay) -> Result<Vec<Ipv4Network>, String> {
    let overlay = overlay.network();
    let mut checked: Vec<Ipv4Network> = Vec::with_capacity(subnets.len());
    for &text in subnets {
        let network = text
            .parse::<Ipv4Network>()
            .map_err(|_| strings::admin_subnet_invalid(text))?;
        if network.overlaps(&overlay) {
            return Err(strings::admin_subnet_in_overlay(text));
        }
        if checked.contains(&network) {
            return Err(strings::admin_subnet_twice(text));
        }
        checked.push(network);
    }
    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    #[test]
    fn test_names_and_subnets_are_checked_before_anything_is_sent() {
        let mut form = AddPeerForm::new(Overlay::DEFAULT);
        for (name, valid) in [
            ("desk-02", true),
            ("Desk-02", false),
            ("-desk", false),
            (&"a".repeat(64), false),
        ] {
            form.set_name(name);
            assert_eq!(form.name_error().is_none(), valid, "{name}");
        }

        let overlay = Overlay::DEFAULT;
        assert!(check_subnets(&["192.168.50.0/24", "10.1.0.0/16"], overlay).is_ok());
        for (subnets, why) in [
            (vec!["192.168.50.1/24"], "host bits set"),
            (vec!["192.168.050.0/24"], "a leading zero"),
            (vec!["192.168.50.0/024"], "a leading zero"),
            (vec!["192.168.50.0/33"], "too long a prefix"),
            (vec!["10.66.0.0/16"], "holds the overlay"),
            (vec!["10.0.0.0/8"], "holds the overlay"),
            (vec!["192.168.50.0/24", "192.168.50.0/24"], "listed twice"),
        ] {
            assert!(check_subnets(&subnets, overlay).is_err(), "{why}");
        }
        assert_eq!(
            check_subnets(&["10.66.0.0/16"], overlay),
            Err("10.66.0.0/16 overlaps the VPN's own addresses.".to_owned())
        );
        let own: Overlay = "10.67.0.0/24".parse().unwrap();
        assert!(check_subnets(&["10.66.0.0/24"], own).is_ok());
        assert!(check_subnets(&["10.67.0.128/25"], own).is_err());
        assert_eq!(split_subnets("a, b;c  d"), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn test_a_phones_subnets_are_ignored() {
        let mut form = AddPeerForm::new(Overlay::DEFAULT);
        form.set_subnets("not a subnet");
        assert!(form.subnets_error().is_some());
        form.set_kind(DeviceKind::App);
        form.set_name("phone-06");
        form.host.set_input("40");

        assert!(form.can_add(), "a phone's subnets are ignored");
        let peer = form.to_peer().unwrap();
        assert!(peer.subnets().is_empty());
        assert_eq!(peer.kind(), DeviceKind::App);
    }

    #[test]
    fn test_host_field_fills_the_lowest_and_refuses_the_current() {
        let mut field = HostField::new(None);
        field.set_free(vec![host(30), host(2), host(31)], true);
        assert_eq!(field.input(), "2");
        field.set_input("3");
        assert_eq!(field.suggestions(), vec!["30", "31"]);
        field.set_input("x");
        assert_eq!(
            field.error().as_deref(),
            Some(strings::ADDRESS_NOT_A_NUMBER)
        );
        assert!(!field.is_valid());

        let mut moving = HostField::new(Some(host(24)));
        moving.set_input("24");
        assert_eq!(
            moving.error().as_deref(),
            Some(strings::ADMIN_MOVE_SAME_ADDRESS)
        );
        assert_eq!(moving.host(), None);
        moving.set_input("31");
        moving.refuse("taken".to_owned());
        assert_eq!(moving.error().as_deref(), Some("taken"));
        moving.set_input("32");
        assert_eq!(moving.error(), None);
        assert_eq!(moving.host(), Some(host(32)));
    }
}
