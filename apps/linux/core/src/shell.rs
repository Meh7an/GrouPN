//! The window's root: which page it shows, from the agent's status stream and the user's moves.

use contract::BundleSummary;
use shared::{AgentStatus, ProfileId};

use crate::{
    CallFailure,
    address::AddressChange,
    admin::{AdminModel, AdminRead},
    app_adapters::AppAdaptersModel,
    apps::{AppCatalog, wrapper::HeldApps},
    diagnostics::DiagnosticsModel,
    first_run::{FirstRun, HubsNow, ImportKind, ImportRequest},
    hubs::HubsModel,
    lan::{DeviceKey, LanModel},
    local::LocalServices,
    local_network::LocalNetwork,
    network::{AdapterNames, AdaptersModel},
    rules::RulesModel,
    status::{ExitPicker, Link, StatusModel, TrayView},
    strings,
    updates::UpdatesModel,
};

/// What the main window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Before the agent's first answer.
    Starting,
    /// The agent does not answer: "Can't reach the GrouPN service".
    Unreachable,
    /// No profile imported yet.
    FirstRun,
    /// The views the switcher picks.
    Main,
    /// The primary menu's Import Bundle, or the Hubs page's Add Hub: first run's page as a
    /// secondary page with Back.
    ImportBundle,
    /// The primary menu's Hubs, or a Manage Hubs or Change Hub button, with Back.
    Hubs,
    /// A peer's page, opened from the Peers view, with Back.
    PeerDetail,
    /// This device's services, opened from the Services view, with Back.
    LocalServices,
    /// The primary menu's Admin, with Back; an admin area is pushed over its hub.
    Admin,
    /// The primary menu's Diagnostics, or the crash-loop banner's Open Diagnostics, with Back.
    Diagnostics,
    /// The primary menu's Network Adapters, or Status's Adapters button, with Back.
    Adapters,
}

/// The views the switcher picks, in its order (Ctrl+1 to Ctrl+4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Status,
    Peers,
    Services,
    Rules,
}

impl View {
    pub const ALL: [Self; 4] = [Self::Status, Self::Peers, Self::Services, Self::Rules];

    /// The view's name in the window's view stack.
    pub fn key(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Peers => "peers",
            Self::Services => "services",
            Self::Rules => "rules",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.key() == key)
    }
}

/// A list the app should read from the agent now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// The peers and services lists.
    Lan,
    /// This device's services.
    LocalServices,
    /// Both rule lists.
    Rules,
    /// A list the Admin page shows.
    Admin(AdminRead),
}

/// The app's state: the page, the view, and every page's model.
#[derive(Debug)]
pub struct Shell {
    pub status: StatusModel,
    pub first_run: FirstRun,
    pub hubs: HubsModel,
    pub lan: LanModel,
    pub local: LocalServices,
    pub rules: RulesModel,
    pub admin: AdminModel,
    pub diagnostics: DiagnosticsModel,
    pub adapters: AdaptersModel,
    /// The adapters page's second part, which app rules lead to as well.
    pub app_adapters: AppAdaptersModel,
    /// See [`Self::take_held_apps_changed`].
    held_apps_changed: bool,
    /// NetworkManager's names for the adapters, which Status and the adapters page show.
    pub adapter_names: AdapterNames,
    /// The menu's apps and the running programs, for app rule rows and the picker.
    pub apps: AppCatalog,
    /// The exit route dialog while it is open.
    pub exit_picker: Option<ExitPicker>,
    /// The Change My Address dialog while it is open.
    pub address_change: Option<AddressChange>,
    /// The Preferences dialog while it is open.
    pub preferences: Option<UpdatesModel>,
    /// Its Local Network group, which follows the status whether it is open or not.
    pub local_network: LocalNetwork,
    page: Page,
    view: View,
    /// The Hubs page opened the import page, so Back leads there.
    adds_from_hubs: bool,
}

impl Shell {
    pub fn new(
        status: StatusModel,
        lan: LanModel,
        admin: AdminModel,
        diagnostics: DiagnosticsModel,
    ) -> Self {
        Self {
            status,
            first_run: FirstRun::default(),
            hubs: HubsModel::default(),
            lan,
            local: LocalServices::default(),
            rules: RulesModel::default(),
            admin,
            diagnostics,
            adapters: AdaptersModel::default(),
            app_adapters: AppAdaptersModel::default(),
            held_apps_changed: false,
            adapter_names: AdapterNames::default(),
            apps: AppCatalog::default(),
            exit_picker: None,
            address_change: None,
            preferences: None,
            local_network: LocalNetwork::default(),
            page: Page::Starting,
            view: View::Status,
            adds_from_hubs: false,
        }
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// Everything the tray shows: the status's items, the LAN's peers, and whether the hubs take
    /// a change now.
    pub fn tray(&self) -> TrayView {
        TrayView {
            peers: self.lan.tray_peers(),
            can_change_hubs: self.hubs.can_act(),
            ..self.status.tray()
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// The view switcher and the primary menu show on the views only.
    pub fn is_switcher_visible(&self) -> bool {
        self.page == Page::Main
    }

    /// A secondary page with Back is on screen.
    pub fn is_back_visible(&self) -> bool {
        matches!(
            self.page,
            Page::ImportBundle
                | Page::Hubs
                | Page::PeerDetail
                | Page::LocalServices
                | Page::Admin
                | Page::Diagnostics
                | Page::Adapters
        )
    }

    /// The status stream ended moments ago and the page on screen stays, dimmed, under the
    /// "Reconnecting to the GrouPN service…" note. Before the first status the starting page
    /// says it is looking already.
    pub fn is_reconnecting(&self) -> bool {
        self.status.link() == Link::Lost && self.page != Page::Starting
    }

    pub fn can_show_diagnostics(&self) -> bool {
        self.page == Page::Main
    }

    /// Whether Export Diagnostics… can ask the agent now.
    pub fn can_export_diagnostics(&self) -> bool {
        self.status.is_reachable() && self.diagnostics.can_export()
    }

    pub fn can_show_import(&self) -> bool {
        self.page == Page::Main
    }

    pub fn can_show_admin(&self) -> bool {
        self.page == Page::Main
    }

    /// Whether the primary menu's Hubs opens: from the views, on an agent that lists its hubs.
    pub fn can_show_hubs(&self) -> bool {
        self.page == Page::Main && !self.hubs.all().is_empty()
    }

    /// Takes a status from the agent's stream. Returns [`Read::Rules`] when its rule counts
    /// differ from the lists the Rules view shows.
    pub fn on_status(&mut self, status: AgentStatus) -> Option<Read> {
        let has_profile = status.selection.is_some();
        let selected_before = self.hubs.selected().map(|hub| hub.id);
        self.hubs.apply(&status.profiles, status.max_profiles);
        if self.hubs.selected().map(|hub| hub.id) != selected_before {
            // Both dialogs are about the hub before.
            self.exit_picker = None;
            self.address_change = None;
        }
        self.lan.apply(&status);
        self.local_network.apply(&status);
        self.admin.apply(&status);
        self.diagnostics.apply(&status);
        self.adapters.apply(&status);
        self.held_apps_changed |= self.app_adapters.apply(&status);
        let rules_drifted = self.rules.apply(&status);
        self.status.apply(status);
        if !has_profile {
            if self.page != Page::FirstRun {
                self.first_run.reset();
                self.admin.close();
                self.hubs.close_dialogs();
                self.page = Page::FirstRun;
            }
        } else if !self.is_back_visible() {
            self.page = Page::Main;
        }
        self.update_lan_active();
        rules_drifted.then_some(Read::Rules)
    }

    /// The apps whose menu entries GrouPN writes: those with a rule or adapters of their own.
    /// `None` until the rules were read, since the entries of apps with one would go.
    pub fn held_apps(&self) -> Option<HeldApps> {
        self.rules.is_loaded().then(|| HeldApps {
            rules: self.rules.lists().clone(),
            with_adapters: self.app_adapters.app_ids(),
        })
    }

    /// Whether other apps have adapters of their own since this was last asked, so that the menu
    /// entries must follow.
    pub fn take_held_apps_changed(&mut self) -> bool {
        self.rules.is_loaded() && std::mem::take(&mut self.held_apps_changed)
    }

    /// The stream ended or could not start: everything stays as it is, the dialogs included,
    /// while the app asks again, and the agent takes no action until a status comes back.
    pub fn on_stream_lost(&mut self) {
        self.status.set_lost();
        self.hubs.set_lost();
        self.app_adapters.set_lost();
    }

    /// No status for the whole grace; the agent is asked again later.
    pub fn on_unreachable(&mut self) {
        self.status.set_unreachable();
        self.hubs.set_unreachable();
        self.lan.set_unreachable();
        self.exit_picker = None;
        self.address_change = None;
        self.local.close_editor();
        self.rules.set_unreachable();
        self.app_adapters.set_unreachable();
        self.admin.set_unreachable();
        self.page = Page::Unreachable;
        self.update_lan_active();
    }

    /// The switcher picked a view. The Services view's link counts this device's announced
    /// services, so showing it reads them; showing Rules reads the lists.
    pub fn show_view(&mut self, view: View) -> Option<Read> {
        self.view = view;
        self.update_lan_active();
        if self.page != Page::Main {
            return None;
        }
        match view {
            View::Services => Some(Read::LocalServices),
            View::Rules => Some(Read::Rules),
            View::Status | View::Peers => None,
        }
    }

    /// Opens Import Bundle from the views.
    pub fn show_import(&mut self) {
        if self.can_show_import() {
            self.open_import(false);
        }
    }

    /// Opens Add Hub from the Hubs page: the same page, with Back to Hubs.
    pub fn show_add_hub(&mut self) {
        if self.page == Page::Hubs && self.hubs.can_add() {
            self.open_import(true);
        }
    }

    fn open_import(&mut self, from_hubs: bool) {
        self.first_run.reset();
        self.adds_from_hubs = from_hubs;
        self.page = Page::ImportBundle;
    }

    /// Whether the import page lies over the Hubs page, which Back then shows.
    pub fn is_import_over_hubs(&self) -> bool {
        self.page == Page::ImportBundle && self.adds_from_hubs
    }

    /// The import page's title: what the reviewed bundle does, or what opened the page.
    pub fn import_title(&self) -> String {
        self.first_run.title().unwrap_or_else(|| {
            if self.adds_from_hubs {
                strings::ADD_HUB_TITLE.to_owned()
            } else {
                strings::IMPORT_BUNDLE_TITLE.to_owned()
            }
        })
    }

    fn hubs_now(&self) -> HubsNow<'_> {
        HubsNow {
            hubs: self.hubs.all(),
            max: self.hubs.max(),
            profile: self.status.profile(),
        }
    }

    /// Takes the agent's preview of a picked bundle.
    pub fn finish_load_bundle(
        &mut self,
        bundle: Vec<u8>,
        answer: Result<BundleSummary, CallFailure>,
    ) {
        let mut page = std::mem::take(&mut self.first_run);
        page.finish_load(bundle, answer, self.hubs_now());
        self.first_run = page;
    }

    /// Starts an import of the reviewed bundle, following the hubs as they are now.
    pub fn begin_import(&mut self, connect: bool) -> Option<ImportRequest> {
        let mut page = std::mem::take(&mut self.first_run);
        let request = page.begin_import(connect, self.hubs_now());
        self.first_run = page;
        request
    }

    /// Takes the import's answer. An added hub shows on the Hubs page, whichever page the
    /// import started from; the page closes otherwise. Returns whether the bundle is imported.
    pub fn finish_import(&mut self, answer: Result<BundleSummary, CallFailure>) -> bool {
        let is_added = matches!(self.first_run.import_kind(), ImportKind::Add(_));
        if !self.first_run.finish_import(answer) {
            return false;
        }
        if self.page == Page::ImportBundle {
            self.back();
            if is_added {
                self.page = Page::Hubs;
            }
        }
        true
    }

    /// Opens the Hubs page from the primary menu, a Manage Hubs or Change Hub button, or the
    /// tray, which may find any page on screen. Before a hub is imported there is none.
    pub fn show_hubs(&mut self) {
        if !self.status.has_profile() || self.hubs.all().is_empty() {
            return;
        }
        if self.page != Page::Main && !self.is_back_visible() {
            return;
        }
        self.local.close_editor();
        self.admin.close();
        self.page = Page::Hubs;
        self.update_lan_active();
    }

    /// Asks before the hub `id` is removed.
    pub fn open_remove_hub(&mut self, id: ProfileId) {
        self.hubs.open_remove(id, self.rules.lists());
    }

    /// Opens Admin from the primary menu: the hub while unlocked, else the unlock page. The
    /// lists it needs wait in the admin model's reads.
    pub fn show_admin(&mut self) {
        if self.can_show_admin() {
            self.page = Page::Admin;
            self.admin.open();
            self.update_lan_active();
        }
    }

    /// Opens Diagnostics from the primary menu or the crash-loop banner.
    pub fn show_diagnostics(&mut self) {
        if self.can_show_diagnostics() {
            self.diagnostics.open();
            self.page = Page::Diagnostics;
            self.update_lan_active();
        }
    }

    /// Opens Network Adapters from the primary menu or Status's Network row.
    pub fn show_adapters(&mut self) {
        if self.page == Page::Main {
            self.page = Page::Adapters;
            self.update_lan_active();
        }
    }

    /// Opens a peer's page from the Peers view.
    pub fn open_peer(&mut self, key: &DeviceKey) {
        if self.page == Page::Main {
            self.lan.open_detail(key);
            self.page = Page::PeerDetail;
            self.update_lan_active();
        }
    }

    /// Opens this device's services from the Services view, in any state: the agent keeps them
    /// while off too.
    pub fn show_local_services(&mut self) -> Option<Read> {
        if self.page != Page::Main {
            return None;
        }
        self.page = Page::LocalServices;
        self.update_lan_active();
        Some(Read::LocalServices)
    }

    /// The list the page on screen reads again on Refresh (Ctrl+R, F5); `None` on a page
    /// without one.
    pub fn refresh(&self) -> Option<Read> {
        match self.page {
            Page::LocalServices => Some(Read::LocalServices),
            Page::PeerDetail => Some(Read::Lan),
            Page::Main if matches!(self.view, View::Peers | View::Services) => Some(Read::Lan),
            Page::Main if self.view == View::Rules => Some(Read::Rules),
            Page::Admin => self.admin.refresh().map(Read::Admin),
            Page::Main
            | Page::Starting
            | Page::Unreachable
            | Page::FirstRun
            | Page::ImportBundle
            | Page::Hubs
            | Page::Diagnostics
            | Page::Adapters => None,
        }
    }

    /// Leaves a secondary page (Back, Escape, or an import that went through). On Admin, Back
    /// leaves an area for the hub first.
    pub fn back(&mut self) {
        if self.page == Page::Admin && self.admin.back() {
            return;
        }
        if self.is_back_visible() {
            self.local.close_editor();
            self.admin.close();
            self.hubs.close_dialogs();
            self.page = if self.page == Page::ImportBundle && self.adds_from_hubs {
                Page::Hubs
            } else {
                Page::Main
            };
            self.update_lan_active();
        }
    }

    /// The LAN lists are read only while a page that shows them is on screen.
    fn update_lan_active(&mut self) {
        let shown = self.page == Page::PeerDetail
            || (self.page == Page::Main && matches!(self.view, View::Peers | View::Services));
        self.lan.set_active(shown);
    }
}

#[cfg(test)]
mod tests {
    use shared::{AdapterExceptionStatus, ConnectionState, Routes, RuleLists};

    use super::*;
    use crate::{
        admin::{Section, audit::tests::MovableClock},
        status::tests::{FULL, FixedTime, SINCE, first_run_status, status},
    };

    fn shell() -> Shell {
        Shell::new(
            StatusModel::new(Box::new(FixedTime)),
            LanModel::new(Box::new(FixedTime)),
            AdminModel::new(Box::new(MovableClock::new())),
            DiagnosticsModel::new(Box::new(FixedTime)),
        )
    }

    fn nas() -> DeviceKey {
        DeviceKey {
            hub: crate::hubs::tests::id(0),
            name: "nas-04".parse().unwrap(),
        }
    }

    fn ready() -> AgentStatus {
        status(ConnectionState::Off, Routes::default())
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

    #[test]
    fn test_starts_on_starting_then_follows_the_profile() {
        let mut shell = shell();
        assert_eq!(shell.page(), Page::Starting);

        shell.on_status(first_run_status());
        assert_eq!(shell.page(), Page::FirstRun);
        assert!(!shell.is_switcher_visible());

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::Main);
        assert!(shell.is_switcher_visible());
    }

    #[test]
    fn test_menu_entries_follow_apps_with_adapters_once_the_rules_were_read() {
        let mut shell = shell();
        let mut preferring = ready();
        preferring.adapter_exceptions = vec![AdapterExceptionStatus {
            app: "/usr/bin/firefox".parse().unwrap(),
            adapters: Vec::new(),
            in_use: None,
            not_enforceable: false,
        }];

        shell.on_status(preferring.clone());
        assert_eq!(shell.held_apps(), None, "the rules' entries would go");
        assert!(!shell.take_held_apps_changed());

        shell.rules.begin_load();
        shell.rules.finish_load(Ok(RuleLists::new()));
        assert_eq!(shell.held_apps().unwrap().with_adapters.len(), 1);
        assert!(shell.take_held_apps_changed());
        shell.on_status(preferring);
        assert!(!shell.take_held_apps_changed());
        shell.on_status(ready());
        assert!(shell.take_held_apps_changed());
    }

    #[test]
    fn test_unreachable_then_back_to_main_on_the_next_status() {
        let mut shell = shell();
        shell.on_status(ready());
        shell.on_unreachable();

        assert_eq!(shell.page(), Page::Unreachable);
        assert!(!shell.status.is_reachable());

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::Main);
    }

    #[test]
    fn test_the_tray_holds_the_status_items_and_the_lans_peers() {
        use crate::status::TimeText as _;

        let mut shell = shell();
        shell.on_status(connected());
        assert!(shell.tray().peers.items.is_empty());

        let now = FixedTime.now();
        let lan = fake_agent::lan::Lan::sample(now);
        let services = lan
            .services()
            .services
            .into_iter()
            .map(contract::ServiceView::from)
            .collect();
        let read = shell.lan.begin_refresh().unwrap();
        shell
            .lan
            .finish_refresh(read, Ok((lan.peers(now), services)));

        let tray = shell.tray();
        assert_eq!(tray.peers, shell.lan.tray_peers());
        assert_eq!(tray.peers.items.len(), 5);
        assert_eq!(tray.state_line, shell.status.tray().state_line);
    }

    #[test]
    fn test_a_lost_stream_keeps_the_page_and_dialogs_until_the_grace_ends() {
        let mut shell = shell();
        shell.on_status(connected());
        shell.show_view(View::Peers);
        shell.open_peer(&nas());
        shell.exit_picker = Some(shell.status.exit_picker());

        shell.on_stream_lost();

        assert!(shell.is_reconnecting());
        assert_eq!(shell.page(), Page::PeerDetail);
        assert!(shell.exit_picker.is_some());
        assert!(shell.lan.wants_reads());
        assert!(!shell.status.can_act());

        shell.on_status(connected());
        assert!(!shell.is_reconnecting());
        assert_eq!(shell.page(), Page::PeerDetail);

        shell.on_stream_lost();
        shell.on_unreachable();
        assert!(!shell.is_reconnecting());
        assert_eq!(shell.page(), Page::Unreachable);
        assert!(shell.exit_picker.is_none());
    }

    #[test]
    fn test_a_lost_stream_before_any_status_stays_on_starting() {
        let mut shell = shell();

        shell.on_stream_lost();

        assert_eq!(shell.page(), Page::Starting);
        assert!(!shell.is_reconnecting());
    }

    #[test]
    fn test_diagnostics_opens_from_the_views_with_back_and_lists_each_status() {
        let mut shell = shell();
        shell.on_status(first_run_status());
        shell.show_diagnostics();
        assert_eq!(shell.page(), Page::FirstRun);

        shell.on_status(connected());
        shell.diagnostics.begin_export();
        shell
            .diagnostics
            .finish_export(Err(crate::CallFailure::Unavailable));
        shell.show_diagnostics();

        assert_eq!(shell.page(), Page::Diagnostics);
        assert!(shell.is_back_visible());
        assert!(!shell.is_switcher_visible());
        assert_eq!(shell.refresh(), None);
        assert_eq!(shell.diagnostics.error(), None, "opening clears the line");
        assert!(shell.can_export_diagnostics());
        assert_eq!(shell.diagnostics.rows()[0].value, "Connected since 09:14");

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::Diagnostics);
        assert_eq!(shell.diagnostics.rows()[0].value, "Off");

        shell.on_stream_lost();
        assert!(!shell.can_export_diagnostics());

        shell.on_status(ready());
        shell.back();
        assert_eq!(shell.page(), Page::Main);
    }

    #[test]
    fn test_import_bundle_stays_open_across_statuses_until_back() {
        let mut shell = shell();
        shell.on_status(ready());
        shell.show_import();
        assert_eq!(shell.page(), Page::ImportBundle);
        assert!(shell.is_back_visible());

        shell.on_status(ready());
        assert_eq!(shell.page(), Page::ImportBundle);

        shell.back();
        assert_eq!(shell.page(), Page::Main);
    }

    #[test]
    fn test_import_bundle_only_from_the_views() {
        let mut shell = shell();
        shell.on_status(first_run_status());
        shell.show_import();

        assert_eq!(shell.page(), Page::FirstRun);
    }

    #[test]
    fn test_first_run_page_resets_when_entered_but_not_on_each_status() {
        let mut shell = shell();
        shell.on_status(first_run_status());
        shell.first_run.begin_load("x".to_owned(), None);
        shell.on_status(first_run_status());
        assert!(shell.first_run.file_error().is_some());

        shell.on_status(ready());
        shell.on_status(first_run_status());
        assert_eq!(shell.first_run.file_error(), None);
    }

    #[test]
    fn test_the_lan_is_read_only_while_peers_or_services_shows() {
        let mut shell = shell();
        shell.on_status(connected());
        assert!(!shell.lan.wants_reads());
        assert_eq!(shell.refresh(), None);

        assert_eq!(shell.show_view(View::Peers), None);
        assert!(shell.lan.wants_reads());
        assert_eq!(shell.refresh(), Some(Read::Lan));

        assert_eq!(shell.show_view(View::Services), Some(Read::LocalServices));
        assert!(shell.lan.wants_reads());

        shell.show_view(View::Rules);
        assert!(!shell.lan.wants_reads());

        shell.show_view(View::Peers);
        shell.on_unreachable();
        assert!(!shell.lan.wants_reads());
    }

    #[test]
    fn test_a_peer_opens_as_a_secondary_page_with_back() {
        let mut shell = shell();
        shell.on_status(connected());
        shell.show_view(View::Peers);

        shell.open_peer(&nas());

        assert_eq!(shell.page(), Page::PeerDetail);
        assert!(shell.is_back_visible());
        assert!(!shell.is_switcher_visible());
        assert!(shell.lan.wants_reads());
        assert_eq!(shell.refresh(), Some(Read::Lan));
        assert_eq!(shell.lan.detail().unwrap().name, "nas-04");

        shell.on_status(connected());
        assert_eq!(shell.page(), Page::PeerDetail);

        shell.back();
        assert_eq!(shell.page(), Page::Main);
        assert_eq!(shell.view(), View::Peers);
    }

    #[test]
    fn test_this_devices_services_open_from_services_in_any_state_with_back() {
        let mut shell = shell();
        shell.on_status(ready());
        shell.show_view(View::Services);

        assert_eq!(shell.show_local_services(), Some(Read::LocalServices));

        assert_eq!(shell.page(), Page::LocalServices);
        assert!(!shell.lan.wants_reads());
        assert_eq!(shell.refresh(), Some(Read::LocalServices));
        shell.local.open_editor(None);

        shell.back();
        assert_eq!(shell.page(), Page::Main);
        assert_eq!(shell.local.editor(), None);
        assert_eq!(shell.show_local_services(), Some(Read::LocalServices));
        shell.on_unreachable();
        assert_eq!(shell.show_local_services(), None);
    }

    #[test]
    fn test_rules_read_when_shown_on_refresh_and_when_counts_drift() {
        let mut shell = shell();
        assert_eq!(shell.on_status(ready()), None);

        assert_eq!(shell.show_view(View::Rules), Some(Read::Rules));
        assert_eq!(shell.refresh(), Some(Read::Rules));
        assert!(shell.rules.begin_load());
        shell.rules.finish_load(Ok(shared::RuleLists::new()));

        let mut changed = ready();
        changed.rules.never = 1;
        assert_eq!(shell.on_status(changed), Some(Read::Rules));

        shell.rules.open_editor(None);
        shell.on_unreachable();
        assert_eq!(shell.rules.editor(), None);
        assert_eq!(shell.show_view(View::Rules), None);
    }

    #[test]
    fn test_admin_is_a_secondary_page_whose_back_goes_to_the_hub_first() {
        let mut shell = shell();
        shell.on_status(connected());
        assert!(shell.can_show_admin());

        shell.show_admin();
        assert_eq!(shell.page(), Page::Admin);
        assert!(shell.is_back_visible());
        assert!(!shell.is_switcher_visible());
        assert_eq!(shell.admin.section(), Section::Unlock);
        assert_eq!(shell.admin.take_reads(), vec![AdminRead::Keys]);
        assert_eq!(shell.refresh(), Some(Read::Admin(AdminRead::Keys)));

        shell.on_status(connected());
        assert_eq!(shell.page(), Page::Admin);
        shell.back();
        assert_eq!(shell.page(), Page::Main);

        shell.show_admin();
        shell.on_unreachable();
        assert_eq!(shell.page(), Page::Unreachable);
        shell.on_status(connected());
        assert_eq!(shell.page(), Page::Main);
        assert!(
            shell.admin.take_reads().is_empty(),
            "a closed page reads nothing"
        );
    }

    #[test]
    fn test_views_have_stable_keys() {
        for view in View::ALL {
            assert_eq!(View::from_key(view.key()), Some(view));
        }
        assert_eq!(View::from_key("admin"), None);
    }

    fn with_hubs() -> AgentStatus {
        let mut status = connected();
        status.profiles = crate::hubs::tests::three();
        status
    }

    #[test]
    fn test_hubs_open_from_the_views_and_add_hub_leads_back_there() {
        let mut shell = shell();
        shell.on_status(connected());
        assert!(!shell.can_show_hubs(), "an agent that lists no hubs");
        shell.show_hubs();
        assert_eq!(shell.page(), Page::Main);

        shell.on_status(with_hubs());
        assert!(shell.can_show_hubs());
        shell.show_hubs();
        assert_eq!(shell.page(), Page::Hubs);
        assert!(shell.is_back_visible());

        shell.show_add_hub();
        assert_eq!(shell.page(), Page::ImportBundle);
        assert_eq!(shell.import_title(), "Add Hub");
        shell.on_status(with_hubs());
        assert_eq!(shell.page(), Page::ImportBundle);
        shell.back();
        assert_eq!(shell.page(), Page::Hubs);
        shell.back();
        assert_eq!(shell.page(), Page::Main);

        shell.show_import();
        assert_eq!(shell.import_title(), "Import Bundle");
        shell.back();
        assert_eq!(shell.page(), Page::Main);
    }

    #[test]
    fn test_hubs_open_from_a_page_and_close_it() {
        let mut shell = shell();
        shell.on_status(with_hubs());
        shell.show_admin();

        shell.show_hubs();

        assert_eq!(shell.page(), Page::Hubs);
        shell.back();
        assert_eq!(shell.page(), Page::Main);
        shell.on_unreachable();
        shell.show_hubs();
        assert_eq!(shell.page(), Page::Unreachable);
        assert!(!shell.tray().can_change_hubs);
    }

    #[test]
    fn test_network_adapters_open_from_the_views_with_back_and_follow_the_status() {
        let mut shell = shell();
        shell.on_status(first_run_status());
        shell.show_adapters();
        assert_eq!(shell.page(), Page::FirstRun);

        let mut status = connected();
        status.adapter_enforcement = shared::AdapterEnforcement::Exact;
        shell.on_status(status);
        shell.show_adapters();

        assert_eq!(shell.page(), Page::Adapters);
        assert!(shell.is_back_visible());
        assert!(!shell.adapters.is_not_applied());
        shell.back();
        assert_eq!(shell.page(), Page::Main);
    }
}
