//! The Admin page (More, then Admin; design/screens/ScreenAdmin.dc.html).
//!
//! Every admin change asks the server for a challenge, has the SSH agent sign the challenge's
//! text with the unlocked key, and sends the signature back. The server answers only over the
//! overlay, so admin works only while the VPN is up in LAN or Full, and leaving that state
//! locks it. The server forgets an Unlock after 15 minutes for the audit log, so admin locks
//! then too.
//!
//! As the other models, this one never calls anything itself: the app asks what to send
//! (`begin_*`), makes the call (signed ones through `agent::Gateway::admin`), and hands the
//! answer back (`finish_*`). The lists to read next wait in [`AdminModel::take_reads`].

pub mod audit;
pub mod peer_names;
pub mod peers;
pub mod services;
pub mod settings;
pub mod ssh;

use contract::{
    Error,
    v1::{ExportedFile, QrCode},
};
use shared::{
    AdminAction, AgentStatus, ConnectionState, Overlay, PeerName, PeerStatus, Profile, ProfileId,
    Timestamp,
    api::{AdminSettings, ApiError, AuditLog, FreeAddresses, PeerList, ServiceList},
};

use self::settings::Change;
pub use self::{
    audit::{AdminClock, AuditRow},
    peer_names::{EditedName, NamesForm},
    peers::{AddPeerForm, AdminPeerRow, HostField, MoveForm},
    services::{AdminServiceRow, AdminServices, ServicesPeerRow},
    settings::{CdnForm, ServerSettings, SniForm},
    ssh::{SshAgentError, SshAgentKeys, SshKey},
};
use crate::{CallFailure, names, strings};

/// How long an Unlock lasts, as the server reads the audit log.
pub const UNLOCK_LIFETIME_SECONDS: i64 = 15 * 60;
/// How long the VPN may be out of LAN or Full before admin locks. Every add or revoke reloads
/// the hub's sing-box, which drops this device's own stream for a few seconds.
pub const RECONNECT_GRACE_SECONDS: i64 = 30;
/// The most audit lines the page asks for; the server's own default.
pub const AUDIT_LIMIT: u32 = 200;

/// What the Admin page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Admin needs the VPN up in LAN or Full.
    Unavailable,
    /// Pick a key from the SSH agent and unlock.
    Unlock,
    /// Unlocked: the list of admin areas.
    Hub,
    Peers,
    Bundles,
    Services,
    /// One peer's services, opened from Services, whose Back leads to Services.
    PeerServices,
    Settings,
    AuditLog,
}

impl Section {
    /// An area over the hub: one opened from it, or a page opened from such an area.
    pub fn is_area(self) -> bool {
        !matches!(self, Self::Unavailable | Self::Unlock | Self::Hub)
    }
}

/// A list the app should read for the Admin page now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminRead {
    /// The SSH agent's keys.
    Keys,
    /// Every peer, from the server.
    Peers,
    /// The free host numbers, for the open Add a Peer or Move dialog.
    Free,
    /// Every peer with its announced services, for the Services area.
    Services,
    /// The server settings.
    Settings,
    /// The audit log.
    Audit,
}

/// An action to sign with a key and send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminRequest {
    pub key: SshKey,
    pub action: AdminAction,
    /// The hub's overlay, in which the action's addresses are shown.
    pub overlay: Overlay,
}

/// What a signed action did, as far as the app needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminDone {
    /// A peer was added under this name.
    PeerAdded(Option<String>),
    /// The files to save: one bundle for a node or a GrouPN phone, a sing-box phone's profiles;
    /// and a GrouPN phone's bundle as a code to scan.
    BundleExported(Vec<ExportedFile>, Option<QrCode>),
    /// The server settings changed, with the root step the server needs next, if any.
    SettingsChanged(Option<String>),
    Done,
}

/// Why a signed action did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminFailure {
    /// The challenge or the signed action was refused, or the agent did not answer.
    Call(CallFailure),
    /// The SSH agent did not sign, so nothing was sent.
    NotSigned,
}

pub type AdminAnswer = Result<AdminDone, AdminFailure>;

/// How saving an exported bundle ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleSave {
    Saved,
    /// A file of that name is there already; bundles never replace one.
    Exists,
    Failed,
    Cancelled,
}

/// An exported bundle for the app to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFiles {
    pub peer: String,
    pub files: Vec<ExportedFile>,
}

/// A GrouPN phone's bundle code, ready to draw: `size` rows of `size` modules, true for dark,
/// with a light margin of [`BundleCode::QUIET_ZONE`] modules around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleCode {
    pub peer: String,
    pub size: usize,
    modules: Vec<bool>,
}

impl BundleCode {
    pub const QUIET_ZONE: usize = 4;
    /// How long the code stays up.
    pub const SHOWN_FOR: std::time::Duration = std::time::Duration::from_secs(120);

    /// `None` when the agent's code is not a square of 0 and 1 bytes.
    pub fn new(peer: &str, qr: &QrCode) -> Option<Self> {
        let size = usize::try_from(qr.size).ok()?;
        let square = size > 0 && qr.modules.len() == size * size;
        if !square || qr.modules.iter().any(|module| *module > 1) {
            return None;
        }
        Some(Self {
            peer: peer.to_owned(),
            size,
            modules: qr.modules.iter().map(|module| *module == 1).collect(),
        })
    }

    pub fn is_dark(&self, row: usize, column: usize) -> bool {
        self.modules[row * self.size + column]
    }

    pub fn title(&self) -> String {
        strings::admin_code_title(&self.peer)
    }
}

impl BundleFiles {
    /// A node's one file goes through a save dialog; a phone's profiles into a folder.
    pub fn is_single(&self) -> bool {
        self.files.len() == 1
    }
}

/// A key on the unlock page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    /// "you@laptop-07 · ed25519", or "Security key · sk-ed25519".
    pub title: String,
    /// The fingerprint, with the touch hint for a security key.
    pub detail: String,
}

impl KeyRow {
    fn new(key: &SshKey) -> Self {
        let name = match (key.comment(), key.is_security_key()) {
            ("", true) => strings::ADMIN_SECURITY_KEY,
            ("", false) => strings::ADMIN_SSH_KEY,
            (comment, _) => comment,
        };
        let kind = if key.is_security_key() {
            strings::ADMIN_KIND_SK
        } else {
            strings::ADMIN_KIND_ED25519
        };
        Self {
            title: strings::admin_key_title(name, kind),
            detail: if key.is_security_key() {
                strings::admin_key_touch(key.fingerprint())
            } else {
                key.fingerprint().to_owned()
            },
        }
    }
}

/// The Admin page's state: the lock, the section on screen, and each area's lists and dialogs.
pub struct AdminModel {
    clock: Box<dyn AdminClock>,
    reachable: bool,
    unavailable_body: &'static str,
    open: bool,
    section: Section,
    reads: Vec<AdminRead>,

    key: Option<SshKey>,
    unlocked_at: Timestamp,
    /// When the VPN left LAN or Full, while it is away.
    left_at: Option<Timestamp>,
    lock_reason: Option<String>,

    keys: Vec<SshKey>,
    selected: usize,
    loading_keys: bool,
    no_keys_text: String,
    unlock_error: Option<String>,
    unlocking: bool,

    peers: Vec<AdminPeerRow>,
    peers_error: Option<String>,
    busy: bool,
    notice: Option<String>,
    added: Option<String>,
    /// A GrouPN phone's bundle code while it is shown; it holds the phone's keys.
    code: Option<BundleCode>,
    /// The Add a Peer dialog while it is open.
    pub add_form: Option<AddPeerForm>,
    /// The Move dialog while it is open.
    pub move_form: Option<MoveForm>,
    /// The Names dialog while it is open.
    pub names_form: Option<NamesForm>,
    /// Whether the hub takes names set by hand; an older one does not. `None` before its peers
    /// were read.
    takes_names: Option<bool>,
    /// The peer the Revoke confirmation asks about while it is open.
    revoking: Option<AdminPeerRow>,

    audit: Vec<AuditRow>,
    audit_loaded: bool,
    audit_loading: bool,
    audit_error: Option<String>,

    /// The Services area and its service dialog.
    pub services: AdminServices,
    /// The Server Settings area and its dialogs.
    pub settings: ServerSettings,
    /// The hub's overlay, the /24 of this device's address in the last status.
    overlay: Overlay,
    /// The selected hub, which every action goes to.
    hub: Option<ProfileId>,
    /// Its name, where there are several hubs.
    hub_name: Option<String>,
    /// Its name, also where it is the only one.
    selected_name: Option<String>,
    /// The unlock on its way was asked of a hub that is no longer the selected one.
    unlock_is_stale: bool,
}

impl std::fmt::Debug for AdminModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminModel")
            .field("section", &self.section)
            .field("unlocked", &self.key.is_some())
            .finish_non_exhaustive()
    }
}

impl AdminModel {
    pub fn new(clock: Box<dyn AdminClock>) -> Self {
        Self {
            clock,
            reachable: false,
            unavailable_body: strings::ADMIN_NEEDS_CONNECTION,
            open: false,
            section: Section::Unavailable,
            reads: Vec::new(),
            key: None,
            unlocked_at: Timestamp::from_unix_seconds(0),
            left_at: None,
            lock_reason: None,
            keys: Vec::new(),
            selected: 0,
            loading_keys: false,
            no_keys_text: strings::ADMIN_NO_KEYS.to_owned(),
            unlock_error: None,
            unlocking: false,
            peers: Vec::new(),
            peers_error: None,
            busy: false,
            notice: None,
            added: None,
            code: None,
            add_form: None,
            move_form: None,
            names_form: None,
            takes_names: None,
            revoking: None,
            audit: Vec::new(),
            audit_loaded: false,
            audit_loading: false,
            audit_error: None,
            services: AdminServices::default(),
            settings: ServerSettings::default(),
            overlay: Overlay::DEFAULT,
            hub: None,
            hub_name: None,
            selected_name: None,
            unlock_is_stale: false,
        }
    }

    // What the page shows

    pub fn section(&self) -> Section {
        self.section
    }

    /// The page's heading for its section.
    pub fn title(&self) -> String {
        match self.section {
            Section::Unavailable | Section::Unlock => strings::ADMIN_UNLOCK_TITLE.to_owned(),
            Section::Hub => self
                .hub_name()
                .map_or_else(|| strings::ADMIN_TITLE.to_owned(), strings::admin_title_for),
            Section::Peers => strings::ADMIN_PEERS_TITLE.to_owned(),
            Section::Bundles => strings::ADMIN_BUNDLES_TITLE.to_owned(),
            Section::Services | Section::PeerServices => self.services.title(),
            Section::Settings => strings::ADMIN_SETTINGS_TITLE.to_owned(),
            Section::AuditLog => strings::ADMIN_AUDIT_TITLE.to_owned(),
        }
    }

    /// The selected hub's name, which the page shows beside a way to change it; `None` with one
    /// hub.
    pub fn hub_name(&self) -> Option<&str> {
        self.hub_name.as_deref()
    }

    pub fn unavailable_body(&self) -> &'static str {
        self.unavailable_body
    }

    pub fn is_unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// The lists to read now, which the app reads after each change.
    pub fn take_reads(&mut self) -> Vec<AdminRead> {
        std::mem::take(&mut self.reads)
    }

    // The unlock page

    pub fn keys(&self) -> Vec<KeyRow> {
        self.keys.iter().map(KeyRow::new).collect()
    }

    pub fn selected_key(&self) -> Option<usize> {
        (self.selected < self.keys.len()).then_some(self.selected)
    }

    pub fn select_key(&mut self, index: usize) {
        if index < self.keys.len() && !self.unlocking {
            self.selected = index;
        }
    }

    pub fn is_loading_keys(&self) -> bool {
        self.loading_keys
    }

    /// The agent answered with no usable key, or no agent answered.
    pub fn has_no_keys(&self) -> bool {
        !self.loading_keys && self.keys.is_empty()
    }

    /// Why no keys show: no agent, an empty agent, or one with no key the server accepts.
    pub fn no_keys_text(&self) -> &str {
        &self.no_keys_text
    }

    pub fn unlock_error(&self) -> Option<&str> {
        self.unlock_error.as_deref()
    }

    pub fn is_unlocking(&self) -> bool {
        self.unlocking
    }

    pub fn can_unlock(&self) -> bool {
        self.section == Section::Unlock && self.selected_key().is_some() && !self.unlocking
    }

    /// "Touch the key when it blinks" while a security key signs.
    pub fn signing_hint(&self) -> Option<&'static str> {
        let security = self
            .keys
            .get(self.selected)
            .is_some_and(SshKey::is_security_key);
        (self.unlocking && security).then_some(strings::ADMIN_TOUCH_KEY)
    }

    /// "Unlocked as you@laptop-07. Each change asks your key to sign."
    pub fn unlocked_as(&self) -> String {
        self.key.as_ref().map_or_else(String::new, |key| {
            let name = if key.comment().is_empty() {
                key.fingerprint()
            } else {
                key.comment()
            };
            strings::admin_unlocked_as(name)
        })
    }

    // The hub, peers and bundles

    pub fn hub_peers_detail(&self) -> String {
        strings::admin_hub_peers_detail(self.peers.len())
    }

    pub fn peers(&self) -> &[AdminPeerRow] {
        &self.peers
    }

    pub fn peers_error(&self) -> Option<&str> {
        self.peers_error.as_deref()
    }

    /// What the last change did, such as "Revoked laptop-02".
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The peer just added, whose bundle the page offers.
    pub fn added(&self) -> Option<&str> {
        self.added.as_deref()
    }

    pub fn added_notice(&self) -> Option<String> {
        self.added.as_deref().map(strings::admin_added_save_bundle)
    }

    /// No change is in flight, so another may start.
    pub fn can_change(&self) -> bool {
        !self.busy
    }

    pub fn revoking(&self) -> Option<&AdminPeerRow> {
        self.revoking.as_ref()
    }

    // The audit log

    pub fn audit(&self) -> &[AuditRow] {
        &self.audit
    }

    pub fn audit_error(&self) -> Option<&str> {
        self.audit_error.as_deref()
    }

    pub fn is_audit_loading(&self) -> bool {
        self.audit_loading
    }

    pub fn is_audit_empty(&self) -> bool {
        self.audit_loaded && self.audit.is_empty() && self.audit_error.is_none()
    }

    // The agent's state and the shell's moves

    /// Takes a status from the agent's stream.
    pub fn apply(&mut self, status: &AgentStatus) {
        self.follow_hub(status);
        if let Some(address) = status.address {
            self.overlay = Overlay::containing(address);
        }
        let (connected, internet) = match &status.connection {
            ConnectionState::Connected { selection, .. } => {
                (true, selection.profile == Profile::Internet)
            }
            _ => (false, false),
        };
        let body = if internet {
            strings::ADMIN_NEEDS_LAN
        } else {
            strings::ADMIN_NEEDS_CONNECTION
        };
        self.set_reachable(connected && !internet, body);
    }

    /// Another selected hub has its own admins, peers and settings: admin locks at once and
    /// forgets what it read from the one before.
    fn follow_hub(&mut self, status: &AgentStatus) {
        let selected = status.profiles.iter().find(|hub| hub.selected);
        self.hub_name = selected
            .filter(|_| status.profiles.len() > 1)
            .map(|hub| hub.name.to_string());
        self.selected_name = selected.map(|hub| hub.name.to_string());
        let hub = selected.map(|hub| hub.id);
        if hub == self.hub {
            return;
        }
        let is_first = self.hub.is_none();
        self.hub = hub;
        if is_first {
            return;
        }
        self.unlock_is_stale = self.unlocking;
        self.close_dialogs();
        self.takes_names = None;
        self.peers.clear();
        self.peers_error = None;
        self.notice = None;
        self.added = None;
        self.code = None;
        self.audit.clear();
        self.audit_loaded = false;
        self.audit_error = None;
        self.services = AdminServices::default();
        self.settings = ServerSettings::default();
        if self.key.is_some() {
            self.lock_with(Some(strings::ADMIN_LOCKED_HUB.to_owned()));
        }
    }

    /// The agent stopped answering.
    pub fn set_unreachable(&mut self) {
        self.set_reachable(false, strings::ADMIN_NEEDS_CONNECTION);
        self.close();
    }

    /// The shell opened the page: the hub when unlocked, else the unlock page.
    pub fn open(&mut self) {
        self.open = true;
        if !self.reachable {
            self.section = Section::Unavailable;
        } else if self.check_expiry() {
            self.section = Section::Hub;
            self.want(AdminRead::Peers);
        } else {
            self.show_unlock();
        }
    }

    /// The shell left the page; admin stays unlocked until it locks.
    pub fn close(&mut self) {
        self.open = false;
        self.reads.clear();
        self.close_dialogs();
    }

    /// Back leads from a peer's services to Services, and from an area to the hub; `false`
    /// when there is no area open, so Back leaves the page.
    pub fn back(&mut self) -> bool {
        if !self.section.is_area() {
            return false;
        }
        self.close_dialogs();
        if self.check_expiry() {
            self.section = if self.section == Section::PeerServices {
                self.services.close();
                Section::Services
            } else {
                Section::Hub
            };
        }
        true
    }

    /// Refresh (Ctrl+R, F5): the list the section shows.
    pub fn refresh(&self) -> Option<AdminRead> {
        match self.section {
            Section::Unlock => Some(AdminRead::Keys),
            Section::Hub | Section::Peers | Section::Bundles => Some(AdminRead::Peers),
            Section::Services | Section::PeerServices => Some(AdminRead::Services),
            Section::Settings => Some(AdminRead::Settings),
            Section::AuditLog => Some(AdminRead::Audit),
            Section::Unavailable => None,
        }
    }

    /// Opens an area from the hub.
    pub fn open_section(&mut self, section: Section) {
        if !section.is_area() || section == Section::PeerServices || !self.check_expiry() {
            return;
        }
        self.section = section;
        let read = match section {
            Section::Services => {
                self.services.show_list();
                AdminRead::Services
            }
            Section::Settings => {
                self.settings.show();
                AdminRead::Settings
            }
            Section::AuditLog => AdminRead::Audit,
            _ => AdminRead::Peers,
        };
        self.want(read);
    }

    /// Opens a peer's services from the Services area.
    pub fn open_peer_services(&mut self, name: &str) {
        if self.section == Section::Services && self.check_expiry() && self.services.open(name) {
            self.section = Section::PeerServices;
        }
    }

    // Keys and the lock

    pub fn begin_load_keys(&mut self) -> bool {
        if self.section != Section::Unlock {
            return false;
        }
        self.loading_keys = true;
        true
    }

    pub fn finish_load_keys(&mut self, answer: Result<SshAgentKeys, SshAgentError>) {
        self.loading_keys = false;
        let picked = self.keys.get(self.selected).cloned();
        match answer {
            Ok(found) => {
                self.no_keys_text = if found.others > 0 {
                    strings::admin_no_usable_keys(found.others)
                } else {
                    strings::ADMIN_NO_KEYS.to_owned()
                };
                self.keys = found.usable;
            }
            Err(error) => {
                self.no_keys_text = if error == SshAgentError::Unavailable {
                    strings::ADMIN_NO_AGENT
                } else {
                    strings::ADMIN_NO_KEYS
                }
                .to_owned();
                self.keys.clear();
            }
        }
        self.selected = picked
            .and_then(|key| self.keys.iter().position(|found| *found == key))
            .unwrap_or(0);
    }

    /// Proves the picked key with the Unlock action.
    pub fn begin_unlock(&mut self) -> Option<AdminRequest> {
        if !self.can_unlock() {
            return None;
        }
        let key = self.keys.get(self.selected)?.clone();
        self.unlocking = true;
        self.unlock_error = None;
        Some(AdminRequest {
            key,
            action: AdminAction::Unlock,
            overlay: self.overlay,
        })
    }

    /// On success admin is unlocked with the key; a key the server does not list is refused
    /// as KeyNotAdmin.
    pub fn finish_unlock(&mut self, key: SshKey, answer: &AdminAnswer) {
        self.unlocking = false;
        if std::mem::take(&mut self.unlock_is_stale) {
            return;
        }
        match answer {
            Ok(_) => {
                self.unlocked_at = self.clock.now();
                self.left_at = None;
                self.lock_reason = None;
                self.key = Some(key);
                if self.section == Section::Unlock {
                    self.section = Section::Hub;
                    self.want(AdminRead::Peers);
                }
            }
            Err(failure) => self.unlock_error = Some(describe(failure)),
        }
    }

    /// The Lock button: no reason is given.
    pub fn lock(&mut self) {
        self.lock_with(None);
    }

    /// Locks once the Unlock is older than the server keeps it; returns whether it is unlocked.
    pub fn check_expiry(&mut self) -> bool {
        let expired = self.clock.now().seconds_since(self.unlocked_at) >= UNLOCK_LIFETIME_SECONDS;
        if self.key.is_some() && expired {
            self.lock_with(Some(strings::ADMIN_LOCKED_EXPIRED.to_owned()));
        }
        self.key.is_some()
    }

    // Peers

    pub fn begin_load_peers(&mut self) -> bool {
        self.is_unlocked() && self.reachable
    }

    pub fn finish_load_peers(&mut self, answer: Result<PeerList, CallFailure>) {
        match answer {
            Ok(list) => {
                let names_of = |status: &PeerStatus| {
                    let given = list.names.iter().flatten();
                    given
                        .filter(|given| given.host == status.peer.host())
                        .flat_map(|given| given.names.iter().cloned())
                        .collect()
                };
                let mut rows: Vec<AdminPeerRow> = list
                    .peers
                    .iter()
                    .map(|status| AdminPeerRow::from_status(status, names_of(status), self.overlay))
                    .collect();
                rows.sort_by_key(|row| row.host);
                self.takes_names = Some(list.names.is_some());
                self.peers = rows;
                self.peers_error = None;
                if let Some(form) = &mut self.names_form {
                    form.finish_read(Ok(&self.peers));
                }
            }
            Err(failure) => {
                let reason = names::describe(&failure);
                if let Some(form) = &mut self.names_form {
                    form.finish_read(Err(&reason));
                }
                self.peers_error = Some(reason);
            }
        }
    }

    /// Whether a peer's menu has Names….
    pub fn can_name_peers(&self) -> bool {
        self.takes_names == Some(true)
    }

    /// The line under the peers for a hub from before names set by hand; `None` for one that takes
    /// them, and with an agent that does not know names itself (`knows_names`).
    pub fn old_names_hub(&self, knows_names: bool) -> Option<String> {
        let hub = self.selected_name.as_deref()?;
        (knows_names && self.takes_names == Some(false)).then(|| strings::admin_names_old_hub(hub))
    }

    /// Opens Names for a peer, and reads the hub's list again for it.
    pub fn open_names(&mut self, name: &str) {
        if !self.can_change() || !self.can_name_peers() || self.section != Section::Peers {
            return;
        }
        let row = self.peers.iter().find(|row| row.name == name);
        let (Some(row), Some(hub)) = (row, &self.selected_name) else {
            return;
        };
        self.names_form = NamesForm::new(row, hub, &self.peers);
        self.want(AdminRead::Peers);
    }

    /// Signs the peer's whole list of names once, a typed one included.
    pub fn begin_save_names(&mut self) -> Option<AdminRequest> {
        if self.busy {
            return None;
        }
        let action = self.names_form.as_mut()?.begin_save()?;
        match self.request(action) {
            Ok(request) => {
                self.busy = true;
                Some(request)
            }
            Err(reason) => {
                if let Some(form) = &mut self.names_form {
                    form.refuse(None, reason);
                }
                None
            }
        }
    }

    /// On success the dialog closes. A name another peer took meanwhile is marked in the list, once
    /// the hub's list says who has it; any other refusal shows above it.
    pub fn finish_save_names(&mut self, peer: &str, answer: &AdminAnswer) {
        self.busy = false;
        self.settle(answer);
        match (answer, &mut self.names_form) {
            (Ok(_), _) => {
                self.notice = Some(strings::audit_names_changed(peer));
                self.names_form = None;
                self.want(AdminRead::Peers);
            }
            (Err(failure), Some(form)) => {
                if form.refuse(server_refusal(failure), describe(failure)) {
                    self.want(AdminRead::Peers);
                }
            }
            (Err(failure), None) => self.peers_error = Some(describe(failure)),
        }
    }

    /// Opens Add a Peer, and reads the free addresses for it.
    pub fn open_add(&mut self) {
        if self.can_change() && self.section == Section::Peers {
            self.add_form = Some(AddPeerForm::new(self.overlay));
            self.want(AdminRead::Free);
        }
    }

    /// Opens Move for a peer, and reads the free addresses for it.
    pub fn open_move(&mut self, name: &str) {
        if !self.can_change() {
            return;
        }
        if let Some(row) = self.peers.iter().find(|row| row.name == name) {
            self.move_form = Some(MoveForm::new(row.clone()));
            self.want(AdminRead::Free);
        }
    }

    /// Asks to confirm revoking a peer.
    pub fn ask_revoke(&mut self, name: &str) {
        if self.can_change() {
            self.revoking = self.peers.iter().find(|row| row.name == name).cloned();
        }
    }

    /// The Revoke confirmation closed without revoking.
    pub fn close_revoke(&mut self) {
        self.revoking = None;
    }

    /// Fills the open dialog's suggestions: Add a Peer also gets the lowest free number.
    pub fn finish_free(&mut self, answer: Result<FreeAddresses, CallFailure>) {
        let (free, error) = match answer {
            Ok(list) if list.hosts.is_empty() => {
                (Vec::new(), Some(strings::ERROR_POOL_FULL.into()))
            }
            Ok(list) => (list.hosts, None),
            Err(failure) => (Vec::new(), Some(names::describe(&failure))),
        };
        if let Some(form) = &mut self.add_form {
            form.host.set_free(free, true);
            form.error = error;
        } else if let Some(form) = &mut self.move_form {
            form.host.set_free(free, false);
            form.error = error;
        }
    }

    pub fn begin_add(&mut self) -> Option<AdminRequest> {
        let peer = self.add_form.as_ref()?.to_peer()?;
        if self.busy {
            return None;
        }
        let request = self.request(AdminAction::AddPeer { peer });
        let form = self.add_form.as_mut()?;
        match request {
            Ok(request) => {
                form.busy = true;
                form.error = None;
                self.busy = true;
                Some(request)
            }
            Err(reason) => {
                form.error = Some(reason);
                None
            }
        }
    }

    /// On success the dialog closes and the page offers the new peer's bundle; a refusal shows
    /// on the field it is about, or above the form.
    pub fn finish_add(&mut self, answer: &AdminAnswer) {
        self.busy = false;
        self.settle(answer);
        let Some(form) = &mut self.add_form else {
            return;
        };
        form.busy = false;
        match answer {
            Ok(done) => {
                let name = match done {
                    AdminDone::PeerAdded(Some(name)) => name.clone(),
                    _ => form.name().to_owned(),
                };
                self.added = Some(name);
                self.notice = None;
                self.add_form = None;
                self.want(AdminRead::Peers);
            }
            Err(failure) => {
                let reason = describe_in(failure, self.overlay);
                match server_refusal(failure) {
                    Some(ApiError::NameTaken { name }) => {
                        form.refuse_name(match peer_names::owner(&self.peers, name) {
                            Some(peer) => strings::error_name_used(name.as_str(), peer),
                            None => reason,
                        });
                    }
                    Some(ApiError::AddressTaken { .. }) => form.host.refuse(reason),
                    _ => form.error = Some(reason),
                }
            }
        }
    }

    pub fn begin_move(&mut self) -> Option<AdminRequest> {
        let form = self.move_form.as_ref()?;
        if !form.can_move() || self.busy {
            return None;
        }
        let action = AdminAction::ReaddressPeer {
            name: form.row.name.parse().ok()?,
            host: form.host.host()?,
        };
        let request = self.request(action);
        let form = self.move_form.as_mut()?;
        match request {
            Ok(request) => {
                form.busy = true;
                form.error = None;
                self.busy = true;
                Some(request)
            }
            Err(reason) => {
                form.error = Some(reason);
                None
            }
        }
    }

    pub fn finish_move(&mut self, answer: &AdminAnswer) {
        self.busy = false;
        self.settle(answer);
        let Some(form) = &mut self.move_form else {
            return;
        };
        form.busy = false;
        match answer {
            Ok(_) => {
                let address = form
                    .host
                    .host()
                    .map(|host| host.address(self.overlay).to_string())
                    .unwrap_or_default();
                self.notice = Some(strings::admin_moved(&form.row.name, &address));
                self.move_form = None;
                self.want(AdminRead::Peers);
            }
            Err(failure) => form.host.refuse(describe_in(failure, self.overlay)),
        }
    }

    /// Revokes `name` once the confirmation said so. The name comes with the answer, since the
    /// confirmation may report itself closed before its answer arrives.
    pub fn begin_revoke(&mut self, name: &str) -> Option<AdminRequest> {
        self.revoking = None;
        let name: PeerName = name.parse().ok()?;
        self.begin_change(AdminAction::RevokePeer { name })
    }

    pub fn finish_revoke(&mut self, name: &str, answer: &AdminAnswer) {
        if self.finish_change(answer) {
            self.notice = Some(strings::admin_revoked(name));
            if self.added.as_deref() == Some(name) {
                self.added = None;
            }
            self.want(AdminRead::Peers);
        }
    }

    /// Exports a peer's bundle, for the app to save.
    pub fn begin_export(&mut self, name: &str) -> Option<AdminRequest> {
        let name: PeerName = name.parse().ok()?;
        self.begin_change(AdminAction::ExportBundle { name })
    }

    /// Returns the files to save, or shows why there are none.
    pub fn finish_export(&mut self, peer: &str, answer: &AdminAnswer) -> Option<BundleFiles> {
        if !self.finish_change(answer) {
            return None;
        }
        match answer {
            Ok(AdminDone::BundleExported(files, _)) if !files.is_empty() => Some(BundleFiles {
                peer: peer.to_owned(),
                files: files.clone(),
            }),
            _ => {
                self.peers_error = Some(strings::error_refused());
                None
            }
        }
    }

    pub fn finish_save_bundle(&mut self, peer: &str, saved: BundleSave) {
        match saved {
            BundleSave::Saved => {
                self.notice = Some(strings::admin_bundle_saved(peer));
                if self.added.as_deref() == Some(peer) {
                    self.added = None;
                }
            }
            BundleSave::Exists => self.notice = Some(strings::ADMIN_BUNDLE_EXISTS.to_owned()),
            BundleSave::Failed => self.peers_error = Some(strings::ADMIN_BUNDLE_FAILED.to_owned()),
            BundleSave::Cancelled => self.notice = None,
        }
    }

    /// Shows a GrouPN phone's bundle as a code, or why there is none. Nothing is saved.
    pub fn finish_show_code(&mut self, peer: &str, answer: &AdminAnswer) {
        if !self.finish_change(answer) {
            return;
        }
        let code = match answer {
            Ok(AdminDone::BundleExported(_, Some(qr))) => BundleCode::new(peer, qr),
            _ => None,
        };
        match code {
            Some(code) => {
                self.code = Some(code);
                if self.added.as_deref() == Some(peer) {
                    self.added = None;
                }
            }
            None => self.peers_error = Some(strings::error_refused()),
        }
    }

    pub fn code(&self) -> Option<&BundleCode> {
        self.code.as_ref()
    }

    pub fn hide_code(&mut self) {
        self.code = None;
    }

    pub fn dismiss_added(&mut self) {
        self.added = None;
    }

    // The audit log

    pub fn begin_load_audit(&mut self) -> bool {
        if !self.check_expiry() {
            self.audit_error = self.lock_reason.clone();
            return false;
        }
        self.audit_loading = true;
        true
    }

    /// A refusal that admin is needed means the server's Unlock window passed, so admin
    /// locks.
    pub fn finish_load_audit(&mut self, answer: Result<AuditLog, CallFailure>) {
        self.audit_loading = false;
        match answer {
            Ok(log) => {
                self.audit = log
                    .entries
                    .iter()
                    .map(|entry| AuditRow::from_entry(entry, self.overlay, self.clock.as_ref()))
                    .collect();
                self.audit_loaded = true;
                self.audit_error = None;
            }
            Err(CallFailure::Refused(Error::Server(ApiError::AdminOnly))) => {
                self.lock_with(Some(strings::ADMIN_LOCKED_EXPIRED.to_owned()));
                self.audit_error = Some(strings::ADMIN_LOCKED_EXPIRED.to_owned());
            }
            Err(failure) => self.audit_error = Some(names::describe(&failure)),
        }
    }

    // Any peer's services

    pub fn begin_load_services(&mut self) -> bool {
        self.is_unlocked() && self.reachable
    }

    pub fn finish_load_services(&mut self, answer: Result<(PeerList, ServiceList), CallFailure>) {
        self.services.finish_load(answer, self.overlay);
    }

    /// Opens the add dialog, or the edit dialog for a service of the open peer.
    pub fn open_service_editor(&mut self, index: Option<usize>) {
        if self.can_change() && self.section == Section::PeerServices {
            self.services.open_editor(index);
        }
    }

    /// Signs the open peer's list with the dialog's service in it.
    pub fn begin_save_service(&mut self) -> Option<AdminRequest> {
        if self.busy {
            return None;
        }
        let action = self.services.save_action()?;
        self.begin_services_change(action)
    }

    /// Signs the open peer's list without the service at `index`.
    pub fn begin_remove_service(&mut self, index: usize) -> Option<AdminRequest> {
        if self.busy {
            return None;
        }
        let action = self.services.remove_action(index)?;
        self.begin_services_change(action)
    }

    /// On success the dialog closes and the lists are read again; a refusal shows on the
    /// dialog, or above the list for a remove.
    pub fn finish_services_change(&mut self, answer: &AdminAnswer) {
        self.busy = false;
        self.settle(answer);
        self.services
            .finish(answer.as_ref().map(|_| ()).map_err(describe));
        if answer.is_ok() {
            self.want(AdminRead::Services);
        }
    }

    fn begin_services_change(&mut self, action: AdminAction) -> Option<AdminRequest> {
        match self.request(action) {
            Ok(request) => {
                self.busy = true;
                self.services.start();
                Some(request)
            }
            Err(reason) => {
                self.services.refuse(reason);
                None
            }
        }
    }

    // Server settings

    /// A change can start: the settings were read, and nothing else is in flight.
    pub fn can_change_settings(&self) -> bool {
        self.can_change() && self.settings.is_loaded() && !self.settings.is_loading()
    }

    pub fn begin_load_settings(&mut self) -> bool {
        if !self.check_expiry() {
            let reason = self
                .lock_reason
                .clone()
                .unwrap_or_else(|| strings::ADMIN_LOCKED.to_owned());
            self.settings.fail_load(reason);
            return false;
        }
        self.settings.begin_load()
    }

    /// A refusal that admin is needed means the server's Unlock window passed, so admin
    /// locks, as for the audit log.
    pub fn finish_load_settings(&mut self, answer: Result<AdminSettings, CallFailure>) {
        if let Err(CallFailure::Refused(Error::Server(ApiError::AdminOnly))) = answer {
            self.lock_with(Some(strings::ADMIN_LOCKED_EXPIRED.to_owned()));
            self.settings
                .fail_load(strings::ADMIN_LOCKED_EXPIRED.to_owned());
            return;
        }
        self.settings.finish_load(answer);
    }

    pub fn open_sni(&mut self) {
        if self.can_change_settings() {
            self.settings.open_sni();
        }
    }

    pub fn open_cdn(&mut self) {
        if self.can_change_settings() {
            self.settings.open_cdn();
        }
    }

    pub fn ask_turn_off_cdn(&mut self) {
        if self.can_change_settings() {
            self.settings.ask_turn_off();
        }
    }

    pub fn begin_change_sni(&mut self) -> Option<AdminRequest> {
        let action = self.settings.sni_action();
        self.begin_settings_change(action)
    }

    pub fn begin_set_cdn(&mut self) -> Option<AdminRequest> {
        let action = self.settings.cdn_action();
        self.begin_settings_change(action)
    }

    /// Turns the CDN fallback off once the confirmation said so.
    pub fn begin_turn_off_cdn(&mut self) -> Option<AdminRequest> {
        let action = self.settings.turn_off_action();
        self.begin_settings_change(action)
    }

    /// On success the dialog closes, the page shows the root step the server asks for, and the
    /// settings are read again; a refusal shows on the dialog, or above the values.
    pub fn finish_settings_change(&mut self, answer: &AdminAnswer) {
        self.busy = false;
        self.settle(answer);
        let result = match answer {
            Ok(AdminDone::SettingsChanged(root_step)) => Ok(root_step.clone()),
            Ok(_) => Ok(None),
            Err(failure) => Err(describe(failure)),
        };
        let changed = result.is_ok();
        self.settings.finish(result);
        if changed {
            self.want(AdminRead::Settings);
        }
    }

    fn begin_settings_change(
        &mut self,
        action: Option<(AdminAction, Change)>,
    ) -> Option<AdminRequest> {
        if !self.can_change_settings() {
            return None;
        }
        let (action, change) = action?;
        match self.request(action) {
            Ok(request) => {
                self.busy = true;
                self.settings.start(change);
                Some(request)
            }
            Err(reason) => {
                self.settings.refuse(reason);
                None
            }
        }
    }

    // Helpers

    /// The unlocked key with `action`, or why it cannot be signed.
    fn request(&mut self, action: AdminAction) -> Result<AdminRequest, String> {
        if !self.check_expiry() {
            return Err(self
                .lock_reason
                .clone()
                .unwrap_or_else(|| strings::ADMIN_LOCKED.to_owned()));
        }
        let key = self
            .key
            .clone()
            .ok_or_else(|| strings::ADMIN_LOCKED.to_owned())?;
        Ok(AdminRequest {
            key,
            action,
            overlay: self.overlay,
        })
    }

    /// Starts a change made from a row, whose refusal shows above the list.
    fn begin_change(&mut self, action: AdminAction) -> Option<AdminRequest> {
        if self.busy {
            return None;
        }
        match self.request(action) {
            Ok(request) => {
                self.busy = true;
                self.peers_error = None;
                Some(request)
            }
            Err(reason) => {
                self.peers_error = Some(reason);
                None
            }
        }
    }

    /// Ends a row's change; returns whether it went through.
    fn finish_change(&mut self, answer: &AdminAnswer) -> bool {
        self.busy = false;
        self.settle(answer);
        match answer {
            Ok(_) => true,
            Err(failure) => {
                self.peers_error = Some(describe(failure));
                false
            }
        }
    }

    /// A refusal of the key itself locks admin, since every later action would be refused too.
    fn settle(&mut self, answer: &AdminAnswer) {
        if let Err(failure) = answer
            && matches!(server_refusal(failure), Some(ApiError::KeyNotAdmin))
        {
            self.lock_with(Some(describe(failure)));
        }
    }

    fn lock_with(&mut self, reason: Option<String>) {
        // The unlock page shows the reason, so it must be set before the page changes.
        self.lock_reason = reason;
        let was_unlocked = self.key.take().is_some();
        if was_unlocked && self.section != Section::Unavailable {
            self.close_dialogs();
            self.show_unlock();
        }
    }

    fn show_unlock(&mut self) {
        self.section = Section::Unlock;
        self.unlock_error.clone_from(&self.lock_reason);
        // The agent's keys are read only while the page is open.
        if self.open {
            self.want(AdminRead::Keys);
        }
    }

    fn want(&mut self, read: AdminRead) {
        if !self.reads.contains(&read) {
            self.reads.push(read);
        }
    }

    fn close_dialogs(&mut self) {
        self.add_form = None;
        self.move_form = None;
        self.names_form = None;
        self.revoking = None;
        self.services.close_editor();
        self.settings.close_dialogs();
    }

    fn set_reachable(&mut self, reachable: bool, body: &'static str) {
        self.unavailable_body = body;
        if reachable == self.reachable {
            return;
        }
        self.reachable = reachable;
        if reachable {
            self.resume();
            if self.open {
                self.open();
            }
        } else {
            let now = self.clock.now();
            self.left_at.get_or_insert(now);
            self.close_dialogs();
            self.busy = false;
            self.unlocking = false;
            self.section = Section::Unavailable;
        }
    }

    /// The VPN is back in LAN or Full: admin locks when it was away longer than the grace.
    fn resume(&mut self) {
        let away = self
            .left_at
            .take()
            .map(|left_at| self.clock.now().seconds_since(left_at));
        if self.key.is_some() && away.is_some_and(|seconds| seconds > RECONNECT_GRACE_SECONDS) {
            self.lock_with(Some(strings::ADMIN_LOCKED_DISCONNECTED.to_owned()));
        }
    }
}

/// Words why a signed action did not run.
pub fn describe(failure: &AdminFailure) -> String {
    match failure {
        AdminFailure::Call(failure) => names::describe(failure),
        AdminFailure::NotSigned => strings::ADMIN_NOT_SIGNED.to_owned(),
    }
}

/// Words a failed admin action on a page that changes addresses, so a taken address is named
/// in the hub's `overlay`.
fn describe_in(failure: &AdminFailure, overlay: Overlay) -> String {
    match failure {
        AdminFailure::Call(CallFailure::Refused(error)) => {
            names::describe_refusal_in(error, overlay)
        }
        _ => describe(failure),
    }
}

fn server_refusal(failure: &AdminFailure) -> Option<&ApiError> {
    match failure {
        AdminFailure::Call(CallFailure::Refused(Error::Server(error))) => Some(error),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use contract::AgentError;
    use shared::{
        DeviceKind, Exit, HostNumber, Peer, PeerStatus, Presence, Selection,
        api::{AuditLog, FreeAddresses, ListedNames},
    };

    use super::{audit::tests::MovableClock, ssh::tests::test_key, *};
    use crate::status::tests::{SINCE, status};

    const KEY_NOT_ADMIN: &str = "The server didn't accept this key. Choose a key on the admin \
                                 list, or ask an admin to add yours.";

    fn connected_in(profile: Profile) -> AgentStatus {
        status(
            ConnectionState::Connected {
                selection: Selection {
                    profile,
                    exit: Exit::Reality,
                },
                since: SINCE,
            },
            shared::Routes::default(),
        )
    }

    fn off() -> AgentStatus {
        status(ConnectionState::Off, shared::Routes::default())
    }

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn peer(name: &str, kind: DeviceKind, number: u8, subnets: &[&str]) -> PeerStatus {
        PeerStatus {
            peer: Peer::new(
                name.parse().unwrap(),
                kind,
                host(number),
                subnets
                    .iter()
                    .map(|subnet| subnet.parse().unwrap())
                    .collect(),
            )
            .unwrap(),
            presence: Presence::Offline { last_seen: None },
        }
    }

    pub(super) fn sample_peers() -> PeerList {
        PeerList {
            peers: vec![
                peer("nas-04", DeviceKind::Node, 24, &["192.168.50.0/24"]),
                peer("desk-01", DeviceKind::Node, 22, &[]),
                peer("laptop-02", DeviceKind::Node, 23, &[]),
                peer("phone-05", DeviceKind::App, 26, &[]),
            ],
            ..PeerList::default()
        }
    }

    pub(super) fn refused(error: ApiError) -> AdminAnswer {
        Err(AdminFailure::Call(CallFailure::Refused(Error::Server(
            error,
        ))))
    }

    pub(super) struct Fixture {
        pub(super) clock: MovableClock,
        pub(super) admin: AdminModel,
    }

    impl Fixture {
        fn new() -> Self {
            let clock = MovableClock::new();
            let admin = AdminModel::new(Box::new(clock.clone()));
            Self { clock, admin }
        }

        /// Opens the page while connected in Full, with the agent's keys read.
        fn opened() -> Self {
            let mut fixture = Self::new();
            fixture.admin.apply(&connected_in(Profile::Full));
            fixture.admin.open();
            assert_eq!(fixture.admin.take_reads(), vec![AdminRead::Keys]);
            assert!(fixture.admin.begin_load_keys());
            let (_, key) = test_key("you@laptop-07");
            fixture.admin.finish_load_keys(Ok(SshAgentKeys {
                usable: vec![key],
                others: 0,
            }));
            fixture
        }

        pub(super) fn unlocked() -> Self {
            let mut fixture = Self::opened();
            let request = fixture.admin.begin_unlock().unwrap();
            fixture
                .admin
                .finish_unlock(request.key, &Ok(AdminDone::Done));
            assert_eq!(fixture.admin.take_reads(), vec![AdminRead::Peers]);
            assert!(fixture.admin.begin_load_peers());
            fixture.admin.finish_load_peers(Ok(sample_peers()));
            fixture
        }
    }

    #[test]
    fn test_admin_needs_the_vpn_up_in_lan_or_full() {
        let mut fixture = Fixture::new();
        let admin = &mut fixture.admin;
        admin.apply(&off());
        admin.open();
        assert_eq!(admin.section(), Section::Unavailable);
        assert_eq!(admin.unavailable_body(), strings::ADMIN_NEEDS_CONNECTION);
        assert_eq!(admin.title(), "Unlock Admin");

        admin.apply(&connected_in(Profile::Internet));
        assert_eq!(admin.section(), Section::Unavailable);
        assert_eq!(
            admin.unavailable_body(),
            "Admin needs the LAN, which the Internet profile turns off. Switch to LAN or Full."
        );
        assert!(admin.take_reads().is_empty());

        admin.apply(&connected_in(Profile::Lan));
        assert_eq!(admin.section(), Section::Unlock);
        assert_eq!(admin.take_reads(), vec![AdminRead::Keys]);
    }

    #[test]
    fn test_opening_lists_the_agents_keys_and_picks_the_first() {
        let fixture = Fixture::opened();
        let admin = &fixture.admin;

        assert_eq!(admin.section(), Section::Unlock);
        assert_eq!(admin.keys()[0].title, "you@laptop-07 · ed25519");
        assert!(admin.keys()[0].detail.starts_with("SHA256:"));
        assert_eq!(admin.selected_key(), Some(0));
        assert!(admin.can_unlock());
        assert!(!admin.has_no_keys());
    }

    #[test]
    fn test_no_agent_or_only_other_keys_says_what_is_needed() {
        let mut fixture = Fixture::opened();
        let admin = &mut fixture.admin;

        admin.finish_load_keys(Err(SshAgentError::Unavailable));
        assert!(admin.has_no_keys());
        assert!(admin.no_keys_text().starts_with("No SSH agent answered."));
        assert!(!admin.can_unlock());

        admin.finish_load_keys(Ok(SshAgentKeys {
            usable: Vec::new(),
            others: 2,
        }));
        assert_eq!(
            admin.no_keys_text(),
            "Your SSH agent has 2 keys, but GrouPN needs an ed25519 key or a security key."
        );

        admin.finish_load_keys(Ok(SshAgentKeys::default()));
        assert!(admin.no_keys_text().starts_with("No keys found?"));
    }

    #[test]
    fn test_unlock_signs_unlock_and_opens_the_hub() {
        let mut fixture = Fixture::opened();
        let request = fixture.admin.begin_unlock().unwrap();
        assert_eq!(request.action, AdminAction::Unlock);
        assert!(fixture.admin.is_unlocking());
        assert_eq!(fixture.admin.begin_unlock(), None, "one unlock at a time");

        fixture
            .admin
            .finish_unlock(request.key, &Ok(AdminDone::Done));

        let admin = &mut fixture.admin;
        assert!(admin.is_unlocked());
        assert_eq!(admin.section(), Section::Hub);
        assert_eq!(admin.title(), "Admin");
        assert!(admin.unlocked_as().contains("you@laptop-07"));
        assert_eq!(admin.take_reads(), vec![AdminRead::Peers]);
        admin.finish_load_peers(Ok(sample_peers()));
        assert_eq!(
            admin.hub_peers_detail(),
            "Add, re-address or revoke · 4 peers"
        );
        assert_eq!(admin.peers()[0].name, "desk-01", "sorted by address");
    }

    #[test]
    fn test_a_key_off_the_list_or_a_refused_signature_stays_locked() {
        let mut fixture = Fixture::opened();
        let request = fixture.admin.begin_unlock().unwrap();
        fixture
            .admin
            .finish_unlock(request.key, &refused(ApiError::KeyNotAdmin));
        assert_eq!(fixture.admin.section(), Section::Unlock);
        assert!(!fixture.admin.is_unlocked());
        assert_eq!(fixture.admin.unlock_error(), Some(KEY_NOT_ADMIN));

        let request = fixture.admin.begin_unlock().unwrap();
        fixture
            .admin
            .finish_unlock(request.key, &Err(AdminFailure::NotSigned));
        assert!(
            fixture
                .admin
                .unlock_error()
                .unwrap()
                .starts_with("Your SSH agent didn't sign the change")
        );
    }

    #[test]
    fn test_admin_locks_after_15_minutes_and_when_the_vpn_leaves_lan() {
        let mut fixture = Fixture::unlocked();
        fixture.admin.open_section(Section::Peers);
        fixture.admin.take_reads();
        fixture.clock.advance(UNLOCK_LIFETIME_SECONDS);

        fixture.admin.ask_revoke("laptop-02");
        assert_eq!(fixture.admin.begin_revoke("laptop-02"), None);

        let admin = &mut fixture.admin;
        assert_eq!(admin.section(), Section::Unlock);
        assert_eq!(admin.unlock_error(), Some(strings::ADMIN_LOCKED_EXPIRED));
        assert_eq!(admin.take_reads(), vec![AdminRead::Keys]);

        let mut again = Fixture::unlocked();
        again.admin.apply(&connected_in(Profile::Internet));
        assert_eq!(again.admin.section(), Section::Unavailable);
        again.clock.advance(RECONNECT_GRACE_SECONDS + 1);
        again.admin.apply(&connected_in(Profile::Full));
        assert!(!again.admin.is_unlocked());
        assert_eq!(again.admin.section(), Section::Unlock);
        assert_eq!(
            again.admin.unlock_error(),
            Some("Admin locked when the VPN left LAN or Full. Unlock it again to go on.")
        );
    }

    #[test]
    fn test_admin_back_within_the_grace_stays_unlocked() {
        let mut fixture = Fixture::unlocked();
        fixture.admin.apply(&connected_in(Profile::Internet));
        assert_eq!(fixture.admin.section(), Section::Unavailable);
        fixture.clock.advance(RECONNECT_GRACE_SECONDS);

        fixture.admin.apply(&connected_in(Profile::Full));

        assert!(fixture.admin.is_unlocked());
        assert_eq!(fixture.admin.section(), Section::Hub);
        assert_eq!(fixture.admin.unlock_error(), None);
    }

    fn with_hubs(selected: usize) -> AgentStatus {
        let mut status = connected_in(Profile::Full);
        status.profiles = crate::hubs::tests::three();
        for (index, hub) in status.profiles.iter_mut().enumerate() {
            hub.selected = index == selected;
        }
        status.address = Some(status.profiles[selected].address);
        status
    }

    #[test]
    fn test_selecting_another_hub_locks_admin_at_once() {
        let mut fixture = Fixture::unlocked();
        fixture.admin.apply(&with_hubs(0));
        assert!(fixture.admin.is_unlocked(), "the hub was always this one");
        assert_eq!(fixture.admin.title(), "Admin for home");
        assert_eq!(fixture.admin.hub_name(), Some("home"));

        fixture.admin.apply(&with_hubs(1));

        assert!(!fixture.admin.is_unlocked());
        assert!(fixture.admin.peers().is_empty());
        assert_eq!(fixture.admin.section(), Section::Unlock);
        assert_eq!(
            fixture.admin.unlock_error(),
            Some("Admin locked when you selected another hub. Unlock it again to go on.")
        );
    }

    #[test]
    fn test_an_unlock_of_the_hub_before_does_not_unlock_the_next() {
        let mut fixture = Fixture::opened();
        fixture.admin.apply(&with_hubs(0));
        let request = fixture.admin.begin_unlock().unwrap();
        fixture.admin.apply(&with_hubs(1));

        fixture
            .admin
            .finish_unlock(request.key, &Ok(AdminDone::Done));

        assert!(!fixture.admin.is_unlocked());
        assert!(fixture.admin.begin_unlock().is_some());
    }

    #[test]
    fn test_adding_a_peer_signs_it_and_offers_its_bundle() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Peers);
        admin.take_reads();
        admin.open_add();
        assert_eq!(admin.take_reads(), vec![AdminRead::Free]);
        admin.finish_free(Ok(FreeAddresses {
            hosts: vec![host(30), host(2)],
        }));
        let form = admin.add_form.as_mut().unwrap();
        assert_eq!(form.host.input(), "2");
        assert_eq!(form.error(), None);
        form.set_name("test-01");
        form.host.set_input("30");
        form.set_subnets("192.168.60.0/24");

        let request = admin.begin_add().unwrap();
        let AdminAction::AddPeer { peer } = &request.action else {
            panic!("not an add: {:?}", request.action);
        };
        assert_eq!(peer.name().as_str(), "test-01");
        assert_eq!(peer.kind(), DeviceKind::Node);
        assert_eq!(peer.host(), host(30));
        assert_eq!(peer.subnets()[0].to_string(), "192.168.60.0/24");
        assert!(!admin.can_change());

        admin.finish_add(&Ok(AdminDone::PeerAdded(Some("test-01".to_owned()))));
        assert_eq!(admin.add_form, None, "the dialog closes");
        assert_eq!(admin.added(), Some("test-01"));
        assert_eq!(
            admin.added_notice().as_deref(),
            Some("Added test-01. Save its bundle and send it to the device.")
        );
        assert_eq!(admin.take_reads(), vec![AdminRead::Peers]);

        let request = admin.begin_export("test-01").unwrap();
        assert!(matches!(request.action, AdminAction::ExportBundle { .. }));
        let file = ExportedFile {
            name: "test-01.groupn".to_owned(),
            content: vec![1],
        };
        let bundle = admin
            .finish_export("test-01", &Ok(AdminDone::BundleExported(vec![file], None)))
            .unwrap();
        assert!(bundle.is_single());
        admin.finish_save_bundle("test-01", BundleSave::Saved);
        assert_eq!(admin.added(), None);
        assert_eq!(admin.notice(), Some("Saved the bundle for test-01"));
    }

    #[test]
    fn test_a_taken_name_or_address_shows_on_its_field() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Peers);
        admin.open_add();
        let form = admin.add_form.as_mut().unwrap();
        form.set_name("desk-01");
        form.host.set_input("40");

        admin.begin_add().unwrap();
        admin.finish_add(&refused(ApiError::NameTaken {
            name: "desk-01".parse().unwrap(),
        }));
        let form = admin.add_form.as_mut().unwrap();
        assert_eq!(
            form.name_error().as_deref(),
            Some("desk-01 is already a peer. Pick another name.")
        );
        assert!(!form.can_add());

        form.set_name("test-01");
        form.host.set_input("22");
        admin.begin_add().unwrap();
        admin.finish_add(&refused(ApiError::AddressTaken {
            host: host(22),
            by: "desk-01".parse().unwrap(),
        }));
        let form = admin.add_form.as_ref().unwrap();
        assert!(form.host.error().unwrap().contains("desk-01"));
        assert_eq!(form.error(), None);
        assert!(admin.can_change());
    }

    fn peer_name(text: &str) -> PeerName {
        text.parse().unwrap()
    }

    /// The sample peers with names set by hand, by host number.
    fn named_peers(given: &[(u8, &[&str])]) -> PeerList {
        PeerList {
            names: Some(
                given
                    .iter()
                    .map(|(number, names)| ListedNames {
                        host: host(*number),
                        names: names.iter().map(|name| peer_name(name)).collect(),
                    })
                    .collect(),
            ),
            ..sample_peers()
        }
    }

    const GIVEN: [(u8, &[&str]); 2] = [(24, &["bank", "files"]), (22, &["photos"])];

    /// On Admin > Peers of home, with the Names dialog of nas-04 open and the hub's list read.
    fn naming() -> Fixture {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.apply(&with_hubs(0));
        admin.open_section(Section::Peers);
        admin.finish_load_peers(Ok(named_peers(&GIVEN)));
        admin.take_reads();
        admin.open_names("nas-04");
        assert_eq!(admin.take_reads(), vec![AdminRead::Peers]);
        assert!(!admin.names_form.as_ref().unwrap().can_edit(), "reading");
        admin.finish_load_peers(Ok(named_peers(&GIVEN)));
        fixture
    }

    fn form(fixture: &mut Fixture) -> &mut NamesForm {
        fixture.admin.names_form.as_mut().unwrap()
    }

    fn typed(fixture: &mut Fixture, name: &str) -> Option<String> {
        let form = form(fixture);
        form.set_input(name);
        form.add();
        form.input_error().map(str::to_owned)
    }

    fn listed(fixture: &mut Fixture) -> Vec<(String, Option<String>)> {
        let names = form(fixture).names().into_iter();
        names.map(|name| (name.name, name.error)).collect()
    }

    fn set_names(names: &[&str]) -> AdminAction {
        AdminAction::SetPeerNames {
            name: peer_name("nas-04"),
            names: names.iter().map(|name| peer_name(name)).collect(),
        }
    }

    #[test]
    fn test_names_are_added_and_removed_and_signed_once_as_a_whole_list() {
        let mut fixture = naming();
        let names = form(&mut fixture);
        assert_eq!(names.title(), "Names of nas-04");
        assert_eq!(
            names.intro(),
            "Peers on home reach nas-04 by these names too. Its own name stays."
        );
        assert_eq!(names.count(), "2 of 8");
        assert!(!names.can_save() && !names.can_add());

        assert_eq!(typed(&mut fixture, " cloud "), None);
        let names = form(&mut fixture);
        assert_eq!(names.input(), "");
        assert_eq!(
            names.take_announcement().as_deref(),
            Some("cloud added, 3 of 8")
        );
        assert!(names.can_save());
        names.remove("cloud");
        assert!(!names.can_save(), "as before");
        names.remove("bank");
        names.set_input("media");
        assert!(names.can_save());

        let request = fixture.admin.begin_save_names().unwrap();
        assert_eq!(request.action, set_names(&["files", "media"]));
        assert!(!fixture.admin.can_change());
        let names = form(&mut fixture);
        assert_eq!(names.note(), "Saving. Your key may ask you to confirm.");
        assert!(!names.can_edit() && !names.can_save());
        fixture
            .admin
            .finish_save_names("nas-04", &Ok(AdminDone::Done));
        assert_eq!(fixture.admin.names_form, None);
        assert_eq!(fixture.admin.notice(), Some("Changed the names of nas-04"));
        assert_eq!(fixture.admin.take_reads(), vec![AdminRead::Peers]);
    }

    #[test]
    fn test_a_name_that_cannot_be_is_refused_as_it_is_added() {
        let mut fixture = naming();
        for (name, why) in [
            (
                "Two words",
                "Use lowercase letters, digits and inner hyphens, at most 63.",
            ),
            (
                "wpad",
                "Programs look up wpad by themselves, so no peer can have this name.",
            ),
            ("bank", "nas-04 already has the name bank."),
            ("nas-04", "nas-04 already has the name nas-04."),
            ("photos", "photos is used by desk-01. Pick another name."),
            ("desk-01", "desk-01 is already a peer. Pick another name."),
        ] {
            assert_eq!(typed(&mut fixture, name).as_deref(), Some(why));
            assert!(!form(&mut fixture).can_save());
            assert_eq!(fixture.admin.begin_save_names(), None);
        }
        assert_eq!(listed(&mut fixture).len(), 2);
        form(&mut fixture).set_input("photo");
        assert_eq!(form(&mut fixture).input_error(), None);

        form(&mut fixture).set_input("photos");
        assert_eq!(
            fixture.admin.begin_save_names(),
            None,
            "checked on Save too"
        );
        assert!(form(&mut fixture).input_error().is_some());
        assert!(fixture.admin.can_change());
    }

    #[test]
    fn test_eight_names_leave_a_sentence_in_place_of_the_field() {
        let mut fixture = naming();
        for name in ["a", "b", "c", "d", "e", "f"] {
            assert_eq!(form(&mut fixture).limit(), None);
            assert_eq!(typed(&mut fixture, name), None);
        }
        assert_eq!(
            form(&mut fixture).limit().as_deref(),
            Some("A peer can have 8 more names at most. Remove one to add another.")
        );
        assert!(form(&mut fixture).can_save());
        form(&mut fixture).remove("a");
        assert_eq!(form(&mut fixture).count(), "7 of 8");
    }

    #[test]
    fn test_a_name_taken_meanwhile_is_marked_and_the_others_can_be_saved() {
        let mut fixture = naming();
        typed(&mut fixture, "cloud");
        fixture.admin.begin_save_names().unwrap();
        fixture.admin.finish_save_names(
            "nas-04",
            &refused(ApiError::NameTaken {
                name: peer_name("cloud"),
            }),
        );
        assert_eq!(fixture.admin.take_reads(), vec![AdminRead::Peers]);
        assert!(
            form(&mut fixture).is_saving(),
            "until it is known who has it"
        );
        let now = [GIVEN[0], (26, &["cloud"] as &[&str])];
        fixture.admin.finish_load_peers(Ok(named_peers(&now)));

        assert_eq!(
            listed(&mut fixture)[2],
            (
                "cloud".to_owned(),
                Some(
                    "cloud is used by phone-05 now. Remove it here to save the others.".to_owned()
                )
            )
        );
        assert!(!form(&mut fixture).can_save());
        form(&mut fixture).remove("cloud");
        form(&mut fixture).remove("bank");
        let request = fixture.admin.begin_save_names().unwrap();
        assert_eq!(request.action, set_names(&["files"]));
    }

    #[test]
    fn test_a_save_that_fails_keeps_the_names_under_the_reason() {
        let mut fixture = naming();
        typed(&mut fixture, "cloud");
        fixture.admin.begin_save_names().unwrap();
        fixture.admin.finish_load_peers(Ok(named_peers(&GIVEN)));
        assert!(form(&mut fixture).is_saving(), "a refresh ends no save");
        let silent = AdminFailure::Call(CallFailure::Refused(Error::Agent(
            AgentError::ServerUnreachable,
        )));
        fixture.admin.finish_save_names("nas-04", &Err(silent));

        assert_eq!(
            form(&mut fixture).error(),
            Some(strings::ERROR_SERVER_UNREACHABLE)
        );
        assert_eq!(listed(&mut fixture).len(), 3);
        assert!(form(&mut fixture).can_save());

        let old = AgentError::ApplyFailed {
            detail: "home is too old for names set by hand".to_owned(),
        };
        fixture.admin.begin_save_names().unwrap();
        let old = AdminFailure::Call(CallFailure::Refused(Error::Agent(old)));
        fixture.admin.finish_save_names("nas-04", &Err(old));
        assert_eq!(
            form(&mut fixture).error(),
            Some("home is too old for names set by hand")
        );
    }

    #[test]
    fn test_the_dialog_takes_what_the_hub_has_now_and_keeps_what_was_changed() {
        let mut fixture = naming();
        fixture
            .admin
            .finish_load_peers(Ok(named_peers(&[(24, &["music"])])));
        assert_eq!(listed(&mut fixture), [("music".to_owned(), None)]);

        typed(&mut fixture, "cloud");
        fixture.admin.finish_load_peers(Ok(named_peers(&[])));
        assert_eq!(listed(&mut fixture).len(), 2);
        assert!(form(&mut fixture).can_save());
    }

    #[test]
    fn test_only_an_older_hub_beside_an_agent_with_names_gets_the_line() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.apply(&with_hubs(0));
        admin.open_section(Section::Peers);
        assert_eq!(
            admin.old_names_hub(true).as_deref(),
            Some("home needs a newer version to give peers more names.")
        );
        assert_eq!(
            admin.old_names_hub(false),
            None,
            "the agent is the older one"
        );
        assert!(!admin.can_name_peers());
        admin.open_names("nas-04");
        assert_eq!(admin.names_form, None);

        admin.finish_load_peers(Ok(named_peers(&[])));
        assert_eq!(admin.old_names_hub(true), None);
        assert!(admin.can_name_peers());
    }

    #[test]
    fn test_a_row_and_its_revoke_say_the_names_set_by_hand() {
        let mut fixture = naming();
        let nas = &fixture.admin.peers()[2];
        assert_eq!(nas.also().as_deref(), Some("Also bank, files"));
        assert_eq!(
            nas.accessible_name(),
            "nas-04, Also bank, files, Node, 10.66.0.24 · 192.168.50.0/24"
        );
        let lost = "nas-04 loses access now. Its keys can't be restored; it would need a new \
                    bundle.";
        let five = ["a", "b", "c", "d", "e"];
        for (names, end) in [
            (&five[..0], ""),
            (&five[..1], " Its name a becomes free."),
            (&five[..2], " Its names a and b become free."),
            (&five[..3], " Its names a, b and c become free."),
            (&five[..], " Its 5 other names become free."),
        ] {
            fixture
                .admin
                .finish_load_peers(Ok(named_peers(&[(24, names)])));
            assert_eq!(
                fixture.admin.peers()[2].revoke_body(),
                format!("{lost}{end}")
            );
        }
    }

    #[test]
    fn test_a_new_peer_under_a_name_set_by_hand_says_who_has_it() {
        let mut fixture = naming();
        fixture.admin.names_form = None;
        fixture.admin.open_add();
        let form = fixture.admin.add_form.as_mut().unwrap();
        form.set_name("bank");
        form.host.set_input("40");
        fixture.admin.begin_add().unwrap();
        fixture.admin.finish_add(&refused(ApiError::NameTaken {
            name: peer_name("bank"),
        }));
        assert_eq!(
            fixture.admin.add_form.unwrap().name_error().as_deref(),
            Some("bank is used by nas-04. Pick another name.")
        );
    }

    #[test]
    fn test_revoke_and_move_are_signed_and_read_the_list_again() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Peers);
        admin.take_reads();
        let nas = admin
            .peers()
            .iter()
            .find(|row| row.name == "nas-04")
            .unwrap();
        assert_eq!(nas.detail(), "10.66.0.24 · 192.168.50.0/24");
        assert_eq!(
            nas.accessible_name(),
            "nas-04, Node, 10.66.0.24 · 192.168.50.0/24"
        );

        admin.ask_revoke("laptop-02");
        assert_eq!(admin.revoking().unwrap().name, "laptop-02");
        admin.close_revoke();
        let request = admin.begin_revoke("laptop-02").unwrap();
        assert_eq!(
            request.action,
            AdminAction::RevokePeer {
                name: "laptop-02".parse().unwrap()
            }
        );
        assert_eq!(admin.revoking(), None);
        admin.finish_revoke("laptop-02", &Ok(AdminDone::Done));
        assert_eq!(admin.notice(), Some("Revoked laptop-02"));
        assert_eq!(admin.take_reads(), vec![AdminRead::Peers]);

        admin.open_move("nas-04");
        assert_eq!(admin.take_reads(), vec![AdminRead::Free]);
        let form = admin.move_form.as_mut().unwrap();
        assert_eq!(form.title(), "Move nas-04");
        form.host.set_input("24");
        assert_eq!(
            form.host.error().as_deref(),
            Some("The peer is at this address already.")
        );
        assert!(admin.begin_move().is_none());
        admin.move_form.as_mut().unwrap().host.set_input("31");
        let request = admin.begin_move().unwrap();
        assert_eq!(
            request.action,
            AdminAction::ReaddressPeer {
                name: "nas-04".parse().unwrap(),
                host: host(31)
            }
        );
        admin.finish_move(&Ok(AdminDone::Done));
        assert_eq!(admin.move_form, None);
        assert_eq!(admin.notice(), Some("Moved nas-04 to 10.66.0.31"));
    }

    #[test]
    fn test_a_phones_profiles_never_replace_a_file() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Bundles);
        assert_eq!(admin.title(), "Admin · Bundles");
        let files: Vec<ExportedFile> = ["lan", "internet", "full"]
            .iter()
            .map(|profile| ExportedFile {
                name: format!("phone-05-{profile}.json"),
                content: Vec::new(),
            })
            .collect();

        admin.begin_export("phone-05").unwrap();
        let bundle = admin
            .finish_export("phone-05", &Ok(AdminDone::BundleExported(files, None)))
            .unwrap();
        assert!(!bundle.is_single());
        admin.finish_save_bundle("phone-05", BundleSave::Exists);

        assert_eq!(
            admin.notice(),
            Some(
                "A file with that name is there already. Pick another folder; bundles never \
                 replace a file."
            )
        );
        admin.finish_save_bundle("phone-05", BundleSave::Failed);
        assert_eq!(admin.peers_error(), Some(strings::ADMIN_BUNDLE_FAILED));
    }

    #[test]
    fn test_a_groupn_phones_code_is_shown_until_hidden() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Bundles);
        let file = ExportedFile {
            name: "phone-06.groupn".to_owned(),
            content: Vec::new(),
        };
        let qr = QrCode {
            size: 2,
            modules: vec![1, 0, 0, 1],
        };

        admin.begin_export("phone-06").unwrap();
        admin.finish_show_code(
            "phone-06",
            &Ok(AdminDone::BundleExported(vec![file.clone()], Some(qr))),
        );
        let code = admin.code().unwrap();
        assert_eq!(code.title(), "Scan this code on phone-06");
        assert!(code.is_dark(1, 1) && !code.is_dark(0, 1));
        admin.hide_code();
        assert_eq!(admin.code(), None);

        admin.begin_export("phone-05").unwrap();
        admin.finish_show_code("phone-05", &Ok(AdminDone::BundleExported(vec![file], None)));
        assert_eq!(admin.code(), None);
        assert_eq!(admin.peers_error(), Some(strings::error_refused().as_str()));
    }

    #[test]
    fn test_a_refused_key_locks_admin_from_any_change() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Peers);
        admin.take_reads();
        admin.ask_revoke("laptop-02");
        admin.begin_revoke("laptop-02").unwrap();

        admin.finish_revoke("laptop-02", &refused(ApiError::KeyNotAdmin));

        assert!(!admin.is_unlocked());
        assert_eq!(admin.section(), Section::Unlock);
        assert_eq!(admin.unlock_error(), Some(KEY_NOT_ADMIN));
    }

    #[test]
    fn test_the_audit_log_locks_admin_when_the_server_says_admin_is_needed() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::AuditLog);
        assert_eq!(admin.take_reads(), vec![AdminRead::Audit]);
        assert!(admin.begin_load_audit());
        admin.finish_load_audit(Ok(AuditLog {
            entries: Vec::new(),
        }));
        assert!(admin.is_audit_empty());

        admin.finish_load_audit(Err(CallFailure::Refused(Error::Server(
            ApiError::AdminOnly,
        ))));

        assert_eq!(admin.audit_error(), Some(strings::ADMIN_LOCKED_EXPIRED));
        assert!(!admin.is_unlocked());
        assert_eq!(admin.section(), Section::Unlock);
    }

    #[test]
    fn test_back_goes_from_an_area_to_the_hub_and_refresh_reads_again() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Peers);
        assert_eq!(admin.title(), "Admin · Peers");
        assert_eq!(admin.refresh(), Some(AdminRead::Peers));
        admin.open_section(Section::AuditLog);
        assert_eq!(admin.refresh(), Some(AdminRead::Audit));

        assert!(admin.back());
        assert_eq!(admin.section(), Section::Hub);
        assert!(!admin.back(), "the hub's Back leaves the page");

        admin.lock();
        assert_eq!(admin.section(), Section::Unlock);
        assert_eq!(
            admin.unlock_error(),
            None,
            "the Lock button gives no reason"
        );
        assert_eq!(admin.refresh(), Some(AdminRead::Keys));
    }

    #[test]
    fn test_a_closed_page_reopens_on_the_hub_while_unlocked() {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Peers);
        admin.take_reads();
        admin.close();

        admin.open();

        assert_eq!(admin.section(), Section::Hub);
        assert_eq!(admin.take_reads(), vec![AdminRead::Peers]);
        fixture.clock.advance(UNLOCK_LIFETIME_SECONDS);
        fixture.admin.close();
        fixture.admin.open();
        assert_eq!(fixture.admin.section(), Section::Unlock);
        assert_eq!(fixture.admin.take_reads(), vec![AdminRead::Keys]);
    }
}
