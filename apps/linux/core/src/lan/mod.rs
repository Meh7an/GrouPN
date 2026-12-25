//! The peers and services lists that the Peers view, the Services view and a peer's page share
//! (design/screens/ScreenPeers.dc.html, ScreenServices.dc.html). They are read only while
//! connected in LAN or Full, and again every [`REFRESH_INTERVAL`] while one of those pages
//! shows or the tray menu lists the peers; the app runs the timer and makes the calls. While off or in the Internet profile the
//! Services view shows the list the agent saved at its last sync instead, with each service's
//! level saying whether it is reachable now.

pub mod levels;
pub mod rows;
pub mod text;

use std::{net::Ipv4Addr, time::Duration};

pub use contract::ServiceLevelChange;
use contract::ServiceView;
use shared::{
    AccessLevel, AgentStatus, ConnectionState, DeviceKind, PeerStatus, Profile, ProfileId,
    Timestamp, api::PeerList,
};

pub use self::{
    levels::LevelChoice,
    rows::{LanSnapshot, PeerRow, ServiceAction, ServiceGroup, ServiceRow},
    text::{LanText, Reach},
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

/// The tray menu's peers: the first [`TRAY_PEER_LIMIT`] in the Peers view's order (online
/// first, then by name), and "All 14 Peers…" when there are more.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayPeers {
    pub items: Vec<TrayPeer>,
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

/// A read the app makes for [`LanModel::begin_refresh`]; its answer goes back with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanRead {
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

/// The lists and what the LAN pages show around them.
pub struct LanModel {
    time: Box<dyn TimeText>,
    own: Option<Ipv4Addr>,
    /// The selected hub, whose lists these are.
    hub: Option<ProfileId>,
    /// Its name, which the pages show where there are several hubs.
    hub_name: Option<String>,
    /// Its name for a peer's path, with one hub too.
    path_hub: Option<String>,
    /// The peers it reaches over the local network now, by overlay address. The status says it
    /// as it changes, and the lists are up to [`REFRESH_INTERVAL`] old.
    local: Vec<Ipv4Addr>,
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
    detail: Option<String>,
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
            hub: None,
            hub_name: None,
            path_hub: None,
            local: Vec::new(),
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
            detail: None,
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

    /// Takes a status from the agent's stream.
    pub fn apply(&mut self, status: &AgentStatus) {
        let selection = status.connection.selection().or(status.selection);
        let saved_before = self.saved_mode();
        self.own = status.address;
        self.phase = match status.connection {
            ConnectionState::Off => Phase::Off,
            ConnectionState::Connecting { .. } => Phase::Connecting,
            ConnectionState::Connected { .. } => Phase::Connected,
            ConnectionState::Reconnecting { .. } => Phase::Reconnecting,
            ConnectionState::Down { .. } => Phase::Down,
        };
        self.internet = selection.is_some_and(|selection| selection.profile == Profile::Internet);
        self.set_connected(self.phase == Phase::Connected && !self.internet);
        if self.saved_mode() != saved_before {
            self.drop_saved();
        }
        let selected = status.profiles.iter().find(|hub| hub.selected);
        self.hub_name = selected
            .filter(|_| status.profiles.len() > 1)
            .map(|hub| hub.name.to_string());
        self.path_hub = selected.map(|hub| hub.name.to_string());
        self.local = selected.map_or_else(Vec::new, |hub| hub.lan_direct.peers.clone());
        let hub = selected.map(|hub| hub.id);
        if hub != self.hub {
            if self.hub.is_some() {
                self.start_over();
            }
            self.hub = hub;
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
        let peers = self
            .known_peers
            .clone()
            .unwrap_or(PeerList { peers: Vec::new() });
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
        if active && !self.active && self.background && self.connected {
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
    /// shows or the tray lists the peers, and the LAN can be read.
    pub fn wants_reads(&self) -> bool {
        (self.active || self.background) && self.connected
    }

    /// Whether a page just opened while the reads were already running, so the app reads now.
    pub fn take_read_now(&mut self) -> bool {
        std::mem::take(&mut self.read_now)
    }

    /// The tray menu's peers, empty until a read since connecting worked.
    pub fn tray_peers(&self) -> TrayPeers {
        let Some(snapshot) = &self.snapshot else {
            return TrayPeers::default();
        };
        let items = snapshot
            .peers
            .iter()
            .take(TRAY_PEER_LIMIT)
            .map(|status| {
                let address = status.peer.address(snapshot.overlay).to_string();
                let mut parts = vec![
                    status.peer.name().as_str().to_owned(),
                    self.text().presence_line(status.presence),
                ];
                if self.is_local(snapshot, status) {
                    parts.push(strings::PEER_LOCAL.to_owned());
                }
                parts.push(address.clone());
                let label = parts.join(strings::LINE_SEPARATOR);
                TrayPeer { label, address }
            })
            .collect();
        let count = snapshot.peers.len();
        TrayPeers {
            items,
            more: (count > TRAY_PEER_LIMIT).then(|| strings::menu_all_peers(count)),
        }
    }

    /// Starts a read of both lists: returns it for the app to make, or `None` while the LAN
    /// cannot be read or a read of this connection is already on its way.
    pub fn begin_refresh(&mut self) -> Option<LanRead> {
        if !self.connected || self.fetching == Some(self.generation) {
            return None;
        }
        self.fetching = Some(self.generation);
        Some(LanRead {
            generation: self.generation,
        })
    }

    /// Takes the answer to a read. An answer from before a disconnect is dropped.
    pub fn finish_refresh(
        &mut self,
        read: LanRead,
        answer: Result<(PeerList, Vec<ServiceView>), CallFailure>,
    ) {
        if self.fetching == Some(read.generation) {
            self.fetching = None;
        }
        if read.generation != self.generation {
            return;
        }
        match answer {
            Ok((peers, services)) => {
                self.error = None;
                self.known_peers = Some(peers.clone());
                self.snapshot = Some(LanSnapshot::new(peers, services, self.own));
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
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

    /// Whether a peer that is online in `snapshot` is reached over the local network now.
    fn is_local(&self, snapshot: &LanSnapshot, status: &PeerStatus) -> bool {
        text::is_online(status.presence)
            && self.local.contains(&status.peer.address(snapshot.overlay))
    }

    // The Peers view

    pub fn peer_rows(&self) -> Vec<PeerRow> {
        let Some(snapshot) = &self.snapshot else {
            return Vec::new();
        };
        let query = self.query.trim();
        snapshot
            .peers
            .iter()
            .map(|status| snapshot.peer_row(status, self.text(), self.is_local(snapshot, status)))
            .filter(|row| matches(row, query))
            .collect()
    }

    /// "5 peers · 4 online", or "5 peers on home · 4 online" where there are several hubs.
    pub fn peers_count_line(&self) -> String {
        let peers = self
            .snapshot
            .as_ref()
            .map_or(&[][..], |snapshot| snapshot.peers.as_slice());
        let online = peers
            .iter()
            .filter(|status| text::is_online(status.presence))
            .count();
        let count = text::count(peers.len(), strings::PEERS_ONE, strings::peers_many);
        strings::peers_count(&self.on_hub(count), &strings::online_count(online))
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

    /// The LAN holds no other peer yet.
    pub fn is_peers_empty(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.peers.is_empty())
    }

    /// Peers exist, but none matches the search.
    pub fn is_no_match(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.peers.is_empty())
            && self.peer_rows().is_empty()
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

    /// Opens the page of the peer named `name`.
    pub fn open_detail(&mut self, name: &str) {
        self.detail = Some(name.to_owned());
    }

    /// The page of the peer last opened, from the latest read; `None` before one was opened.
    pub fn detail(&self) -> Option<PeerDetail> {
        let name = self.detail.as_deref()?;
        let status = self.snapshot.as_ref().and_then(|lan| lan.find(name));
        let text = self.text();
        let Some(status) = status else {
            return Some(PeerDetail {
                name: name.to_owned(),
                is_gone: self.snapshot.is_some(),
                gone_text: strings::peer_gone(name),
                ..PeerDetail::default()
            });
        };
        let snapshot = self.snapshot.as_ref()?;
        let peer = &status.peer;
        let is_phone = peer.kind() == DeviceKind::App;
        let subnets: Vec<String> = peer.subnets().iter().map(ToString::to_string).collect();
        let services: Vec<ServiceRow> = snapshot
            .services_of(name)
            .map(|view| snapshot.service_row(view, text, self.hub_name()))
            .collect();
        Some(PeerDetail {
            name: name.to_owned(),
            subtitle: [
                text::kind_name(peer.kind()).to_owned(),
                text.detail_presence_line(status.presence),
            ]
            .join(strings::LINE_SEPARATOR),
            address: peer.address(snapshot.overlay).to_string(),
            path: if self.is_local(snapshot, status) {
                Some(strings::PEER_PATH_LOCAL.to_owned())
            } else {
                self.path_hub.as_deref().map(strings::peer_path_hub)
            },
            is_phone,
            subnets_label: if subnets.len() == 1 {
                strings::PUBLISHED_SUBNET_ONE
            } else {
                strings::PUBLISHED_SUBNET_MANY
            },
            subnet_hint: strings::subnet_hint(name),
            subnets,
            is_services_visible: !is_phone,
            is_no_services_visible: !is_phone && services.is_empty(),
            no_services_text: strings::no_services_announced(name),
            services,
            is_gone: false,
            gone_text: strings::peer_gone(name),
        })
    }
}

/// A peer's page: its presence, address, published subnets and services.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeerDetail {
    pub name: String,
    /// "Node · Online · seen 48 s ago".
    pub subtitle: String,
    pub address: String,
    /// "Local network, encrypted" or "Through home"; `None` from an agent that names no hub.
    pub path: Option<String>,
    pub is_phone: bool,
    pub subnets: Vec<String>,
    /// "Published Subnet" or "Published Subnets".
    pub subnets_label: &'static str,
    /// "Devices on nas-04's network, reached through nas-04".
    pub subnet_hint: String,
    pub services: Vec<ServiceRow>,
    /// A node's services section shows; a phone gets the phone note instead.
    pub is_services_visible: bool,
    pub is_no_services_visible: bool,
    pub no_services_text: String,
    /// The latest read no longer lists the peer: re-addressed or revoked. Without a read (not
    /// connected), the page shows the LAN's own message instead.
    pub is_gone: bool,
    pub gone_text: String,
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

fn matches(row: &PeerRow, query: &str) -> bool {
    query.is_empty()
        || row.name.to_lowercase().contains(&query.to_lowercase())
        || row.address.contains(query)
}

#[cfg(test)]
mod tests {
    use contract::{AgentError, Error};
    use fake_agent::lan::Lan;
    use shared::{
        ConnectionState, Exit, HostNumber, Peer, PeerStatus, Presence, Reachability, Routes,
        Selection, ServiceSpec, Timestamp, api::ServiceList,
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
        assert_eq!(rows[2].address, "10.66.0.24");
        assert_eq!(
            rows[2].accessible_name,
            "nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24"
        );
        assert_eq!(line(&rows[4]), "Phone · Last seen 2 h ago");
        assert!(!rows[4].is_online);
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
        model.open_detail("nas-04");
        assert_eq!(model.detail().unwrap().path, None, "no hub is named");

        model.apply(&with_local(&["10.66.0.24", "10.66.0.26"]));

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
        model.open_detail("phone-03");

        model.apply(&with_local(&["10.66.0.25"]));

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

        model.open_detail("nas-04");
        let nas = model.detail().unwrap();

        assert_eq!(nas.subtitle, "Node · Online · seen 48 s ago");
        assert_eq!(nas.address, "10.66.0.24");
        assert_eq!(nas.subnets, ["192.168.50.0/24"]);
        assert_eq!(nas.subnets_label, "Published Subnet");
        assert_eq!(
            nas.subnet_hint,
            "Devices on nas-04's network, reached through nas-04"
        );
        let services: Vec<&str> = nas.services.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(services, ["File share", "Photos web app", "Media server"]);
        assert!(nas.is_services_visible);
        assert!(!nas.is_phone);

        model.open_detail("desk-01");
        let desk = model.detail().unwrap();
        assert_eq!(desk.subtitle, "Node · Online · seen 12 s ago");
        assert!(desk.subnets.is_empty());
        assert!(!desk.is_no_services_visible);

        model.open_detail("laptop-02");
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

        model.open_detail("laptop-02");
        let laptop = model.detail().unwrap();

        assert!(laptop.is_no_services_visible);
        assert_eq!(laptop.no_services_text, "laptop-02 announces no services.");
    }

    #[test]
    fn test_a_phones_page_has_the_phone_note_instead_of_services() {
        let mut model = read(Ok(sample()));

        model.open_detail("phone-03");
        let phone = model.detail().unwrap();

        assert_eq!(phone.subtitle, "Phone · Last seen 2 h ago");
        assert!(phone.is_phone);
        assert!(!phone.is_services_visible);
        assert!(!phone.is_no_services_visible);
    }

    #[test]
    fn test_a_peers_page_follows_each_read_and_says_when_it_is_gone() {
        let mut model = read(Ok(sample()));
        model.open_detail("phone-03");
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
