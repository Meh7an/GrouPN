//! Status's Network row and the Network Adapters page: the adapters in the order the agent tries
//! them, each with its rule, what it carries or why it is skipped, and the ones a rule names that
//! are not here. A rule changes from the row's menu; preferred adapters move up and down, written
//! as priorities 10, 20, 30. The page shows the agent's status as it comes, never a change ahead
//! of it. The wording is the Windows and macOS apps' `AdapterText`.

use std::{
    collections::HashMap,
    num::NonZeroU16,
    time::{Duration, Instant},
};

use shared::{
    AdapterEnforcement, AdapterId, AdapterKind, AdapterRule, AdapterSkip, AdapterStatus,
    AgentStatus,
};

use crate::{CallFailure, names, strings};

/// The step between preferred adapters' priorities.
pub const PRIORITY_STEP: u16 = 10;
/// A name not found is looked up again at most this often: an adapter plugged in later.
pub const NAMES_RELOAD_AFTER: Duration = Duration::from_secs(10);

/// The names NetworkManager gives this device's adapters, by kernel name: "enp0s5" is "Wired
/// connection 1". The agent names adapters by kernel name; the app reads the friendly names
/// itself and hands them over.
#[derive(Debug, Clone, Default)]
pub struct AdapterNames {
    names: HashMap<String, String>,
    loaded_at: Option<Instant>,
}

impl AdapterNames {
    /// Whether the app should read the names again: never read, or a present adapter has none
    /// and the last read is older than [`NAMES_RELOAD_AFTER`].
    pub fn wants_reload(&self, adapters: &[AdapterStatus], now: Instant) -> bool {
        let Some(loaded_at) = self.loaded_at else {
            return true;
        };
        let missing = adapters.iter().any(|adapter| {
            adapter.present && wants_friendly(adapter) && !self.names.contains_key(&adapter.name)
        });
        missing && now.saturating_duration_since(loaded_at) >= NAMES_RELOAD_AFTER
    }

    /// Takes the names just read.
    pub fn replace(&mut self, names: HashMap<String, String>, now: Instant) {
        self.names = names;
        self.loaded_at = Some(now);
    }

    /// The name to show: NetworkManager's, else the kind ("Ethernet"), else the kernel name;
    /// one a rule names that is not here has only its id.
    pub fn title(&self, adapter: &AdapterStatus) -> String {
        if adapter.name.is_empty() {
            return adapter.id.to_string();
        }
        if let Some(name) = self
            .names
            .get(&adapter.name)
            .filter(|name| !name.is_empty())
        {
            return name.clone();
        }
        match adapter.kind {
            Some(AdapterKind::Wired) => strings::KIND_ETHERNET.to_owned(),
            Some(AdapterKind::Wireless) => strings::KIND_WIFI.to_owned(),
            _ => adapter.name.clone(),
        }
    }

    /// [`Self::title`], with the kernel name where another of `adapters` has the same title, for
    /// a text that shows no kernel name beside it.
    pub fn distinct_title(&self, adapter: &AdapterStatus, adapters: &[AdapterStatus]) -> String {
        let title = self.title(adapter);
        let is_shared = adapters
            .iter()
            .any(|other| other.id != adapter.id && self.title(other) == title);
        match self.system_name(adapter).filter(|_| is_shared) {
            Some(system) => strings::adapter_with_system_name(&title, &system),
            None => title,
        }
    }

    /// The kernel name under a friendly one ("enp0s5"); `None` when the title is the kernel
    /// name already.
    pub fn system_name(&self, adapter: &AdapterStatus) -> Option<String> {
        (!adapter.name.is_empty() && self.title(adapter) != adapter.name)
            .then(|| adapter.name.clone())
    }
}

/// Only wired and wireless adapters get a friendly name: NetworkManager leaves tunnels and
/// virtual adapters alone, or names them as the kernel does.
fn wants_friendly(adapter: &AdapterStatus) -> bool {
    matches!(
        adapter.kind,
        Some(AdapterKind::Wired | AdapterKind::Wireless)
    )
}

/// Status's Network row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkSummary {
    /// The adapter that carries the tunnel, else the one for direct traffic.
    pub name: String,
    /// "Carries the tunnel and direct traffic".
    pub detail: String,
    /// "Ethernet is preferred, but the server did not answer through it".
    pub warning: Option<String>,
    /// No adapter can carry anything: the row reads as an error.
    pub is_down: bool,
    /// How far the rules apply here; `None` where they apply exactly.
    pub enforcement: Option<&'static str>,
    /// "2 apps have their own adapters", in every state.
    pub apps: Option<String>,
}

impl NetworkSummary {
    /// The row's value as a screen reader says it, after the row's "Network" caption.
    pub fn accessible_name(&self) -> String {
        [Some(self.name.as_str()), Some(self.detail.as_str())]
            .into_iter()
            .chain([
                self.warning.as_deref(),
                self.enforcement,
                self.apps.as_deref(),
            ])
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(strings::NAME_SEPARATOR)
    }

    /// Said when another adapter starts carrying the traffic: "Network: Wi-Fi, Carries…".
    pub fn announcement(&self) -> String {
        strings::network_changed(&self.accessible_name())
    }
}

/// The Network row without its line on apps; `None` while the agent lists no adapter, which hides
/// it.
pub fn summarize(
    adapters: &[AdapterStatus],
    enforcement: AdapterEnforcement,
    names: &AdapterNames,
) -> Option<NetworkSummary> {
    if adapters.is_empty() {
        return None;
    }
    let tunnel = adapters.iter().find(|adapter| adapter.carries_tunnel);
    let direct = adapters.iter().find(|adapter| adapter.carries_direct);
    let line = status_enforcement(enforcement);
    let Some(carrier) = tunnel.or(direct) else {
        let ready = adapters
            .iter()
            .find(|adapter| adapter.present && adapter.usable && adapter.skipped.is_none());
        return Some(match ready {
            Some(ready) => NetworkSummary {
                name: names.title(ready),
                detail: strings::NETWORK_READY.to_owned(),
                warning: None,
                is_down: false,
                enforcement: line,
                apps: None,
            },
            None => NetworkSummary {
                name: strings::NETWORK_NONE.to_owned(),
                detail: String::new(),
                warning: None,
                is_down: true,
                enforcement: line,
                apps: None,
            },
        });
    };
    let detail = match (tunnel, direct) {
        (Some(tunnel), Some(direct)) if tunnel.id == direct.id => {
            strings::NETWORK_CARRIES_BOTH.to_owned()
        }
        (Some(tunnel), Some(direct)) => {
            strings::network_split(&names.title(tunnel), &names.title(direct))
        }
        (Some(_), None) => strings::NETWORK_CARRIES_TUNNEL.to_owned(),
        (None, _) => strings::NETWORK_CARRIES_DIRECT.to_owned(),
    };
    Some(NetworkSummary {
        name: names.title(carrier),
        detail,
        warning: warning(adapters, names),
        is_down: false,
        enforcement: line,
        apps: None,
    })
}

/// The first preferred adapter when it is skipped and does not carry the tunnel, with why;
/// `None` when the adapter GrouPN prefers is the one in use.
pub fn warning(adapters: &[AdapterStatus], names: &AdapterNames) -> Option<String> {
    let preferred = adapters
        .iter()
        .find(|adapter| adapter.present && matches!(adapter.rule, AdapterRule::Prefer { .. }))?;
    if preferred.carries_tunnel {
        return None;
    }
    let why = match preferred.skipped? {
        AdapterSkip::Failing => strings::PREFERRED_FAILING,
        AdapterSkip::LinkDown => strings::PREFERRED_LINK_DOWN,
        AdapterSkip::NoAddress => strings::PREFERRED_NO_ADDRESS,
        AdapterSkip::NoDefaultRoute => strings::PREFERRED_NO_ROUTE,
        _ => strings::PREFERRED_UNUSABLE,
    };
    Some(strings::network_preferred_skipped(
        &names.title(preferred),
        why,
    ))
}

/// The Network row's last line; `None` where the rules apply exactly.
pub fn status_enforcement(enforcement: AdapterEnforcement) -> Option<&'static str> {
    match enforcement {
        AdapterEnforcement::Exact => None,
        AdapterEnforcement::BestEffort => Some(strings::ADAPTER_RULES_BEST_EFFORT_SHORT),
        AdapterEnforcement::NotYet => Some(strings::ADAPTER_RULES_NOT_YET_SHORT),
    }
}

/// The adapters page's note on how far the rules apply here.
pub fn page_enforcement(enforcement: AdapterEnforcement) -> String {
    match enforcement {
        AdapterEnforcement::Exact => strings::adapter_rules_exact(),
        AdapterEnforcement::BestEffort => strings::adapter_rules_best_effort(),
        AdapterEnforcement::NotYet => strings::ADAPTER_RULES_NOT_YET.to_owned(),
    }
}

/// The three rules the row's menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterChoice {
    Automatic,
    Preferred,
    Never,
}

impl AdapterChoice {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::Preferred, Self::Never];

    pub fn of(rule: AdapterRule) -> Self {
        match rule {
            AdapterRule::Automatic => Self::Automatic,
            AdapterRule::Prefer { .. } => Self::Preferred,
            AdapterRule::Never => Self::Never,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => strings::ADAPTER_AUTOMATIC,
            Self::Preferred => strings::ADAPTER_PREFERRED,
            Self::Never => strings::ADAPTER_NEVER,
        }
    }

    /// The choice's name in the row menu's radio action.
    pub fn key(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Preferred => "preferred",
            Self::Never => "never",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }
}

/// "Preferred, 1st", "Automatic" or "Never"; the place counts from 1.
pub fn rule_line(choice: AdapterChoice, place: usize) -> String {
    match choice {
        AdapterChoice::Preferred => strings::adapter_preferred_place(&ordinal(place)),
        AdapterChoice::Never => strings::ADAPTER_NEVER.to_owned(),
        AdapterChoice::Automatic => strings::ADAPTER_AUTOMATIC.to_owned(),
    }
}

/// "In use: tunnel and direct traffic", "Ready", "Skipped: …", "Not connected now".
pub fn state_line(adapter: &AdapterStatus) -> String {
    let line = match (adapter.carries_tunnel, adapter.carries_direct) {
        _ if !adapter.present => strings::ADAPTER_ABSENT,
        (true, true) => strings::ADAPTER_IN_USE_BOTH,
        (true, false) => strings::ADAPTER_IN_USE_TUNNEL,
        (false, true) => strings::ADAPTER_IN_USE_DIRECT,
        (false, false) => {
            return adapter
                .skipped
                .map_or(strings::ADAPTER_READY.to_owned(), skip_line);
        }
    };
    line.to_owned()
}

pub fn skip_line(skip: AdapterSkip) -> String {
    match skip {
        AdapterSkip::LinkDown => strings::SKIPPED_LINK_DOWN.to_owned(),
        AdapterSkip::NoAddress => strings::SKIPPED_NO_ADDRESS.to_owned(),
        AdapterSkip::NoDefaultRoute => strings::SKIPPED_NO_ROUTE.to_owned(),
        AdapterSkip::Loopback => strings::SKIPPED_LOOPBACK.to_owned(),
        AdapterSkip::GroupnTunnel => strings::skipped_own_tunnel(),
        AdapterSkip::Tailscale => strings::SKIPPED_TAILSCALE.to_owned(),
        AdapterSkip::Vpn => strings::SKIPPED_VPN.to_owned(),
        AdapterSkip::Virtual => strings::SKIPPED_VIRTUAL.to_owned(),
        AdapterSkip::Never => strings::SKIPPED_NEVER.to_owned(),
        AdapterSkip::Failing => strings::SKIPPED_FAILING.to_owned(),
    }
}

/// "1st", "2nd", "3rd", "4th", "11th", "21st".
pub fn ordinal(place: usize) -> String {
    let teen = (11..=13).contains(&(place % 100));
    let suffix = match place % 10 {
        1 if !teen => "st",
        2 if !teen => "nd",
        3 if !teen => "rd",
        _ => "th",
    };
    format!("{place}{suffix}")
}

/// One adapter on the Network Adapters page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterRow {
    pub id: AdapterId,
    /// "Wired connection 1", or the kernel name for an adapter NetworkManager does not name.
    pub name: String,
    /// "enp0s5 · Preferred, 1st": the kernel name under a friendly one, then the rule.
    pub rule_line: String,
    /// "In use: tunnel and direct traffic", "Skipped: Tailscale…".
    pub state_line: String,
    pub kind: Option<AdapterKind>,
    pub is_present: bool,
    pub is_in_use: bool,
    pub choice: AdapterChoice,
    pub can_move_up: bool,
    pub can_move_down: bool,
    /// The row as a screen reader says it.
    pub accessible_name: String,
    /// The row's menu button: "Rule for Wi-Fi".
    pub menu_name: String,
}

impl AdapterRow {
    /// The Adwaita symbolic icon for the adapter's kind.
    pub fn icon_name(&self) -> &'static str {
        match self.kind {
            Some(AdapterKind::Wired) => "network-wired-symbolic",
            Some(AdapterKind::Wireless) => "network-wireless-symbolic",
            Some(AdapterKind::Tunnel) => "network-vpn-symbolic",
            Some(AdapterKind::Virtual | AdapterKind::Loopback) | None => {
                "network-workgroup-symbolic"
            }
        }
    }
}

/// One rule to send: `None` clears it, so the adapter is automatic again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterWrite {
    pub id: AdapterId,
    pub rule: Option<AdapterRule>,
}

/// A change for the app to send, in order, stopping at the first refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterChange {
    pub writes: Vec<AdapterWrite>,
    /// The row, its new rule and a preferred adapter's place, announced once it went through.
    said: (AdapterId, AdapterChoice, usize),
}

/// An adapter whose rule or place changed: its row's id and "Wi-Fi: Preferred, 1st".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterChanged {
    pub id: AdapterId,
    pub text: String,
    /// Counts the changes, so the same change twice is said twice.
    pub serial: u64,
}

/// The page's state: the agent's adapters and the change in flight.
#[derive(Debug, Clone, Default)]
pub struct AdaptersModel {
    adapters: Vec<AdapterStatus>,
    enforcement: AdapterEnforcement,
    busy: bool,
    error: Option<String>,
    changed: Option<AdapterChanged>,
}

impl AdaptersModel {
    /// Takes a status from the agent's stream.
    pub fn apply(&mut self, status: &AgentStatus) {
        self.adapters.clone_from(&status.adapters);
        self.enforcement = status.adapter_enforcement;
    }

    pub fn adapters(&self) -> &[AdapterStatus] {
        &self.adapters
    }

    pub fn enforcement_note(&self) -> String {
        page_enforcement(self.enforcement)
    }

    /// The rules are saved only: the note shows as a warning.
    pub fn is_not_applied(&self) -> bool {
        !self.enforcement.is_enforced()
    }

    /// The agent lists no adapter: "No Adapters Found".
    pub fn is_empty(&self) -> bool {
        self.adapters.is_empty()
    }

    /// A change is on its way: the menus are off.
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Why the last change failed; `None` after one that worked.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The last rule change or move that went through, for the screen reader.
    pub fn changed(&self) -> Option<&AdapterChanged> {
        self.changed.as_ref()
    }

    pub fn rows(&self, names: &AdapterNames) -> Vec<AdapterRow> {
        let preferred = self.preferred_ids();
        self.adapters
            .iter()
            .map(|adapter| {
                let choice = AdapterChoice::of(adapter.rule);
                let place = preferred.iter().position(|id| *id == adapter.id);
                let name = names.title(adapter);
                let rule = rule_line(choice, place.unwrap_or(0) + 1);
                let rule_line = names
                    .system_name(adapter)
                    .into_iter()
                    .chain([rule])
                    .collect::<Vec<_>>()
                    .join(strings::LINE_SEPARATOR);
                let state = state_line(adapter);
                AdapterRow {
                    id: adapter.id.clone(),
                    accessible_name: [name.as_str(), &rule_line, &state]
                        .join(strings::NAME_SEPARATOR),
                    menu_name: strings::adapter_rule_for(&name),
                    name,
                    rule_line,
                    state_line: state,
                    kind: adapter.kind,
                    is_present: adapter.present,
                    is_in_use: adapter.carries_tunnel || adapter.carries_direct,
                    choice,
                    can_move_up: place.is_some_and(|place| place > 0),
                    can_move_down: place.is_some_and(|place| place + 1 < preferred.len()),
                }
            })
            .collect()
    }

    /// The row's menu picked a rule: returns the change to send, or `None` when it is the rule
    /// the adapter has or another change is on its way. A new preferred adapter goes last.
    pub fn begin_set_rule(
        &mut self,
        id: &AdapterId,
        choice: AdapterChoice,
    ) -> Option<AdapterChange> {
        let adapter = self.adapters.iter().find(|adapter| adapter.id == *id)?;
        if self.busy || AdapterChoice::of(adapter.rule) == choice {
            return None;
        }
        let rule = match choice {
            AdapterChoice::Automatic => None,
            AdapterChoice::Never => Some(AdapterRule::Never),
            AdapterChoice::Preferred => Some(prefer(self.next_priority())),
        };
        let place = self.preferred_ids().len() + 1;
        self.start(AdapterChange {
            writes: vec![AdapterWrite {
                id: id.clone(),
                rule,
            }],
            said: (id.clone(), choice, place),
        })
    }

    /// Swaps a preferred adapter with its preferred neighbour (`up` toward the first), then
    /// writes 10, 20, 30 for every preferred adapter whose priority changes: one or two calls
    /// once they are numbered so.
    pub fn begin_move(&mut self, id: &AdapterId, up: bool) -> Option<AdapterChange> {
        if self.busy {
            return None;
        }
        let mut order = self.preferred_ids();
        let at = order.iter().position(|preferred| preferred == id)?;
        let to = if up { at.checked_sub(1)? } else { at + 1 };
        if to >= order.len() {
            return None;
        }
        order.swap(at, to);
        let writes = order
            .iter()
            .zip(1u16..)
            .filter_map(|(id, place)| {
                let priority = place.saturating_mul(PRIORITY_STEP);
                let current = self
                    .adapters
                    .iter()
                    .find(|adapter| adapter.id == *id)
                    .map(|adapter| adapter.rule);
                let wanted = prefer(priority);
                (current != Some(wanted)).then(|| AdapterWrite {
                    id: id.clone(),
                    rule: Some(wanted),
                })
            })
            .collect();
        self.start(AdapterChange {
            writes,
            said: (id.clone(), AdapterChoice::Preferred, to + 1),
        })
    }

    /// Takes the answer to a change. The rows follow the agent's next status, so a change that
    /// stopped halfway shows as it stands.
    pub fn finish(
        &mut self,
        change: AdapterChange,
        answer: Result<(), CallFailure>,
        names: &AdapterNames,
    ) {
        self.busy = false;
        match answer {
            Ok(()) => {
                self.error = None;
                let (id, choice, place) = change.said;
                let name = self
                    .adapters
                    .iter()
                    .find(|adapter| adapter.id == id)
                    .map_or_else(|| id.to_string(), |adapter| names.title(adapter));
                let serial = self.changed.as_ref().map_or(0, |changed| changed.serial) + 1;
                self.changed = Some(AdapterChanged {
                    text: strings::adapter_changed(&name, &rule_line(choice, place)),
                    id,
                    serial,
                });
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    fn start(&mut self, change: AdapterChange) -> Option<AdapterChange> {
        if change.writes.is_empty() {
            return None;
        }
        self.busy = true;
        self.error = None;
        Some(change)
    }

    /// A priority after every preferred adapter's, so a new one goes last.
    fn next_priority(&self) -> u16 {
        let highest = self
            .adapters
            .iter()
            .filter_map(|adapter| match adapter.rule {
                AdapterRule::Prefer { priority } => Some(priority.get()),
                AdapterRule::Automatic | AdapterRule::Never => None,
            })
            .max()
            .unwrap_or(0);
        highest.saturating_add(PRIORITY_STEP)
    }

    fn preferred_ids(&self) -> Vec<AdapterId> {
        self.adapters
            .iter()
            .filter(|adapter| matches!(adapter.rule, AdapterRule::Prefer { .. }))
            .map(|adapter| adapter.id.clone())
            .collect()
    }
}

fn prefer(priority: u16) -> AdapterRule {
    AdapterRule::Prefer {
        priority: NonZeroU16::new(priority).unwrap_or(NonZeroU16::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str, kind: AdapterKind, rule: AdapterRule) -> AdapterStatus {
        AdapterStatus {
            id: format!("id-{name}").parse().unwrap(),
            name: name.to_owned(),
            kind: Some(kind),
            present: true,
            usable: true,
            rule,
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        }
    }

    fn preferred(name: &str, priority: u16) -> AdapterStatus {
        adapter(
            name,
            AdapterKind::Wired,
            AdapterRule::Prefer {
                priority: NonZeroU16::new(priority).unwrap(),
            },
        )
    }

    fn carrying(mut adapter: AdapterStatus) -> AdapterStatus {
        adapter.carries_tunnel = true;
        adapter.carries_direct = true;
        adapter
    }

    fn model(adapters: Vec<AdapterStatus>) -> AdaptersModel {
        AdaptersModel {
            adapters,
            enforcement: AdapterEnforcement::Exact,
            ..AdaptersModel::default()
        }
    }

    fn named(pairs: &[(&str, &str)]) -> AdapterNames {
        let mut names = AdapterNames::default();
        names.replace(
            pairs
                .iter()
                .map(|(kernel, friendly)| ((*kernel).to_owned(), (*friendly).to_owned()))
                .collect(),
            Instant::now(),
        );
        names
    }

    #[test]
    fn test_title_prefers_network_manager_then_kind_then_kernel_name() {
        let names = named(&[("enp0s5", "Wired connection 1")]);
        let wired = adapter("enp0s5", AdapterKind::Wired, AdapterRule::Automatic);
        let wifi = adapter("wlp2s0", AdapterKind::Wireless, AdapterRule::Automatic);
        let tunnel = adapter("tailscale0", AdapterKind::Tunnel, AdapterRule::Automatic);

        assert_eq!(names.title(&wired), "Wired connection 1");
        assert_eq!(names.system_name(&wired).as_deref(), Some("enp0s5"));
        assert_eq!(names.title(&wifi), "Wi-Fi");
        assert_eq!(names.title(&tunnel), "tailscale0");
        assert_eq!(names.system_name(&tunnel), None);
    }

    #[test]
    fn test_two_adapters_with_one_title_are_told_apart_by_kernel_name() {
        let names = named(&[]);
        let wired = |name| adapter(name, AdapterKind::Wired, AdapterRule::Automatic);
        let wifi = adapter("wlp2s0", AdapterKind::Wireless, AdapterRule::Automatic);
        let adapters = [wired("enp0s5"), wired("enp0s6"), wifi];

        assert_eq!(
            names.distinct_title(&adapters[1], &adapters),
            "Ethernet (enp0s6)"
        );
        assert_eq!(names.distinct_title(&adapters[2], &adapters), "Wi-Fi");
    }

    #[test]
    fn test_an_absent_adapter_is_titled_by_its_id() {
        let mut absent = adapter("", AdapterKind::Wired, AdapterRule::Never);
        absent.kind = None;
        absent.present = false;

        assert_eq!(AdapterNames::default().title(&absent), "id-");
    }

    #[test]
    fn test_names_are_read_again_only_for_a_missing_name_after_the_wait() {
        let start = Instant::now();
        let mut names = AdapterNames::default();
        let adapters = vec![adapter(
            "enp0s5",
            AdapterKind::Wired,
            AdapterRule::Automatic,
        )];

        assert!(names.wants_reload(&adapters, start));
        names.replace(HashMap::new(), start);
        assert!(!names.wants_reload(&adapters, start + Duration::from_secs(5)));
        assert!(names.wants_reload(&adapters, start + NAMES_RELOAD_AFTER));

        names.replace(
            HashMap::from([("enp0s5".to_owned(), "Wired".to_owned())]),
            start,
        );
        assert!(!names.wants_reload(&adapters, start + Duration::from_secs(60)));
    }

    #[test]
    fn test_summary_names_the_carrier_and_what_it_carries() {
        let names = named(&[]);
        let adapters = vec![carrying(adapter(
            "enp0s5",
            AdapterKind::Wired,
            AdapterRule::Automatic,
        ))];

        let summary = summarize(&adapters, AdapterEnforcement::Exact, &names).unwrap();

        assert_eq!(summary.name, "Ethernet");
        assert_eq!(summary.detail, strings::NETWORK_CARRIES_BOTH);
        assert_eq!(summary.enforcement, None);
        assert_eq!(
            summary.accessible_name(),
            "Ethernet, Carries the tunnel and direct traffic"
        );
        assert_eq!(
            summary.announcement(),
            "Network: Ethernet, Carries the tunnel and direct traffic"
        );
    }

    #[test]
    fn test_summary_splits_tunnel_and_direct_and_warns_of_a_passed_over_preference() {
        let names = named(&[]);
        let mut wired = preferred("enp0s5", 10);
        wired.skipped = Some(AdapterSkip::Failing);
        wired.carries_direct = true;
        let mut wifi = adapter("wlp2s0", AdapterKind::Wireless, AdapterRule::Automatic);
        wifi.carries_tunnel = true;

        let summary = summarize(&[wired, wifi], AdapterEnforcement::Exact, &names).unwrap();

        assert_eq!(summary.name, "Wi-Fi");
        assert_eq!(
            summary.detail,
            "Tunnel on Wi-Fi, direct traffic on Ethernet"
        );
        assert_eq!(
            summary.warning.as_deref(),
            Some("Ethernet is preferred, but the server did not answer through it")
        );
    }

    #[test]
    fn test_summary_without_a_carrier_is_ready_or_down() {
        let names = named(&[]);
        let ready = vec![adapter(
            "enp0s5",
            AdapterKind::Wired,
            AdapterRule::Automatic,
        )];
        let mut dead = adapter("enp0s5", AdapterKind::Wired, AdapterRule::Automatic);
        dead.usable = false;
        dead.skipped = Some(AdapterSkip::LinkDown);

        let ready = summarize(&ready, AdapterEnforcement::NotYet, &names).unwrap();
        let down = summarize(&[dead], AdapterEnforcement::Exact, &names).unwrap();

        assert_eq!(ready.detail, strings::NETWORK_READY);
        assert_eq!(
            ready.enforcement,
            Some(strings::ADAPTER_RULES_NOT_YET_SHORT)
        );
        assert!(down.is_down);
        assert_eq!(down.name, strings::NETWORK_NONE);
        assert!(summarize(&[], AdapterEnforcement::Exact, &names).is_none());
    }

    #[test]
    fn test_rows_show_the_rule_with_its_place_and_the_state() {
        let names = named(&[("enp0s5", "Wired connection 1")]);
        let mut tailscale = adapter("tailscale0", AdapterKind::Tunnel, AdapterRule::Automatic);
        tailscale.skipped = Some(AdapterSkip::Tailscale);
        let page = model(vec![
            carrying(preferred("enp0s5", 10)),
            preferred("wlp2s0", 20),
            tailscale,
        ]);

        let rows = page.rows(&names);

        assert_eq!(rows[0].name, "Wired connection 1");
        assert_eq!(rows[0].rule_line, "enp0s5 · Preferred, 1st");
        assert_eq!(rows[0].state_line, strings::ADAPTER_IN_USE_BOTH);
        assert!(!rows[0].can_move_up && rows[0].can_move_down);
        assert_eq!(rows[1].rule_line, "wlp2s0 · Preferred, 2nd");
        assert!(rows[1].can_move_up && !rows[1].can_move_down);
        assert_eq!(rows[2].rule_line, "Automatic");
        assert_eq!(rows[2].state_line, strings::SKIPPED_TAILSCALE);
        assert!(!rows[2].can_move_up && !rows[2].can_move_down);
        assert_eq!(rows[2].menu_name, "Rule for tailscale0");
    }

    #[test]
    fn test_a_new_preferred_adapter_goes_last_and_the_same_choice_sends_nothing() {
        let mut page = model(vec![
            preferred("enp0s5", 30),
            adapter("wlp2s0", AdapterKind::Wireless, AdapterRule::Automatic),
        ]);
        let wifi: AdapterId = "id-wlp2s0".parse().unwrap();

        assert!(
            page.begin_set_rule(&wifi, AdapterChoice::Automatic)
                .is_none()
        );
        let change = page
            .begin_set_rule(&wifi, AdapterChoice::Preferred)
            .unwrap();

        assert_eq!(
            change.writes,
            vec![AdapterWrite {
                id: wifi.clone(),
                rule: Some(prefer(40))
            }]
        );
        assert!(page.is_busy());
        assert!(page.begin_set_rule(&wifi, AdapterChoice::Never).is_none());
    }

    #[test]
    fn test_automatic_clears_the_rule() {
        let mut page = model(vec![preferred("enp0s5", 10)]);
        let wired: AdapterId = "id-enp0s5".parse().unwrap();

        let change = page
            .begin_set_rule(&wired, AdapterChoice::Automatic)
            .unwrap();

        assert_eq!(
            change.writes,
            vec![AdapterWrite {
                id: wired,
                rule: None
            }]
        );
    }

    #[test]
    fn test_a_move_renumbers_only_what_changes_and_announces_the_new_place() {
        let mut wireless = preferred("wlp2s0", 20);
        wireless.kind = Some(AdapterKind::Wireless);
        let mut page = model(vec![preferred("enp0s5", 10), wireless]);
        let wifi: AdapterId = "id-wlp2s0".parse().unwrap();
        let wired: AdapterId = "id-enp0s5".parse().unwrap();
        let names = named(&[]);

        assert!(page.begin_move(&wired, true).is_none());
        let change = page.begin_move(&wifi, true).unwrap();
        assert_eq!(
            change.writes,
            vec![
                AdapterWrite {
                    id: wifi.clone(),
                    rule: Some(prefer(10))
                },
                AdapterWrite {
                    id: wired,
                    rule: Some(prefer(20))
                },
            ]
        );
        page.finish(change, Ok(()), &names);

        let moved = page.changed().unwrap();
        assert_eq!(moved.id, wifi);
        assert_eq!(moved.text, "Wi-Fi: Preferred, 1st");
        assert!(!page.is_busy());
    }

    #[test]
    fn test_a_rule_change_that_went_through_is_announced_with_its_place() {
        let mut page = model(vec![
            preferred("enp0s5", 10),
            adapter("wlp2s0", AdapterKind::Wireless, AdapterRule::Automatic),
        ]);
        let wifi: AdapterId = "id-wlp2s0".parse().unwrap();
        let wired: AdapterId = "id-enp0s5".parse().unwrap();
        let names = named(&[]);

        let change = page
            .begin_set_rule(&wifi, AdapterChoice::Preferred)
            .unwrap();
        page.finish(change, Ok(()), &names);
        let preferred = page.changed().unwrap().clone();
        let change = page.begin_set_rule(&wired, AdapterChoice::Never).unwrap();
        page.finish(change, Ok(()), &names);
        let never = page.changed().unwrap();

        assert_eq!(preferred.id, wifi);
        assert_eq!(preferred.text, "Wi-Fi: Preferred, 2nd");
        assert_eq!(never.id, wired);
        assert_eq!(never.text, "Ethernet: Never");
        assert_eq!(never.serial, preferred.serial + 1);
    }

    #[test]
    fn test_odd_priorities_are_written_as_steps_of_ten() {
        let mut page = model(vec![
            preferred("a", 5),
            preferred("b", 7),
            preferred("c", 30),
        ]);
        let c: AdapterId = "id-c".parse().unwrap();

        let change = page.begin_move(&c, true).unwrap();

        let written: Vec<(String, Option<AdapterRule>)> = change
            .writes
            .iter()
            .map(|write| (write.id.to_string(), write.rule))
            .collect();
        assert_eq!(
            written,
            vec![
                ("id-a".to_owned(), Some(prefer(10))),
                ("id-c".to_owned(), Some(prefer(20))),
                ("id-b".to_owned(), Some(prefer(30))),
            ]
        );
    }

    #[test]
    fn test_a_refused_change_shows_why_and_moves_nothing() {
        let mut page = model(vec![preferred("a", 10), preferred("b", 20)]);
        let b: AdapterId = "id-b".parse().unwrap();

        let change = page.begin_move(&b, true).unwrap();
        page.finish(change, Err(CallFailure::Unavailable), &named(&[]));

        assert!(page.error().is_some());
        assert!(page.changed().is_none());
        assert!(!page.is_busy());
    }

    #[test]
    fn test_ordinals() {
        let words: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111]
            .into_iter()
            .map(ordinal)
            .collect();

        assert_eq!(
            words,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st",
                "111th"
            ]
        );
    }
}
