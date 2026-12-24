//! The hubs this device has joined (design/screens/ScreenHubs.dc.html): the Hubs page, its rename
//! and remove dialogs, and what the other views ask about a hub by its id.
//!
//! The agent's status lists the selected hub first; the page and the tray list hubs by slot, so a
//! row keeps its place when another hub is selected.

use shared::{ConnectionState, ProfileId, ProfileName, ProfileStatus, RuleLists};

use crate::{CallFailure, names, strings};

/// How long a hub's name may be, as one DNS label.
pub const MAX_NAME_CHARS: usize = 63;

/// How far a hub is, as its row says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubState {
    Off,
    Connecting,
    Connected,
    Reconnecting,
    Unreachable,
}

impl HubState {
    pub fn of(hub: &ProfileStatus) -> Self {
        match hub.connection {
            ConnectionState::Off => Self::Off,
            ConnectionState::Connecting { .. } => Self::Connecting,
            ConnectionState::Connected { .. } => Self::Connected,
            ConnectionState::Reconnecting { .. } => Self::Reconnecting,
            ConnectionState::Down { .. } => Self::Unreachable,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Off => strings::HUB_OFF,
            Self::Connecting => strings::HUB_CONNECTING,
            Self::Connected => strings::HUB_CONNECTED,
            Self::Reconnecting => strings::HUB_RECONNECTING,
            Self::Unreachable => strings::HUB_UNREACHABLE,
        }
    }

    /// What a screen reader hears when `hub` gets here.
    fn announcement(self, hub: &str) -> String {
        match self {
            Self::Off => strings::hub_now_off(hub),
            Self::Connecting => strings::hub_now_connecting(hub),
            Self::Connected => strings::hub_now_connected(hub),
            Self::Reconnecting => strings::hub_now_reconnecting(hub),
            Self::Unreachable => strings::hub_unreachable(hub),
        }
    }
}

/// What the hub a rule names does for the rule now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleHub {
    /// The rule goes through the hub of this name.
    Through(String),
    /// The hub is off and still carries the rule, without joining its LAN.
    OffButUsed(String),
    /// The hub can't be reached, so the rule is skipped.
    Skipped(String),
    /// The hub is no longer on this device, so the rule does nothing.
    Removed,
}

/// What the hub `via` does for a rule that names it, from the status's `hubs`.
pub fn rule_hub(hubs: &[ProfileStatus], via: ProfileId) -> RuleHub {
    let Some(hub) = hubs.iter().find(|hub| hub.id == via) else {
        return RuleHub::Removed;
    };
    let name = hub.name.to_string();
    match HubState::of(hub) {
        HubState::Connecting => RuleHub::Through(name),
        HubState::Unreachable => RuleHub::Skipped(name),
        _ if hub.exit_up == Some(false) => RuleHub::Skipped(name),
        HubState::Off => RuleHub::OffButUsed(name),
        HubState::Connected | HubState::Reconnecting => RuleHub::Through(name),
    }
}

/// `hubs` in the order every list of them has: by slot, which a hub keeps.
pub fn in_order(hubs: &[ProfileStatus]) -> Vec<ProfileStatus> {
    let mut sorted = hubs.to_vec();
    sorted.sort_by_key(|hub| hub.slot);
    sorted
}

/// How many of `hubs` are connected.
pub fn connected_count(hubs: &[ProfileStatus]) -> usize {
    hubs.iter()
        .filter(|hub| HubState::of(hub) == HubState::Connected)
        .count()
}

/// What is wrong with `input` as a hub's name, with a name that would do where one can be made
/// from it; `None` for a name the agent takes. Letters may be typed in either case.
pub fn name_problem(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() {
        return Some(strings::HUB_NAME_EMPTY.to_owned());
    }
    if input.parse::<ProfileName>().is_ok() {
        return None;
    }
    let is_allowed = |letter: char| letter.is_ascii_alphanumeric() || letter == '-';
    let problem = if input.chars().any(char::is_whitespace) {
        strings::HUB_NAME_SPACES.to_owned()
    } else if !input.chars().all(is_allowed) {
        strings::HUB_NAME_LETTERS.to_owned()
    } else if input.len() > MAX_NAME_CHARS {
        strings::hub_name_too_long(MAX_NAME_CHARS)
    } else {
        strings::HUB_NAME_HYPHEN.to_owned()
    };
    Some(match suggested_name(input) {
        Some(suggestion) => strings::hub_name_try(&problem, &suggestion),
        None => problem,
    })
}

/// `input` with every run of other characters as one hyphen.
fn suggested_name(input: &str) -> Option<String> {
    let words: Vec<&str> = input
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut name = words.join("-").to_ascii_lowercase();
    name.truncate(MAX_NAME_CHARS);
    name.trim_end_matches('-')
        .parse::<ProfileName>()
        .ok()
        .map(|name| name.to_string())
}

/// A change to the hubs for the app to send. Each names the hub by its id, which a rename
/// keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubCall {
    Select(ProfileId),
    Connect(ProfileId),
    /// Also stops a connect in progress.
    Disconnect(ProfileId),
    Rename(ProfileId, String),
    Remove(ProfileId),
}

impl HubCall {
    pub fn hub(&self) -> ProfileId {
        match self {
            Self::Select(id)
            | Self::Connect(id)
            | Self::Disconnect(id)
            | Self::Rename(id, _)
            | Self::Remove(id) => *id,
        }
    }
}

/// What a row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubAction {
    Connect,
    Disconnect,
    Cancel,
}

impl HubAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connect => strings::ACTION_CONNECT,
            Self::Disconnect => strings::ACTION_DISCONNECT,
            Self::Cancel => strings::ACTION_CANCEL,
        }
    }

    /// The button's accessible name: "Disconnect office".
    fn name(self, hub: &str) -> String {
        match self {
            Self::Connect => strings::connect_hub(hub),
            Self::Disconnect => strings::disconnect_hub(hub),
            Self::Cancel => strings::cancel_hub(hub),
        }
    }

    pub fn call(self, id: ProfileId) -> HubCall {
        match self {
            Self::Connect => HubCall::Connect(id),
            Self::Disconnect | Self::Cancel => HubCall::Disconnect(id),
        }
    }
}

/// The line under a hub that needs a word more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubNote {
    pub text: String,
    pub is_error: bool,
}

/// A hub's row on the Hubs page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubRow {
    pub id: ProfileId,
    pub name: String,
    pub is_selected: bool,
    pub state: HubState,
    pub state_line: String,
    pub note: Option<HubNote>,
    pub action: Option<HubAction>,
    /// The button's accessible name; empty without a button.
    pub action_name: String,
    pub options_name: String,
    /// The address Copy My Address copies.
    pub address: String,
}

/// The Rename Hub dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameHub {
    pub id: ProfileId,
    /// The name the hub has now.
    pub name: String,
    input: String,
    saving: bool,
    refusal: Option<String>,
}

impl RenameHub {
    pub fn input(&self) -> &str {
        &self.input
    }

    /// What is wrong with the name typed, or why the agent refused it.
    pub fn error(&self) -> Option<String> {
        name_problem(&self.input).or_else(|| self.refusal.clone())
    }

    pub fn can_save(&self) -> bool {
        !self.saving
            && name_problem(&self.input).is_none()
            && !self.input.trim().eq_ignore_ascii_case(&self.name)
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }
}

/// The Remove question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveHub {
    pub id: ProfileId,
    pub name: String,
    pub body: String,
}

/// The Hubs page, and the hubs for every view that names one.
#[derive(Debug, Default)]
pub struct HubsModel {
    /// By slot.
    hubs: Vec<ProfileStatus>,
    max: u32,
    known: bool,
    reachable: bool,
    busy: Option<HubCall>,
    failure: Option<(ProfileId, CallFailure)>,
    rename: Option<RenameHub>,
    removing: Option<RemoveHub>,
    selection_shown: u64,
    announcements: Vec<String>,
}

impl HubsModel {
    /// Takes the hubs of a status. A hub that is gone takes its dialog and error with it.
    pub fn apply(&mut self, hubs: &[ProfileStatus], max: u32) {
        let hubs = in_order(hubs);
        if self.known {
            for hub in hubs.iter().filter(|hub| !hub.selected) {
                let before = self.find(hub.id).map(HubState::of);
                let now = HubState::of(hub);
                if before.is_some_and(|before| before != now) {
                    self.announcements.push(now.announcement(hub.name.as_str()));
                }
            }
        }
        self.known = true;
        self.reachable = true;
        self.hubs = hubs;
        self.max = max;
        let is_here = |id: ProfileId| self.hubs.iter().any(|hub| hub.id == id);
        if self
            .rename
            .as_ref()
            .is_some_and(|dialog| !is_here(dialog.id))
        {
            self.rename = None;
        }
        if self
            .removing
            .as_ref()
            .is_some_and(|dialog| !is_here(dialog.id))
        {
            self.removing = None;
        }
        if self.failure.as_ref().is_some_and(|(id, _)| !is_here(*id)) {
            self.failure = None;
        }
    }

    /// The agent does not answer now: the hubs stay on screen with every action off.
    pub fn set_lost(&mut self) {
        self.reachable = false;
    }

    /// The agent is away: the dialogs close, and the next status is news to nobody.
    pub fn set_unreachable(&mut self) {
        self.reachable = false;
        self.known = false;
        self.failure = None;
        self.close_dialogs();
    }

    /// The hubs, by slot.
    pub fn all(&self) -> &[ProfileStatus] {
        &self.hubs
    }

    pub fn find(&self, id: ProfileId) -> Option<&ProfileStatus> {
        self.hubs.iter().find(|hub| hub.id == id)
    }

    pub fn selected(&self) -> Option<&ProfileStatus> {
        self.hubs.iter().find(|hub| hub.selected)
    }

    /// Whether the views name hubs: with one, they look as they did before there were several.
    pub fn has_several(&self) -> bool {
        self.hubs.len() > 1
    }

    /// Whether the device holds as many hubs as it can; an agent before contract revision 25
    /// does not say, and refuses the import instead.
    pub fn is_full(&self) -> bool {
        self.max > 0 && self.hubs.len() >= usize::try_from(self.max).unwrap_or(usize::MAX)
    }

    /// How many hubs the device can hold; 0 when the agent does not say.
    pub fn max(&self) -> u32 {
        self.max
    }

    /// Why Add Hub is off; `None` while there is room.
    pub fn limit_note(&self) -> Option<String> {
        self.is_full().then(|| strings::hub_limit(self.max))
    }

    pub fn can_add(&self) -> bool {
        self.reachable && !self.is_full()
    }

    /// Whether a row's button or menu can act now.
    pub fn can_act(&self) -> bool {
        self.reachable && self.busy.is_none()
    }

    /// "2 of 3 connected", with how many can't be reached.
    pub fn summary(&self) -> String {
        let connected = strings::hubs_connected(connected_count(&self.hubs), self.hubs.len());
        let unreachable = self
            .hubs
            .iter()
            .filter(|hub| HubState::of(hub) == HubState::Unreachable)
            .count();
        if unreachable == 0 {
            connected
        } else {
            [connected, strings::hubs_unreachable(unreachable)].join(strings::LINE_SEPARATOR)
        }
    }

    pub fn rows(&self, rules: &RuleLists) -> Vec<HubRow> {
        self.hubs.iter().map(|hub| self.row(hub, rules)).collect()
    }

    fn row(&self, hub: &ProfileStatus, rules: &RuleLists) -> HubRow {
        let name = hub.name.to_string();
        let state = HubState::of(hub);
        let used = rules_through(rules, hub.id);
        let after = match state {
            _ if hub.selected => Some(strings::HUB_SELECTED.to_owned()),
            HubState::Connected => Some(strings::HUB_LAN_ONLY.to_owned()),
            HubState::Off if hub.exit_up == Some(false) => None,
            HubState::Off if used == 1 => Some(strings::HUB_USED_BY_ONE.to_owned()),
            HubState::Off if used > 1 => Some(strings::hub_used_by_many(used)),
            _ => None,
        };
        let state_line = match after {
            Some(after) => [state.text(), &after].join(strings::LINE_SEPARATOR),
            None => state.text().to_owned(),
        };
        let action = match state {
            HubState::Off => Some(HubAction::Connect),
            _ if hub.selected => None,
            HubState::Connecting => Some(HubAction::Cancel),
            HubState::Connected | HubState::Reconnecting | HubState::Unreachable => {
                Some(HubAction::Disconnect)
            }
        };
        HubRow {
            id: hub.id,
            is_selected: hub.selected,
            state,
            state_line,
            note: self.note(hub, state, used),
            action,
            action_name: action.map(|action| action.name(&name)).unwrap_or_default(),
            options_name: strings::hub_options(&name),
            address: hub.address.to_string(),
            name,
        }
    }

    fn note(&self, hub: &ProfileStatus, state: HubState, used: usize) -> Option<HubNote> {
        if let Some(text) = self.error(hub, state) {
            return Some(HubNote {
                text,
                is_error: true,
            });
        }
        // An off hub that a rule names has its exit tried all the same.
        let is_skipping =
            state == HubState::Off && !hub.selected && used > 0 && hub.exit_up == Some(false);
        (state == HubState::Unreachable || is_skipping).then(|| HubNote {
            text: if used == 0 || hub.selected {
                strings::hub_keeps_trying()
            } else {
                strings::hub_keeps_trying_rules(hub.name.as_str(), used)
            },
            is_error: false,
        })
    }

    /// What is wrong with the hub `id`, as its row says it, for a change made away from the page;
    /// without an id, the first hub something is wrong with.
    pub fn error_text(&self, id: Option<ProfileId>) -> Option<String> {
        self.hubs
            .iter()
            .filter(|hub| id.is_none_or(|id| hub.id == id))
            .find_map(|hub| self.error(hub, HubState::of(hub)))
    }

    /// Why the last change to `hub` failed, or why the agent keeps it off. Two hubs on one
    /// network read the same either way, and only while the other one is still in the way.
    fn error(&self, hub: &ProfileStatus, state: HubState) -> Option<String> {
        let failure = self
            .failure
            .as_ref()
            .filter(|(id, _)| *id == hub.id)
            .map(|(_, failure)| failure);
        let is_conflict = matches!(
            failure,
            Some(CallFailure::Refused(contract::Error::Agent(
                contract::AgentError::ProfileConflict { .. }
            )))
        );
        if state == HubState::Off
            && (is_conflict || hub.refused.is_some())
            && let Some(other) = self.in_the_way_of(hub)
        {
            return Some(strings::hub_overlap(
                hub.name.as_str(),
                other.name.as_str(),
                &hub.overlay.to_string(),
            ));
        }
        if is_conflict {
            return None;
        }
        failure.map(names::describe).or_else(|| hub.refused.clone())
    }

    /// A hub that is up on the network `hub` needs.
    fn in_the_way_of(&self, hub: &ProfileStatus) -> Option<&ProfileStatus> {
        self.hubs.iter().find(|other| {
            other.id != hub.id
                && HubState::of(other) != HubState::Off
                && other.overlay.overlaps(&hub.overlay)
        })
    }

    // Changes

    /// Counts the picks answered or dropped. A radio button the user moved keeps showing its own
    /// choice until it is drawn again, so the app redraws the rows when this changes.
    pub fn selection_shown(&self) -> u64 {
        self.selection_shown
    }

    /// Starts a change: returns it for the app to send, or `None` while another one is on its
    /// way, the agent is away, the hub is gone, or it would change nothing.
    pub fn begin(&mut self, call: HubCall) -> Option<HubCall> {
        let hub = self.find(call.hub());
        let changes = hub.is_some_and(|hub| match call {
            HubCall::Select(_) => !hub.selected,
            HubCall::Connect(_) => HubState::of(hub) == HubState::Off,
            HubCall::Disconnect(_) => HubState::of(hub) != HubState::Off,
            HubCall::Rename(..) => true,
            HubCall::Remove(_) => !hub.selected,
        });
        if !changes || !self.can_act() {
            self.selection_shown += 1;
            return None;
        }
        self.failure = None;
        self.busy = Some(call.clone());
        Some(call)
    }

    /// Starts the connect of a hub just added, which a status may not list yet.
    pub fn begin_added(&mut self, id: ProfileId) -> Option<HubCall> {
        if !self.can_act() {
            return None;
        }
        self.failure = None;
        self.busy = Some(HubCall::Connect(id));
        self.busy.clone()
    }

    /// Takes the answer to the change `begin` started. Nothing moves ahead of the agent: the
    /// status stream brings what changed. A refused name stays in its dialog.
    pub fn finish(&mut self, answer: Result<(), CallFailure>) {
        let Some(call) = self.busy.take() else {
            return;
        };
        self.selection_shown += 1;
        if let HubCall::Rename(id, _) = &call
            && let Some(dialog) = self.rename.as_mut().filter(|dialog| dialog.id == *id)
        {
            dialog.saving = false;
            match answer {
                Ok(()) => self.rename = None,
                Err(failure) => dialog.refusal = Some(names::describe(&failure)),
            }
            return;
        }
        self.failure = answer.err().map(|failure| (call.hub(), failure));
    }

    // The rename dialog

    pub fn rename(&self) -> Option<&RenameHub> {
        self.rename.as_ref()
    }

    pub fn open_rename(&mut self, id: ProfileId) {
        self.rename = self.find(id).map(|hub| RenameHub {
            id,
            name: hub.name.to_string(),
            input: hub.name.to_string(),
            saving: false,
            refusal: None,
        });
    }

    pub fn set_rename_input(&mut self, input: &str) {
        if let Some(dialog) = &mut self.rename {
            dialog.input = input.to_owned();
            dialog.refusal = None;
        }
    }

    /// Starts the rename the dialog holds.
    pub fn begin_rename(&mut self) -> Option<HubCall> {
        let dialog = self.rename.as_ref().filter(|dialog| dialog.can_save())?;
        let call = HubCall::Rename(dialog.id, dialog.input.trim().to_owned());
        let call = self.begin(call)?;
        if let Some(dialog) = &mut self.rename {
            dialog.saving = true;
        }
        Some(call)
    }

    // The remove dialog

    pub fn removing(&self) -> Option<&RemoveHub> {
        self.removing.as_ref()
    }

    /// Asks before `id` is removed. The selected hub cannot be: another one is selected first.
    pub fn open_remove(&mut self, id: ProfileId, rules: &RuleLists) {
        self.removing = self.find(id).filter(|hub| !hub.selected).map(|hub| {
            let name = hub.name.to_string();
            let used = rules_through(rules, id);
            let mut body = strings::remove_hub_body(&name);
            if used > 0 {
                body = format!("{body}\n\n{}", strings::remove_hub_rules(&name, used));
            }
            RemoveHub { id, name, body }
        });
    }

    /// Starts the removal of `id`, whose question was answered with yes.
    pub fn begin_remove(&mut self, id: ProfileId) -> Option<HubCall> {
        self.removing = None;
        self.begin(HubCall::Remove(id))
    }

    pub fn close_dialogs(&mut self) {
        self.rename = None;
        self.removing = None;
    }

    /// What to say about the hubs that are not selected and changed since the last call; Status's
    /// title speaks for the selected one.
    pub fn take_announcements(&mut self) -> Vec<String> {
        std::mem::take(&mut self.announcements)
    }
}

/// How many rules name the hub `id`.
fn rules_through(rules: &RuleLists, id: ProfileId) -> usize {
    rules
        .entries()
        .filter(|entry| entry.via == Some(id))
        .count()
}

#[cfg(test)]
pub(crate) mod tests {
    use contract::{AgentError, Error};
    use shared::{DomainMatch, RoutingRule, RuleListKind, WgPublicKey, tunnel::Slot};

    use super::*;
    use crate::status::tests::{FULL, SINCE};

    pub(crate) const UP: ConnectionState = ConnectionState::Connected {
        selection: FULL,
        since: SINCE,
    };
    pub(crate) const DOWN: ConnectionState = ConnectionState::Down {
        selection: FULL,
        since: SINCE,
    };

    pub(crate) fn id(slot: u8) -> ProfileId {
        ProfileId::from_hub_key(WgPublicKey::from_bytes([slot + 1; 32]))
    }

    /// The hub in `slot`, on 10.66.0.0/24 and up.
    pub(crate) fn hub(slot: u8, name: &str, connection: ConnectionState) -> ProfileStatus {
        ProfileStatus {
            id: id(slot),
            name: name.parse().unwrap(),
            overlay: format!("10.{}.0.0/24", 66 + slot).parse().unwrap(),
            address: format!("10.{}.0.21", 66 + slot).parse().unwrap(),
            slot: Slot::new(slot).unwrap(),
            selected: slot == 0,
            connection,
            refused: None,
            exit_up: match connection {
                ConnectionState::Connected { .. } => Some(true),
                ConnectionState::Down { .. } => Some(false),
                _ => None,
            },
            lan_direct: Default::default(),
        }
    }

    /// home selected and up, office up, lab off on home's network.
    pub(crate) fn three() -> Vec<ProfileStatus> {
        let mut lab = hub(2, "lab", ConnectionState::Off);
        lab.overlay = "10.66.0.0/24".parse().unwrap();
        vec![hub(0, "home", UP), hub(1, "office", UP), lab]
    }

    /// Always rules, each through the hub in its slot.
    pub(crate) fn rules_via(rules: &[(&str, Option<u8>)]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (value, slot) in rules {
            let rule = RoutingRule::parse(value, DomainMatch::WithSubdomains).unwrap();
            lists.add(RuleListKind::Always, rule.clone()).unwrap();
            lists.set_via(&rule, slot.map(id));
        }
        lists
    }

    fn model(hubs: &[ProfileStatus]) -> HubsModel {
        let mut model = HubsModel::default();
        model.apply(hubs, 8);
        model
    }

    fn conflict() -> CallFailure {
        CallFailure::Refused(Error::Agent(AgentError::ProfileConflict {
            detail: "lab's overlay overlaps home's".to_owned(),
        }))
    }

    #[test]
    fn test_rows_say_each_hubs_state() {
        let rules = rules_via(&[("example.org", Some(2))]);
        let rows = model(&three()).rows(&rules);

        let lines: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.state_line.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                ("home", "Connected · selected"),
                ("office", "Connected · LAN only"),
                ("lab", "Off · 1 rule still uses it"),
            ]
        );
        assert_eq!(
            rows.iter().map(|row| row.action).collect::<Vec<_>>(),
            [None, Some(HubAction::Disconnect), Some(HubAction::Connect)]
        );
        assert_eq!(rows[1].action_name, "Disconnect office");
        assert_eq!(rows[1].options_name, "More for office");
        assert!(rows.iter().all(|row| row.note.is_none()));
    }

    #[test]
    fn test_rows_keep_their_place_when_another_hub_is_selected() {
        let mut hubs = three();
        hubs[0].selected = false;
        hubs[1].selected = true;
        hubs.swap(0, 1);

        let rows = model(&hubs).rows(&RuleLists::new());

        assert_eq!(rows[0].name, "home");
        assert!(rows[1].is_selected);
    }

    #[test]
    fn test_selected_hub_off_offers_connect() {
        let rows = model(&[hub(0, "home", ConnectionState::Off)]).rows(&RuleLists::new());

        assert_eq!(rows[0].state_line, "Off · selected");
        assert_eq!(rows[0].action, Some(HubAction::Connect));
    }

    #[test]
    fn test_unreachable_hub_names_the_rules_it_skips() {
        let mut hubs = three();
        hubs[1].connection = DOWN;
        let model = model(&hubs);

        let quiet = model.rows(&RuleLists::new())[1].note.clone().unwrap();
        let one = model.rows(&rules_via(&[("example.org", Some(1))]))[1]
            .note
            .clone()
            .unwrap();
        let two = rules_via(&[("example.org", Some(1)), ("example.net", Some(1))]);
        let two = model.rows(&two)[1].note.clone().unwrap();

        assert_eq!(model.summary(), "1 of 3 connected · 1 can't be reached");
        assert_eq!(quiet.text, "GrouPN keeps trying.");
        assert_eq!(
            one.text,
            "GrouPN keeps trying. 1 rule that uses office is skipped until it answers."
        );
        assert_eq!(
            two.text,
            "GrouPN keeps trying. 2 rules that use office are skipped until it answers."
        );
        assert!(!one.is_error);
    }

    #[test]
    fn test_off_hub_with_its_exit_down_says_its_rules_are_skipped() {
        let mut hubs = three();
        hubs[2].exit_up = Some(false);
        let model = model(&hubs);

        let used = model.rows(&rules_via(&[("example.org", Some(2))]));
        let unused = model.rows(&RuleLists::new());

        assert_eq!(used[2].state_line, "Off");
        assert_eq!(
            used[2].note.as_ref().map(|note| note.text.as_str()),
            Some("GrouPN keeps trying. 1 rule that uses lab is skipped until it answers.")
        );
        assert_eq!(unused[2].state_line, "Off");
        assert!(unused[2].note.is_none());
    }

    #[test]
    fn test_overlapping_hub_says_which_to_disconnect_until_it_is_off() {
        let mut hubs = three();
        let mut model = model(&hubs);
        assert_eq!(
            model.begin(HubCall::Connect(id(2))),
            Some(HubCall::Connect(id(2)))
        );
        model.finish(Err(conflict()));

        let note = model.rows(&RuleLists::new())[2].note.clone().unwrap();
        assert_eq!(
            note.text,
            "lab and home both use 10.66.0.0/24. Disconnect home first, then connect lab."
        );
        assert!(note.is_error);

        hubs[0].connection = ConnectionState::Off;
        model.apply(&hubs, 8);
        assert_eq!(model.rows(&RuleLists::new())[2].note, None);
    }

    #[test]
    fn test_hub_the_agent_keeps_off_says_why() {
        let mut hubs = three();
        hubs[2].refused = Some("overlaps".to_owned());
        let overlap = model(&hubs).rows(&RuleLists::new())[2].note.clone();
        hubs[2].overlay = "10.68.0.0/24".parse().unwrap();
        let other = model(&hubs).rows(&RuleLists::new())[2].note.clone();

        assert!(overlap.unwrap().text.starts_with("lab and home both use"));
        assert_eq!(other.unwrap().text, "overlaps");
    }

    #[test]
    fn test_one_change_at_a_time_and_none_without_the_agent() {
        let mut model = model(&three());

        assert!(model.begin(HubCall::Select(id(1))).is_some());
        assert!(!model.can_act());
        assert_eq!(model.begin(HubCall::Disconnect(id(1))), None);
        model.finish(Ok(()));
        assert!(model.can_act());

        model.set_lost();
        assert_eq!(model.begin(HubCall::Disconnect(id(1))), None);
    }

    #[test]
    fn test_picks_that_change_nothing_only_redraw_the_radios() {
        let mut model = model(&three());
        let shown = model.selection_shown();

        assert_eq!(model.begin(HubCall::Select(id(0))), None);
        assert_eq!(model.begin(HubCall::Remove(id(0))), None);

        assert_eq!(model.selection_shown(), shown + 2);
    }

    #[test]
    fn test_limit_turns_add_off() {
        let mut model = HubsModel::default();
        model.apply(&three(), 3);
        assert!(!model.can_add());
        assert_eq!(
            model.limit_note().as_deref(),
            Some("This device holds 3 hubs at most. Remove one to add another.")
        );

        model.apply(&three(), 0);
        assert!(model.can_add(), "an older agent does not say its limit");
    }

    #[test]
    fn test_name_problems_suggest_a_name() {
        assert_eq!(name_problem("head-office"), None);
        assert_eq!(name_problem(" Office "), None);
        assert_eq!(name_problem("  ").as_deref(), Some("Enter a name."));
        assert_eq!(
            name_problem("Head office").as_deref(),
            Some("A name can't contain spaces. Try head-office.")
        );
        assert_eq!(
            name_problem("head_office").as_deref(),
            Some("Use only letters, digits and hyphens. Try head-office.")
        );
        assert_eq!(
            name_problem("office-").as_deref(),
            Some("A name can't start or end with a hyphen. Try office.")
        );
        assert_eq!(
            name_problem("!").as_deref(),
            Some("Use only letters, digits and hyphens.")
        );
        assert!(
            name_problem(&"a".repeat(64))
                .unwrap()
                .starts_with("Use at most 63 characters.")
        );
    }

    #[test]
    fn test_rename_needs_a_new_name_and_keeps_a_refusal() {
        let mut model = model(&three());
        model.open_rename(id(1));
        assert!(!model.rename().unwrap().can_save());
        assert_eq!(model.rename().unwrap().error(), None);

        model.set_rename_input("OFFICE");
        assert!(!model.rename().unwrap().can_save());
        model.set_rename_input("head office");
        assert_eq!(model.begin_rename(), None);
        model.set_rename_input("head-office");
        assert_eq!(
            model.begin_rename(),
            Some(HubCall::Rename(id(1), "head-office".to_owned()))
        );
        assert!(model.rename().unwrap().is_saving());

        model.finish(Err(CallFailure::Unavailable));
        assert_eq!(
            model.rename().unwrap().error().as_deref(),
            Some("Can't reach the GrouPN service.")
        );
        assert!(model.begin_rename().is_some());
        model.finish(Ok(()));
        assert_eq!(model.rename(), None);
    }

    #[test]
    fn test_remove_names_the_rules_left_behind() {
        let mut model = model(&three());
        model.open_remove(id(0), &RuleLists::new());
        assert_eq!(model.removing(), None, "the selected hub stays");

        model.open_remove(id(1), &rules_via(&[("example.org", Some(1))]));
        let question = model.removing().unwrap();
        assert!(question.body.contains("deletes its keys"));
        assert!(question.body.ends_with(
            "1 rule uses office. It stays in the list but does nothing until you add office again."
        ));
        assert_eq!(model.begin_remove(id(1)), Some(HubCall::Remove(id(1))));
        assert_eq!(model.removing(), None);
    }

    #[test]
    fn test_a_hub_that_goes_takes_its_dialogs() {
        let mut model = model(&three());
        model.open_rename(id(2));
        model.open_remove(id(2), &RuleLists::new());

        model.apply(&three()[..2], 8);

        assert_eq!(model.rename(), None);
        assert_eq!(model.removing(), None);
    }

    #[test]
    fn test_other_hubs_changes_are_said_once_with_the_name() {
        let mut hubs = three();
        let mut model = model(&hubs);
        assert!(
            model.take_announcements().is_empty(),
            "the first is no news"
        );

        hubs[0].connection = DOWN;
        hubs[1].connection = DOWN;
        model.apply(&hubs, 8);
        model.apply(&hubs, 8);

        assert_eq!(model.take_announcements(), ["office can't be reached"]);
        assert!(model.take_announcements().is_empty());
    }

    #[test]
    fn test_rule_hub_follows_the_hubs_state() {
        let mut hubs = three();
        assert_eq!(
            rule_hub(&hubs, id(1)),
            RuleHub::Through("office".to_owned())
        );
        assert_eq!(
            rule_hub(&hubs, id(2)),
            RuleHub::OffButUsed("lab".to_owned())
        );
        assert_eq!(rule_hub(&hubs, id(5)), RuleHub::Removed);

        hubs[1].connection = DOWN;
        hubs[2].exit_up = Some(false);
        assert_eq!(
            rule_hub(&hubs, id(1)),
            RuleHub::Skipped("office".to_owned())
        );
        assert_eq!(rule_hub(&hubs, id(2)), RuleHub::Skipped("lab".to_owned()));

        hubs[1].connection = ConnectionState::Connecting { selection: FULL };
        assert_eq!(
            rule_hub(&hubs, id(1)),
            RuleHub::Through("office".to_owned())
        );
    }
}
