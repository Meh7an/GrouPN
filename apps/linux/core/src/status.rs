//! The Status view, the tray icon and the tray menu, all read from one agent status. Every value
//! is derived from the latest status; nothing changes ahead of the agent.

use std::{net::Ipv4Addr, time::Duration};

use shared::{
    AgentStatus, ConnectionState, Exit, HealthCheck, ProcessHealth, Profile, ProfileId,
    ProfileStatus, ReconnectCause, RouteState, RuleCounts, Selection, StreamHealth, Timestamp,
};

use crate::{
    CallFailure,
    address::AddressChange,
    hubs::{self, HubState},
    lan::TrayPeers,
    names,
    network::{self, AdapterNames, NetworkSummary},
    strings,
};

/// The status hero's look, one per state the design draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeroState {
    Off,
    /// Off but not idle: always rules or kept services still use the VPN, or apps have adapters
    /// of their own.
    OffRules,
    Connecting,
    Connected,
    Reconnecting,
    Down,
}

/// What the hero control does; its label and glyph follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeroAction {
    Connect,
    Disconnect,
    /// Stops a connect in progress (the cancel glyph). The agent call is a disconnect.
    Cancel,
}

/// A route line's pattern: what each kind of traffic does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutePattern {
    /// Solid, in the tunnel color.
    Through,
    /// Dashed, grey.
    Direct,
    /// Dotted, grey.
    Waiting,
    /// Dotted, red.
    Unreachable,
    /// Dashed, amber, with a square end.
    Bypassed,
}

/// One line of the route figure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteLine {
    pub pattern: RoutePattern,
    pub label: String,
}

/// The tray mark's five drawn states (design/screens/ScreenTray.dc.html).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayMark {
    Off,
    OffRules,
    Connecting,
    Connected,
    Down,
}

/// Everything the tray shows: the icon, the tooltip and the menu. The menu holds the same items
/// as the Windows tray menu, and each also lives in the main window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayView {
    pub mark: TrayMark,
    /// The menu's first line, disabled: "GrouPN · Connected in Full".
    pub state_line: String,
    /// The tooltip (KDE shows it; GNOME's extension does not).
    pub tooltip: String,
    pub hero_label: String,
    pub hero_enabled: bool,
    /// The profile in use or to connect with; `None` before first run.
    pub profile: Option<Profile>,
    pub exit: Option<Exit>,
    /// Whether the Profile and Exit Route submenus take a pick now.
    pub can_switch: bool,
    /// The exit routes this device can use; the others show disabled.
    pub exits: Vec<Exit>,
    pub copy_label: String,
    pub copy_enabled: bool,
    /// The Copy Peer Address submenu; the app fills it from the LAN lists.
    pub peers: TrayPeers,
    /// The Hubs submenu's hubs, by slot; empty with one hub, which has no submenu.
    pub hubs: Vec<TrayHub>,
    /// Whether the Hubs submenu takes a pick now.
    pub can_change_hubs: bool,
    pub quit_label: String,
}

/// A hub in the tray's Hubs submenu: a dot while selected, a check while it is not off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayHub {
    pub id: ProfileId,
    pub name: String,
    pub is_selected: bool,
    pub is_on: bool,
}

/// Status's Hubs row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubsSummary {
    /// "2 of 3 connected".
    pub count: String,
    /// The hubs besides the selected one that can't be reached.
    pub problem: Option<String>,
}

/// Words a time the status shows: a clock time for today, otherwise the day, in this device's
/// time zone and locale. The app formats with GLib; tests use a fixed text.
pub trait TimeText {
    fn describe(&self, at: Timestamp) -> String;

    /// The time now, which "seen 48 s ago" counts from.
    fn now(&self) -> Timestamp;
}

/// A profile or exit route the user picked, for the app to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Profile(Profile),
    Exit(Exit),
}

/// The exit route dialog (design/screens/ScreenRouting.dc.html): every route, the ones the
/// device cannot use yet shown off with the reason, and a button that names the choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitPicker {
    offered: Vec<Exit>,
    /// The route in use when the dialog opened.
    pub current: Exit,
    pub chosen: Exit,
}

impl ExitPicker {
    pub fn new(offered: Vec<Exit>, current: Exit) -> Self {
        Self {
            offered,
            current,
            chosen: current,
        }
    }

    pub fn is_offered(&self, exit: Exit) -> bool {
        self.offered.contains(&exit)
    }

    pub fn is_cdn_note_visible(&self) -> bool {
        !self.is_offered(Exit::Cdn)
    }

    pub fn use_label(&self) -> String {
        strings::use_exit(names::exit(self.chosen))
    }

    /// Whether the button switches: a usable route other than the current one.
    pub fn can_use(&self) -> bool {
        self.chosen != self.current && self.is_offered(self.chosen)
    }
}

/// Whether the agent's status stream is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// The stream delivers statuses.
    Answering,
    /// The stream ended moments ago; the last status stays on screen while the app asks again.
    Lost,
    /// No status for the whole grace: the agent counts as away.
    Away,
}

/// How long the stream may send and get nothing back before Status calls it stale, as the
/// agent's own send-only check (decision 8).
pub const STALE_AFTER_SECS: i64 = 15;

/// The Status view's state: the agent's latest status and the hero action in flight.
pub struct StatusModel {
    status: Option<AgentStatus>,
    link: Link,
    acting: bool,
    switching: bool,
    selection_shown: u64,
    action_error: Option<String>,
    time: Box<dyn TimeText>,
}

impl std::fmt::Debug for StatusModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusModel")
            .field("status", &self.status)
            .field("link", &self.link)
            .field("acting", &self.acting)
            .field("switching", &self.switching)
            .field("action_error", &self.action_error)
            .finish_non_exhaustive()
    }
}

impl StatusModel {
    /// A model with no status yet, as the app starts.
    pub fn new(time: Box<dyn TimeText>) -> Self {
        Self {
            status: None,
            link: Link::Away,
            acting: false,
            switching: false,
            selection_shown: 0,
            action_error: None,
            time,
        }
    }

    /// Takes a status from the agent's stream. A refusal shown from an earlier action no longer
    /// applies once the hero shows another state, so it is cleared then.
    pub fn apply(&mut self, status: AgentStatus) {
        let before = self.hero_state();
        self.status = Some(status);
        self.link = Link::Answering;
        if self.hero_state() != before {
            self.action_error = None;
        }
    }

    /// Notes that the stream ended: the last status stays on screen, including the tray's,
    /// with every action off, and an earlier action's refusal is cleared.
    pub fn set_lost(&mut self) {
        if self.link == Link::Answering {
            self.link = Link::Lost;
        }
        self.action_error = None;
    }

    /// Notes that the agent stopped answering for the whole grace; the last status stays on
    /// screen, the tray says the service is away, and an earlier action's refusal is cleared.
    pub fn set_unreachable(&mut self) {
        self.link = Link::Away;
        self.action_error = None;
    }

    /// Whether the agent answers, so actions can go to it.
    pub fn is_reachable(&self) -> bool {
        self.link == Link::Answering
    }

    pub fn link(&self) -> Link {
        self.link
    }

    /// Why the last connect, disconnect or switch was refused; `None` when it was not.
    pub fn action_error(&self) -> Option<&str> {
        self.action_error.as_deref()
    }

    /// Whether a connect or disconnect call is on its way.
    pub fn is_acting(&self) -> bool {
        self.acting
    }

    // The hero

    /// The hero's state. A connected tunnel whose stream has gone stale shows as reconnecting:
    /// nothing gets through until the agent replaces the stream.
    pub fn hero_state(&self) -> HeroState {
        match self.connection() {
            ConnectionState::Off
                if self.rules().always > 0 || self.kept() > 0 || self.apps_with_adapters() > 0 =>
            {
                HeroState::OffRules
            }
            ConnectionState::Off => HeroState::Off,
            ConnectionState::Connecting { .. } => HeroState::Connecting,
            ConnectionState::Connected { .. } if self.stale_since().is_some() => {
                HeroState::Reconnecting
            }
            ConnectionState::Connected { .. } => HeroState::Connected,
            ConnectionState::Reconnecting { .. } => HeroState::Reconnecting,
            ConnectionState::Down { .. } => HeroState::Down,
        }
    }

    pub fn hero_action(&self) -> HeroAction {
        match self.hero_state() {
            HeroState::Off | HeroState::OffRules => HeroAction::Connect,
            HeroState::Connecting => HeroAction::Cancel,
            HeroState::Connected | HeroState::Reconnecting | HeroState::Down => {
                HeroAction::Disconnect
            }
        }
    }

    /// The hero's label, which is also its accessible name.
    pub fn action_label(&self) -> &'static str {
        match self.hero_action() {
            HeroAction::Connect => strings::ACTION_CONNECT,
            HeroAction::Cancel => strings::ACTION_CANCEL,
            HeroAction::Disconnect => strings::ACTION_DISCONNECT,
        }
    }

    /// Whether the hero can act: a profile is imported, the agent answers, and no call is on
    /// its way.
    pub fn can_act(&self) -> bool {
        self.has_profile() && self.is_reachable() && !self.acting
    }

    pub fn is_off(&self) -> bool {
        matches!(self.hero_state(), HeroState::Off | HeroState::OffRules)
    }

    pub fn title(&self) -> String {
        let rules = self.rules();
        if let Some(hub) = self.selected_name() {
            match self.hero_state() {
                HeroState::Connected => return strings::title_connected_to(hub),
                HeroState::Off | HeroState::OffRules => return strings::hub_now_off(hub),
                HeroState::Connecting | HeroState::Reconnecting | HeroState::Down => {}
            }
        }
        match self.hero_state() {
            HeroState::OffRules if self.apps_named_while_off().is_some() => {
                self.off_text(strings::TITLE_OFF)
            }
            HeroState::OffRules if rules.always == 0 => plural(
                self.kept(),
                strings::TITLE_OFF_KEPT_ONE,
                strings::title_off_kept_many,
            ),
            HeroState::OffRules => plural(
                rules.always,
                strings::TITLE_OFF_RULES_ONE,
                strings::title_off_rules_many,
            ),
            HeroState::Connecting => strings::TITLE_CONNECTING.to_owned(),
            HeroState::Connected => strings::TITLE_CONNECTED.to_owned(),
            HeroState::Reconnecting => strings::TITLE_RECONNECTING.to_owned(),
            HeroState::Down if rules.always > 0 => strings::TITLE_DOWN_BYPASSED.to_owned(),
            HeroState::Down => strings::TITLE_DOWN.to_owned(),
            HeroState::Off => strings::TITLE_OFF.to_owned(),
        }
    }

    pub fn subtitle(&self) -> String {
        if let Some(since) = self.stale_since() {
            return strings::no_reply_since(&self.time.describe(since));
        }
        let others = self.others(HubState::Connected);
        if self.is_off() && !others.is_empty() {
            return strings::hubs_stay_connected(&others);
        }
        let name = self.profile().map(names::profile).unwrap_or_default();
        match self.connection() {
            ConnectionState::Connecting { .. } => strings::subtitle_profile(name),
            ConnectionState::Connected { since, .. } => {
                strings::subtitle_connected(name, &self.time.describe(since))
            }
            ConnectionState::Reconnecting { since, .. } => {
                strings::subtitle_reconnecting(name, &self.time.describe(since))
            }
            ConnectionState::Down { since, .. } => {
                strings::subtitle_down(name, &self.time.describe(since))
            }
            ConnectionState::Off => match (self.rules().always, self.kept()) {
                (0, 0) => strings::SUBTITLE_OFF.to_owned(),
                (_, 0) => strings::SUBTITLE_OFF_RULES.to_owned(),
                (0, _) => strings::SUBTITLE_OFF_KEPT.to_owned(),
                (_, kept) => plural(
                    kept,
                    strings::SUBTITLE_OFF_RULES_KEPT_ONE,
                    strings::subtitle_off_rules_kept_many,
                ),
            },
        }
    }

    /// Starts the hero's action: returns it for the app to call (connect, or disconnect for
    /// both Disconnect and Cancel), or `None` while it cannot act.
    pub fn begin_action(&mut self) -> Option<HeroAction> {
        if !self.can_act() {
            return None;
        }
        self.action_error = None;
        self.acting = true;
        Some(self.hero_action())
    }

    /// Takes the answer to the call `begin_action` started.
    pub fn finish_action(&mut self, answer: Result<(), CallFailure>) {
        self.acting = false;
        self.action_error = answer.err().map(|failure| names::describe(&failure));
    }

    // Profile and exit route

    /// Whether a profile is imported; false means first run.
    pub fn has_profile(&self) -> bool {
        self.selection().is_some()
    }

    /// The profile in use, or the one to connect with while off.
    pub fn profile(&self) -> Option<Profile> {
        self.active_selection()
            .or(self.selection())
            .map(|selection| selection.profile)
    }

    /// The profile picker's accessible name.
    pub fn profile_picker_name(&self) -> &'static str {
        if self.is_off() {
            strings::PROFILE_PICKER_OFF
        } else {
            strings::PROFILE_PICKER
        }
    }

    pub fn is_connect_with_visible(&self) -> bool {
        self.is_off()
    }

    /// The label over the profile picker while off: "Connect With", naming the selected hub
    /// where there are several.
    pub fn connect_with_label(&self) -> String {
        self.selected_name().map_or_else(
            || strings::CONNECT_WITH.to_owned(),
            strings::connect_hub_with,
        )
    }

    pub fn is_profile_hint_visible(&self) -> bool {
        matches!(
            self.hero_state(),
            HeroState::Connecting | HeroState::Reconnecting
        )
    }

    pub fn exit(&self) -> Exit {
        self.active_selection()
            .or(self.selection())
            .map_or(Exit::Reality, |selection| selection.exit)
    }

    pub fn exit_name(&self) -> &'static str {
        names::exit(self.exit())
    }

    pub fn is_exit_row_visible(&self) -> bool {
        matches!(
            self.hero_state(),
            HeroState::Connected | HeroState::Connecting | HeroState::Reconnecting
        )
    }

    /// The exit routes this device can use.
    pub fn exits(&self) -> &[Exit] {
        self.status
            .as_ref()
            .map_or(&[], |status| status.exits.as_slice())
    }

    /// Whether a switch is on its way.
    pub fn is_switching(&self) -> bool {
        self.switching
    }

    /// Whether a picker takes a change: off, up or down, with no switch already on its way.
    pub fn can_switch(&self) -> bool {
        self.is_reachable()
            && self.has_profile()
            && !self.switching
            && !self.is_profile_hint_visible()
    }

    /// Counts the switches answered or dropped. A picker the user moved keeps showing its own
    /// choice until it is drawn again, so the app redraws pickers when this changes.
    pub fn selection_shown(&self) -> u64 {
        self.selection_shown
    }

    /// Starts a switch: returns it for the app to send, or `None` when it would change nothing
    /// or a picker cannot take it now. Either way the pickers are drawn again once it settles.
    pub fn begin_switch(&mut self, switch: Switch) -> Option<Switch> {
        let unchanged = match switch {
            Switch::Profile(profile) => self.profile() == Some(profile),
            Switch::Exit(exit) => exit == self.exit() || !self.exits().contains(&exit),
        };
        if unchanged || !self.can_switch() {
            self.selection_shown += 1;
            return None;
        }
        self.switching = true;
        self.action_error = None;
        Some(switch)
    }

    /// Takes the answer to the switch `begin_switch` started. Nothing moves ahead of the agent:
    /// the status stream brings the new choice.
    pub fn finish_switch(&mut self, answer: Result<(), CallFailure>) {
        self.switching = false;
        self.selection_shown += 1;
        self.action_error = answer.err().map(|failure| names::describe(&failure));
    }

    /// The exit route dialog, starting at the route in use.
    pub fn exit_picker(&self) -> ExitPicker {
        ExitPicker::new(self.exits().to_vec(), self.exit())
    }

    // Address

    pub fn address(&self) -> Option<Ipv4Addr> {
        self.status.as_ref().and_then(|status| status.address)
    }

    /// Whether this device can move to another address now: connected in LAN or Full, with no
    /// switch on its way.
    pub fn can_change_address(&self) -> bool {
        self.is_reachable()
            && !self.switching
            && self.address().is_some()
            && self.hero_state() == HeroState::Connected
            && self.profile() != Some(Profile::Internet)
    }

    /// The menu item, saying why it is off when it is.
    pub fn change_address_label(&self) -> &'static str {
        if self.can_change_address() {
            strings::CHANGE_MY_ADDRESS
        } else if self.profile() == Some(Profile::Internet) {
            strings::CHANGE_MY_ADDRESS_INTERNET
        } else {
            strings::CHANGE_MY_ADDRESS_NOT_UP
        }
    }

    /// The Change My Address dialog; `None` while the address cannot change.
    pub fn address_change(&self) -> Option<AddressChange> {
        self.address()
            .filter(|_| self.can_change_address())
            .map(AddressChange::new)
    }

    pub fn address_label(&self) -> String {
        self.selected_name()
            .map_or_else(|| strings::MY_ADDRESS.to_owned(), strings::my_address_on)
    }

    pub fn is_address_row_visible(&self) -> bool {
        self.address().is_some() && self.hero_state() != HeroState::Down
    }

    pub fn address_note(&self) -> Option<&'static str> {
        self.is_off().then_some(strings::ADDRESS_NOTE_OFF)
    }

    // Hubs

    /// The Hubs row; `None` with one hub.
    pub fn hubs_summary(&self) -> Option<HubsSummary> {
        let hubs = self.several_hubs();
        if hubs.is_empty() {
            return None;
        }
        let unreachable = self.others(HubState::Unreachable);
        Some(HubsSummary {
            count: strings::hubs_connected(hubs::connected_count(hubs), hubs.len()),
            problem: (!unreachable.is_empty())
                .then(|| strings::hub_unreachable(&strings::join_names(&unreachable))),
        })
    }

    /// Every hub, the selected one first; empty with one, so that nothing names it.
    fn several_hubs(&self) -> &[ProfileStatus] {
        match &self.status {
            Some(status) if status.profiles.len() > 1 => &status.profiles,
            _ => &[],
        }
    }

    /// The selected hub's name; `None` with one hub.
    fn selected_name(&self) -> Option<&str> {
        self.several_hubs()
            .iter()
            .find(|hub| hub.selected)
            .map(|hub| hub.name.as_str())
    }

    /// The names of the hubs besides the selected one that are in `state`, by slot.
    fn others(&self, state: HubState) -> Vec<&str> {
        let mut others: Vec<&ProfileStatus> = self
            .several_hubs()
            .iter()
            .filter(|hub| !hub.selected && HubState::of(hub) == state)
            .collect();
        others.sort_by_key(|hub| hub.slot);
        others.into_iter().map(|hub| hub.name.as_str()).collect()
    }

    // Rules and banners

    pub fn rules_summary(&self) -> String {
        let rules = self.rules();
        let always = (rules.always > 0).then(|| strings::always_via_vpn(rules.always));
        let never = (rules.never > 0).then(|| strings::never_via_vpn(rules.never));
        match (always, never) {
            (Some(always), Some(never)) => strings::rules_summary(&always, &never),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => strings::NO_RULES.to_owned(),
        }
    }

    pub fn is_rules_row_visible(&self) -> bool {
        self.is_off() || self.hero_state() == HeroState::Connected
    }

    /// "1 service kept while off", beside a link to Services.
    pub fn kept_summary(&self) -> String {
        if self.is_off() {
            plural(
                self.kept(),
                strings::KEPT_WHILE_OFF_ONE,
                strings::kept_while_off_many,
            )
        } else {
            plural(
                self.kept(),
                strings::KEPT_IN_INTERNET_ONE,
                strings::kept_in_internet_many,
            )
        }
    }

    pub fn is_kept_row_visible(&self) -> bool {
        self.kept() > 0 && (self.is_off() || self.hero_state() == HeroState::Connected)
    }

    /// The Network row; `None` while the agent lists no adapter, or before a profile.
    pub fn network(&self, names: &AdapterNames) -> Option<NetworkSummary> {
        let status = self.status.as_ref().filter(|_| self.has_profile())?;
        let summary = network::summarize(&status.adapters, status.adapter_enforcement, names)?;
        let apps = self.apps_with_adapters();
        Some(NetworkSummary {
            apps: (apps > 0).then(|| {
                plural(
                    apps,
                    strings::APPS_HAVE_ADAPTERS_ONE,
                    strings::apps_have_adapters_many,
                )
            }),
            ..summary
        })
    }

    pub fn is_network_row_visible(&self) -> bool {
        self.has_profile()
            && self
                .status
                .as_ref()
                .is_some_and(|status| !status.adapters.is_empty())
    }

    /// Whether any of the address, exit route, rules and network rows shows.
    pub fn is_info_card_visible(&self) -> bool {
        self.is_address_row_visible()
            || self.is_exit_row_visible()
            || self.is_rules_row_visible()
            || self.is_network_row_visible()
            || self.hubs_summary().is_some()
    }

    pub fn is_down_banner_visible(&self) -> bool {
        self.hero_state() == HeroState::Down
    }

    /// Whether a part the agent supervises keeps stopping (a crash loop), while the agent is
    /// not counted away.
    pub fn is_crash_banner_visible(&self) -> bool {
        self.link != Link::Away
            && self.health().is_some_and(|health| {
                health
                    .processes
                    .iter()
                    .any(|part| matches!(part.health, ProcessHealth::CrashLoop { .. }))
            })
    }

    // The stale stream

    /// Since when the tunnel's stream has had no reply, while that keeps traffic from getting
    /// through: reconnecting with the stream as the cause, or connected with the stream sending
    /// only for over [`STALE_AFTER_SECS`]. The time is the stream's own when the health check
    /// has it.
    pub fn stale_since(&self) -> Option<Timestamp> {
        let send_only = self.send_only_since();
        match self.connection() {
            ConnectionState::Reconnecting {
                since,
                cause: Some(ReconnectCause::Stream),
                ..
            } => Some(send_only.unwrap_or(since)),
            ConnectionState::Connected { .. } => {
                send_only.filter(|&since| self.time.now().seconds_since(since) > STALE_AFTER_SECS)
            }
            ConnectionState::Off
            | ConnectionState::Connecting { .. }
            | ConnectionState::Reconnecting { .. }
            | ConnectionState::Down { .. } => None,
        }
    }

    /// How long until a connected stream that sends only turns stale, so the app can draw
    /// Status again then without a new status; `None` when nothing is pending.
    pub fn stale_due_in(&self) -> Option<Duration> {
        if !matches!(self.connection(), ConnectionState::Connected { .. }) {
            return None;
        }
        let since = self.send_only_since()?;
        let left = STALE_AFTER_SECS + 1 - self.time.now().seconds_since(since);
        u64::try_from(left)
            .ok()
            .filter(|&left| left > 0)
            .map(Duration::from_secs)
    }

    fn send_only_since(&self) -> Option<Timestamp> {
        match self.health()?.tunnel?.stream {
            StreamHealth::SendOnly { since } => Some(since),
            StreamHealth::Flowing | StreamHealth::Idle | StreamHealth::Closed => None,
        }
    }

    fn health(&self) -> Option<&HealthCheck> {
        self.status
            .as_ref()
            .and_then(|status| status.health.as_ref())
    }

    // The route figure

    pub fn routes(&self) -> Vec<RouteLine> {
        if self.hero_state() == HeroState::Connecting {
            let mut lines = vec![RouteLine {
                pattern: RoutePattern::Waiting,
                label: strings::ROUTE_STARTING.to_owned(),
            }];
            lines.extend(self.hub_lan_lines(None));
            return lines;
        }
        let Some(status) = &self.status else {
            return Vec::new();
        };
        let routes = status.routes;
        let rules = status.rules;
        let internet = routes.internet;
        let always = routes.always.filter(|_| rules.always > 0);
        let never = routes.never.filter(|_| rules.never > 0);
        // Always rules that go through the tunnel with everything else need no line of their
        // own, and never rules matter only while the internet goes through it.
        let show_always = always.is_some()
            && !(always == Some(RouteState::Through) && internet == Some(RouteState::Through));
        let show_never = never.is_some() && internet == Some(RouteState::Through);

        let kept = self.kept();
        let mut lines = Vec::new();
        if !self.several_hubs().is_empty() {
            lines.extend(self.hub_lan_lines(routes.lan));
        } else if let Some(lan) = routes.lan {
            lines.push(self.line(strings::SUBJECT_LAN, lan, true));
        }
        let has_other_lan = !self.others(HubState::Connected).is_empty();
        // Kept services ride the tunnel by pin where the profile would not route them.
        if kept > 0 && (self.is_off() || self.hero_state() == HeroState::Connected) {
            let subject = plural(
                kept,
                strings::KEPT_SERVICES_ONE,
                strings::kept_services_many,
            );
            lines.push(self.line(&subject, RouteState::Through, true));
        }
        if let Some(always) = always.filter(|_| show_always) {
            let subject = plural(
                rules.always,
                strings::ALWAYS_RULES_ONE,
                strings::always_rules_many,
            );
            lines.push(self.line(&subject, always, false));
        }
        if let Some(internet) = internet {
            let subject = match (self.is_off(), show_always || kept > 0 || has_other_lan) {
                (true, true) => strings::SUBJECT_EVERYTHING_ELSE,
                (true, false) => strings::SUBJECT_EVERYTHING,
                (false, _) => strings::SUBJECT_INTERNET,
            };
            lines.push(match self.selected_name() {
                Some(hub) if internet == RouteState::Through => {
                    let (pattern, phrase) = self.phrase(internet, false);
                    RouteLine {
                        pattern,
                        label: strings::route_line(subject, &strings::route_on_hub(hub, &phrase)),
                    }
                }
                _ => self.line(subject, internet, false),
            });
        }
        if let Some(never) = never.filter(|_| show_never) {
            let subject = plural(
                rules.never,
                strings::NEVER_RULES_ONE,
                strings::never_rules_many,
            );
            lines.push(self.line(&subject, never, false));
        }
        lines
    }

    /// The LAN lines with several hubs: one for the LANs that get through, `selected` being the
    /// selected hub's, then one for each that waits or can't be reached.
    fn hub_lan_lines(&self, selected: Option<RouteState>) -> Vec<RouteLine> {
        let line = |pattern, phrase: &str| RouteLine {
            pattern,
            label: strings::route_line(strings::SUBJECT_LAN, phrase),
        };
        let hub = self.selected_name().unwrap_or_default();
        let mut through = self.others(HubState::Connected);
        let mut rest = Vec::new();
        match selected {
            Some(RouteState::Through) => through.insert(0, hub),
            Some(route) => {
                let (pattern, phrase) = self.phrase(route, true);
                rest.push(line(pattern, &strings::route_on_hub(hub, &phrase)));
            }
            None => {}
        }
        for state in [HubState::Connecting, HubState::Reconnecting] {
            for name in self.others(state) {
                let phrase = strings::route_on_hub(name, strings::ROUTE_WAITING);
                rest.push(line(RoutePattern::Waiting, &phrase));
            }
        }
        for name in self.others(HubState::Unreachable) {
            rest.push(line(
                RoutePattern::Unreachable,
                &strings::hub_unreachable(name),
            ));
        }
        if !through.is_empty() {
            rest.insert(
                0,
                line(RoutePattern::Through, &strings::join_names(&through)),
            );
        }
        rest
    }

    /// The route figure's one accessible name, listing every route.
    pub fn routes_name(&self) -> String {
        let labels: Vec<String> = self.routes().into_iter().map(|line| line.label).collect();
        strings::routes_name(&labels)
    }

    // The tray

    pub fn tray_mark(&self) -> TrayMark {
        if self.link == Link::Away || !self.has_profile() {
            return TrayMark::Off;
        }
        match self.hero_state() {
            HeroState::Connected => TrayMark::Connected,
            HeroState::Connecting | HeroState::Reconnecting => TrayMark::Connecting,
            HeroState::Down => TrayMark::Down,
            HeroState::OffRules => TrayMark::OffRules,
            // Another hub's LAN still uses the VPN, as always rules would.
            HeroState::Off if !self.others(HubState::Connected).is_empty() => TrayMark::OffRules,
            HeroState::Off => TrayMark::Off,
        }
    }

    /// The tray menu's state line.
    pub fn tray_line(&self) -> String {
        strings::tray_line(&self.tray_state())
    }

    /// The design's tray tooltip, ending with the crash-loop sentence while a part keeps
    /// stopping.
    pub fn summary(&self) -> String {
        let summary = self.state_summary();
        if self.is_crash_banner_visible() {
            format!("{summary} {}", strings::crash_loop())
        } else {
            summary
        }
    }

    fn state_summary(&self) -> String {
        if self.link == Link::Away {
            return strings::summary_unreachable();
        }
        if !self.has_profile() {
            return strings::summary_not_set_up();
        }
        if let Some(summary) = self.hub_summary() {
            return summary;
        }
        let name = self.profile().map(names::profile).unwrap_or_default();
        let rules = self.rules();
        let (state, rules_text) = match self.connection() {
            ConnectionState::Connected { .. } if self.stale_since().is_some() => {
                (strings::summary_reconnecting(name), both_lists(rules))
            }
            ConnectionState::Connected { since, .. } => (
                strings::summary_connected(name, &self.time.describe(since)),
                both_lists(rules),
            ),
            ConnectionState::Connecting { .. } => {
                (strings::summary_connecting(name), both_lists(rules))
            }
            ConnectionState::Reconnecting { .. } => {
                (strings::summary_reconnecting(name), both_lists(rules))
            }
            ConnectionState::Down { .. } => (
                strings::summary_down(),
                always_only(
                    rules,
                    strings::SUMMARY_DOWN_RULES_ONE,
                    strings::summary_down_rules_many,
                ),
            ),
            ConnectionState::Off => (
                strings::summary_off(),
                always_only(
                    rules,
                    strings::SUMMARY_OFF_RULES_ONE,
                    strings::summary_off_rules_many,
                )
                .or_else(|| self.apps_sentence()),
            ),
        };
        match rules_text {
            Some(rules_text) => format!("{state} {rules_text}"),
            None => state,
        }
    }

    /// The tooltip with several hubs: the selected one, then the others in one sentence, which
    /// leaves no room for the rules. `None` with one hub, or where the hubs change nothing: the
    /// VPN is down, or every hub is off, unless apps have adapters of their own then.
    fn hub_summary(&self) -> Option<String> {
        let hub = self.selected_name()?;
        let connected = self.others(HubState::Connected);
        let unreachable = self.others(HubState::Unreachable);
        if connected.is_empty()
            && unreachable.is_empty()
            && let Some(apps) = self.apps_sentence()
        {
            let state = strings::summary_hub(&strings::hub_now_off(hub));
            return Some(format!("{state} {apps}"));
        }
        let profile = self.profile().map(names::profile).unwrap_or_default();
        let state = match (self.hero_state(), self.connection()) {
            (HeroState::Connected, ConnectionState::Connected { since, .. }) => {
                let state = strings::tray_hub_connected(hub, profile);
                if unreachable.is_empty() {
                    strings::summary_hub_since(&state, &self.time.describe(since))
                } else {
                    strings::summary_hub(&state)
                }
            }
            (HeroState::Connecting, _) => {
                strings::summary_hub(&strings::tray_hub_connecting(hub, profile))
            }
            (HeroState::Reconnecting, _) => {
                strings::summary_hub(&strings::tray_hub_reconnecting(hub, profile))
            }
            (HeroState::Off | HeroState::OffRules, _)
                if !connected.is_empty() || !unreachable.is_empty() =>
            {
                strings::summary_hub(&strings::hub_now_off(hub))
            }
            _ => return None,
        };
        let others = if !unreachable.is_empty() {
            strings::sentence(&strings::hub_unreachable(&strings::join_names(
                &unreachable,
            )))
        } else if self.is_off() {
            strings::sentence(&strings::hubs_stay_connected(&connected))
        } else {
            let hubs = self.several_hubs();
            strings::summary_hubs_connected(hubs::connected_count(hubs), hubs.len())
        };
        Some(format!("{state} {others}"))
    }

    /// Whether any hub uses the VPN now.
    fn is_any_hub_on(&self) -> bool {
        !self.is_off()
            || self
                .several_hubs()
                .iter()
                .any(|hub| HubState::of(hub) != HubState::Off)
    }

    /// The tray's connect item, naming the hub it acts on where there are several.
    fn tray_hero_label(&self) -> String {
        match (self.selected_name(), self.hero_action()) {
            (Some(hub), HeroAction::Connect) => strings::connect_hub(hub),
            (Some(hub), HeroAction::Disconnect) => strings::disconnect_hub(hub),
            (Some(hub), HeroAction::Cancel) => strings::cancel_hub(hub),
            (None, _) => self.action_label().to_owned(),
        }
    }

    /// Quit's label: the VPN keeps its state when the app quits, and says so while it is on.
    pub fn quit_label(&self) -> String {
        if self.link != Link::Away && self.is_any_hub_on() {
            strings::quit_vpn_stays_on()
        } else {
            strings::quit()
        }
    }

    /// The tray menu's copy item: it shows the address it copies.
    pub fn copy_menu_label(&self) -> String {
        match self.address() {
            Some(address) => strings::menu_copy_address(&address.to_string()),
            None => strings::MENU_COPY_ADDRESS_NONE.to_owned(),
        }
    }

    /// Everything the tray shows, in one value the tray thread can own.
    pub fn tray(&self) -> TrayView {
        let has_profile = self.has_profile();
        TrayView {
            mark: self.tray_mark(),
            state_line: self.tray_line(),
            tooltip: self.summary(),
            hero_label: self.tray_hero_label(),
            hero_enabled: self.can_act(),
            profile: self.profile().filter(|_| has_profile),
            exit: has_profile.then(|| self.exit()),
            can_switch: self.can_switch(),
            exits: self.exits().to_vec(),
            copy_label: self.copy_menu_label(),
            copy_enabled: self.address().is_some(),
            peers: TrayPeers::default(),
            hubs: hubs::in_order(self.several_hubs())
                .into_iter()
                .map(|hub| TrayHub {
                    id: hub.id,
                    is_selected: hub.selected,
                    is_on: HubState::of(&hub) != HubState::Off,
                    name: hub.name.to_string(),
                })
                .collect(),
            can_change_hubs: self.is_reachable(),
            quit_label: self.quit_label(),
        }
    }

    // Helpers

    fn connection(&self) -> ConnectionState {
        self.status
            .as_ref()
            .map_or(ConnectionState::Off, |status| status.connection)
    }

    fn selection(&self) -> Option<Selection> {
        self.status.as_ref().and_then(|status| status.selection)
    }

    fn active_selection(&self) -> Option<Selection> {
        self.connection().selection()
    }

    fn rules(&self) -> RuleCounts {
        self.status
            .as_ref()
            .map_or(RuleCounts::default(), |status| status.rules)
    }

    /// Peer services the tunnel carries by pin where the profile would not route them.
    fn kept(&self) -> u32 {
        self.status
            .as_ref()
            .map_or(0, |status| status.services_kept)
    }

    /// Apps the agent holds to adapters of their own, in every state.
    fn apps_with_adapters(&self) -> u32 {
        self.status.as_ref().map_or(0, |status| {
            u32::try_from(status.active_exceptions()).unwrap_or(u32::MAX)
        })
    }

    /// How many apps the texts name while off: none while always rules or kept services say
    /// already that GrouPN is not idle.
    fn apps_named_while_off(&self) -> Option<u32> {
        let is_named = self.is_off() && self.rules().always == 0 && self.kept() == 0;
        Some(self.apps_with_adapters()).filter(|apps| is_named && *apps > 0)
    }

    /// `state` ("Off", "home is off") with the apps that have their own adapters, if they are
    /// named: "Off · 2 app adapters active".
    fn off_text(&self, state: &str) -> String {
        match self.apps_named_while_off() {
            Some(apps) => strings::off_with(
                state,
                &plural(
                    apps,
                    strings::APP_ADAPTERS_ACTIVE_ONE,
                    strings::app_adapters_active_many,
                ),
            ),
            None => state.to_owned(),
        }
    }

    /// "2 apps have their own adapters.", the tooltip's last sentence while off.
    fn apps_sentence(&self) -> Option<String> {
        self.apps_named_while_off().map(|apps| {
            strings::sentence(&plural(
                apps,
                strings::APPS_HAVE_ADAPTERS_ONE,
                strings::apps_have_adapters_many,
            ))
        })
    }

    fn tray_state(&self) -> String {
        if self.link == Link::Away {
            return strings::TRAY_UNREACHABLE.to_owned();
        }
        if !self.has_profile() {
            return strings::TRAY_NOT_SET_UP.to_owned();
        }
        let name = self.profile().map(names::profile).unwrap_or_default();
        if let Some(hub) = self.selected_name() {
            return match self.hero_state() {
                HeroState::Connected => strings::tray_hub_connected(hub, name),
                HeroState::Connecting => strings::tray_hub_connecting(hub, name),
                HeroState::Reconnecting => strings::tray_hub_reconnecting(hub, name),
                HeroState::Down => strings::TRAY_DOWN.to_owned(),
                HeroState::Off | HeroState::OffRules => self.off_text(&strings::hub_now_off(hub)),
            };
        }
        match self.hero_state() {
            HeroState::Connected => strings::tray_connected(name),
            HeroState::Connecting => strings::tray_connecting(name),
            HeroState::Reconnecting => strings::tray_reconnecting(name),
            HeroState::Down => strings::TRAY_DOWN.to_owned(),
            HeroState::Off | HeroState::OffRules => self.off_text(strings::TRAY_OFF),
        }
    }

    fn line(&self, subject: &str, route: RouteState, lan: bool) -> RouteLine {
        let (pattern, phrase) = self.phrase(route, lan);
        RouteLine {
            pattern,
            label: strings::route_line(subject, &phrase),
        }
    }

    /// How a route line of `route` is drawn and what it says after its subject.
    fn phrase(&self, route: RouteState, lan: bool) -> (RoutePattern, String) {
        match route {
            RouteState::Through if lan => {
                (RoutePattern::Through, strings::ROUTE_THROUGH_VPN.into())
            }
            RouteState::Through => {
                let exit = match self.exit() {
                    Exit::Cdn => strings::ROUTE_THROUGH_CDN,
                    Exit::Reality => strings::EXIT_REALITY,
                };
                (RoutePattern::Through, strings::route_through_exit(exit))
            }
            RouteState::Waiting => (RoutePattern::Waiting, strings::ROUTE_WAITING.into()),
            RouteState::Unreachable => {
                (RoutePattern::Unreachable, strings::ROUTE_UNREACHABLE.into())
            }
            RouteState::Bypassed => (RoutePattern::Bypassed, strings::ROUTE_BYPASSED.into()),
            RouteState::Direct => (RoutePattern::Direct, strings::ROUTE_DIRECT.into()),
        }
    }
}

fn plural(count: u32, one: &str, many: fn(u32) -> String) -> String {
    if count == 1 {
        one.to_owned()
    } else {
        many(count)
    }
}

fn both_lists(rules: RuleCounts) -> Option<String> {
    let always = (rules.always > 0).then(|| {
        plural(
            rules.always,
            strings::ALWAYS_RULES_ONE,
            strings::always_rules_many,
        )
    });
    let never = (rules.never > 0).then(|| {
        plural(
            rules.never,
            strings::NEVER_RULES_ONE,
            strings::never_rules_many,
        )
    });
    let lists = match (always, never) {
        (Some(always), Some(never)) => Some(strings::rules_summary(&always, &never)),
        (one, other) => one.or(other),
    };
    lists.map(|lists| strings::summary_rules(&lists))
}

/// The always rules' sentence while off or down; `None` without always rules.
fn always_only(rules: RuleCounts, one: &str, many: fn(u32) -> String) -> Option<String> {
    (rules.always > 0).then(|| plural(rules.always, one, many))
}

#[cfg(test)]
pub(crate) mod tests {
    use shared::{
        AdapterEnforcement, AdapterExceptionStatus, AdapterKind, AdapterRule, AdapterStatus,
        AppEnforcement, Routes,
    };

    use super::*;
    use crate::hubs::tests::{DOWN, three};

    /// Every time reads "09:14", so texts compare exactly.
    pub(crate) struct FixedTime;

    impl TimeText for FixedTime {
        fn describe(&self, _at: Timestamp) -> String {
            "09:14".to_owned()
        }

        fn now(&self) -> Timestamp {
            NOW
        }
    }

    pub(crate) const SINCE: Timestamp = Timestamp::from_unix_seconds(1_764_926_040);
    /// 16 minutes after `SINCE`.
    pub(crate) const NOW: Timestamp = Timestamp::from_unix_seconds(1_764_927_000);
    pub(crate) const FULL: Selection = Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    };

    pub(crate) fn status(connection: ConnectionState, routes: Routes) -> AgentStatus {
        AgentStatus {
            connection,
            selection: Some(FULL),
            exits: vec![Exit::Reality],
            routes,
            rules: RuleCounts::default(),
            services_kept: 0,
            app_rules: Default::default(),
            adapters: Vec::new(),
            adapter_enforcement: Default::default(),
            adapter_exceptions: Vec::new(),
            address: Some(Ipv4Addr::new(10, 66, 0, 21)),
            health: None,
            profiles: Vec::new(),
            max_profiles: 8,
            lan_direct: Some(true),
        }
    }

    pub(crate) fn first_run_status() -> AgentStatus {
        AgentStatus {
            connection: ConnectionState::Off,
            selection: None,
            exits: Vec::new(),
            routes: Routes::default(),
            rules: RuleCounts::default(),
            services_kept: 0,
            app_rules: Default::default(),
            adapters: Vec::new(),
            adapter_enforcement: Default::default(),
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: 8,
            lan_direct: Some(true),
        }
    }

    fn connected() -> AgentStatus {
        status(
            ConnectionState::Connected {
                selection: FULL,
                since: SINCE,
            },
            Routes {
                lan: Some(RouteState::Through),
                internet: Some(RouteState::Through),
                always: None,
                never: None,
            },
        )
    }

    fn off_with_rules(always: u32) -> AgentStatus {
        let mut off = status(
            ConnectionState::Off,
            Routes {
                lan: None,
                internet: Some(RouteState::Direct),
                always: Some(RouteState::Through),
                never: None,
            },
        );
        off.rules = RuleCounts { always, never: 0 };
        off
    }

    fn model(status: AgentStatus) -> StatusModel {
        let mut model = StatusModel::new(Box::new(FixedTime));
        model.apply(status);
        model
    }

    #[test]
    fn test_hero_connected_offers_disconnect_with_time() {
        let model = model(connected());

        assert_eq!(model.hero_state(), HeroState::Connected);
        assert_eq!(model.action_label(), "Disconnect");
        assert_eq!(model.title(), "Connected");
        assert_eq!(model.subtitle(), "Full profile · since 09:14");
    }

    #[test]
    fn test_hero_connecting_offers_cancel_and_one_waiting_line() {
        let model = model(status(
            ConnectionState::Connecting { selection: FULL },
            Routes::default(),
        ));

        assert_eq!(model.hero_action(), HeroAction::Cancel);
        assert_eq!(model.title(), "Connecting…");
        assert!(model.is_profile_hint_visible());
        assert_eq!(
            model.routes(),
            vec![RouteLine {
                pattern: RoutePattern::Waiting,
                label: "Starting the tunnel to the server".to_owned(),
            }]
        );
    }

    #[test]
    fn test_hero_off_with_rules_counts_always_rules() {
        let one = model(off_with_rules(1));
        let three = model(off_with_rules(3));

        assert_eq!(one.hero_state(), HeroState::OffRules);
        assert_eq!(one.title(), "Off · 1 rule active");
        assert_eq!(three.title(), "Off · 3 rules active");
        assert_eq!(three.subtitle(), "Always rules still use the VPN");
        assert_eq!(three.hero_action(), HeroAction::Connect);
    }

    /// Off, with `count` apps that have adapters of their own.
    fn off_with_apps(count: usize) -> AgentStatus {
        let mut off = status(ConnectionState::Off, Routes::default());
        off.app_rules.enforcement = AppEnforcement::Exact;
        off.adapter_enforcement = AdapterEnforcement::Exact;
        off.adapter_exceptions = (0..count)
            .map(|app| AdapterExceptionStatus {
                app: format!("/usr/bin/app-{app}").parse().unwrap(),
                adapters: Vec::new(),
                in_use: None,
                not_enforceable: false,
            })
            .collect();
        off
    }

    #[test]
    fn test_off_with_apps_on_their_own_adapters_is_not_idle() {
        let one = model(off_with_apps(1));
        let two = model(off_with_apps(2));

        assert_eq!(one.title(), "Off · 1 app adapter active");
        assert_eq!(one.summary(), "GrouPN: off. 1 app has its own adapters.");
        assert_eq!(two.hero_state(), HeroState::OffRules);
        assert_eq!(two.title(), "Off · 2 app adapters active");
        assert_eq!(two.subtitle(), "Nothing goes through the VPN");
        assert_eq!(two.tray_mark(), TrayMark::OffRules);
        assert_eq!(two.tray_line(), "GrouPN · Off · 2 app adapters active");
        assert_eq!(
            two.summary(),
            "GrouPN: off. 2 apps have their own adapters."
        );
    }

    #[test]
    fn test_always_rules_and_kept_services_come_before_apps_while_off() {
        let mut ruled = off_with_apps(2);
        ruled.rules.always = 3;
        let mut kept = off_with_apps(2);
        kept.services_kept = 1;

        let ruled = model(ruled);
        assert_eq!(ruled.title(), "Off · 3 rules active");
        assert_eq!(ruled.tray_line(), "GrouPN · Off");
        assert_eq!(
            ruled.summary(),
            "GrouPN: off. 3 always rules still use the VPN."
        );
        assert_eq!(model(kept).title(), strings::TITLE_OFF_KEPT_ONE);
    }

    #[test]
    fn test_the_tray_names_the_selected_hub_and_the_apps_while_every_hub_is_off() {
        let mut off = off_with_apps(2);
        off.profiles = three();
        for hub in &mut off.profiles {
            hub.connection = ConnectionState::Off;
        }

        let model = model(off);

        assert_eq!(model.title(), "home is off");
        assert_eq!(
            model.tray_line(),
            "GrouPN · home is off · 2 app adapters active"
        );
        assert_eq!(
            model.summary(),
            "GrouPN: home is off. 2 apps have their own adapters."
        );
    }

    #[test]
    fn test_the_network_row_counts_the_apps_the_agent_holds() {
        let names = AdapterNames::default();
        let mut status = off_with_apps(3);
        status.adapter_exceptions[0].not_enforceable = true;
        status.adapters = vec![AdapterStatus {
            id: "eth0".parse().unwrap(),
            name: "eth0".to_owned(),
            kind: Some(AdapterKind::Wired),
            present: true,
            usable: true,
            rule: AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: false,
            carries_direct: true,
        }];

        let network = model(status.clone()).network(&names).unwrap();
        assert_eq!(
            network.accessible_name(),
            "Ethernet, Carries direct traffic, 2 apps have their own adapters"
        );

        status.adapter_exceptions.clear();
        assert_eq!(model(status).network(&names).unwrap().apps, None);
    }

    #[test]
    fn test_off_routes_split_everything_else_from_always_rules() {
        let model = model(off_with_rules(3));
        let labels: Vec<String> = model.routes().into_iter().map(|line| line.label).collect();

        assert_eq!(
            labels,
            vec![
                "3 always rules · through REALITY",
                "Everything else · direct",
            ]
        );
        assert_eq!(
            model.routes_name(),
            "Routes now: 3 always rules · through REALITY; Everything else · direct"
        );
    }

    #[test]
    fn test_connected_routes_hide_always_rules_that_go_through_anyway() {
        let mut connected = connected();
        connected.rules = RuleCounts {
            always: 2,
            never: 1,
        };
        connected.routes.always = Some(RouteState::Through);
        connected.routes.never = Some(RouteState::Direct);
        let model = model(connected);
        let patterns: Vec<RoutePattern> = model.routes().iter().map(|line| line.pattern).collect();
        let labels: Vec<String> = model.routes().into_iter().map(|line| line.label).collect();

        assert_eq!(
            labels,
            vec![
                "LAN · through the VPN",
                "Internet · through REALITY",
                "1 never rule · direct",
            ]
        );
        assert_eq!(
            patterns,
            vec![
                RoutePattern::Through,
                RoutePattern::Through,
                RoutePattern::Direct
            ]
        );
    }

    #[test]
    fn test_down_with_rules_reads_bypassed_and_hides_address() {
        let mut down = status(
            ConnectionState::Down {
                selection: FULL,
                since: SINCE,
            },
            Routes {
                lan: Some(RouteState::Unreachable),
                internet: Some(RouteState::Waiting),
                always: Some(RouteState::Bypassed),
                never: None,
            },
        );
        down.rules = RuleCounts {
            always: 2,
            never: 0,
        };
        let model = model(down);

        assert_eq!(model.title(), "VPN down, rules bypassed");
        assert_eq!(model.subtitle(), "Full profile · down since 09:14");
        assert!(model.is_down_banner_visible());
        assert!(!model.is_address_row_visible());
        assert_eq!(model.tray_mark(), TrayMark::Down);
        assert_eq!(
            model.summary(),
            "GrouPN: VPN down, reconnecting. 2 always rules go direct until it is back."
        );
        assert_eq!(model.routes()[1].pattern, RoutePattern::Bypassed);
    }

    #[test]
    fn test_summary_connected_matches_the_design_tooltip() {
        let mut connected = connected();
        connected.rules = RuleCounts {
            always: 3,
            never: 2,
        };
        let model = model(connected);

        assert_eq!(
            model.summary(),
            "GrouPN: connected in Full since 09:14. 3 always rules, 2 never rules."
        );
        assert_eq!(model.tray_line(), "GrouPN · Connected in Full");
    }

    #[test]
    fn test_rules_summary_names_each_list() {
        let mut off = off_with_rules(3);
        assert_eq!(model(off.clone()).rules_summary(), "3 always via VPN");
        off.rules.never = 2;
        assert_eq!(
            model(off.clone()).rules_summary(),
            "3 always via VPN, 2 never via VPN"
        );
        off.rules = RuleCounts::default();
        assert_eq!(model(off).rules_summary(), "No rules");
    }

    #[test]
    fn test_quit_label_says_vpn_stays_on_only_while_on() {
        assert_eq!(
            model(connected()).quit_label(),
            "Quit GrouPN (VPN Stays On)"
        );
        assert_eq!(model(off_with_rules(0)).quit_label(), "Quit GrouPN");

        let mut away = model(connected());
        away.set_unreachable();
        assert_eq!(away.quit_label(), "Quit GrouPN");
    }

    #[test]
    fn test_unreachable_keeps_status_and_marks_tray_off() {
        let mut model = model(connected());
        model.set_unreachable();

        assert_eq!(model.title(), "Connected");
        assert_eq!(model.tray_mark(), TrayMark::Off);
        assert_eq!(model.summary(), "GrouPN: can't reach the GrouPN service.");
        assert!(!model.can_act());
    }

    /// A health check with one supervised part and the tunnel's stream as given.
    pub(crate) fn health(stream: StreamHealth, part: ProcessHealth) -> HealthCheck {
        HealthCheck {
            checked_at: NOW,
            tunnel: Some(shared::TunnelHealth {
                up: true,
                mtu: Some(60000),
                latest_handshake: Some(Timestamp::from_unix_seconds(NOW.unix_seconds() - 12)),
                received_bytes: 1_288_490_188,
                sent_bytes: 402_653_184,
                stream,
            }),
            frame_port: Some(shared::PortHealth::Listening),
            processes: vec![shared::ProcessEntry {
                name: "wgframe".to_owned(),
                health: part,
            }],
            exit: Some(shared::ExitHealth {
                exit: Exit::Reality,
                last_success: Some(Timestamp::from_unix_seconds(NOW.unix_seconds() - 12)),
                failures: 0,
                last_failure: None,
            }),
            router_tun_up: Some(true),
            router_problem: None,
        }
    }

    pub(crate) const RUNNING: ProcessHealth = ProcessHealth::Running { restarts_24h: 0 };

    fn seconds_ago(seconds: i64) -> Timestamp {
        Timestamp::from_unix_seconds(NOW.unix_seconds() - seconds)
    }

    fn connected_with(health: HealthCheck) -> AgentStatus {
        let mut status = connected();
        status.health = Some(health);
        status
    }

    #[test]
    fn test_a_lost_stream_keeps_the_status_and_tray_but_turns_actions_off() {
        let mut model = model(connected());
        model.set_lost();

        assert_eq!(model.link(), Link::Lost);
        assert_eq!(model.title(), "Connected");
        assert_eq!(model.tray_mark(), TrayMark::Connected);
        assert_eq!(model.tray_line(), "GrouPN · Connected in Full");
        assert_eq!(model.quit_label(), "Quit GrouPN (VPN Stays On)");
        assert!(!model.can_act());
        assert!(!model.can_switch());
        assert!(!model.can_change_address());

        model.set_unreachable();
        assert_eq!(model.link(), Link::Away);
        model.set_lost();
        assert_eq!(model.link(), Link::Away, "away stays away until a status");

        model.apply(connected());
        assert!(model.can_act());
    }

    #[test]
    fn test_a_crash_loop_shows_the_banner_and_ends_the_tooltip() {
        let looping = ProcessHealth::CrashLoop { restarts_24h: 7 };
        let mut model = model(connected_with(health(StreamHealth::Flowing, looping)));

        assert!(model.is_crash_banner_visible());
        assert_eq!(model.title(), "Connected");
        assert_eq!(
            model.summary(),
            "GrouPN: connected in Full since 09:14. \
             Part of GrouPN keeps stopping. It tries again every minute."
        );

        model.set_unreachable();
        assert!(!model.is_crash_banner_visible());

        model.apply(connected_with(health(StreamHealth::Flowing, RUNNING)));
        assert!(!model.is_crash_banner_visible());
        assert_eq!(model.summary(), "GrouPN: connected in Full since 09:14.");
    }

    #[test]
    fn test_reconnecting_for_the_stream_says_no_reply_since_the_send_only_time() {
        let mut stale = status(
            ConnectionState::Reconnecting {
                selection: FULL,
                since: SINCE,
                cause: Some(ReconnectCause::Stream),
            },
            Routes::default(),
        );
        let model_without_health = model(stale.clone());
        assert_eq!(model_without_health.stale_since(), Some(SINCE));
        assert_eq!(
            model_without_health.subtitle(),
            "No reply from the server since 09:14"
        );

        stale.health = Some(health(
            StreamHealth::SendOnly {
                since: seconds_ago(40),
            },
            RUNNING,
        ));
        let model = model(stale);
        assert_eq!(model.stale_since(), Some(seconds_ago(40)));
        assert_eq!(model.hero_state(), HeroState::Reconnecting);
        assert_eq!(model.title(), "Reconnecting…");
    }

    #[test]
    fn test_reconnecting_for_another_cause_keeps_the_dropped_at_subtitle() {
        let model = model(status(
            ConnectionState::Reconnecting {
                selection: FULL,
                since: SINCE,
                cause: Some(ReconnectCause::Network),
            },
            Routes::default(),
        ));

        assert_eq!(model.stale_since(), None);
        assert_eq!(model.subtitle(), "Full profile · dropped at 09:14");
    }

    #[test]
    fn test_connected_but_sending_only_turns_reconnecting_after_fifteen_seconds() {
        let fresh = model(connected_with(health(
            StreamHealth::SendOnly {
                since: seconds_ago(10),
            },
            RUNNING,
        )));
        assert_eq!(fresh.hero_state(), HeroState::Connected);
        assert_eq!(fresh.stale_due_in(), Some(Duration::from_secs(6)));

        let at_limit = model(connected_with(health(
            StreamHealth::SendOnly {
                since: seconds_ago(STALE_AFTER_SECS),
            },
            RUNNING,
        )));
        assert_eq!(at_limit.hero_state(), HeroState::Connected);

        let stale = model(connected_with(health(
            StreamHealth::SendOnly {
                since: seconds_ago(16),
            },
            RUNNING,
        )));
        assert_eq!(stale.hero_state(), HeroState::Reconnecting);
        assert_eq!(stale.hero_action(), HeroAction::Disconnect);
        assert_eq!(stale.subtitle(), "No reply from the server since 09:14");
        assert_eq!(stale.tray_mark(), TrayMark::Connecting);
        assert_eq!(stale.tray_line(), "GrouPN · Reconnecting in Full");
        assert_eq!(stale.summary(), "GrouPN: reconnecting in Full.");
        assert_eq!(stale.stale_due_in(), None);

        let flowing = model(connected_with(health(StreamHealth::Flowing, RUNNING)));
        assert_eq!(flowing.stale_since(), None);
        assert_eq!(flowing.stale_due_in(), None);
    }

    #[test]
    fn test_first_run_has_no_profile_and_cannot_act() {
        let mut model = model(first_run_status());

        assert!(!model.has_profile());
        assert_eq!(model.summary(), "GrouPN: not set up yet.");
        assert_eq!(model.begin_action(), None);
        let tray = model.tray();
        assert_eq!(tray.profile, None);
        assert_eq!(tray.exit, None);
        assert!(!tray.copy_enabled);
        assert_eq!(tray.copy_label, "Copy My Address");
    }

    #[test]
    fn test_begin_action_blocks_a_second_call_until_finished() {
        let mut model = model(connected());

        assert_eq!(model.begin_action(), Some(HeroAction::Disconnect));
        assert!(model.is_acting());
        assert_eq!(model.begin_action(), None);
        assert!(!model.tray().hero_enabled);

        model.finish_action(Err(CallFailure::Refused(contract::Error::Agent(
            contract::AgentError::Busy,
        ))));
        assert!(!model.is_acting());
        assert_eq!(
            model.action_error(),
            Some("GrouPN is busy with another change. Try again in a moment.")
        );

        assert_eq!(model.begin_action(), Some(HeroAction::Disconnect));
        assert_eq!(model.action_error(), None);
        model.finish_action(Ok(()));
        assert_eq!(model.action_error(), None);
    }

    #[test]
    fn test_action_error_clears_on_a_new_state_or_unreachable() {
        let refused = || {
            Err(CallFailure::Refused(contract::Error::Agent(
                contract::AgentError::Busy,
            )))
        };
        let mut model = model(off_with_rules(0));
        model.begin_action();
        model.finish_action(refused());

        model.apply(off_with_rules(0));
        assert!(model.action_error().is_some());

        model.apply(connected());
        assert_eq!(model.action_error(), None);

        model.begin_action();
        model.finish_action(refused());
        model.set_unreachable();
        assert_eq!(model.action_error(), None);
    }

    #[test]
    fn test_tray_copy_item_shows_the_address() {
        let tray = model(connected()).tray();

        assert_eq!(tray.copy_label, "Copy My Address (10.66.0.21)");
        assert!(tray.copy_enabled);
        assert_eq!(tray.profile, Some(Profile::Full));
        assert_eq!(tray.exit, Some(Exit::Reality));
        assert_eq!(tray.mark, TrayMark::Connected);
    }

    #[test]
    fn test_off_shows_connect_with_and_address_note() {
        let model = model(off_with_rules(0));

        assert!(model.is_connect_with_visible());
        assert_eq!(model.profile_picker_name(), "Profile to connect with");
        assert_eq!(
            model.address_note(),
            Some("Reachable by peers once you connect")
        );
        assert!(!model.is_exit_row_visible());
        assert!(model.is_rules_row_visible());
    }

    fn connecting() -> AgentStatus {
        status(
            ConnectionState::Connecting { selection: FULL },
            Routes::default(),
        )
    }

    fn reconnecting() -> AgentStatus {
        status(
            ConnectionState::Reconnecting {
                selection: FULL,
                since: SINCE,
                cause: None,
            },
            Routes::default(),
        )
    }

    fn down() -> AgentStatus {
        status(
            ConnectionState::Down {
                selection: FULL,
                since: SINCE,
            },
            Routes::default(),
        )
    }

    /// `status` picking `profile` and `exit`, in the selection and the connection alike.
    fn selecting(mut status: AgentStatus, profile: Profile, exit: Exit) -> AgentStatus {
        let selection = Selection { profile, exit };
        status.selection = Some(selection);
        status.connection = match status.connection {
            ConnectionState::Off => ConnectionState::Off,
            ConnectionState::Connecting { .. } => ConnectionState::Connecting { selection },
            ConnectionState::Connected { since, .. } => {
                ConnectionState::Connected { selection, since }
            }
            ConnectionState::Reconnecting { since, cause, .. } => ConnectionState::Reconnecting {
                selection,
                since,
                cause,
            },
            ConnectionState::Down { since, .. } => ConnectionState::Down { selection, since },
        };
        status
    }

    fn with_cdn(mut status: AgentStatus) -> AgentStatus {
        status.exits = vec![Exit::Reality, Exit::Cdn];
        status
    }

    fn busy() -> CallFailure {
        CallFailure::Refused(contract::Error::Agent(contract::AgentError::Busy))
    }

    #[test]
    fn test_pickers_take_a_change_only_while_off_up_or_down() {
        assert!(model(off_with_rules(0)).can_switch());
        assert!(model(connected()).can_switch());
        assert!(model(down()).can_switch());
        assert!(!model(connecting()).can_switch());
        assert!(!model(reconnecting()).can_switch());
        assert!(!model(first_run_status()).can_switch());

        let mut away = model(connected());
        away.set_unreachable();
        assert!(!away.can_switch());
        assert!(!away.tray().can_switch);
    }

    #[test]
    fn test_picking_a_profile_while_connected_shows_what_the_agent_reports() {
        let mut model = model(connected());

        let sent = model.begin_switch(Switch::Profile(Profile::Lan));
        assert_eq!(sent, Some(Switch::Profile(Profile::Lan)));
        model.finish_switch(Ok(()));

        // Nothing moves ahead of the agent: the status stream brings the new profile.
        assert_eq!(model.profile(), Some(Profile::Full));
        model.apply(selecting(connected(), Profile::Lan, Exit::Reality));
        assert_eq!(model.profile(), Some(Profile::Lan));
        assert_eq!(model.subtitle(), "LAN profile · since 09:14");
        assert_eq!(model.action_error(), None);
        assert!(model.can_switch());
    }

    #[test]
    fn test_picking_a_profile_while_off_sends_only_the_profile() {
        let mut model = model(off_with_rules(0));

        let sent = model.begin_switch(Switch::Profile(Profile::Internet));
        model.finish_switch(Ok(()));

        assert_eq!(sent, Some(Switch::Profile(Profile::Internet)));
        model.apply(selecting(
            off_with_rules(0),
            Profile::Internet,
            Exit::Reality,
        ));
        assert_eq!(model.profile(), Some(Profile::Internet));
        assert_eq!(model.hero_action(), HeroAction::Connect);
    }

    #[test]
    fn test_picking_from_down_restarts_with_the_new_profile() {
        let mut model = model(down());

        assert!(model.begin_switch(Switch::Profile(Profile::Lan)).is_some());
        model.finish_switch(Ok(()));
        model.apply(selecting(connecting(), Profile::Lan, Exit::Reality));

        assert_eq!(model.hero_state(), HeroState::Connecting);
        assert_eq!(model.subtitle(), "LAN profile");
        assert_eq!(model.profile(), Some(Profile::Lan));
        assert!(!model.can_switch());
        assert!(model.is_profile_hint_visible());
    }

    #[test]
    fn test_picking_the_current_choice_sends_nothing_and_shows_it_again() {
        let mut model = model(connected());
        let shown = model.selection_shown();

        assert_eq!(model.begin_switch(Switch::Profile(Profile::Full)), None);
        assert_eq!(model.begin_switch(Switch::Exit(Exit::Reality)), None);

        assert_eq!(model.selection_shown(), shown + 2);
        assert!(!model.is_switching());
    }

    #[test]
    fn test_picking_while_the_tunnel_starts_sends_nothing() {
        let mut model = model(with_cdn(connecting()));

        assert_eq!(model.begin_switch(Switch::Profile(Profile::Lan)), None);
        assert_eq!(model.begin_switch(Switch::Exit(Exit::Cdn)), None);
    }

    #[test]
    fn test_a_switch_in_flight_holds_every_picker() {
        let mut model = model(with_cdn(connected()));

        assert!(model.begin_switch(Switch::Profile(Profile::Lan)).is_some());
        assert!(!model.can_switch());
        assert!(!model.can_change_address());
        // A second pick, from the tray say, is dropped while the first is in flight.
        assert_eq!(model.begin_switch(Switch::Profile(Profile::Internet)), None);
        assert_eq!(model.begin_switch(Switch::Exit(Exit::Cdn)), None);

        model.finish_switch(Ok(()));
        assert!(model.can_switch());
    }

    #[test]
    fn test_a_refused_switch_says_why_and_the_picker_goes_back() {
        let mut model = model(connected());

        model.begin_switch(Switch::Profile(Profile::Internet));
        let shown = model.selection_shown();
        model.finish_switch(Err(busy()));

        assert_eq!(
            model.action_error(),
            Some("GrouPN is busy with another change. Try again in a moment.")
        );
        assert_eq!(model.profile(), Some(Profile::Full));
        assert_eq!(model.hero_state(), HeroState::Connected);
        assert!(model.can_switch());
        // The pickers are drawn again after the refusal, so a moved one goes back.
        assert_eq!(model.selection_shown(), shown + 1);
    }

    #[test]
    fn test_an_exit_route_the_device_lacks_is_refused_in_words() {
        let mut model = model(with_cdn(connected()));

        model.begin_switch(Switch::Exit(Exit::Cdn));
        model.finish_switch(Err(CallFailure::Refused(contract::Error::Agent(
            contract::AgentError::ExitUnavailable { exit: Exit::Cdn },
        ))));

        assert_eq!(
            model.action_error(),
            Some("This device can't use the CDN fallback exit route.")
        );
        assert_eq!(model.exit(), Exit::Reality);
    }

    #[test]
    fn test_a_switch_to_an_agent_that_went_away_says_so() {
        let mut model = model(connected());

        model.begin_switch(Switch::Profile(Profile::Lan));
        model.finish_switch(Err(CallFailure::Unavailable));

        assert_eq!(
            model.action_error(),
            Some("Can't reach the GrouPN service.")
        );
        assert!(model.can_switch());
    }

    #[test]
    fn test_a_switch_that_succeeds_clears_an_earlier_refusal() {
        let mut model = model(connected());
        model.begin_switch(Switch::Profile(Profile::Lan));
        model.finish_switch(Err(busy()));
        assert!(model.action_error().is_some());

        model.begin_switch(Switch::Profile(Profile::Lan));
        assert_eq!(model.action_error(), None);
        model.finish_switch(Ok(()));

        assert_eq!(model.action_error(), None);
    }

    #[test]
    fn test_changing_the_exit_shows_the_reconnect_then_the_new_route() {
        let mut model = model(with_cdn(connected()));

        assert_eq!(
            model.begin_switch(Switch::Exit(Exit::Cdn)),
            Some(Switch::Exit(Exit::Cdn))
        );
        model.finish_switch(Ok(()));

        model.apply(with_cdn(selecting(
            reconnecting(),
            Profile::Full,
            Exit::Cdn,
        )));
        assert_eq!(model.hero_state(), HeroState::Reconnecting);
        assert_eq!(model.exit_name(), "CDN fallback");
        assert!(model.is_exit_row_visible());
        assert!(!model.can_switch());

        model.apply(with_cdn(selecting(connected(), Profile::Full, Exit::Cdn)));
        assert_eq!(model.hero_state(), HeroState::Connected);
        assert!(model.can_switch());
        assert_eq!(
            model.routes()[1].label,
            "Internet · through the CDN fallback"
        );
    }

    #[test]
    fn test_an_exit_route_not_offered_sends_nothing() {
        let mut model = model(connected());

        assert_eq!(model.begin_switch(Switch::Exit(Exit::Cdn)), None);
    }

    #[test]
    fn test_the_exit_dialog_offers_only_a_route_the_device_can_use() {
        let mut picker = model(connected()).exit_picker();

        assert_eq!(picker.chosen, Exit::Reality);
        assert!(picker.is_offered(Exit::Reality));
        assert!(!picker.is_offered(Exit::Cdn));
        assert!(picker.is_cdn_note_visible());
        assert_eq!(picker.use_label(), "Use REALITY");
        assert!(!picker.can_use());

        picker.chosen = Exit::Cdn;
        assert_eq!(picker.use_label(), "Use CDN fallback");
        assert!(!picker.can_use());
    }

    #[test]
    fn test_the_exit_dialog_switches_only_to_another_route() {
        let mut picker = model(with_cdn(connected())).exit_picker();
        assert!(!picker.is_cdn_note_visible());

        picker.chosen = Exit::Cdn;
        assert!(picker.can_use());

        picker.chosen = Exit::Reality;
        assert!(!picker.can_use());
    }

    #[test]
    fn test_the_tray_offers_the_exits_the_device_can_use() {
        let tray = model(with_cdn(connected())).tray();

        assert!(tray.can_switch);
        assert_eq!(tray.exits, [Exit::Reality, Exit::Cdn]);
    }

    #[test]
    fn test_cdn_exit_names_the_fallback_in_route_lines() {
        let mut connected = connected();
        let cdn = Selection {
            profile: Profile::Internet,
            exit: Exit::Cdn,
        };
        connected.connection = ConnectionState::Connected {
            selection: cdn,
            since: SINCE,
        };
        connected.routes.lan = None;
        let model = model(connected);

        assert_eq!(model.exit_name(), "CDN fallback");
        assert_eq!(
            model.routes()[0].label,
            "Internet · through the CDN fallback"
        );
    }

    #[test]
    fn test_off_with_kept_services_alone_says_so() {
        let mut off = off_with_rules(0);
        off.routes.always = None;
        off.services_kept = 1;
        let model = model(off);

        assert_eq!(model.hero_state(), HeroState::OffRules);
        assert_eq!(model.title(), "Off · 1 service kept");
        assert_eq!(model.subtitle(), "Kept services still use the VPN");
        assert_eq!(model.kept_summary(), "1 service kept while off");
        assert!(model.is_kept_row_visible());
        let labels: Vec<String> = model.routes().into_iter().map(|line| line.label).collect();
        assert_eq!(
            labels,
            [
                "1 kept service · through the VPN",
                "Everything else · direct"
            ]
        );
    }

    #[test]
    fn test_off_with_rules_and_kept_services_names_both() {
        let mut off = off_with_rules(3);
        off.services_kept = 2;
        let model = model(off);

        assert_eq!(model.title(), "Off · 3 rules active");
        assert_eq!(
            model.subtitle(),
            "Always rules and 2 kept services still use the VPN"
        );
        assert_eq!(model.kept_summary(), "2 services kept while off");
    }

    fn labels(model: &StatusModel) -> Vec<String> {
        model.routes().into_iter().map(|line| line.label).collect()
    }

    #[test]
    fn test_several_hubs_are_named_on_status() {
        let mut status = connected();
        status.profiles = three();
        let model = model(status);

        assert_eq!(model.title(), "Connected to home");
        assert_eq!(model.address_label(), "My Address on home");
        assert_eq!(model.action_label(), "Disconnect");
        assert_eq!(
            labels(&model),
            ["LAN · home and office", "Internet · home, through REALITY"]
        );
        let hubs = model.hubs_summary().unwrap();
        assert_eq!(hubs.count, "2 of 3 connected");
        assert_eq!(hubs.problem, None);
        let tray = model.tray();
        assert_eq!(tray.hero_label, "Disconnect home");
        assert_eq!(
            tray.hubs
                .iter()
                .map(|hub| (hub.name.as_str(), hub.is_selected, hub.is_on))
                .collect::<Vec<_>>(),
            [
                ("home", true, true),
                ("office", false, true),
                ("lab", false, false)
            ]
        );
        assert_eq!(
            tray.tooltip,
            "GrouPN: home connected in Full since 09:14. 2 of 3 hubs connected."
        );
    }

    #[test]
    fn test_another_hub_down_is_a_problem_beside_the_selected_one() {
        let mut status = connected();
        status.profiles = three();
        status.profiles[1].connection = DOWN;
        let model = model(status);

        assert_eq!(model.title(), "Connected to home");
        assert_eq!(
            labels(&model),
            [
                "LAN · home",
                "LAN · office can't be reached",
                "Internet · home, through REALITY"
            ]
        );
        assert_eq!(
            model.hubs_summary().unwrap().problem.as_deref(),
            Some("office can't be reached")
        );
        assert_eq!(
            model.tray().tooltip,
            "GrouPN: home connected in Full. office can't be reached."
        );
    }

    #[test]
    fn test_selected_hub_off_says_which_hubs_stay_connected() {
        let mut status = off_with_rules(0);
        status.routes.always = None;
        status.profiles = three();
        status.profiles[0].connection = ConnectionState::Off;
        let model = model(status);

        assert_eq!(model.title(), "home is off");
        assert_eq!(model.subtitle(), "office stays connected");
        assert_eq!(model.connect_with_label(), "Connect home With");
        assert_eq!(labels(&model), ["LAN · office", "Everything else · direct"]);
        let tray = model.tray();
        assert_eq!(tray.mark, TrayMark::OffRules);
        assert_eq!(tray.hero_label, "Connect home");
        assert_eq!(tray.tooltip, "GrouPN: home is off. office stays connected.");
    }

    #[test]
    fn test_one_hub_is_never_named() {
        let mut status = connected();
        status.profiles = vec![three().remove(0)];
        let one = model(status);
        let none = model(connected());

        assert_eq!(one.title(), "Connected");
        assert_eq!(one.hubs_summary(), None);
        assert_eq!(one.address_label(), none.address_label());
        assert_eq!(one.connect_with_label(), none.connect_with_label());
        assert_eq!(labels(&one), labels(&none));
        assert_eq!(one.tray(), none.tray());
        assert!(one.tray().hubs.is_empty());
    }

    #[test]
    fn test_the_network_row_shows_once_the_agent_lists_adapters() {
        let mut connected = connected();
        assert!(!model(connected.clone()).is_network_row_visible());
        connected.adapters = vec![shared::AdapterStatus {
            id: "enp0s5".parse().unwrap(),
            name: "enp0s5".to_owned(),
            kind: Some(shared::AdapterKind::Wired),
            present: true,
            usable: true,
            rule: shared::AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: true,
            carries_direct: true,
        }];
        connected.adapter_enforcement = shared::AdapterEnforcement::Exact;
        let model = model(connected);

        assert!(model.is_network_row_visible());
        let network = model.network(&AdapterNames::default()).unwrap();
        assert_eq!(network.name, "Ethernet");
        assert_eq!(network.detail, "Carries the tunnel and direct traffic");
    }
}
