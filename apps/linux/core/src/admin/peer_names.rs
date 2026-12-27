//! The Names dialog of a peer in Admin (design/screens/ScreenPeerNamesEdit.dc.html): the names
//! an admin gives it besides its own. A name is checked as it is added, Save signs the whole list
//! once, and the hub decides in the end.

use shared::{
    AdminAction, PeerName,
    api::{ApiError, MAX_MANUAL_NAMES},
    peer_names::is_reserved,
};

use super::peers::AdminPeerRow;
use crate::strings;

/// A name in the dialog's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditedName {
    pub name: String,
    /// Why the hub refused it; `None` while it may be saved.
    pub error: Option<String>,
}

/// The dialog's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamesForm {
    peer: PeerName,
    hub: String,
    /// The names the hub has for the peer.
    before: Vec<PeerName>,
    names: Vec<PeerName>,
    input: String,
    input_error: Option<String>,
    /// The name in the list that the hub refused, since another peer has it.
    refused: Option<PeerName>,
    /// The hub's peers with their names, to say who has one.
    peers: Vec<AdminPeerRow>,
    error: Option<String>,
    /// The hub's list is being read, so nothing is added, removed or saved yet.
    reading: bool,
    saving: bool,
    announcement: Option<String>,
}

impl NamesForm {
    /// The dialog for the peer of `row` on `hub`, before the hub's list was read again.
    pub fn new(row: &AdminPeerRow, hub: &str, peers: &[AdminPeerRow]) -> Option<Self> {
        Some(Self {
            peer: row.name.parse().ok()?,
            hub: hub.to_owned(),
            before: row.names.clone(),
            names: row.names.clone(),
            input: String::new(),
            input_error: None,
            refused: None,
            peers: peers.to_vec(),
            error: None,
            reading: true,
            saving: false,
            announcement: None,
        })
    }

    pub fn title(&self) -> String {
        strings::admin_names_title(self.peer.as_str())
    }

    pub fn intro(&self) -> String {
        strings::admin_names_intro(&self.hub, self.peer.as_str())
    }

    /// Stands in place of the list while it is empty.
    pub fn none_text(&self) -> String {
        strings::admin_names_none(self.peer.as_str())
    }

    pub fn names(&self) -> Vec<EditedName> {
        self.names
            .iter()
            .map(|name| EditedName {
                name: name.to_string(),
                error: (self.refused.as_ref() == Some(name)).then(|| match self.owner(name) {
                    Some(peer) => strings::admin_name_lost(name.as_str(), peer),
                    None => strings::error_name_taken(name.as_str()),
                }),
            })
            .collect()
    }

    /// "3 of 8", beside the field.
    pub fn count(&self) -> String {
        strings::admin_names_count(self.names.len(), MAX_MANUAL_NAMES)
    }

    /// The sentence in place of the field once the peer has as many names as it can.
    pub fn limit(&self) -> Option<String> {
        (self.names.len() >= MAX_MANUAL_NAMES).then(|| strings::admin_names_limit(MAX_MANUAL_NAMES))
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn set_input(&mut self, input: &str) {
        if self.input != input {
            input.clone_into(&mut self.input);
            self.input_error = None;
        }
    }

    /// Why the typed name was not added; cleared once it changes.
    pub fn input_error(&self) -> Option<&str> {
        self.input_error.as_deref()
    }

    /// Why the list was not read or saved, above it.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// The line over the buttons: what Save does, or that it is on its way.
    pub fn note(&self) -> &'static str {
        if self.saving {
            strings::ADMIN_NAMES_SAVING
        } else {
            strings::ADMIN_SIGNS_NOTE
        }
    }

    /// Whether names may be added and removed now.
    pub fn can_edit(&self) -> bool {
        !self.reading && !self.saving
    }

    fn has_input(&self) -> bool {
        self.limit().is_none() && !self.input.trim().is_empty()
    }

    pub fn can_add(&self) -> bool {
        self.can_edit() && self.has_input() && self.input_error.is_none()
    }

    /// Something changed, a typed name included, and nothing in the list or the field is wrong.
    pub fn can_save(&self) -> bool {
        self.can_edit()
            && self.input_error.is_none()
            && self.refused.is_none()
            && (self.has_input() || self.is_changed())
    }

    fn is_changed(&self) -> bool {
        self.names.len() != self.before.len()
            || self.names.iter().any(|name| !self.before.contains(name))
    }

    /// Adds the typed name, or says under the field why it can't be one.
    pub fn add(&mut self) -> bool {
        if !self.can_add() {
            return false;
        }
        match self.check(self.input.trim()) {
            Ok(name) => {
                self.input.clear();
                self.names.push(name.clone());
                self.announcement = Some(strings::admin_name_added(name.as_str(), &self.count()));
                true
            }
            Err(reason) => {
                self.input_error = Some(reason);
                false
            }
        }
    }

    fn check(&self, text: &str) -> Result<PeerName, String> {
        let name: PeerName = text
            .parse()
            .map_err(|_| strings::ADMIN_NAME_INVALID.to_owned())?;
        if is_reserved(&name) {
            return Err(strings::admin_name_reserved(name.as_str()));
        }
        if name == self.peer || self.names.contains(&name) {
            return Err(strings::admin_name_twice(self.peer.as_str(), name.as_str()));
        }
        match self.owner(&name) {
            Some(peer) => Err(strings::error_name_used(name.as_str(), peer)),
            None => Ok(name),
        }
    }

    /// The other peer that has `name`, as its own or by hand.
    fn owner(&self, name: &PeerName) -> Option<&str> {
        owner(&self.peers, name).filter(|peer| *peer != self.peer.as_str())
    }

    pub fn remove(&mut self, name: &str) {
        if !self.can_edit() {
            return;
        }
        self.names.retain(|held| held.as_str() != name);
        if self
            .refused
            .as_ref()
            .is_some_and(|held| held.as_str() == name)
        {
            self.refused = None;
        }
    }

    /// What a screen reader hears after a name was added, once.
    pub fn take_announcement(&mut self) -> Option<String> {
        self.announcement.take()
    }

    /// Starts to save: a name typed but not added counts as added. `None` when nothing is to be
    /// saved, or the typed name can't be one.
    pub(super) fn begin_save(&mut self) -> Option<AdminAction> {
        if !self.can_save() || (self.has_input() && !self.add()) {
            return None;
        }
        self.announcement = None;
        self.error = None;
        self.saving = true;
        Some(AdminAction::SetPeerNames {
            name: self.peer.clone(),
            names: self.names.clone(),
        })
    }

    /// Takes why nothing was saved. For a name another peer has, the hub's list is read again
    /// first, to say who: then it returns `true`, and [`Self::finish_read`] ends the save.
    pub(super) fn refuse(&mut self, refusal: Option<&ApiError>, reason: String) -> bool {
        if let Some(ApiError::NameTaken { name }) = refusal
            && self.names.contains(name)
        {
            self.refused = Some(name.clone());
            return true;
        }
        self.saving = false;
        self.error = Some(reason);
        false
    }

    /// Takes the hub's list, or why it could not be read. What was changed here stays.
    pub(super) fn finish_read(&mut self, peers: Result<&[AdminPeerRow], &str>) {
        let was_reading = std::mem::take(&mut self.reading);
        let was_changed = self.is_changed();
        // Any other read leaves a save on its way alone.
        if self.refused.is_some() {
            self.saving = false;
        }
        match peers {
            Ok(peers) => {
                self.peers = peers.to_vec();
                if let Some(row) = peers.iter().find(|row| row.name == self.peer.as_str()) {
                    self.before.clone_from(&row.names);
                    if !was_changed {
                        self.names.clone_from(&row.names);
                    }
                }
            }
            Err(reason) if was_reading => self.error = Some(reason.to_owned()),
            Err(_) => {}
        }
    }
}

/// The peer that has `name`, as its own or by hand.
pub(super) fn owner<'a>(peers: &'a [AdminPeerRow], name: &PeerName) -> Option<&'a str> {
    peers
        .iter()
        .find(|row| row.name == name.as_str() || row.names.contains(name))
        .map(|row| row.name.as_str())
}
