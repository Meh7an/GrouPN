//! The peers and services lists that the Peers view, the Services view and a peer's page share
//! (design/screens/ScreenAllPeers.dc.html, ScreenServices.dc.html). They are read again every
//! [`REFRESH_INTERVAL`] while one of those pages shows or the tray menu lists the peers; the app
//! runs the timer and makes the calls.
//!
//! The services are the selected hub's, read only while it is connected in LAN or Full. The peers
//! are every connected hub's. While the selected hub alone is connected, or with an agent that
//! lists one hub, they come from that hub's own list, with its errors and its message pages.
//!
//! While off or in the Internet profile the Services view shows the list the agent saved at its
//! last sync instead, with each service's level saying whether it is reachable now.

pub mod devices;
pub mod levels;
pub mod peer_names;
pub mod rows;
pub mod text;

use std::{net::Ipv4Addr, time::Duration};

pub use contract::ServiceLevelChange;
use contract::ServiceView;
use shared::{
    AccessLevel, AgentStatus, ConnectionState, Profile, ProfileId, ProfileStatus, Timestamp,
    api::PeerList,
    device_list::{DeviceList, HubListing, ListedHub},
    peer_names::NameList,
};

pub use self::{
    devices::{
        AddressEntry, DeviceKey, Dot, HubNotice, PeerDetail, PeerRow, RowAddress, SubnetGroup,
    },
    levels::LevelChoice,
    peer_names::{DeviceNames, PeerNameRow},
    rows::{LanSnapshot, ServiceAction, ServiceGroup, ServiceRow},
    text::{LanText, Reach},
};
use self::{
    devices::{Devices, HubNow, SelectedServices},
    peer_names::Names,
};
use crate::{CallFailure, names, status::TimeText, strings};

/// How often a shown list is read again: the server's presence window is 3 minutes and its
/// service checks run every minute (Mehran, M5.2).
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// How many peers the tray menu lists.
pub const TRAY_PEER_LIMIT: usize = 10;

/// One peer in the tray menu: "nas-04 · Online · Local network · 10.66.0.24", which copies its
/// address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayPeer {
    pub label: String,
    pub address: String,
}

/// One peer's name in the tray menu: "nas-04 · Online", which copies the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayName {
    pub label: String,
    pub name: String,
}

/// The tray menu's peers: the first [`TRAY_PEER_LIMIT`] in the Peers view's order (online
/// first, then by name), and "All 14 Peers…" when there are more.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayPeers {
    pub items: Vec<TrayPeer>,
    /// The names of the same peers; `None` where no name works.
    pub names: Option<Vec<TrayName>>,
    pub more: Option<String>,
}

/// What the Peers and Services views show instead of, or with, their lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanState {
    /// Off, connecting, reconnecting or down: the lists need the tunnel up.
    NotConnected,
    /// The Internet profile has no LAN: "LAN features are off".
    InternetProfile,
    /// The first read since connecting is in flight.
    Loading,
    /// The lists from the last read that worked.
    Ready,
    /// No read worked since connecting; the error says why.
    Failed,
}

/// The Services view's filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServiceFilter {
    #[default]
    All,
    Reachable,
}

/// What a page shows while it has no lists: a title and a text, with the one action that helps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    pub title: &'static str,
    pub body: String,
    pub is_connect_visible: bool,
    pub is_switch_to_lan_visible: bool,
    pub is_try_again_visible: bool,
    pub is_loading: bool,
}

/// A read the app makes for [`LanModel::begin_refresh`]; its answer goes back with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanRead {
    generation: u64,
    /// The peers of every connected hub are wanted.
    pub devices: bool,
    /// The selected hub's own lists are wanted: its LAN can be read.
    pub selected: bool,
}

/// The answer to a [`LanRead`]; a part it did not want is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanAnswer {
    /// Also `None` from an agent that lists one hub only.
    pub devices: Option<Result<DeviceList, CallFailure>>,
    pub selected: Option<Result<(PeerList, Vec<ServiceView>), CallFailure>>,
    /// The peers' names, asked for with every read; `None` when that was not done.
    pub names: Option<NamesAnswer>,
}

impl From<Result<(PeerList, Vec<ServiceView>), CallFailure>> for LanAnswer {
    fn from(selected: Result<(PeerList, Vec<ServiceView>), CallFailure>) -> Self {
        Self {
            selected: Some(selected),
            ..Self::default()
        }
    }
}

/// The peers' names as the agent answers them; `Ok(None)` from one before there were any.
pub type NamesAnswer = Result<Option<NameList>, CallFailure>;

/// A read of the peers' names alone, for [`LanModel::take_names_read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamesRead {
    generation: u64,
}

/// A read of the saved services list for [`LanModel::begin_saved_read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedRead {
    generation: u64,
}

/// The services list as `ListServices` answers it: live, or saved at the last sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedServices {
    pub services: Vec<ServiceView>,
    /// When the saved list was read from the server; `None` for a list read just now.
    pub as_of: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    None,
    Off,
    Connecting,
    Connected,
    Reconnecting,
    Down,
}

impl Phase {
    const fn of(connection: &ConnectionState) -> Self {
        match connection {
            ConnectionState::Off => Self::Off,
            ConnectionState::Connecting { .. } => Self::Connecting,
            ConnectionState::Connected { .. } => Self::Connected,
            ConnectionState::Reconnecting { .. } => Self::Reconnecting,
            ConnectionState::Down { .. } => Self::Down,
        }
    }
}

/// The device whose page is open. Its first address can change, so it is known by all of them.
#[derive(Debug, Clone)]
struct OpenPeer {
    name: String,
    keys: Vec<DeviceKey>,
}

/// The lists and what the LAN pages show around them.
pub struct LanModel {
    time: Box<dyn TimeText>,
    own: Option<Ipv4Addr>,
    /// The hubs this device has joined, on or off.
    hubs: Vec<HubNow>,
    /// The selected hub, whose services these are.
    hub: Option<ProfileId>,
    /// Its name, which the pages show where there are several hubs.
    hub_name: Option<String>,
    phase: Phase,
    internet: bool,
    connected: bool,
    active: bool,
    background: bool,
    /// A page opened while the tray's reads ran: it reads now instead of at the next tick.
    read_now: bool,
    generation: u64,
    fetching: Option<u64>,
    snapshot: Option<LanSnapshot>,
    error: Option<String>,
    /// The peers of every connected hub; `None` before a read, and while the selected hub's own
    /// list is the one to show.
    devices: Option<DeviceList>,
    devices_error: Option<String>,
    /// The last answer came from an agent that lists the selected hub only.
    is_older_agent: bool,
    /// The names of this device and of every hub's peers; `None` before a read, and from an agent
    /// before there were any.
    names: Option<NameList>,
    names_generation: u64,
    /// The hubs changed since the names were last asked for.
    names_wanted: bool,
    announcements: Vec<String>,
    open: Option<OpenPeer>,
    /// The peers of the last live read, for the saved list's addresses.
    known_peers: Option<PeerList>,
    saved_generation: u64,
    saved_reading: Option<u64>,
    saved: Option<LanSnapshot>,
    /// The saved list shown is older than a change made since: it stays until read again.
    saved_stale: bool,
    saved_note: String,
    level_busy: bool,
    level_error: Option<String>,
    /// What the level change on its way sets, said once it went through.
    level_pending: Option<String>,
    level_changed: Option<String>,
    /// The Peers view's search: a peer matches by name, ignoring case, or by address.
    pub query: String,
    pub filter: ServiceFilter,
}

impl std::fmt::Debug for LanModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanModel")
            .field("phase", &self.phase)
            .field("connected", &self.connected)
            .field("active", &self.active)
            .field("generation", &self.generation)
            .field("snapshot", &self.snapshot)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl LanModel {
    pub fn new(time: Box<dyn TimeText>) -> Self {
        Self {
            time,
            own: None,
            hubs: Vec::new(),
            hub: None,
            hub_name: None,
            phase: Phase::None,
            internet: false,
            connected: false,
            active: false,
            background: false,
            read_now: false,
            generation: 0,
            fetching: None,
            snapshot: None,
            error: None,
            devices: None,
            devices_error: None,
            is_older_agent: false,
            names: None,
            names_generation: 0,
            names_wanted: false,
            announcements: Vec::new(),
            open: None,
            known_peers: None,
            saved_generation: 0,
            saved_reading: None,
            saved: None,
            saved_stale: false,
            saved_note: String::new(),
            level_busy: false,
            level_error: None,
            level_pending: None,
            level_changed: None,
            query: String::new(),
            filter: ServiceFilter::All,
        }
    }

    pub fn text(&self) -> LanText<'_> {
        LanText::new(self.time.as_ref())
    }

    pub fn state(&self) -> LanState {
        if self.internet {
            LanState::InternetProfile
        } else if !self.connected {
            LanState::NotConnected
        } else if self.snapshot.is_some() {
            LanState::Ready
        } else if self.error.is_some() {
            LanState::Failed
        } else {
            LanState::Loading
        }
    }

    /// The last read that worked since connecting; `None` before one.
    pub fn snapshot(&self) -> Option<&LanSnapshot> {
        self.snapshot.as_ref()
    }

    /// Why the last read failed; `None` after one that worked.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_refreshing(&self) -> bool {
        self.fetching.is_some()
    }

    /// Whether a page shows a message instead of the lists.
    pub fn is_message_visible(&self) -> bool {
        self.state() != LanState::Ready
    }

    /// Whether the Services view shows a message: no live list and no saved one.
    pub fn is_services_message_visible(&self) -> bool {
        self.is_message_visible() && !self.is_saved_list()
    }

    /// A failed read while the lists from an earlier one still show.
    pub fn has_stale_error(&self) -> bool {
        self.state() == LanState::Ready && self.error.is_some()
    }

    /// The message page offers Connect: the VPN is off.
    pub fn is_connect_visible(&self) -> bool {
        self.state() == LanState::NotConnected && self.phase == Phase::Off
    }

    /// The message page offers Switch to LAN: the Internet profile is in use.
    pub fn is_switch_to_lan_visible(&self) -> bool {
        self.state() == LanState::InternetProfile
    }

    /// The message page offers Try Again: the first read failed.
    pub fn is_try_again_visible(&self) -> bool {
        self.state() == LanState::Failed
    }

    pub fn is_loading(&self) -> bool {
        self.state() == LanState::Loading
    }

    /// The message page's title for the current state.
    pub fn message_title(&self) -> &'static str {
        match self.state() {
            LanState::InternetProfile => strings::LAN_INTERNET_TITLE,
            LanState::NotConnected => strings::LAN_OFF_TITLE,
            LanState::Failed => strings::LAN_FAILED_TITLE,
            LanState::Loading | LanState::Ready => "",
        }
    }

    /// The message page's text for the current state.
    pub fn message_body(&self) -> String {
        match self.state() {
            LanState::InternetProfile => strings::lan_internet_body(),
            LanState::NotConnected => match self.phase {
                Phase::Connecting | Phase::Reconnecting => strings::LAN_WAITING_BODY.to_owned(),
                Phase::Down => strings::LAN_DOWN_BODY.to_owned(),
                Phase::None | Phase::Off | Phase::Connected => strings::lan_off_body(),
            },
            LanState::Failed => self.error.clone().unwrap_or_default(),
            LanState::Loading => strings::LAN_LOADING.to_owned(),
            LanState::Ready => String::new(),
        }
    }

    /// The message the Services view shows for its state.
    pub fn services_message(&self) -> MessagePage {
        MessagePage {
            title: self.message_title(),
            body: self.message_body(),
            is_connect_visible: self.is_connect_visible(),
            is_switch_to_lan_visible: self.is_switch_to_lan_visible(),
            is_try_again_visible: self.is_try_again_visible(),
            is_loading: self.is_loading(),
        }
    }

    // The peers of every hub

    /// The peers come from every connected hub: more than the selected one is connected, and the
    /// agent lists them.
    fn lists_every_hub(&self) -> bool {
        self.is_beyond_selected() && !self.is_older_agent
    }

    /// Whether a hub other than the selected one is connected, or on its way.
    fn is_beyond_selected(&self) -> bool {
        self.hubs
            .iter()
            .any(|hub| !hub.is_selected && hub.phase != Phase::Off)
    }

    /// What the Peers view and a peer's page show. With one hub it is [`Self::state`]. With
    /// several, the page lists what there is, whichever of them answers.
    pub fn peers_state(&self) -> LanState {
        if !self.lists_every_hub() {
            return self.state();
        }
        match &self.devices {
            Some(list) if list.hubs.iter().any(is_answered) => LanState::Ready,
            Some(_) => LanState::Loading,
            None if self.state() == LanState::Ready => LanState::Ready,
            None if self.devices_error.is_some() => LanState::Failed,
            None => LanState::Loading,
        }
    }

    /// Whether the Peers view and a peer's page show a message instead of the peers.
    pub fn is_peers_message_visible(&self) -> bool {
        self.peers_state() != LanState::Ready
    }

    /// The message the Peers view and a peer's page show for their state.
    pub fn peers_message(&self) -> MessagePage {
        if !self.lists_every_hub() {
            return self.services_message();
        }
        let is_failed = self.peers_state() == LanState::Failed;
        MessagePage {
            title: if is_failed {
                strings::LAN_FAILED_TITLE
            } else {
                ""
            },
            body: match &self.devices_error {
                Some(error) if is_failed => error.clone(),
                _ => strings::LAN_LOADING.to_owned(),
            },
            is_connect_visible: false,
            is_switch_to_lan_visible: false,
            is_try_again_visible: is_failed,
            is_loading: !is_failed,
        }
    }

    /// Why the last read of the peers failed, while the ones from an earlier read still show.
    pub fn stale_peers_error(&self) -> Option<&str> {
        let error = if self.lists_every_hub() {
            self.devices_error.as_deref()
        } else {
            self.error()
        };
        error.filter(|_| self.peers_state() == LanState::Ready)
    }

    /// What to say about hubs that stopped answering since the last call.
    pub fn take_announcements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.announcements)
    }

    /// Hands the list the Peers view shows to `read`: every hub's, else the selected one's.
    fn with_devices<T>(&self, read: impl FnOnce(Devices<'_>) -> T) -> Option<T> {
        if self.peers_state() != LanState::Ready {
            return None;
        }
        let selected_only;
        let list = match self.devices.as_ref().filter(|_| self.lists_every_hub()) {
            Some(list) => list,
            None => {
                let selected = self.hubs.iter().find(|hub| hub.is_selected);
                selected_only = devices::selected_only(self.snapshot.as_ref()?, selected);
                &selected_only
            }
        };
        Some(read(Devices {
            list,
            hubs: &self.hubs,
            services: self.snapshot.as_ref().map(|snapshot| SelectedServices {
                snapshot,
                hub: self.hub_name(),
            }),
            names: self.names.as_ref(),
            text: self.text(),
        }))
    }

    // The peers' names

    /// The names to ask for now: a hub was added, renamed or selected, or its connection changed.
    /// Every read of the lists asks for them too.
    pub fn take_names_read(&mut self) -> Option<NamesRead> {
        std::mem::take(&mut self.names_wanted).then(|| {
            self.names_generation += 1;
            NamesRead {
                generation: self.names_generation,
            }
        })
    }

    /// Takes the answer to a read of the names alone, unless a newer one is on its way.
    pub fn finish_names_read(&mut self, read: NamesRead, answer: NamesAnswer) {
        if read.generation == self.names_generation {
            self.set_names(answer);
        }
    }

    /// The names stay as they were after a read that failed.
    fn set_names(&mut self, answer: NamesAnswer) {
        if let Ok(names) = answer {
            self.names = names;
        }
    }

    /// Whether the agent knows names of peers, so a hub that takes none by hand is an older one.
    pub fn knows_names(&self) -> bool {
        self.names.is_some()
    }

    /// The name others reach this device by on the selected hub, in the form that works; `None`
    /// while none answers.
    pub fn own_name(&self) -> Option<String> {
        Names::of(self.names.as_ref()?)?.own(self.hub?, self.own?)
    }

    /// Takes a status from the agent's stream.
    pub fn apply(&mut self, status: &AgentStatus) {
        let selection = status.connection.selection().or(status.selection);
        let saved_before = self.saved_mode();
        let hubs_before = std::mem::replace(
            &mut self.hubs,
            status.profiles.iter().map(hub_now).collect(),
        );
        let named = |hubs: &[HubNow]| {
            hubs.iter()
                .map(|hub| (hub.id, hub.name.clone(), hub.phase, hub.is_internet))
                .collect::<Vec<_>>()
        };
        self.names_wanted |= named(&hubs_before) != named(&self.hubs) || self.own != status.address;
        self.own = status.address;
        self.phase = Phase::of(&status.connection);
        self.internet = selection.is_some_and(|selection| selection.profile == Profile::Internet);
        self.set_connected(self.phase == Phase::Connected && !self.internet);
        if self.saved_mode() != saved_before {
            self.drop_saved();
        }
        let selected = status.profiles.iter().find(|hub| hub.selected);
        self.hub_name = selected
            .filter(|_| status.profiles.len() > 1)
            .map(|hub| hub.name.to_string());
        let hub = selected.map(|hub| hub.id);
        if hub != self.hub {
            if self.hub.is_some() {
                self.start_over();
            }
            self.hub = hub;
        }
        self.follow_hubs(&hubs_before);
    }

    /// Reads the peers of every hub again as soon as one of them connects, leaves or stops
    /// answering. The list before stays until then.
    fn follow_hubs(&mut self, before: &[HubNow]) {
        let is_several = self.is_beyond_selected();
        if !is_several {
            self.devices = None;
            self.devices_error = None;
        }
        let was_several = before
            .iter()
            .any(|hub| !hub.is_selected && hub.phase != Phase::Off);
        let standing = |hubs: &[HubNow]| {
            hubs.iter()
                .map(|hub| (hub.id, hub.phase, hub.is_selected, hub.is_internet))
                .collect::<Vec<_>>()
        };
        if (is_several || was_several) && standing(before) != standing(&self.hubs) {
            self.generation += 1;
            self.read_now = self.wants_reads();
        }
    }

    /// Another hub was selected: its lists take the place of the ones before, read at once where
    /// they show.
    fn start_over(&mut self) {
        self.generation += 1;
        self.error = None;
        self.snapshot = None;
        self.known_peers = None;
        self.drop_saved();
        self.read_now = self.wants_reads();
    }

    /// The selected hub's name, which the pages show beside a way to change it; `None` with one
    /// hub.
    pub fn hub_name(&self) -> Option<&str> {
        self.hub_name.as_deref()
    }

    /// The agent stopped answering: the window shows its own page; stop reading.
    pub fn set_unreachable(&mut self) {
        self.phase = Phase::None;
        self.internet = false;
        self.set_connected(false);
        self.drop_saved();
        let hubs_before = std::mem::take(&mut self.hubs);
        self.follow_hubs(&hubs_before);
        self.is_older_agent = false;
        self.names = None;
        self.names_wanted = false;
        self.names_generation += 1;
    }

    // The saved list, while off or in the Internet profile

    /// Off, or connected in the Internet profile: the services list is the saved one.
    /// `Some(true)` while off.
    fn saved_mode(&self) -> Option<bool> {
        match self.phase {
            Phase::Off => Some(true),
            Phase::Connected if self.internet => Some(false),
            Phase::None
            | Phase::Connecting
            | Phase::Connected
            | Phase::Reconnecting
            | Phase::Down => None,
        }
    }

    fn drop_saved(&mut self) {
        self.saved_generation += 1;
        self.saved_stale = false;
        self.saved = None;
        self.saved_note.clear();
    }

    /// Whether the app should read the saved list now: a LAN page shows in its states and it
    /// was not read since they began.
    pub fn wants_saved_read(&self) -> bool {
        self.active && self.saved_mode().is_some() && (self.saved.is_none() || self.saved_stale)
    }

    /// Starts a read of the saved list, or `None` outside its states or while one is on its way.
    pub fn begin_saved_read(&mut self) -> Option<SavedRead> {
        if self.saved_mode().is_none() || self.saved_reading == Some(self.saved_generation) {
            return None;
        }
        self.saved_reading = Some(self.saved_generation);
        self.saved_stale = false;
        Some(SavedRead {
            generation: self.saved_generation,
        })
    }

    /// Takes the saved list. An answer from before a change of state is dropped, and a failed
    /// read leaves the message page.
    pub fn finish_saved_read(
        &mut self,
        read: SavedRead,
        answer: Result<SavedServices, CallFailure>,
    ) {
        if self.saved_reading == Some(read.generation) {
            self.saved_reading = None;
        }
        let (Some(off), true) = (self.saved_mode(), read.generation == self.saved_generation)
        else {
            return;
        };
        let Ok(list) = answer else {
            return;
        };
        let peers = self.known_peers.clone().unwrap_or_default();
        self.saved = Some(LanSnapshot::new(peers, list.services, self.own));
        let note = if off {
            strings::saved_list_off()
        } else {
            strings::SAVED_LIST_INTERNET.to_owned()
        };
        self.saved_note = match list.as_of {
            Some(as_of) => strings::saved_list_as_of(&note, &self.time.describe(as_of)),
            None => note,
        };
    }

    /// The Services view shows the saved list, under its note.
    pub fn is_saved_list(&self) -> bool {
        self.state() != LanState::Ready && self.saved_mode().is_some() && self.saved.is_some()
    }

    /// The line above the saved list: what is reachable now, and when it was saved.
    pub fn saved_note(&self) -> &str {
        &self.saved_note
    }

    // Levels

    /// A level change is on its way: the level menus are off.
    pub fn is_changing_level(&self) -> bool {
        self.level_busy
    }

    /// Why the last level change failed; `None` after one that worked.
    pub fn level_error(&self) -> Option<&str> {
        self.level_error.as_deref()
    }

    /// What a screen reader hears after the last level change went through: "Remote desktop
    /// access: follows the profile".
    pub fn level_changed(&self) -> Option<&str> {
        self.level_changed.as_deref()
    }

    /// Sets this device's own level for a row's service from its menu, for the hub alone where
    /// the row's level is; the default choice clears it. Returns the changes to send, in order,
    /// or `None` when it is the row's choice already or another change is on its way.
    pub fn begin_set_level(
        &mut self,
        row: &ServiceRow,
        choice: LevelChoice,
    ) -> Option<Vec<ServiceLevelChange>> {
        if self.level_busy || row.level_choice == choice {
            return None;
        }
        let changes = match (row.is_for_hub, choice) {
            // Clearing only the hub's level would bring back one set for every hub.
            (true, LevelChoice::Default) => {
                vec![self.level_for_hub(row, None)?, level_for_all(row, None)?]
            }
            (true, LevelChoice::Level(level)) => vec![self.level_for_hub(row, Some(level))?],
            (false, _) => vec![level_for_all(row, choice.level())?],
        };
        self.start_level(strings::level_changed(&row.name, &row.level_word(choice)));
        Some(changes)
    }

    /// Makes this device's own level for a row's service count only while the selected hub is
    /// selected, or for every hub again: the new one is set before the old one is cleared, so
    /// the service keeps its level throughout. `None` for a row that follows its peer's choice.
    pub fn begin_set_hub_only(
        &mut self,
        row: &ServiceRow,
        hub_only: bool,
    ) -> Option<Vec<ServiceLevelChange>> {
        if self.level_busy || row.is_for_hub == hub_only {
            return None;
        }
        let level = row.level_choice.level()?;
        let changes = if hub_only {
            vec![
                self.level_for_hub(row, Some(level))?,
                level_for_all(row, None)?,
            ]
        } else {
            vec![
                level_for_all(row, Some(level))?,
                self.level_for_hub(row, None)?,
            ]
        };
        let changed = strings::level_changed(&row.name, &row.level_word(row.level_choice));
        self.start_level(match self.hub_name().filter(|_| hub_only) {
            Some(hub) => strings::access_only_while_selected(&changed, hub),
            None => changed,
        });
        Some(changes)
    }

    fn level_for_hub(
        &self,
        row: &ServiceRow,
        level: Option<AccessLevel>,
    ) -> Option<ServiceLevelChange> {
        Some(ServiceLevelChange {
            profile: Some(self.hub?.to_text()),
            ..level_for_all(row, level)?
        })
    }

    fn start_level(&mut self, pending: String) {
        self.level_busy = true;
        self.level_error = None;
        self.level_changed = None;
        self.level_pending = Some(pending);
    }

    /// Takes the answer to a level change. The list is read again: the saved one in its states,
    /// so the row shows what the agent keeps, also when only the first of two changes went
    /// through.
    pub fn finish_set_level(&mut self, answer: Result<(), CallFailure>) {
        self.level_busy = false;
        let pending = self.level_pending.take();
        if self.saved_mode().is_some() {
            self.saved_stale = true;
        }
        match answer {
            Ok(()) => {
                self.level_error = None;
                self.level_changed = pending;
            }
            Err(failure) => self.level_error = Some(names::describe(&failure)),
        }
    }

    /// Tells whether the Peers view, the Services view or a peer's page shows.
    pub fn set_active(&mut self, active: bool) {
        if active && !self.active && self.background && self.can_read() {
            self.read_now = true;
        }
        self.active = active;
    }

    /// Tells whether the tray menu lists the peers, so the lists are read with no page shown
    /// (Mehran, 2026-12-20).
    pub fn set_background(&mut self, background: bool) {
        self.background = background;
    }

    /// Whether the app should read the lists now and every [`REFRESH_INTERVAL`]: a LAN page
    /// shows or the tray lists the peers, and a hub can list them.
    pub fn wants_reads(&self) -> bool {
        (self.active || self.background) && self.can_read()
    }

    fn can_read(&self) -> bool {
        self.connected || self.is_beyond_selected()
    }

    /// Whether a page just opened while the reads were already running, so the app reads now.
    pub fn take_read_now(&mut self) -> bool {
        std::mem::take(&mut self.read_now)
    }

    /// The tray menu's peers, empty until a read since connecting worked.
    pub fn tray_peers(&self) -> TrayPeers {
        self.with_devices(|devices| {
            let all = &devices.list.devices;
            TrayPeers {
                items: all
                    .iter()
                    .take(TRAY_PEER_LIMIT)
                    .filter_map(|device| devices.tray_peer(device))
                    .collect(),
                names: self.names_work().then(|| {
                    all.iter()
                        .take(TRAY_PEER_LIMIT)
                        .filter_map(|device| devices.tray_name(device))
                        .collect()
                }),
                more: (all.len() > TRAY_PEER_LIMIT).then(|| strings::menu_all_peers(all.len())),
            }
        })
        .unwrap_or_else(|| TrayPeers {
            names: self.names_work().then(Vec::new),
            ..TrayPeers::default()
        })
    }

    fn names_work(&self) -> bool {
        self.names.as_ref().and_then(Names::of).is_some()
    }

    /// Starts a read of the lists: returns it for the app to make, or `None` while no hub can
    /// list its peers or a read of these connections is already on its way.
    pub fn begin_refresh(&mut self) -> Option<LanRead> {
        if !self.can_read() || self.fetching == Some(self.generation) {
            return None;
        }
        self.fetching = Some(self.generation);
        Some(LanRead {
            generation: self.generation,
            devices: self.is_beyond_selected(),
            selected: self.connected,
        })
    }

    /// Takes the answer to a read. An answer from before a hub connected or left is dropped.
    pub fn finish_refresh(&mut self, read: LanRead, answer: impl Into<LanAnswer>) {
        if self.fetching == Some(read.generation) {
            self.fetching = None;
        }
        if read.generation != self.generation {
            return;
        }
        let answer = answer.into();
        if let Some(names) = answer.names {
            self.set_names(names);
        }
        match answer.selected {
            Some(Ok((peers, services))) => {
                self.error = None;
                self.known_peers = Some(peers.clone());
                self.snapshot = Some(LanSnapshot::new(peers, services, self.own));
            }
            Some(Err(failure)) => self.error = Some(names::describe(&failure)),
            None => {}
        }
        self.is_older_agent = read.devices && answer.devices.is_none();
        match answer.devices {
            Some(Ok(list)) => {
                self.announce_silent(&list);
                self.devices_error = None;
                self.devices = Some(list);
            }
            Some(Err(failure)) => self.devices_error = Some(names::describe(&failure)),
            None => {
                self.devices = None;
                self.devices_error = None;
            }
        }
        self.follow_open_peer();
    }

    /// Says once that a hub stopped answering. One the status has as down is announced with the
    /// status.
    fn announce_silent(&mut self, list: &DeviceList) {
        if !self.active {
            return;
        }
        let was_answering = |id: ProfileId| {
            self.devices.as_ref().is_some_and(|before| {
                before
                    .hubs
                    .iter()
                    .any(|hub| hub.id == id && hub.listing == HubListing::Current)
            })
        };
        let silent = list.hubs.iter().filter(|hub| {
            let is_down = self
                .hubs
                .iter()
                .any(|now| now.id == hub.id && now.phase == Phase::Down);
            hub.listing == HubListing::LastKnown && was_answering(hub.id) && !is_down
        });
        let texts: Vec<String> = silent
            .map(|hub| strings::hub_unreachable(hub.name.as_str()))
            .collect();
        self.announcements.extend(texts);
    }

    /// Learns the open peer's name and addresses from the lists just read, so its page stays on
    /// it when its first address changes.
    fn follow_open_peer(&mut self) {
        let Some(open) = &self.open else {
            return;
        };
        let known = open.keys.clone();
        let found = self.with_devices(|devices| {
            devices::find(devices.list, &known)
                .map(|device| (device.name.to_string(), devices::keys(device)))
        });
        let Some((name, mut keys)) = found.flatten() else {
            return;
        };
        // Where it was on a hub that lists it no more, since that hub may only be off for now.
        let before = known
            .into_iter()
            .filter(|key| keys.iter().all(|now| now.hub != key.hub))
            .collect::<Vec<_>>();
        keys.extend(before);
        self.open = Some(OpenPeer { name, keys });
    }

    /// Leaving or reaching a readable LAN starts a new generation: older lists are dropped, so
    /// presence is never shown from before a disconnect, and late answers are ignored.
    fn set_connected(&mut self, connected: bool) {
        if connected == self.connected {
            return;
        }
        self.connected = connected;
        self.generation += 1;
        self.error = None;
        self.snapshot = None;
    }

    // The Peers view

    pub fn peer_rows(&self) -> Vec<PeerRow> {
        self.with_devices(|devices| devices.rows(self.query.trim()))
            .unwrap_or_default()
    }

    /// "5 peers · 4 online", "5 peers on home · 4 online" where there are several hubs, or
    /// "7 peers on 2 hubs · 6 online" once two of them list peers.
    pub fn peers_count_line(&self) -> String {
        self.with_devices(|devices| devices.count_line())
            .unwrap_or_default()
    }

    /// What the view says about the hubs whose peers are not listed as they are now.
    pub fn hub_notices(&self) -> Vec<HubNotice> {
        self.with_devices(|devices| devices.notices())
            .unwrap_or_default()
    }

    /// The link beside the count, to the Hubs page; `None` with one hub.
    pub fn hubs_link(&self) -> Option<&'static str> {
        self.hub_name()?;
        let connected = self
            .hubs
            .iter()
            .filter(|hub| hub.phase != Phase::Off)
            .count();
        Some(if connected > 1 && !self.is_older_agent {
            strings::MANAGE_HUBS
        } else {
            strings::CHANGE_HUB
        })
    }

    /// "3 services on home", over the Services view's lists; `None` with one hub.
    pub fn services_count_line(&self) -> Option<String> {
        self.hub_name()?;
        let count = self.service_rows().len();
        Some(self.on_hub(text::count(
            count,
            strings::SERVICES_ONE,
            strings::services_many,
        )))
    }

    fn on_hub(&self, count: String) -> String {
        match self.hub_name() {
            Some(hub) => strings::on_hub(&count, hub),
            None => count,
        }
    }

    /// No hub has another peer yet, and none has anything to say about that.
    pub fn is_peers_empty(&self) -> bool {
        self.with_devices(|devices| devices.list.devices.is_empty() && devices.notices().is_empty())
            .unwrap_or_default()
    }

    /// Peers exist, but none matches the search.
    pub fn is_no_match(&self) -> bool {
        self.with_devices(|devices| {
            !devices.list.devices.is_empty() && devices.rows(self.query.trim()).is_empty()
        })
        .unwrap_or_default()
    }

    pub fn no_match_text(&self) -> String {
        strings::peers_no_match(self.query.trim())
    }

    // The Services view

    /// The snapshot the Services view lists: the live one, else the saved one.
    fn shown(&self) -> Option<&LanSnapshot> {
        if self.state() == LanState::Ready {
            self.snapshot.as_ref()
        } else if self.is_saved_list() {
            self.saved.as_ref()
        } else {
            None
        }
    }

    fn service_rows(&self) -> Vec<ServiceRow> {
        if let Some(snapshot) = self
            .snapshot
            .as_ref()
            .filter(|_| self.state() == LanState::Ready)
        {
            return snapshot
                .services
                .iter()
                .map(|view| snapshot.service_row(view, self.text(), self.hub_name()))
                .collect();
        }
        let (Some(saved), Some(off)) = (self.shown(), self.saved_mode()) else {
            return Vec::new();
        };
        saved
            .services
            .iter()
            .map(|view| saved.saved_row(view, off, self.hub_name()))
            .collect()
    }

    /// "All · 5".
    pub fn all_label(&self) -> String {
        strings::filter_all(self.service_rows().len())
    }

    /// "Reachable · 3".
    pub fn reachable_label(&self) -> String {
        let reachable = self
            .service_rows()
            .iter()
            .filter(|row| row.reach == Reach::Reachable)
            .count();
        strings::filter_reachable(reachable)
    }

    /// The shown services grouped by peer, peers by name.
    pub fn service_groups(&self) -> Vec<ServiceGroup> {
        let Some(snapshot) = self.shown() else {
            return Vec::new();
        };
        let mut shown = self.service_rows();
        if self.filter == ServiceFilter::Reachable {
            shown.retain(|row| row.reach == Reach::Reachable);
        }
        let mut peers: Vec<String> = shown.iter().map(|row| row.peer.clone()).collect();
        peers.sort();
        peers.dedup();
        peers
            .into_iter()
            .map(|peer| {
                let heading = snapshot.find(&peer).map_or_else(
                    || peer.clone(),
                    |status| {
                        let address = status.peer.address(snapshot.overlay).to_string();
                        strings::service_group_heading(&peer, &address)
                    },
                );
                let rows = shown
                    .iter()
                    .filter(|row| row.peer == peer)
                    .cloned()
                    .collect();
                ServiceGroup {
                    peer,
                    heading,
                    rows,
                }
            })
            .collect()
    }

    /// No peer announces a service: "No services yet".
    pub fn is_services_empty(&self) -> bool {
        self.shown().is_some() && self.service_rows().is_empty()
    }

    /// Services exist, but none answered the last check.
    pub fn is_none_reachable(&self) -> bool {
        !self.service_rows().is_empty() && self.service_groups().is_empty()
    }

    // A peer's page

    /// Opens the page of the device a row is about.
    pub fn open_detail(&mut self, key: &DeviceKey) {
        self.open = Some(OpenPeer {
            name: key.name.to_string(),
            keys: vec![key.clone()],
        });
        self.follow_open_peer();
    }

    /// The page of the peer last opened, from the latest read; `None` before one was opened.
    pub fn detail(&self) -> Option<PeerDetail> {
        let open = self.open.as_ref()?;
        let found = self.with_devices(|devices| {
            devices::find(devices.list, &open.keys).map(|device| devices.detail(device))
        });
        Some(match found {
            Some(Some(detail)) => detail,
            missing => PeerDetail {
                name: open.name.clone(),
                is_gone: missing.is_some(),
                gone_text: if self.hub_name.is_some() {
                    strings::peer_gone_or_hub(&open.name)
                } else {
                    strings::peer_gone(&open.name)
                },
                ..PeerDetail::default()
            },
        })
    }
}

/// The change that sets, or with `None` clears, this device's level of a row's service for every
/// hub.
fn level_for_all(row: &ServiceRow, level: Option<AccessLevel>) -> Option<ServiceLevelChange> {
    Some(ServiceLevelChange {
        peer: row.peer.parse().ok()?,
        protocol: row.protocol,
        port: row.port_number.try_into().ok()?,
        level,
        profile: None,
    })
}

fn hub_now(hub: &ProfileStatus) -> HubNow {
    HubNow {
        id: hub.id,
        name: hub.name.to_string(),
        is_selected: hub.selected,
        phase: Phase::of(&hub.connection),
        is_internet: hub
            .connection
            .selection()
            .is_some_and(|selection| selection.profile == Profile::Internet),
        local: hub.lan_direct.peers.clone(),
    }
}

/// Whether the page has peers of the hub or something to say about it.
fn is_answered(hub: &ListedHub) -> bool {
    hub.listing != HubListing::Connecting
}

#[cfg(test)]
mod tests {
    use contract::{AgentError, Error};
    use fake_agent::lan::Lan;
    use shared::{
        ConnectionState, DeviceKind, Exit, HostNumber, Overlay, Peer, PeerStatus, Presence,
        Reachability, Routes, Selection, ServiceSpec, Timestamp,
        api::ServiceList,
        device_list::{DeviceAddress, ProvenPeer},
        peer_names::{NameSupport, NamedHub, NamedPeer, PeerNames},
    };

    use super::*;
    use crate::{
        hubs::tests::{UP, hub},
        status::tests::{FULL, SINCE, status},
    };

    /// A day at 09:30 UTC.
    const NOW: Timestamp = Timestamp::from_unix_seconds(1_764_322_200);

    /// Reads times as "HH:MM" in UTC, and dates as "day N".
    struct UtcClock;

    impl TimeText for UtcClock {
        fn describe(&self, at: Timestamp) -> String {
            let seconds = at.unix_seconds();
            if NOW.seconds_since(at) >= 24 * 3600 {
                return format!("day {}", seconds / 86_400);
            }
            let minutes = seconds.rem_euclid(86_400) / 60;
            format!("{:02}:{:02}", minutes / 60, minutes % 60)
        }

        fn now(&self) -> Timestamp {
            NOW
        }
    }

    fn connected() -> AgentStatus {
        status(
            ConnectionState::Connected {
                selection: FULL,
                since: SINCE,
            },
            Routes::default(),
        )
    }

    fn with_profile(mut status: AgentStatus, profile: Profile) -> AgentStatus {
        let selection = Selection {
            profile,
            exit: Exit::Reality,
        };
        status.selection = Some(selection);
        if let ConnectionState::Connected { since, .. } = status.connection {
            status.connection = ConnectionState::Connected { selection, since };
        }
        status
    }

    fn sample() -> (PeerList, ServiceList) {
        let lan = Lan::sample(NOW);
        (lan.peers(NOW), lan.services())
    }

    /// The lists as the agent answers them, with no level of this device's own.
    fn live((peers, services): (PeerList, ServiceList)) -> (PeerList, Vec<ServiceView>) {
        (
            peers,
            services
                .services
                .into_iter()
                .map(ServiceView::from)
                .collect(),
        )
    }

    fn model(status: &AgentStatus) -> LanModel {
        let mut model = LanModel::new(Box::new(UtcClock));
        model.apply(status);
        model
    }

    /// A connected model that has read the sample LAN.
    fn read(answer: Result<(PeerList, ServiceList), CallFailure>) -> LanModel {
        let mut model = model(&connected());
        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, answer.map(live));
        model
    }

    fn row(model: &LanModel, port: u16) -> ServiceRow {
        model
            .service_groups()
            .into_iter()
            .flat_map(|group| group.rows)
            .find(|row| row.endpoint.ends_with(&format!(":{port}")))
            .unwrap()
    }

    /// Opens the page of the first row called `name`.
    fn open(model: &mut LanModel, name: &str) {
        let rows = model.peer_rows();
        let row = rows.iter().find(|row| row.name == name).unwrap();
        model.open_detail(&row.key);
    }

    fn names(rows: &[PeerRow]) -> Vec<&str> {
        rows.iter().map(|row| row.name.as_str()).collect()
    }

    /// A row's line with ordinary spaces.
    fn line(row: &PeerRow) -> String {
        row.line
            .split(char::is_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Connected to home alone, which reaches the peers at `addresses` over the local network.
    fn with_local(addresses: &[&str]) -> AgentStatus {
        let mut home = hub(0, "home", UP);
        home.lan_direct.peers = addresses
            .iter()
            .map(|address| address.parse().unwrap())
            .collect();
        AgentStatus {
            profiles: vec![home],
            ..connected()
        }
    }

    #[test]
    fn test_peers_list_others_online_first_with_the_designs_lines() {
        let model = read(Ok(sample()));
        let rows = model.peer_rows();

        assert_eq!(model.state(), LanState::Ready);
        assert_eq!(model.peers_count_line(), "5 peers · 4 online");
        assert_eq!(
            names(&rows),
            ["desk-01", "laptop-02", "nas-04", "phone-05", "phone-03"]
        );
        assert_eq!(line(&rows[2]), "Node · Online · 1 subnet · 3 services");
        assert_eq!(
            rows[2].addresses,
            [RowAddress {
                address: "10.66.0.24".to_owned(),
                hub: None,
            }]
        );
        assert_eq!(
            rows[2].accessible_name,
            "nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24"
        );
        assert_eq!(line(&rows[4]), "Phone · Last seen 2 h ago");
        assert_eq!(rows[4].dot, Dot::Offline);
        assert_eq!(line(&rows[1]), "Node · Online · 1 service");
    }

    #[test]
    fn test_a_rows_line_wraps_only_after_a_separator() {
        let rows = read(Ok(sample())).peer_rows();

        let pieces: Vec<&str> = rows[2].line.split(' ').collect();

        assert_eq!(pieces.len(), 4, "{pieces:?}");
        assert!(pieces[..3].iter().all(|piece| piece.ends_with('·')));
    }

    #[test]
    fn test_a_peer_on_the_local_network_says_so_everywhere_as_the_status_changes() {
        let mut model = read(Ok(sample()));
        open(&mut model, "nas-04");
        assert_eq!(model.detail().unwrap().path, None, "no hub is named");

        model.apply(&with_local(&["10.66.0.24", "10.66.0.26"]));
        open(&mut model, "nas-04");

        let rows = model.peer_rows();
        assert_eq!(
            line(&rows[2]),
            "Node · Online · Local network · 1 subnet · 3 services"
        );
        assert_eq!(
            rows[2].accessible_name,
            "nas-04, Node, Online, Local network, 1 subnet, 3 services, 10.66.0.24"
        );
        assert_eq!(line(&rows[3]), "Phone · Online · Local network");
        assert_eq!(line(&rows[1]), "Node · Online · 1 service");
        assert_eq!(
            model.tray_peers().items[2].label,
            "nas-04 · Online · Local network · 10.66.0.24"
        );
        let path = |model: &LanModel| model.detail().unwrap().path;
        assert_eq!(path(&model).as_deref(), Some("Local network, encrypted"));

        model.apply(&with_local(&[]));

        assert_eq!(path(&model).as_deref(), Some("Through home"));
        assert_eq!(
            line(&model.peer_rows()[2]),
            "Node · Online · 1 subnet · 3 services"
        );
    }

    #[test]
    fn test_a_peer_the_list_has_as_offline_is_not_on_the_local_network() {
        let mut model = read(Ok(sample()));

        model.apply(&with_local(&["10.66.0.25"]));
        open(&mut model, "phone-03");

        assert_eq!(line(&model.peer_rows()[4]), "Phone · Last seen 2 h ago");
        assert_eq!(
            model.tray_peers().items[4].label,
            "phone-03 · Last seen 2 h ago · 10.66.0.25"
        );
        assert_eq!(
            model.detail().unwrap().path.as_deref(),
            Some("Through home")
        );
    }

    #[test]
    fn test_search_matches_a_name_or_an_address() {
        let mut model = read(Ok(sample()));

        model.query = "PHONE".to_owned();
        assert_eq!(names(&model.peer_rows()), ["phone-05", "phone-03"]);

        model.query = "0.24".to_owned();
        assert_eq!(names(&model.peer_rows()), ["nas-04"]);

        model.query = " printer ".to_owned();
        assert!(model.is_no_match());
        assert_eq!(model.no_match_text(), "No peers match printer.");
        assert_eq!(model.peers_count_line(), "5 peers · 4 online");
    }

    #[test]
    fn test_a_lan_of_this_device_alone_shows_the_empty_pages() {
        let lan = Lan::empty(NOW);
        let model = read(Ok((lan.peers(NOW), lan.services())));

        assert!(model.is_peers_empty());
        assert!(!model.is_no_match());
        assert_eq!(model.peers_count_line(), "0 peers · 0 online");
        assert!(model.is_services_empty());
        assert!(model.service_groups().is_empty());
    }

    #[test]
    fn test_this_devices_own_services_are_left_out() {
        let (peers, mut services) = sample();
        let mut own = services.services[0].clone();
        own.peer = "laptop-07".parse().unwrap();
        services.services.push(own);

        let model = read(Ok((peers, services)));

        assert!(
            model
                .service_groups()
                .iter()
                .all(|group| group.peer != "laptop-07")
        );
    }

    #[test]
    fn test_services_group_by_peer_with_the_filter() {
        let mut model = read(Ok(sample()));

        assert_eq!(model.all_label(), "All · 6");
        assert_eq!(model.reachable_label(), "Reachable · 3");
        let headings: Vec<String> = model
            .service_groups()
            .into_iter()
            .map(|group| group.heading)
            .collect();
        assert_eq!(
            headings,
            [
                "desk-01 · 10.66.0.22",
                "laptop-02 · 10.66.0.23",
                "nas-04 · 10.66.0.24"
            ]
        );

        model.filter = ServiceFilter::Reachable;
        let shown: Vec<String> = model
            .service_groups()
            .into_iter()
            .flat_map(|group| group.rows)
            .map(|row| row.name)
            .collect();
        assert_eq!(shown, ["Remote desktop", "SSH", "File share"]);
        assert!(!model.is_none_reachable());
    }

    #[test]
    fn test_none_reachable_shows_its_own_line() {
        let (peers, mut services) = sample();
        services
            .services
            .retain(|entry| !matches!(entry.reachability, Reachability::Reachable { .. }));
        let mut model = read(Ok((peers, services)));

        model.filter = ServiceFilter::Reachable;

        assert!(model.is_none_reachable());
        assert!(!model.is_services_empty());
    }

    #[test]
    fn test_each_service_row_says_its_state_and_offers_one_action() {
        let model = read(Ok(sample()));

        let share = row(&model, 445);
        assert_eq!(share.detail, "TCP 445 · Reachable");
        assert_eq!(share.action, ServiceAction::Copy);
        assert_eq!(share.action_label, "Copy");
        assert_eq!(share.action_name, "Copy 10.66.0.24:445");
        assert_eq!(share.copy_label(), "Copy 10.66.0.24:445");
        assert_eq!(share.note, None);

        let photos = row(&model, 8080);
        assert_eq!(photos.detail, "TCP 8080 · Not reachable");
        assert_eq!(photos.note.as_deref(), Some("No answer at 09:29"));
        assert_eq!(photos.action, ServiceAction::CheckAgain);
        assert_eq!(photos.action_name, "Check Photos web app again");
        assert_eq!(photos.link.as_deref(), Some("http://10.66.0.24:8080/"));
        assert_eq!(
            photos.accessible_name,
            "Photos web app, TCP 8080, Not reachable, No answer at 09:29, Access: follows the \
             profile"
        );

        let media = row(&model, 8096);
        assert_eq!(media.detail, "TCP 8096 · Checking…");
        assert_eq!(media.action, ServiceAction::Copy);

        let game = row(&model, 27015);
        assert_eq!(game.detail, "UDP 27015 · Not checked");
    }

    #[test]
    fn test_only_tcp_services_on_web_ports_get_a_browser_link() {
        let link = |protocol, port| {
            let spec = ServiceSpec {
                name: "Web".parse().unwrap(),
                protocol,
                port: std::num::NonZeroU16::new(port).unwrap(),
                level: Default::default(),
            };
            text::web_link(&spec, "10.66.0.24")
        };

        assert_eq!(
            link(shared::Protocol::Tcp, 8080).as_deref(),
            Some("http://10.66.0.24:8080/")
        );
        assert_eq!(
            link(shared::Protocol::Tcp, 80).as_deref(),
            Some("http://10.66.0.24/")
        );
        assert_eq!(
            link(shared::Protocol::Tcp, 443).as_deref(),
            Some("https://10.66.0.24/")
        );
        assert_eq!(
            link(shared::Protocol::Tcp, 8443).as_deref(),
            Some("https://10.66.0.24:8443/")
        );
        assert_eq!(link(shared::Protocol::Tcp, 22), None);
        assert_eq!(link(shared::Protocol::Udp, 8080), None);
    }

    #[test]
    fn test_a_reachable_web_service_opens_in_the_browser() {
        let (peers, mut services) = sample();
        for entry in &mut services.services {
            if entry.service.port.get() == 8080 {
                entry.reachability = Reachability::Reachable { checked_at: NOW };
            }
        }
        let model = read(Ok((peers, services)));

        let photos = row(&model, 8080);

        assert_eq!(photos.action, ServiceAction::Open);
        assert_eq!(photos.action_label, "Open in Browser");
        assert_eq!(photos.action_name, "Open Photos web app in browser");
    }

    #[test]
    fn test_a_peers_page_shows_presence_address_subnets_and_services() {
        let mut model = read(Ok(sample()));

        open(&mut model, "nas-04");
        let nas = model.detail().unwrap();

        assert_eq!(nas.subtitle, "Node · Online · seen 48 s ago");
        assert_eq!(nas.address, "10.66.0.24");
        assert_eq!(nas.entries, []);
        assert_eq!(nas.subnets.len(), 1);
        assert_eq!(nas.subnets[0].subnets, ["192.168.50.0/24"]);
        assert_eq!(nas.subnets[0].label, "Published Subnet");
        assert_eq!(
            nas.subnets[0].hint,
            "Devices on nas-04's network, reached through nas-04"
        );
        assert_eq!(nas.services_title, "Services");
        let services: Vec<&str> = nas.services.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(services, ["File share", "Photos web app", "Media server"]);
        assert!(nas.is_services_visible);
        assert!(!nas.is_phone_note_visible);

        open(&mut model, "desk-01");
        let desk = model.detail().unwrap();
        assert_eq!(desk.subtitle, "Node · Online · seen 12 s ago");
        assert!(desk.subnets.is_empty());
        assert!(!desk.is_no_services_visible);

        open(&mut model, "laptop-02");
        assert_eq!(
            model.detail().unwrap().subtitle,
            "Node · Online · seen 1 min ago"
        );
    }

    #[test]
    fn test_a_node_without_services_says_so() {
        let (peers, mut services) = sample();
        services
            .services
            .retain(|entry| entry.peer.as_str() != "laptop-02");
        let mut model = read(Ok((peers, services)));

        open(&mut model, "laptop-02");
        let laptop = model.detail().unwrap();

        assert!(laptop.is_no_services_visible);
        assert_eq!(laptop.no_services_text, "laptop-02 announces no services.");
    }

    #[test]
    fn test_a_sing_box_phones_page_has_the_phone_note_instead_of_services() {
        let mut model = read(Ok(sample()));

        open(&mut model, "phone-03");
        let phone = model.detail().unwrap();

        assert_eq!(phone.subtitle, "Phone · Last seen 2 h ago");
        assert!(phone.is_phone_note_visible);
        assert!(!phone.is_services_visible);
        assert!(!phone.is_no_services_visible);
    }

    #[test]
    fn test_a_phone_with_groupns_app_has_no_note_and_only_the_services_it_announces() {
        let mut model = read(Ok(sample()));
        open(&mut model, "phone-05");
        let phone = model.detail().unwrap();
        assert!(!phone.is_phone_note_visible);
        assert!(!phone.is_services_visible);

        let (peers, mut services) = sample();
        services.services[0].peer = "phone-05".parse().unwrap();
        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, Ok(live((peers, services))));

        let phone = model.detail().unwrap();
        assert!(phone.is_services_visible);
        assert_eq!(phone.services.len(), 1);
    }

    #[test]
    fn test_a_peers_page_follows_each_read_and_says_when_it_is_gone() {
        let mut model = read(Ok(sample()));
        open(&mut model, "phone-03");
        let (mut peers, services) = sample();
        for status in &mut peers.peers {
            if status.peer.name().as_str() == "phone-03" {
                status.presence = Presence::Online {
                    last_handshake: Timestamp::from_unix_seconds(NOW.unix_seconds() - 10),
                };
            }
        }

        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, Ok(live((peers.clone(), services.clone()))));
        let phone = model.detail().unwrap();
        assert_eq!(phone.subtitle, "Phone · Online · seen 10 s ago");
        assert!(!phone.is_gone);

        peers
            .peers
            .retain(|status| status.peer.name().as_str() != "phone-03");
        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, Ok(live((peers, services))));
        let phone = model.detail().unwrap();
        assert!(phone.is_gone);
        assert_eq!(
            phone.gone_text,
            "phone-03 is no longer on the peers list. An admin may have changed its address \
             or removed it."
        );
    }

    #[test]
    fn test_reads_are_wanted_only_while_a_lan_page_shows_and_connected() {
        let mut model = model(&connected());
        assert!(!model.wants_reads());
        assert_eq!(model.state(), LanState::Loading);

        model.set_active(true);
        assert!(model.wants_reads());

        model.apply(&status(ConnectionState::Off, Routes::default()));
        assert!(!model.wants_reads());
        assert_eq!(model.begin_refresh(), None);
    }

    #[test]
    fn test_the_tray_wants_reads_with_no_page_shown_and_a_page_then_reads_now() {
        let mut model = model(&connected());

        model.set_background(true);
        assert!(model.wants_reads());
        assert!(!model.take_read_now());

        model.set_active(true);
        assert!(model.take_read_now());
        assert!(!model.take_read_now());
        model.set_active(false);
        assert!(model.wants_reads());

        model.set_background(false);
        assert!(!model.wants_reads());
        model.apply(&status(ConnectionState::Off, Routes::default()));
        model.set_background(true);
        assert!(!model.wants_reads());
    }

    #[test]
    fn test_the_tray_lists_peers_in_the_peers_order_with_presence_and_address() {
        let model = read(Ok(sample()));

        let peers = model.tray_peers();
        let labels: Vec<&str> = peers.items.iter().map(|peer| peer.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "desk-01 · Online · 10.66.0.22",
                "laptop-02 · Online · 10.66.0.23",
                "nas-04 · Online · 10.66.0.24",
                "phone-05 · Online · 10.66.0.26",
                "phone-03 · Last seen 2 h ago · 10.66.0.25",
            ]
        );
        assert_eq!(peers.items[2].address, "10.66.0.24");
        assert_eq!(peers.more, None);
    }

    #[test]
    fn test_the_tray_lists_ten_peers_and_offers_all_of_them() {
        let (mut peers, services) = sample();
        let own = peers
            .peers
            .iter()
            .find(|status| status.peer.name().as_str() == "laptop-07")
            .cloned()
            .unwrap();
        peers.peers = vec![own];
        for number in 1..=14_u8 {
            let presence = if number % 2 == 0 {
                Presence::Online {
                    last_handshake: Timestamp::from_unix_seconds(NOW.unix_seconds() - 30),
                }
            } else {
                Presence::Offline { last_seen: None }
            };
            let peer = Peer::new(
                format!("peer-{number:02}").parse().unwrap(),
                DeviceKind::Node,
                HostNumber::new(30 + number).unwrap(),
                Vec::new(),
            )
            .unwrap();
            peers.peers.push(PeerStatus { peer, presence });
        }

        let model = read(Ok((peers, services)));

        let tray = model.tray_peers();
        let shown: Vec<&str> = tray
            .items
            .iter()
            .map(|peer| peer.label.split(" · ").next().unwrap())
            .collect();
        assert_eq!(
            shown,
            [
                "peer-02", "peer-04", "peer-06", "peer-08", "peer-10", "peer-12", "peer-14",
                "peer-01", "peer-03", "peer-05",
            ]
        );
        assert_eq!(tray.more.as_deref(), Some("All 14 Peers…"));
    }

    #[test]
    fn test_the_tray_has_no_peers_before_a_read_or_after_going_down() {
        let mut model = read(Ok(sample()));
        assert_eq!(model.tray_peers().items.len(), 5);

        model.apply(&status(ConnectionState::Off, Routes::default()));

        assert_eq!(model.tray_peers(), TrayPeers::default());
    }

    #[test]
    fn test_one_read_at_a_time() {
        let mut model = model(&connected());

        let read = model.begin_refresh().unwrap();
        assert!(model.is_refreshing());
        assert_eq!(model.begin_refresh(), None);

        model.finish_refresh(read, Ok(live(sample())));
        assert!(!model.is_refreshing());
        assert!(model.begin_refresh().is_some());
    }

    #[test]
    fn test_off_shows_the_not_connected_page_with_connect() {
        let mut model = model(&status(ConnectionState::Off, Routes::default()));

        assert_eq!(model.state(), LanState::NotConnected);
        assert_eq!(model.message_title(), "Not Connected");
        assert_eq!(
            model.message_body(),
            "Peers and their services show while GrouPN is connected."
        );
        assert!(model.is_connect_visible());
        assert!(model.is_message_visible());

        model.apply(&status(
            ConnectionState::Connecting { selection: FULL },
            Routes::default(),
        ));
        assert!(!model.is_connect_visible());
        assert_eq!(
            model.message_body(),
            "Peers and their services show once the tunnel is up."
        );

        model.apply(&connected());
        assert_eq!(model.state(), LanState::Loading);
        assert_eq!(model.message_body(), "Loading peers…");
    }

    #[test]
    fn test_going_down_drops_the_lists_so_old_presence_never_shows() {
        let mut model = read(Ok(sample()));
        assert_eq!(model.peer_rows().len(), 5);

        model.apply(&status(
            ConnectionState::Down {
                selection: FULL,
                since: SINCE,
            },
            Routes::default(),
        ));

        assert_eq!(model.state(), LanState::NotConnected);
        assert_eq!(
            model.message_body(),
            "The VPN is down. Peers and their services show once it is back."
        );
        assert_eq!(model.snapshot(), None);
        assert!(model.peer_rows().is_empty());
        assert!(model.service_groups().is_empty());
    }

    #[test]
    fn test_the_internet_profile_offers_switch_to_lan_and_reads_nothing() {
        let mut model = model(&with_profile(connected(), Profile::Internet));
        model.set_active(true);

        assert_eq!(model.state(), LanState::InternetProfile);
        assert_eq!(
            model.message_title(),
            "LAN Features Are Off in the Internet Profile"
        );
        assert!(
            model
                .message_body()
                .starts_with("This profile sends only internet traffic through GrouPN")
        );
        assert!(model.is_switch_to_lan_visible());
        assert!(!model.is_connect_visible());
        assert!(!model.wants_reads());
        assert_eq!(model.begin_refresh(), None);
    }

    #[test]
    fn test_a_first_read_the_server_refuses_shows_why_with_try_again() {
        let refused = CallFailure::Refused(Error::Agent(AgentError::ServerUnreachable));
        let mut model = read(Err(refused));

        assert_eq!(model.state(), LanState::Failed);
        assert_eq!(model.message_title(), "Couldn't Load Peers");
        assert_eq!(
            model.message_body(),
            "The server didn't answer. Check this device's internet connection."
        );
        assert!(model.is_try_again_visible());

        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, Ok(live(sample())));
        assert_eq!(model.state(), LanState::Ready);
        assert_eq!(model.error(), None);
    }

    #[test]
    fn test_a_later_failed_read_keeps_the_lists_with_a_banner() {
        let mut model = read(Ok(sample()));

        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, Err(CallFailure::Unavailable));

        assert_eq!(model.state(), LanState::Ready);
        assert!(model.has_stale_error());
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
        assert_eq!(model.peer_rows().len(), 5);
    }

    #[test]
    fn test_an_answer_that_arrives_after_a_disconnect_is_dropped() {
        let mut model = model(&connected());
        let read = model.begin_refresh().unwrap();

        model.apply(&status(ConnectionState::Off, Routes::default()));
        model.finish_refresh(read, Ok(live(sample())));

        assert!(!model.is_refreshing());
        assert_eq!(model.snapshot(), None);
        assert_eq!(model.state(), LanState::NotConnected);
    }

    #[test]
    fn test_times_read_in_seconds_minutes_hours_then_a_date() {
        let clock = UtcClock;
        let text = LanText::new(&clock);
        let ago =
            |seconds: i64| text.ago(Timestamp::from_unix_seconds(NOW.unix_seconds() - seconds));

        assert_eq!(ago(-5), "0 s ago");
        assert_eq!(ago(59), "59 s ago");
        assert_eq!(ago(5 * 60), "5 min ago");
        assert_eq!(ago(23 * 3600), "23 h ago");
        assert_eq!(ago(48 * 3600), "day 20418");
        assert_eq!(
            text.presence_line(Presence::Offline { last_seen: None }),
            "Never seen"
        );
    }

    /// The sample's services as the agent saves them, Remote desktop on desk-01 set to Full by
    /// this device.
    fn saved(as_of: Option<Timestamp>) -> SavedServices {
        let (_, services) = live(sample());
        let services = services
            .into_iter()
            .map(|mut view| {
                if view.entry.service.port.get() == 3389 {
                    view.local_level = Some(shared::AccessLevel::Full);
                }
                view
            })
            .collect();
        SavedServices { services, as_of }
    }

    fn off() -> AgentStatus {
        status(ConnectionState::Off, Routes::default())
    }

    #[test]
    fn test_rows_carry_the_level_and_its_menu() {
        let model = read(Ok(sample()));

        let desktop = row(&model, 3389);
        let ssh = row(&model, 22);

        assert_eq!(desktop.access_line, "Access: follows the profile");
        assert_eq!(desktop.level_choice, LevelChoice::Default);
        assert_eq!(
            desktop.level_label(LevelChoice::Default),
            "desk-01's Choice: Follows the Profile"
        );
        assert_eq!(
            desktop.level_label(LevelChoice::Level(shared::AccessLevel::Full)),
            "Always, Even While GrouPN Is Off"
        );
        assert_eq!(
            desktop.level_word(LevelChoice::Default),
            "follows the profile"
        );
        assert_eq!(
            desktop.level_word(LevelChoice::Level(shared::AccessLevel::Full)),
            "always, even while GrouPN is off"
        );
        assert_eq!(ssh.access_line, "Access: always, even while GrouPN is off");
    }

    #[test]
    fn test_off_shows_the_saved_list_with_what_is_kept_and_when() {
        let mut model = read(Ok(sample()));
        model.set_active(true);
        model.apply(&off());

        assert!(model.wants_saved_read());
        assert!(model.is_services_message_visible());
        let read = model.begin_saved_read().unwrap();
        assert_eq!(model.begin_saved_read(), None);
        model.finish_saved_read(read, Ok(saved(Some(NOW))));

        assert!(model.is_saved_list());
        assert!(!model.is_services_message_visible());
        assert!(!model.wants_saved_read());
        assert_eq!(
            model.saved_note(),
            "Off. Only services set to always, even while GrouPN is off, are reachable now. \
             List as of 09:30."
        );
        let desktop = row(&model, 3389);
        assert!(desktop.is_kept);
        assert_eq!(desktop.detail, "TCP 3389 · Kept reachable");
        assert_eq!(desktop.action, ServiceAction::Copy);
        assert_eq!(
            desktop.access_line,
            "Access: always, even while GrouPN is off · set by you"
        );
        let share = row(&model, 445);
        assert!(!share.is_kept);
        assert_eq!(share.detail, "TCP 445 · Not while GrouPN is off");
        assert_eq!(share.action, ServiceAction::None);
    }

    #[test]
    fn test_the_internet_profile_keeps_internet_and_full_services() {
        let mut model = model(&with_profile(connected(), Profile::Internet));
        model.set_active(true);

        let read = model.begin_saved_read().unwrap();
        model.finish_saved_read(read, Ok(saved(None)));

        assert_eq!(model.saved_note(), strings::SAVED_LIST_INTERNET);
        assert_eq!(row(&model, 27015).detail, "UDP 27015 · Not in this profile");
        assert!(row(&model, 445).is_kept);
        let desktop = row(&model, 3389);
        assert!(desktop.is_kept);
        assert_eq!(
            desktop.action,
            ServiceAction::None,
            "no live read gave the peer's address"
        );
    }

    #[test]
    fn test_a_saved_list_from_another_state_is_dropped() {
        let mut model = model(&off());
        model.set_active(true);
        let read = model.begin_saved_read().unwrap();

        model.apply(&with_profile(connected(), Profile::Internet));
        model.finish_saved_read(read, Ok(saved(None)));

        assert!(!model.is_saved_list());
        assert!(model.wants_saved_read());
    }

    #[test]
    fn test_a_level_change_is_sent_once_and_read_again_after() {
        let mut model = model(&off());
        model.set_active(true);
        let read = model.begin_saved_read().unwrap();
        model.finish_saved_read(read, Ok(saved(None)));
        let desktop = row(&model, 3389);

        assert_eq!(
            model.begin_set_level(&desktop, LevelChoice::Level(shared::AccessLevel::Full)),
            None,
            "the row's own choice changes nothing"
        );
        let changes = model
            .begin_set_level(&desktop, LevelChoice::Default)
            .unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].peer.as_str(), "desk-01");
        assert_eq!(changes[0].port.get(), 3389);
        assert_eq!(changes[0].level, None);
        assert_eq!(changes[0].profile, None);
        assert!(model.is_changing_level());
        assert_eq!(model.begin_set_level(&desktop, LevelChoice::Default), None);
        assert_eq!(model.level_changed(), None);

        model.finish_set_level(Ok(()));

        assert_eq!(
            model.level_changed(),
            Some("Remote desktop access: follows the profile")
        );
        assert!(!model.is_changing_level());
        assert!(model.wants_saved_read());
        assert!(
            model.is_saved_list(),
            "the list stays on screen until it is read again"
        );
        let read = model.begin_saved_read().unwrap();
        assert!(!model.wants_saved_read());
        model.finish_saved_read(read, Ok(saved(None)));
        assert!(model.is_saved_list());
    }

    fn with_hubs(selected: usize) -> AgentStatus {
        let mut status = connected();
        status.profiles = crate::hubs::tests::three();
        for (index, hub) in status.profiles.iter_mut().enumerate() {
            hub.selected = index == selected;
        }
        status
    }

    #[test]
    fn test_lists_name_the_selected_hub_and_start_over_with_another() {
        let mut model = model(&with_hubs(0));
        model.set_active(true);
        let first = model.begin_refresh().unwrap();
        model.finish_refresh(first, Ok(live(sample())));
        assert_eq!(model.peers_count_line(), "5 peers on home · 4 online");
        assert_eq!(model.hub_name(), Some("home"));
        assert!(model.services_count_line().unwrap().ends_with(" on home"));
        let late = model.begin_refresh().unwrap();

        model.apply(&with_hubs(1));

        assert_eq!(model.state(), LanState::Loading);
        assert!(model.take_read_now());
        model.finish_refresh(late, Ok(live(sample())));
        assert_eq!(
            model.state(),
            LanState::Loading,
            "home's late answer is not office's list"
        );
    }

    /// home's sample LAN and office's, as an agent that has read both lists them. `change` plays
    /// what happened to one of them, and `listings` how each stands.
    fn devices(listings: [HubListing; 2], change: impl FnOnce(&mut Lan, &mut Lan)) -> DeviceList {
        let own = Peer::new(
            "laptop-07".parse().unwrap(),
            DeviceKind::Node,
            HostNumber::new(21).unwrap(),
            Vec::new(),
        )
        .unwrap();
        let mut home = Lan::sample(NOW);
        let mut office = Lan::office(&own);
        change(&mut home, &mut office);
        let mut peers = Vec::new();
        let mut hubs = Vec::new();
        for (slot, (lan, listing)) in [home, office].iter().zip(listings).enumerate() {
            let slot = u8::try_from(slot).unwrap();
            let hub = hub(slot, ["home", "office"][usize::from(slot)], UP);
            hubs.push(ListedHub {
                id: hub.id,
                name: hub.name.clone(),
                listing,
            });
            if !matches!(listing, HubListing::Current | HubListing::LastKnown) {
                continue;
            }
            let overlay = Overlay::containing(hub.address);
            for mut peer in lan.proven(hub.id, overlay, own.host(), NOW) {
                if listing == HubListing::LastKnown {
                    peer.place.presence = None;
                }
                peers.push(peer);
            }
        }
        DeviceList {
            hubs,
            devices: shared::device_list::merge(peers),
        }
    }

    const BOTH: [HubListing; 2] = [HubListing::Current; 2];

    fn answer(list: DeviceList) -> LanAnswer {
        LanAnswer {
            devices: Some(Ok(list)),
            selected: Some(Ok(live(sample()))),
            names: None,
        }
    }

    /// home selected and office connected, both read.
    fn both(list: DeviceList) -> LanModel {
        let mut model = model(&with_hubs(0));
        model.set_active(true);
        refresh(&mut model, answer(list));
        model
    }

    fn refresh(model: &mut LanModel, answer: LanAnswer) {
        let read = model.begin_refresh().unwrap();
        model.finish_refresh(read, answer);
    }

    /// home selected, with home and office each in a state of its own.
    fn with_states(home: ConnectionState, office: ConnectionState) -> AgentStatus {
        let mut status = with_hubs(0);
        status.connection = home;
        status.profiles[0].connection = home;
        status.profiles[1].connection = office;
        status
    }

    #[test]
    fn test_two_hubs_list_every_device_once_with_its_addresses() {
        let model = both(devices(BOTH, |_, _| {}));
        let rows = model.peer_rows();

        assert_eq!(
            names(&rows),
            [
                "build-01",
                "desk-01",
                "desk-01",
                "laptop-02",
                "nas-04",
                "phone-05",
                "phone-03"
            ]
        );
        assert_eq!(model.peers_count_line(), "7 peers on 2 hubs · 6 online");
        assert_eq!(model.hubs_link(), Some("Manage Hubs"));
        assert_eq!(model.hub_notices(), []);
        assert_eq!(
            rows[4].accessible_name,
            "nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24 on home, 10.67.0.40 on office"
        );
        assert_ne!(rows[1].key, rows[2].key, "one name on two devices");
        assert_eq!(line(&rows[1]), "Node · Online · 2 services");
        assert_eq!(
            line(&rows[2]),
            "Node · Online",
            "home's desk-01 has the services"
        );
        assert_eq!(
            model.tray_peers().items[4].label,
            "nas-04 · Online · 10.66.0.24 on home"
        );
    }

    #[test]
    fn test_a_row_shows_two_addresses_and_counts_the_rest() {
        let mut list = devices(BOTH, |_, _| {});
        let nas = list
            .devices
            .iter_mut()
            .find(|device| device.name.as_str() == "nas-04")
            .unwrap();
        let mut third = nas.addresses[1].clone();
        third.address = "10.68.0.40".parse().unwrap();
        nas.addresses.push(third);

        let row = both(list).peer_rows().swap_remove(4);

        assert_eq!(row.addresses.len(), 2);
        assert_eq!(row.more.as_deref(), Some("1 more"));
        assert!(row.accessible_name.ends_with(", 1 more address"));
    }

    #[test]
    fn test_search_finds_every_name_address_and_hub() {
        let mut model = both(devices(BOTH, |_, _| {}));

        model.query = "work".to_owned();
        assert_eq!(names(&model.peer_rows()), ["phone-05"]);
        model.query = "10.67.0.4".to_owned();
        assert_eq!(
            names(&model.peer_rows()),
            ["laptop-02", "nas-04", "phone-05"]
        );
        model.query = "Office".to_owned();
        assert_eq!(model.peer_rows().len(), 5);
    }

    /// The names of home's sample LAN and of office's, as the agent works them out. `change` plays
    /// what happened to one of them.
    fn name_list(support: NameSupport, change: impl FnOnce(&mut Lan, &mut Lan)) -> NameList {
        let own = Peer::new(
            "laptop-07".parse().unwrap(),
            DeviceKind::Node,
            HostNumber::new(21).unwrap(),
            Vec::new(),
        )
        .unwrap();
        let mut home = Lan::sample(NOW);
        let mut office = Lan::office(&own);
        change(&mut home, &mut office);
        let hubs: Vec<NamedHub> = [("home", home), ("office", office)]
            .into_iter()
            .zip(0..)
            .map(|((name, lan), slot)| {
                let hub = hub(slot, name, UP);
                let this = ProvenPeer {
                    place: DeviceAddress {
                        hub: hub.id,
                        peer: own.clone(),
                        address: hub.address,
                        presence: Some(Presence::Online {
                            last_handshake: NOW,
                        }),
                    },
                    device: None,
                    names: Vec::new(),
                };
                let overlay = Overlay::containing(hub.address);
                let peers = lan.proven(hub.id, overlay, own.host(), NOW);
                NamedHub {
                    name: hub.name,
                    peers: std::iter::once(this)
                        .chain(peers)
                        .map(|peer| NamedPeer {
                            peer,
                            reached: true,
                        })
                        .collect(),
                }
            })
            .collect();
        NameList {
            support,
            entries: PeerNames::new(&hubs).entries().to_vec(),
        }
    }

    fn named(names: NameList) -> LanModel {
        let mut model = model(&with_hubs(0));
        model.set_active(true);
        let answer = LanAnswer {
            names: Some(Ok(Some(names))),
            ..answer(devices(BOTH, |_, _| {}))
        };
        refresh(&mut model, answer);
        model
    }

    /// The intro of the open peer's Names, and each name with what stands under it.
    fn page_names(model: &LanModel) -> (String, Vec<(String, String)>) {
        match model.detail().unwrap().names {
            DeviceNames::Names { intro, rows } => {
                let rows = rows.into_iter().map(|row| {
                    assert_eq!(row.copy_name, format!("Copy {}", row.name));
                    (row.name, row.note)
                });
                (intro, rows.collect())
            }
            other => panic!("expected names, got {other:?}"),
        }
    }

    fn pairs(names: &[(&str, &str)]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|(name, note)| ((*name).to_owned(), (*note).to_owned()))
            .collect()
    }

    /// Each row's last line, for the rows that have one.
    fn also(model: &LanModel) -> Vec<(String, String)> {
        let rows = model.peer_rows().into_iter();
        rows.filter_map(|row| Some((row.name, row.also?))).collect()
    }

    #[test]
    fn test_a_row_has_the_names_set_by_hand_two_at_most() {
        let model = named(name_list(NameSupport::Short, |_, _| {}));

        assert_eq!(
            also(&model),
            pairs(&[
                ("desk-01", "Also cache, docs, 6 more"),
                ("desk-01", "Also workshop"),
                ("laptop-02", "Also reception"),
                ("nas-04", "Also bank, files"),
            ])
        );
        assert_eq!(
            model.peer_rows()[4].accessible_name,
            "nas-04, Also bank, files, Node, Online, 1 subnet, 3 services, 10.66.0.24 on home, \
             10.67.0.40 on office"
        );
    }

    #[test]
    fn test_search_finds_any_name_and_shows_the_match_first() {
        let mut model = named(name_list(NameSupport::Short, |_, _| {}));

        model.query = "Photos".to_owned();
        assert_eq!(
            also(&model),
            pairs(&[("desk-01", "Also photos, cache, 6 more")])
        );
        model.query = "work".to_owned();
        assert_eq!(
            also(&model),
            pairs(&[
                ("desk-01", "Also workshop"),
                ("phone-05", "Also work-phone")
            ])
        );
        model.query = "nas".to_owned();
        assert_eq!(also(&model), pairs(&[("nas-04", "Also bank, files")]));
    }

    #[test]
    fn test_a_peers_page_has_each_name_once_with_what_it_is() {
        let mut model = named(name_list(NameSupport::Short, |_, _| {}));

        open(&mut model, "nas-04");
        let (intro, names) = page_names(&model);
        assert_eq!(
            intro,
            "Use them wherever you would type the address. They lead to 10.66.0.24."
        );
        assert_eq!(
            names,
            pairs(&[
                ("nas-04", "Its own name"),
                ("bank", "Set by hand"),
                ("files", "Set by hand"),
            ])
        );

        open(&mut model, "phone-05");
        assert_eq!(
            page_names(&model).1,
            pairs(&[
                ("phone-05", "Its name on home"),
                ("work-phone", "Its name on office"),
            ])
        );
    }

    #[test]
    fn test_a_short_name_that_leads_elsewhere_shows_in_full_with_the_reason() {
        let mut model = named(name_list(NameSupport::Short, |_, _| {}));
        let office_desk = model.peer_rows()[2].key.clone();
        model.open_detail(&office_desk);
        let (intro, names) = page_names(&model);
        assert_eq!(intro, "Use them wherever you would type the address.");
        assert_eq!(
            names,
            pairs(&[
                (
                    "desk-01.office.groupn.internal",
                    "Its full name. The short one leads to desk-01 on home"
                ),
                ("workshop", "Set by hand"),
            ])
        );

        let mut by_hand = named(name_list(NameSupport::Short, |home, _| {
            home.call("nas-04", &["build-01".parse().unwrap()]).unwrap();
        }));
        open(&mut by_hand, "build-01");
        assert_eq!(
            page_names(&by_hand).1,
            pairs(&[(
                "build-01.office.groupn.internal",
                "Its full name. The short one leads to another device on home"
            )])
        );
    }

    #[test]
    fn test_full_names_only_show_and_copy_with_the_ending() {
        let mut model = named(name_list(NameSupport::FullOnly, |_, _| {}));

        open(&mut model, "nas-04");
        let names: Vec<String> = page_names(&model)
            .1
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [
                "nas-04.groupn.internal",
                "bank.groupn.internal",
                "files.groupn.internal"
            ]
        );
        assert_eq!(
            model.own_name().as_deref(),
            Some("laptop-07.groupn.internal")
        );
        let tray = model.tray_peers().names.unwrap();
        assert_eq!(tray[0].label, "build-01.groupn.internal · Online");
    }

    #[test]
    fn test_where_no_name_works_the_page_says_so_and_nothing_else_shows() {
        let mut model = named(name_list(NameSupport::Unsupported, |_, _| {}));

        open(&mut model, "nas-04");
        assert_eq!(model.detail().unwrap().names, DeviceNames::Unsupported);
        assert_eq!(also(&model), []);
        assert_eq!(model.tray_peers().names, None);
        assert_eq!(model.own_name(), None);
        assert!(model.knows_names());
    }

    #[test]
    fn test_an_older_agent_and_an_answer_that_failed() {
        let mut model = named(name_list(NameSupport::Short, |_, _| {}));
        let failed = LanAnswer {
            names: Some(Err(CallFailure::Unavailable)),
            ..answer(devices(BOTH, |_, _| {}))
        };
        refresh(&mut model, failed);
        assert_eq!(also(&model).len(), 4, "the names stay");

        let older = LanAnswer {
            names: Some(Ok(None)),
            ..answer(devices(BOTH, |_, _| {}))
        };
        refresh(&mut model, older);
        open(&mut model, "nas-04");
        assert_eq!(model.detail().unwrap().names, DeviceNames::None);
        assert_eq!(also(&model), []);
        assert_eq!(model.tray_peers().names, None);
        assert!(!model.knows_names());
    }

    #[test]
    fn test_a_name_that_does_not_answer_now_is_left_out() {
        let mut names = name_list(NameSupport::Short, |_, _| {});
        for entry in &mut names.entries {
            entry.active = entry.hub_name.as_str() == "office";
        }
        let mut model = named(names);

        open(&mut model, "nas-04");
        assert_eq!(
            page_names(&model).1,
            pairs(&[("nas-04", "Its own name")]),
            "bank and files are home's"
        );
        assert_eq!(model.own_name(), None, "home is the selected hub");
    }

    #[test]
    fn test_the_tray_copies_the_first_name_of_the_first_ten_devices() {
        let model = named(name_list(NameSupport::Short, |_, _| {}));

        let names = model.tray_peers().names.unwrap();
        let labels: Vec<&str> = names.iter().map(|name| name.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "build-01 · Online",
                "desk-01 · Online",
                "desk-01.office.groupn.internal · Online",
                "laptop-02 · Online",
                "nas-04 · Online",
                "phone-05 · Online",
                "phone-03 · Last seen 2 h ago",
            ]
        );
        assert_eq!(names[2].name, "desk-01.office.groupn.internal");

        let mut many = named(name_list(NameSupport::Short, |_, _| {}));
        let mut list = devices(BOTH, |_, _| {});
        let copies: Vec<_> = list.devices.iter().cycle().take(14).cloned().collect();
        list.devices = copies;
        refresh(&mut many, answer(list));
        assert_eq!(many.tray_peers().names.unwrap().len(), TRAY_PEER_LIMIT);
    }

    #[test]
    fn test_names_are_asked_for_when_the_hubs_change_and_a_late_answer_is_dropped() {
        let mut model = model(&with_hubs(0));
        assert!(model.take_names_read().is_some());
        assert!(model.take_names_read().is_none(), "asked once");
        model.apply(&with_hubs(0));
        assert!(model.take_names_read().is_none(), "nothing changed");

        let mut renamed = with_hubs(0);
        renamed.profiles[1].name = "work".parse().unwrap();
        model.apply(&renamed);
        let first = model.take_names_read().unwrap();
        model.apply(&with_hubs(0));
        let second = model.take_names_read().unwrap();
        let names = name_list(NameSupport::Short, |_, _| {});
        model.finish_names_read(first, Ok(Some(names.clone())));
        assert!(!model.knows_names());
        model.finish_names_read(second, Ok(Some(names)));
        assert_eq!(model.own_name().as_deref(), Some("laptop-07"));

        model.set_unreachable();
        assert!(!model.knows_names());
    }

    #[test]
    fn test_a_device_on_two_hubs_has_an_entry_per_address() {
        let mut status = with_hubs(0);
        status.profiles[0].lan_direct.peers = vec!["10.66.0.24".parse().unwrap()];
        let mut model = both(devices(BOTH, |_, _| {}));
        model.apply(&status);

        open(&mut model, "nas-04");
        let nas = model.detail().unwrap();

        assert_eq!(nas.subtitle, "Node · Online");
        let shown: Vec<[&str; 4]> = nas
            .entries
            .iter()
            .map(|entry| {
                [&entry.label, &entry.address, &entry.state, &entry.copy_name].map(String::as_str)
            })
            .collect();
        assert_eq!(
            shown,
            [
                [
                    "On home",
                    "10.66.0.24",
                    "Online · Local network, encrypted",
                    "Copy 10.66.0.24, On home"
                ],
                [
                    "On office",
                    "10.67.0.40",
                    "Online · Through office",
                    "Copy 10.67.0.40, On office"
                ],
            ]
        );
        assert_eq!(nas.subnets[0].label, "Published Subnet on home");
        assert_eq!(nas.services_title, "Services on home");
        assert_eq!(nas.services.len(), 3);

        open(&mut model, "phone-05");
        let phone = model.detail().unwrap();
        assert_eq!(phone.entries[1].label, "On office, as work-phone");
        assert!(!phone.is_phone_note_visible);
        assert_eq!(phone.services_note, None);

        open(&mut model, "build-01");
        let build = model.detail().unwrap();
        assert_eq!(build.services_title, "Services");
        assert_eq!(
            build.services_note.as_deref(),
            Some("Services show for the selected hub, home.")
        );
        assert!(!build.is_services_visible);
    }

    #[test]
    fn test_an_open_page_follows_its_device_when_the_first_address_changes() {
        let mut model = both(devices(BOTH, |_, _| {}));
        open(&mut model, "phone-05");
        assert_eq!(model.detail().unwrap().entries[0].address, "10.66.0.26");

        refresh(
            &mut model,
            answer(devices(BOTH, |home, _| {
                home.set_online("phone-05", false, NOW).unwrap();
            })),
        );

        let phone = model.detail().unwrap();
        assert!(!phone.is_gone);
        assert_eq!(phone.entries[0].address, "10.67.0.42");
        assert_eq!(phone.subtitle, "Phone · Online");
        assert_eq!(phone.entries[1].state, "Last seen 30 s ago");
        let tray = model.tray_peers();
        assert_eq!(tray.items[5].address, "10.67.0.42");
    }

    #[test]
    fn test_a_hub_that_stops_answering_leaves_its_peers_unknown() {
        let mut model = both(devices(BOTH, |_, _| {}));
        let listings = [HubListing::Current, HubListing::LastKnown];
        let down = answer(devices(listings, |_, _| {}));

        refresh(&mut model, down.clone());

        let rows = model.peer_rows();
        let build = rows.iter().find(|row| row.name == "build-01").unwrap();
        assert_eq!(build.dot, Dot::Unknown);
        assert_eq!(line(build), "Node · Unknown");
        assert_eq!(model.peers_count_line(), "7 peers on 2 hubs · 4 online");
        assert_eq!(
            model.hub_notices(),
            [HubNotice {
                title: "office can't be reached".to_owned(),
                body: "Its peers show as Unknown until it answers.".to_owned(),
                is_warning: true,
            }]
        );
        open(&mut model, "nas-04");
        assert_eq!(
            model.detail().unwrap().entries[1].state,
            "Unknown · office can't be reached"
        );
        assert_eq!(model.take_announcements(), ["office can't be reached"]);
        refresh(&mut model, down);
        assert_eq!(model.take_announcements(), Vec::<String>::new());
    }

    #[test]
    fn test_a_hub_that_never_answered_leaves_the_other_one_unnamed_beside_addresses() {
        let listings = [HubListing::Current, HubListing::Unanswered];
        let model = both(devices(listings, |_, _| {}));

        assert_eq!(model.peers_count_line(), "5 peers on home · 4 online");
        assert_eq!(model.peer_rows()[0].addresses[0].hub, None);
        assert_eq!(
            model.hub_notices()[0].body,
            "Its peers show once it answers."
        );
    }

    #[test]
    fn test_the_selected_hub_in_the_internet_profile_leaves_the_others_listed() {
        let mut status = with_profile(with_hubs(0), Profile::Internet);
        status.profiles[0].connection = status.connection;
        let mut model = model(&status);
        model.set_active(true);

        let read = model.begin_refresh().unwrap();
        assert!(read.devices && !read.selected);
        let listings = [HubListing::Unused, HubListing::Current];
        model.finish_refresh(
            read,
            LanAnswer {
                devices: Some(Ok(devices(listings, |_, _| {}))),
                ..LanAnswer::default()
            },
        );

        assert_eq!(model.peers_state(), LanState::Ready);
        assert_eq!(model.state(), LanState::InternetProfile);
        assert_eq!(model.peers_count_line(), "5 peers on office · 5 online");
        assert_eq!(
            model.hub_notices(),
            [HubNotice {
                title: "home's peers aren't listed".to_owned(),
                body: "Your Internet profile doesn't use home's LAN.".to_owned(),
                is_warning: false,
            }]
        );
    }

    #[test]
    fn test_disconnecting_the_other_hub_leaves_the_selected_ones_peers() {
        let mut model = both(devices(BOTH, |_, _| {}));
        open(&mut model, "build-01");

        model.apply(&with_states(UP, ConnectionState::Off));

        assert!(model.take_read_now());
        assert_eq!(model.peers_count_line(), "5 peers on home · 4 online");
        assert_eq!(model.hubs_link(), Some("Change Hub"));
        let gone = model.detail().unwrap();
        assert!(gone.is_gone);
        assert_eq!(
            gone.gone_text,
            "build-01 is no longer on the peers list. Its hub may be disconnected, or an admin \
             may have changed its address or removed it."
        );
        assert!(!model.begin_refresh().unwrap().devices);
    }

    #[test]
    fn test_the_other_hubs_peers_show_while_the_selected_one_is_off() {
        let mut model = both(devices(BOTH, |_, _| {}));

        model.apply(&with_states(ConnectionState::Off, UP));

        assert!(model.wants_reads());
        let read = model.begin_refresh().unwrap();
        assert!(!read.selected);
        let mut office = devices(BOTH, |home, _| *home = Lan::alone());
        office.hubs.remove(0);
        model.finish_refresh(
            read,
            LanAnswer {
                devices: Some(Ok(office)),
                ..LanAnswer::default()
            },
        );
        assert_eq!(model.peers_count_line(), "5 peers on office · 5 online");
        assert_eq!(model.hub_notices(), []);
        assert_eq!(model.state(), LanState::NotConnected);
    }

    #[test]
    fn test_a_late_answer_does_not_bring_back_a_hub_that_left() {
        let mut model = both(devices(BOTH, |_, _| {}));
        let late = model.begin_refresh().unwrap();

        model.apply(&with_states(UP, ConnectionState::Off));
        model.finish_refresh(late, answer(devices(BOTH, |_, _| {})));

        assert_eq!(model.peer_rows().len(), 5);
    }

    #[test]
    fn test_an_older_agent_shows_the_selected_hubs_list() {
        let mut model = model(&with_hubs(0));
        model.set_active(true);
        let read = model.begin_refresh().unwrap();
        assert!(read.devices);

        model.finish_refresh(read, Ok(live(sample())));

        assert_eq!(model.peers_state(), LanState::Ready);
        assert_eq!(model.peers_count_line(), "5 peers on home · 4 online");
        assert_eq!(model.peer_rows()[0].addresses[0].hub, None);
        assert_eq!(model.hubs_link(), Some("Change Hub"));
        assert!(model.begin_refresh().unwrap().devices, "it may be updated");
    }

    #[test]
    fn test_a_failed_read_of_every_hub_keeps_the_list_under_a_banner() {
        let mut model = both(devices(BOTH, |_, _| {}));

        refresh(
            &mut model,
            LanAnswer {
                devices: Some(Err(CallFailure::Unavailable)),
                selected: Some(Err(CallFailure::Unavailable)),
                names: None,
            },
        );

        assert_eq!(model.peer_rows().len(), 7);
        assert_eq!(
            model.stale_peers_error(),
            Some("Can't reach the GrouPN service.")
        );
    }

    #[test]
    fn test_one_hub_is_not_named_in_the_counts() {
        let model = read(Ok(sample()));

        assert_eq!(model.hub_name(), None);
        assert_eq!(model.services_count_line(), None);
    }

    #[test]
    fn test_a_level_moves_between_one_hub_and_every_hub() {
        let mut model = model(&with_hubs(0));
        let token = model.begin_refresh().unwrap();
        model.finish_refresh(token, Ok(live(sample())));
        let home = Some(crate::hubs::tests::id(0).to_text());
        let full = Some(shared::AccessLevel::Full);
        let mut ssh = row(&model, 22);
        assert_eq!(
            model.begin_set_hub_only(&ssh, true),
            None,
            "the peer's own choice is for every hub"
        );
        let sent = |changes: Vec<ServiceLevelChange>| {
            changes
                .into_iter()
                .map(|change| (change.level, change.profile))
                .collect::<Vec<_>>()
        };

        ssh.level_choice = LevelChoice::Level(shared::AccessLevel::Full);
        let changes = model.begin_set_hub_only(&ssh, true).unwrap();
        assert_eq!(sent(changes), [(full, home.clone()), (None, None)]);
        model.finish_set_level(Ok(()));
        assert!(
            model
                .level_changed()
                .unwrap()
                .ends_with(" · only while home is selected")
        );

        ssh.is_for_hub = true;
        let changes = model.begin_set_hub_only(&ssh, false).unwrap();
        assert_eq!(sent(changes), [(full, None), (None, home.clone())]);
        model.finish_set_level(Ok(()));

        let lan = LevelChoice::Level(shared::AccessLevel::Lan);
        let changes = model.begin_set_level(&ssh, lan).unwrap();
        assert_eq!(
            sent(changes),
            [(Some(shared::AccessLevel::Lan), home.clone())],
            "another level keeps its scope"
        );
        model.finish_set_level(Ok(()));

        let changes = model.begin_set_level(&ssh, LevelChoice::Default).unwrap();
        assert_eq!(sent(changes), [(None, home), (None, None)]);
    }

    #[test]
    fn test_a_refused_level_change_says_why() {
        let mut model = read(Ok(sample()));
        let ssh = row(&model, 22);
        model
            .begin_set_level(&ssh, LevelChoice::Level(shared::AccessLevel::Internet))
            .unwrap();

        model.finish_set_level(Err(CallFailure::Unavailable));

        assert!(model.level_error().is_some());
        assert_eq!(model.level_changed(), None);
        assert!(!model.is_changing_level());
    }
}
