//! Adapters for apps, the second part of the Network Adapters page (v0.3 M4.2,
//! design/screens/ScreenAppAdaptersMacLinux.dc.html): the apps that prefer adapters of their own,
//! the adapter each uses now and why it isn't the first one, and the dialog that chooses an app,
//! then puts its adapters in order. The contract calls these adapter exceptions. An agent before
//! contract revision 28 has none, and then nothing here shows.

use shared::{
    AdapterException, AdapterExceptionStatus, AdapterId, AdapterRule, AdapterSkip, AdapterStatus,
    AgentStatus, AppId, MAX_EXCEPTION_ADAPTERS, PreferredAdapter, ProfileId,
};

use crate::{
    CallFailure,
    apps::{AppCatalog, picker::AppPicker},
    names,
    network::{self, AdapterNames},
    strings,
};

/// The line under an app that says why it does not simply use its first adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowNote {
    pub text: String,
    /// The preference can't hold at all: the line shows as a warning.
    pub is_warning: bool,
}

/// One app that prefers adapters of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppAdaptersRow {
    pub app: AppId,
    pub name: String,
    pub icon: Option<String>,
    /// "Prefers Wi-Fi, then Ethernet 2".
    pub prefers: String,
    /// "Uses Wi-Fi now"; `None` while the preference does not hold.
    pub uses: Option<String>,
    pub note: Option<RowNote>,
    /// The command a Copy Command item copies, for a program without a menu entry.
    pub start_command: Option<String>,
    /// The row as a screen reader says it.
    pub accessible_name: String,
    /// The row's menu button: "More for Firefox".
    pub menu_name: String,
    /// "Remove Firefox".
    pub remove_label: String,
}

/// One chosen adapter in the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenAdapter {
    pub id: AdapterId,
    pub name: String,
    /// Its place, from 1.
    pub place: usize,
    /// "Ready", "Not connected now".
    pub state: String,
    pub can_move_up: bool,
    pub can_move_down: bool,
    pub accessible_name: String,
}

/// An adapter the dialog's Add Adapter menu offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterOption {
    pub id: AdapterId,
    pub name: String,
    pub state: String,
}

/// The dialog's second step: one app's adapters, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterOrder {
    app: AppId,
    name: String,
    is_new: bool,
    chosen: Vec<AdapterId>,
    saving: bool,
    error: Option<String>,
}

impl AdapterOrder {
    pub fn app(&self) -> &AppId {
        &self.app
    }

    /// "Adapters for Firefox".
    pub fn title(&self) -> String {
        strings::app_adapters_for(&self.name)
    }

    pub fn intro(&self) -> String {
        strings::app_adapters_order(&self.name)
    }

    pub fn list_name(&self) -> String {
        strings::app_adapters_list(&self.name)
    }

    /// "Add Firefox", or "Save Changes" for an app that has adapters already.
    pub fn save_label(&self) -> String {
        if self.is_new {
            strings::add_app(&self.name)
        } else {
            strings::APP_ADAPTERS_SAVE.to_owned()
        }
    }

    /// What the user must do for a new preference to hold. A change of one that holds already
    /// needs nothing.
    pub fn restart_note(&self) -> Option<String> {
        self.is_new
            .then(|| strings::app_adapters_restart(&self.name))
    }

    /// The app has as many adapters as it can.
    pub fn is_full(&self) -> bool {
        self.chosen.len() >= MAX_EXCEPTION_ADAPTERS
    }

    /// The line under the list: the limit, or that an adapter must be chosen.
    pub fn hint(&self) -> Option<String> {
        if self.is_full() {
            Some(strings::app_adapters_limit(MAX_EXCEPTION_ADAPTERS))
        } else if self.chosen.is_empty() {
            Some(strings::APP_ADAPTERS_NONE.to_owned())
        } else {
            None
        }
    }

    pub fn can_save(&self) -> bool {
        !self.chosen.is_empty() && !self.saving
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// Why the agent refused the last save.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// The open dialog: Add App… starts with the app, a change with its adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dialog {
    /// The first step; `None` when the dialog opened for an app.
    picker: Option<AppPicker>,
    order: Option<AdapterOrder>,
}

/// A change for the app to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppAdaptersChange {
    pub call: AppAdaptersCall,
    /// What a screen reader hears once the agent kept it.
    said: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppAdaptersCall {
    /// Gives an app its adapters, replacing the ones it has.
    Set(AdapterException),
    /// Has an app follow the device's order again.
    Clear(AppId),
}

/// Something to say to a screen reader.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    /// Counts what was said, so the same words twice are said twice.
    pub serial: u64,
}

/// The state of the page's second part and its dialog.
#[derive(Debug, Clone, Default)]
pub struct AppAdaptersModel {
    apps: Vec<AdapterExceptionStatus>,
    adapters: Vec<AdapterStatus>,
    hubs: Vec<(ProfileId, String)>,
    known: bool,
    asked: bool,
    dialog: Option<Dialog>,
    busy: bool,
    error: Option<String>,
    said: Said,
}

impl AppAdaptersModel {
    /// Takes a status from the agent's stream. Returns whether other apps have adapters now, so
    /// that their menu entries follow.
    pub fn apply(&mut self, status: &AgentStatus) -> bool {
        let before = self.app_ids();
        self.apps.clone_from(&status.adapter_exceptions);
        self.adapters.clone_from(&status.adapters);
        self.hubs = status
            .profiles
            .iter()
            .map(|hub| (hub.id, hub.name.to_string()))
            .collect();
        self.known |= !self.apps.is_empty();
        self.app_ids() != before
    }

    // Whether the agent knows them

    /// Starts asking the agent whether it knows adapters for apps: false when it was asked since
    /// the stream began.
    pub fn begin_check(&mut self) -> bool {
        !std::mem::replace(&mut self.asked, true)
    }

    /// Takes the answer; a call that failed is made again with the next status.
    pub fn finish_check(&mut self, answer: Result<bool, CallFailure>) {
        match answer {
            Ok(known) => {
                self.known = known;
                if !known {
                    self.dialog = None;
                }
            }
            Err(_) => self.asked = false,
        }
    }

    /// The stream ended: another agent may answer next.
    pub fn set_lost(&mut self) {
        self.asked = false;
    }

    pub fn set_unreachable(&mut self) {
        self.asked = false;
        self.dialog = None;
    }

    /// Whether anything on adapters for apps shows.
    pub fn is_known(&self) -> bool {
        self.known
    }

    // The page

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// The apps that prefer adapters of their own, in the order they were added.
    pub fn app_ids(&self) -> Vec<AppId> {
        self.apps.iter().map(|entry| entry.app.clone()).collect()
    }

    pub fn has(&self, app: &AppId) -> bool {
        self.find(app).is_some()
    }

    fn find(&self, app: &AppId) -> Option<&AdapterExceptionStatus> {
        self.apps.iter().find(|entry| entry.app == *app)
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Why the last removal failed; the dialog shows its own errors.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The last thing to say to a screen reader.
    pub fn said(&self) -> &Said {
        &self.said
    }

    /// "Prefers Wi-Fi, then Ethernet 2", as an app's rule says it too; `None` for an app that
    /// follows the device's order.
    pub fn prefers(&self, app: &AppId, names: &AdapterNames) -> Option<String> {
        self.find(app).map(|entry| self.prefers_line(entry, names))
    }

    fn prefers_line(&self, entry: &AdapterExceptionStatus, names: &AdapterNames) -> String {
        let adapters: Vec<String> = entry
            .adapters
            .iter()
            .map(|adapter| self.name_of(&adapter.id, names))
            .collect();
        strings::app_prefers(&adapters)
    }

    /// The adapter's name, else its id: one that isn't here has no name.
    fn name_of(&self, id: &AdapterId, names: &AdapterNames) -> String {
        self.adapters
            .iter()
            .find(|adapter| adapter.id == *id)
            .map_or_else(
                || id.to_string(),
                |adapter| names.distinct_title(adapter, &self.adapters),
            )
    }

    pub fn rows(&self, names: &AdapterNames, apps: &AppCatalog) -> Vec<AppAdaptersRow> {
        self.apps
            .iter()
            .map(|entry| self.row(entry, names, apps))
            .collect()
    }

    fn row(
        &self,
        entry: &AdapterExceptionStatus,
        names: &AdapterNames,
        apps: &AppCatalog,
    ) -> AppAdaptersRow {
        let look = apps.look(&entry.app);
        let prefers = self.prefers_line(entry, names);
        let start_command = look.start_command(&entry.app);
        let unheld = if entry.not_enforceable {
            Some((strings::APP_ADAPTERS_NOT_ENFORCEABLE, true))
        } else if look.is_snap {
            Some((strings::APP_ADAPTERS_SNAP, true))
        } else if apps.runs_outside_own_group(&entry.app) {
            Some((strings::APP_ADAPTERS_RUNNING_NOW, false))
        } else {
            None
        };
        let (uses, note) = match unheld {
            Some((text, is_warning)) => (
                None,
                Some(RowNote {
                    text: text.to_owned(),
                    is_warning,
                }),
            ),
            None => {
                let uses = entry.in_use.as_ref().map_or_else(
                    || strings::APP_USES_DEVICE_ORDER.to_owned(),
                    |id| strings::app_uses(&self.name_of(id, names)),
                );
                let text = self
                    .why(entry, names)
                    .or_else(|| start_command.as_deref().map(strings::app_start_with));
                let note = text.map(|text| RowNote {
                    text,
                    is_warning: false,
                });
                (Some(uses), note)
            }
        };
        let accessible_name = [Some(look.name.as_str()), Some(prefers.as_str())]
            .into_iter()
            .chain([
                uses.as_deref(),
                note.as_ref().map(|note| note.text.as_str()),
            ])
            .flatten()
            .collect::<Vec<_>>()
            .join(strings::NAME_SEPARATOR);
        AppAdaptersRow {
            app: entry.app.clone(),
            menu_name: strings::app_adapters_more(&look.name),
            remove_label: strings::app_adapters_remove(&look.name),
            name: look.name,
            icon: look.icon,
            prefers,
            uses,
            note,
            start_command,
            accessible_name,
        }
    }

    /// Why an adapter before the one in use is not used, or which hubs the one in use does not
    /// reach.
    fn why(&self, entry: &AdapterExceptionStatus, names: &AdapterNames) -> Option<String> {
        let is_in_use = |adapter: &&PreferredAdapter| entry.in_use.as_ref() == Some(&adapter.id);
        let passed_over = entry
            .adapters
            .iter()
            .take_while(|adapter| !is_in_use(adapter))
            .find_map(|adapter| reason(adapter, &self.name_of(&adapter.id, names)));
        if passed_over.is_some() {
            return passed_over;
        }
        let used = entry.adapters.iter().find(is_in_use)?;
        let hubs: Vec<&str> = self
            .hubs
            .iter()
            .filter(|(id, _)| used.failing_hubs.contains(id))
            .map(|(_, name)| name.as_str())
            .collect();
        let adapter = self.name_of(&used.id, names);
        match hubs.as_slice() {
            [] => None,
            [hub] => Some(strings::app_hub_blocked(hub, &adapter)),
            several => Some(strings::app_hubs_blocked(
                &strings::join_names(several),
                &adapter,
            )),
        }
    }

    // The dialog

    /// Opens Add App… at its first step. `ruled` holds the apps with a rule, which must be named
    /// alike here.
    pub fn open_picker(&mut self, ruled: Vec<AppId>) {
        if self.known && !self.busy {
            self.dialog = Some(Dialog {
                picker: Some(AppPicker::for_adapters(self.app_ids(), ruled)),
                order: None,
            });
        }
    }

    /// Opens the second step for `app`, which the page or a rule names: its adapters now, or none.
    pub fn open_order(&mut self, app: &AppId, name: &str) {
        if self.known && !self.busy {
            self.dialog = Some(Dialog {
                picker: None,
                order: Some(self.order_for(app, name)),
            });
        }
    }

    fn order_for(&self, app: &AppId, name: &str) -> AdapterOrder {
        let entry = self.find(app);
        AdapterOrder {
            app: app.clone(),
            name: name.to_owned(),
            is_new: entry.is_none(),
            chosen: entry
                .into_iter()
                .flat_map(|entry| &entry.adapters)
                .map(|adapter| adapter.id.clone())
                .collect(),
            saving: false,
            error: None,
        }
    }

    /// The first step's Next: shows the adapters of the chosen app. Without one the picker says
    /// so.
    pub fn choose_adapters(&mut self) {
        let chosen = self.picker_mut().and_then(AppPicker::begin_adapters);
        if let Some((app, name)) = chosen {
            let order = self.order_for(&app, &name);
            if let Some(dialog) = &mut self.dialog {
                dialog.order = Some(order);
            }
        }
    }

    /// Back to the first step, which keeps its choice.
    pub fn back_to_picker(&mut self) {
        if let Some(dialog) = &mut self.dialog
            && dialog.picker.is_some()
            && dialog.order.as_ref().is_none_or(|order| !order.saving)
        {
            dialog.order = None;
        }
    }

    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }

    pub fn is_dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn picker(&self) -> Option<&AppPicker> {
        self.dialog.as_ref()?.picker.as_ref()
    }

    pub fn picker_mut(&mut self) -> Option<&mut AppPicker> {
        self.dialog.as_mut()?.picker.as_mut()
    }

    pub fn order(&self) -> Option<&AdapterOrder> {
        self.dialog.as_ref()?.order.as_ref()
    }

    /// The order while it can be changed: not while it is being saved.
    fn order_mut(&mut self) -> Option<&mut AdapterOrder> {
        self.dialog
            .as_mut()?
            .order
            .as_mut()
            .filter(|order| !order.saving)
    }

    /// The chosen adapters, first one first.
    pub fn chosen(&self, names: &AdapterNames) -> Vec<ChosenAdapter> {
        let Some(order) = self.order() else {
            return Vec::new();
        };
        let count = order.chosen.len();
        order
            .chosen
            .iter()
            .zip(1..)
            .map(|(id, place)| {
                let name = self.name_of(id, names);
                let state = self
                    .adapters
                    .iter()
                    .find(|adapter| adapter.id == *id)
                    .map_or_else(|| strings::ADAPTER_ABSENT.to_owned(), choice_state);
                ChosenAdapter {
                    id: id.clone(),
                    accessible_name: [
                        name.as_str(),
                        &strings::app_adapter_place(place, count),
                        &state,
                    ]
                    .join(strings::NAME_SEPARATOR),
                    name,
                    place,
                    state,
                    can_move_up: place > 1,
                    can_move_down: place < count,
                }
            })
            .collect()
    }

    /// The adapters that can be added: every one but GrouPN's own tunnel, the loopback and the
    /// chosen ones.
    pub fn options(&self, names: &AdapterNames) -> Vec<AdapterOption> {
        let Some(order) = self.order() else {
            return Vec::new();
        };
        self.adapters
            .iter()
            .filter(|adapter| {
                !order.chosen.contains(&adapter.id)
                    && !matches!(
                        adapter.skipped,
                        Some(AdapterSkip::GroupnTunnel | AdapterSkip::Loopback)
                    )
            })
            .map(|adapter| AdapterOption {
                id: adapter.id.clone(),
                name: names.distinct_title(adapter, &self.adapters),
                state: choice_state(adapter),
            })
            .collect()
    }

    pub fn add_adapter(&mut self, id: &AdapterId, names: &AdapterNames) {
        let Some(order) = self.order_mut() else {
            return;
        };
        if order.is_full() || order.chosen.contains(id) {
            return;
        }
        order.chosen.push(id.clone());
        let place = order.chosen.len();
        self.say_place(id, place, names);
    }

    pub fn remove_adapter(&mut self, id: &AdapterId, names: &AdapterNames) {
        let Some(order) = self.order_mut() else {
            return;
        };
        order.chosen.retain(|chosen| chosen != id);
        let name = self.name_of(id, names);
        self.say(strings::app_adapter_removed(&name));
    }

    /// Swaps an adapter with the one before it (`up`) or after it.
    pub fn move_adapter(&mut self, id: &AdapterId, up: bool, names: &AdapterNames) {
        let Some(order) = self.order_mut() else {
            return;
        };
        let Some(at) = order.chosen.iter().position(|chosen| chosen == id) else {
            return;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        let Some(to) = to.filter(|to| *to < order.chosen.len()) else {
            return;
        };
        order.chosen.swap(at, to);
        self.say_place(id, to + 1, names);
    }

    fn say_place(&mut self, id: &AdapterId, place: usize, names: &AdapterNames) {
        let name = self.name_of(id, names);
        let count = self.order().map_or(0, |order| order.chosen.len());
        self.say(strings::app_adapter_moved(
            &name,
            &network::ordinal(place),
            count,
        ));
    }

    fn say(&mut self, text: String) {
        self.said = Said {
            text,
            serial: self.said.serial + 1,
        };
    }

    // Changes

    /// The dialog's main button: returns the change to send, or `None` with no adapter chosen or
    /// while another change is on its way.
    pub fn begin_save(&mut self, names: &AdapterNames) -> Option<AppAdaptersChange> {
        if self.busy {
            return None;
        }
        let order = self.order().filter(|order| order.can_save())?;
        let exception = AdapterException::new(order.app.clone(), order.chosen.iter().cloned())?;
        let adapters: Vec<String> = order
            .chosen
            .iter()
            .map(|id| self.name_of(id, names))
            .collect();
        let said = strings::app_adapters_kept(&order.name, &strings::app_prefers(&adapters));
        if let Some(order) = self.order_mut() {
            order.saving = true;
            order.error = None;
        }
        self.busy = true;
        Some(AppAdaptersChange {
            call: AppAdaptersCall::Set(exception),
            said,
        })
    }

    /// The row's Remove, which asks nothing, as removing a rule doesn't.
    pub fn begin_clear(&mut self, app: &AppId, name: &str) -> Option<AppAdaptersChange> {
        if self.busy || !self.has(app) {
            return None;
        }
        self.busy = true;
        self.error = None;
        Some(AppAdaptersChange {
            call: AppAdaptersCall::Clear(app.clone()),
            said: strings::app_adapters_cleared(name),
        })
    }

    /// Takes the answer to a change: the dialog closes, or stays open with the reason. The rows
    /// follow the agent's next status.
    pub fn finish(&mut self, change: AppAdaptersChange, answer: Result<(), CallFailure>) {
        self.busy = false;
        let error = answer.err().map(|failure| names::describe(&failure));
        let is_save = matches!(change.call, AppAdaptersCall::Set(_));
        match error {
            None => {
                if is_save {
                    self.dialog = None;
                }
                self.say(change.said);
            }
            Some(error) if is_save => {
                if let Some(order) = self.dialog.as_mut().and_then(|open| open.order.as_mut()) {
                    order.saving = false;
                    order.error = Some(error);
                }
            }
            Some(error) => {
                self.say(error.clone());
                self.error = Some(error);
            }
        }
    }
}

/// Why new connections do not leave by `adapter`; `None` while they may.
fn reason(adapter: &PreferredAdapter, name: &str) -> Option<String> {
    if !adapter.present {
        return Some(strings::app_adapter_absent(name));
    }
    Some(match adapter.skipped? {
        AdapterSkip::LinkDown => strings::app_adapter_link_down(name),
        AdapterSkip::NoAddress => strings::app_adapter_no_address(name),
        AdapterSkip::NoDefaultRoute => strings::app_adapter_no_route(name),
        AdapterSkip::Failing => strings::app_adapter_failing(name),
        _ => strings::app_adapter_unusable(name),
    })
}

/// What an adapter does now, as the dialog says it. A rule that keeps everything else off it does
/// not keep an app off it.
fn choice_state(adapter: &AdapterStatus) -> String {
    let skipped = match adapter.skipped {
        _ if !adapter.present => return strings::ADAPTER_ABSENT.to_owned(),
        Some(skipped) if !adapter.usable => skipped,
        _ if adapter.rule == AdapterRule::Never => {
            return strings::APP_ADAPTER_NEVER.to_owned();
        }
        Some(skipped) => skipped,
        None => return network::state_line(adapter),
    };
    match skipped {
        AdapterSkip::LinkDown => strings::APP_ADAPTER_LINK_DOWN,
        AdapterSkip::NoAddress => strings::APP_ADAPTER_NO_ADDRESS,
        AdapterSkip::NoDefaultRoute => strings::APP_ADAPTER_NO_ROUTE,
        AdapterSkip::Tailscale | AdapterSkip::Vpn => strings::APP_ADAPTER_VPN,
        AdapterSkip::Virtual => strings::APP_ADAPTER_VIRTUAL,
        AdapterSkip::Failing => strings::SKIPPED_FAILING,
        AdapterSkip::Never | AdapterSkip::Loopback | AdapterSkip::GroupnTunnel => {
            strings::APP_ADAPTER_UNUSABLE
        }
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use shared::{AdapterKind, ConnectionState, Routes};

    use super::*;
    use crate::{apps::running::Process, hubs::tests::three, status::tests::status};

    const FIREFOX: &str = "/opt/none/firefox";

    fn app() -> AppId {
        FIREFOX.parse().unwrap()
    }

    fn adapter(id: &str, kind: AdapterKind) -> AdapterStatus {
        AdapterStatus {
            id: id.parse().unwrap(),
            name: id.to_owned(),
            kind: Some(kind),
            present: true,
            usable: true,
            rule: AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        }
    }

    fn preferred(id: &str, skipped: Option<AdapterSkip>) -> PreferredAdapter {
        PreferredAdapter {
            id: id.parse().unwrap(),
            name: id.to_owned(),
            present: true,
            skipped,
            failing_hubs: Vec::new(),
        }
    }

    /// A device with Wi-Fi and Ethernet on which Firefox prefers `adapters`.
    fn preferring(adapters: Vec<PreferredAdapter>, in_use: Option<&str>) -> AppAdaptersModel {
        let mut model = AppAdaptersModel::default();
        let mut status = status(ConnectionState::Off, Routes::default());
        status.adapters = vec![
            adapter("wlan0", AdapterKind::Wireless),
            adapter("eth0", AdapterKind::Wired),
        ];
        status.profiles = three();
        if !adapters.is_empty() {
            status.adapter_exceptions = vec![AdapterExceptionStatus {
                app: app(),
                adapters,
                in_use: in_use.map(|id| id.parse().unwrap()),
                not_enforceable: false,
            }];
        }
        model.apply(&status);
        model.finish_check(Ok(true));
        model
    }

    fn only_row(model: &AppAdaptersModel, apps: &AppCatalog) -> AppAdaptersRow {
        model.rows(&AdapterNames::default(), apps).remove(0)
    }

    fn texts(model: &AppAdaptersModel) -> (Option<String>, Option<String>) {
        let row = only_row(model, &AppCatalog::default());
        (row.uses, row.note.map(|note| note.text))
    }

    #[test]
    fn test_a_row_says_what_the_app_prefers_and_uses() {
        let model = preferring(
            vec![preferred("wlan0", None), preferred("eth0", None)],
            Some("wlan0"),
        );

        let row = only_row(&model, &AppCatalog::default());

        assert_eq!(row.name, "firefox");
        assert_eq!(row.prefers, "Prefers Wi-Fi, then Ethernet");
        assert_eq!(row.uses.as_deref(), Some("Uses Wi-Fi now"));
        assert_eq!(row.note, None);
        assert_eq!(
            row.accessible_name,
            "firefox, Prefers Wi-Fi, then Ethernet, Uses Wi-Fi now"
        );
        assert_eq!(row.menu_name, "More for firefox");
        assert_eq!(row.remove_label, "Remove firefox");
    }

    #[test]
    fn test_a_row_says_why_the_first_adapter_is_not_used() {
        for (skip, why) in [
            (AdapterSkip::LinkDown, "Wi-Fi has no cable or network"),
            (AdapterSkip::NoAddress, "Wi-Fi has no address yet"),
            (AdapterSkip::NoDefaultRoute, "Wi-Fi has no internet route"),
            (
                AdapterSkip::Failing,
                "Wi-Fi is passed over for now: a connection failed through it",
            ),
            (AdapterSkip::Virtual, "Wi-Fi can't be used now"),
        ] {
            let both = vec![preferred("wlan0", Some(skip)), preferred("eth0", None)];
            let (uses, note) = texts(&preferring(both, Some("eth0")));
            assert_eq!(uses.as_deref(), Some("Uses Ethernet now"));
            assert_eq!(note.as_deref(), Some(why));

            let (uses, note) = texts(&preferring(vec![preferred("wlan0", Some(skip))], None));
            assert_eq!(uses.as_deref(), Some("Uses the device's order now"));
            assert_eq!(note.as_deref(), Some(why));
        }

        let mut gone = preferred("usb-1", None);
        gone.present = false;
        let (_, note) = texts(&preferring(vec![gone], None));
        assert_eq!(note.as_deref(), Some("usb-1 isn't connected"));
    }

    #[test]
    fn test_a_row_names_the_hubs_that_do_not_answer_through_the_adapter() {
        let hubs = three();
        let blocked = |count: usize| {
            let mut wifi = preferred("wlan0", None);
            wifi.failing_hubs = hubs.iter().take(count).map(|hub| hub.id).collect();
            texts(&preferring(vec![wifi], Some("wlan0")))
        };

        let (uses, one) = blocked(1);
        assert_eq!(uses.as_deref(), Some("Uses Wi-Fi now"));
        assert_eq!(
            one.as_deref(),
            Some(
                "home doesn't answer through Wi-Fi, so connections through home use the next \
                 adapter"
            )
        );
        assert_eq!(
            blocked(2).1.as_deref(),
            Some(
                "home and office don't answer through Wi-Fi, so connections through them use the \
                 next adapter"
            )
        );
    }

    #[test]
    fn test_an_app_that_ran_before_is_told_to_open_again_and_names_no_adapter() {
        let model = preferring(vec![preferred("wlan0", None)], Some("wlan0"));
        let running = |cgroup: String| AppCatalog {
            processes: vec![Process {
                pid: 1,
                exe: PathBuf::from(FIREFOX),
                cgroup,
            }],
            ..AppCatalog::default()
        };

        let before = only_row(&model, &running("/user.slice/app-1.scope".to_owned()));
        let own = format!("/groupn-app-{:016x}", app().digest());
        let held = only_row(&model, &running(own));

        assert_eq!(before.uses, None);
        let note = before.note.unwrap();
        assert_eq!(note.text, strings::APP_ADAPTERS_RUNNING_NOW);
        assert!(!note.is_warning);
        assert_eq!(held.uses.as_deref(), Some("Uses Wi-Fi now"));
        assert_eq!(held.note, None);
    }

    #[test]
    fn test_an_app_the_device_cannot_hold_is_a_warning() {
        let mut model = preferring(vec![preferred("wlan0", None)], None);
        model.apps[0].not_enforceable = true;

        let row = only_row(&model, &AppCatalog::default());

        assert_eq!(row.uses, None);
        assert_eq!(
            row.note,
            Some(RowNote {
                text: strings::APP_ADAPTERS_NOT_ENFORCEABLE.to_owned(),
                is_warning: true,
            })
        );
    }

    #[test]
    fn test_adapters_are_put_in_order_and_sent() {
        let names = AdapterNames::default();
        let mut model = preferring(Vec::new(), None);
        let (wifi, eth): (AdapterId, AdapterId) =
            ("wlan0".parse().unwrap(), "eth0".parse().unwrap());
        model.open_order(&app(), "Firefox");
        let order = model.order().unwrap();
        assert_eq!(order.title(), "Adapters for Firefox");
        assert_eq!(order.save_label(), "Add Firefox");
        assert_eq!(order.hint().as_deref(), Some(strings::APP_ADAPTERS_NONE));
        assert_eq!(
            order.restart_note().as_deref(),
            Some("Quit Firefox and open it again so this applies.")
        );
        assert_eq!(model.begin_save(&names), None);

        model.add_adapter(&eth, &names);
        model.add_adapter(&wifi, &names);
        assert_eq!(model.said().text, "Wi-Fi: 2nd of 2");
        assert!(model.options(&names).is_empty());
        model.move_adapter(&wifi, true, &names);
        assert_eq!(model.said().text, "Wi-Fi: 1st of 2");
        let serial = model.said().serial;
        model.move_adapter(&wifi, true, &names);
        assert_eq!(model.said().serial, serial, "it is first already");

        let chosen = model.chosen(&names);
        assert_eq!(chosen[0].accessible_name, "Wi-Fi, 1 of 2, Ready");
        assert!(!chosen[0].can_move_up && chosen[0].can_move_down);
        assert!(chosen[1].can_move_up && !chosen[1].can_move_down);

        let change = model.begin_save(&names).unwrap();
        let wanted = AdapterException::new(app(), [wifi.clone(), eth]).unwrap();
        assert_eq!(change.call, AppAdaptersCall::Set(wanted));
        assert!(model.is_busy());
        model.remove_adapter(&wifi, &names);
        assert_eq!(model.chosen(&names).len(), 2, "it is being saved");
        assert_eq!(model.begin_save(&names), None);

        model.finish(change, Ok(()));
        assert!(!model.is_dialog_open());
        assert_eq!(model.said().text, "Firefox: Prefers Wi-Fi, then Ethernet");
    }

    #[test]
    fn test_a_refused_save_keeps_the_dialog_and_a_refused_removal_shows_on_the_page() {
        let names = AdapterNames::default();
        let mut model = preferring(vec![preferred("wlan0", None)], Some("wlan0"));
        model.open_order(&app(), "Firefox");
        let order = model.order().unwrap();
        assert_eq!(order.save_label(), "Save Changes");
        assert_eq!(order.restart_note(), None);

        let change = model.begin_save(&names).unwrap();
        model.finish(change, Err(CallFailure::Unavailable));
        let order = model.order().unwrap();
        assert!(order.error().is_some() && order.can_save());
        assert_eq!(model.error(), None);
        model.close_dialog();

        let change = model.begin_clear(&app(), "Firefox").unwrap();
        assert_eq!(change.call, AppAdaptersCall::Clear(app()));
        assert_eq!(model.begin_clear(&app(), "Firefox"), None);
        model.finish(change, Err(CallFailure::Unavailable));
        assert!(model.error().is_some());
        let change = model.begin_clear(&app(), "Firefox").unwrap();
        model.finish(change, Ok(()));
        assert_eq!(model.error(), None);
        assert_eq!(model.said().text, "Firefox follows the device's order");
    }

    #[test]
    fn test_an_app_takes_four_adapters_at_most() {
        let names = AdapterNames::default();
        let mut model = preferring(Vec::new(), None);
        model.open_order(&app(), "Firefox");

        for id in ["a", "b", "c", "d", "e"] {
            model.add_adapter(&id.parse().unwrap(), &names);
        }

        let order = model.order().unwrap();
        assert!(order.is_full() && order.can_save());
        assert_eq!(
            order.hint().as_deref(),
            Some("An app can prefer 4 adapters at most. Remove one to add another.")
        );
        let chosen = model.chosen(&names);
        assert_eq!(chosen.len(), 4);
        assert_eq!(chosen[3].state, "Not connected now");
    }

    #[test]
    fn test_the_menu_offers_every_adapter_but_groupns_own() {
        let names = AdapterNames::default();
        let mut model = preferring(Vec::new(), None);
        let with = |id: &str, change: fn(&mut AdapterStatus)| {
            let mut adapter = adapter(id, AdapterKind::Virtual);
            change(&mut adapter);
            adapter
        };
        model.adapters = vec![
            with("used", |it| it.carries_direct = true),
            with("never", |it| {
                it.rule = AdapterRule::Never;
                it.skipped = Some(AdapterSkip::Never);
            }),
            with("never-down", |it| {
                it.rule = AdapterRule::Never;
                it.usable = false;
                it.skipped = Some(AdapterSkip::LinkDown);
            }),
            with("tailscale0", |it| it.skipped = Some(AdapterSkip::Tailscale)),
            with("groupn", |it| it.skipped = Some(AdapterSkip::GroupnTunnel)),
            with("lo", |it| it.skipped = Some(AdapterSkip::Loopback)),
        ];
        model.open_order(&app(), "Firefox");

        let offered: Vec<(String, String)> = model
            .options(&names)
            .into_iter()
            .map(|option| (option.name, option.state))
            .collect();

        let texts: Vec<(&str, &str)> = offered
            .iter()
            .map(|(name, state)| (name.as_str(), state.as_str()))
            .collect();
        assert_eq!(
            texts,
            [
                ("used", "In use: direct traffic"),
                ("never", "Ready. Set to never for everything else"),
                ("never-down", "No cable or network"),
                ("tailscale0", "Another VPN"),
            ]
        );
    }

    #[test]
    fn test_an_older_agent_shows_nothing_and_is_asked_once_per_stream() {
        let mut model = AppAdaptersModel::default();
        assert!(model.begin_check());
        assert!(!model.begin_check());
        model.finish_check(Ok(false));
        assert!(!model.is_known());
        model.open_picker(Vec::new());
        model.open_order(&app(), "Firefox");
        assert!(!model.is_dialog_open());

        model.set_lost();
        assert!(model.begin_check(), "it may be a newer agent now");
        model.finish_check(Err(CallFailure::Unavailable));
        assert!(model.begin_check(), "the call failed");
        model.finish_check(Ok(true));
        assert!(model.is_known());
    }

    #[test]
    fn test_the_dialog_goes_from_the_app_to_its_adapters_and_back() {
        let mut model = preferring(Vec::new(), None);
        model.open_picker(Vec::new());
        model.choose_adapters();
        assert_eq!(model.order(), None);
        assert!(model.picker().unwrap().is_none_chosen());

        #[cfg(unix)]
        {
            let places = crate::apps::desktop::Places::from_env();
            let sh = crate::apps::picker::browsed(std::path::Path::new("/bin/sh"), &places);
            model.picker_mut().unwrap().take_browsed(sh);
            model.choose_adapters();
            assert_eq!(model.order().unwrap().title(), "Adapters for sh");
            model.back_to_picker();
            assert_eq!(model.order(), None);
            assert_eq!(model.picker().unwrap().chosen().unwrap().name, "sh");
        }
    }

    #[test]
    fn test_apply_says_when_the_apps_change() {
        let mut model = AppAdaptersModel::default();
        let mut status = status(ConnectionState::Off, Routes::default());
        assert!(!model.apply(&status));

        status.adapter_exceptions = vec![AdapterExceptionStatus {
            app: app(),
            adapters: vec![preferred("wlan0", None)],
            in_use: None,
            not_enforceable: false,
        }];
        assert!(model.apply(&status));
        assert!(model.is_known());
        status.adapter_exceptions[0].in_use = Some("wlan0".parse().unwrap());
        assert!(!model.apply(&status));
    }
}
