//! The app: one window, a tray where the desktop has one, the agent's status stream, and the
//! calls the user starts.
//!
//! GTK runs on the main thread and owns every widget and the [`Shell`]. The agent calls, the
//! status stream and the tray run on a small Tokio runtime; their results come back to the main
//! loop as [`Event`]s or through [`App::call`]. With a tray, closing the window hides it and an
//! `ApplicationHoldGuard` keeps the app running; without one, closing the window quits the app
//! (the agent keeps the VPN as it is).

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    future::Future,
    io::Write as _,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use adw::prelude::*;
use groupn_linux_core::{
    CallFailure,
    admin::{
        self, AddPeerForm, AdminAnswer, AdminFailure, AdminModel, AdminRead, AdminRequest,
        BundleCode, BundleFiles, BundleSave, CdnForm, NamesForm, Section, SshAgentError,
        ssh::{self, SshAgentClient},
    },
    agent::{self, Gateway, StatusEvent},
    app_adapters::{AppAdaptersChange, AppAdaptersModel},
    apps::{
        self,
        desktop::Places,
        picker::{self, AppPicker},
    },
    diagnostics::{DiagnosticsModel, DiagnosticsReport},
    first_run::ImportKind,
    hubs::HubCall,
    lan::{self, LanModel, ServiceAction, ServiceFilter, ServiceLevelChange},
    local::LocalServiceEditor,
    network::{AdapterChange, AdapterNames},
    rules::{ChangeAnswer, ExportedFile, RuleChange, RuleEditor, SaveOutcome},
    shell::{Page, Read, Shell, View},
    status::{HeroAction, StatusModel, Switch, TrayMark, TrayView},
    strings,
    updates::{self, UpdatesModel},
};
use gtk::{gio, glib};
use ksni::TrayMethods;
use shared::{AdminAction, LocalService, PRODUCT_NAME, ProfileId, RoutingRule, api::ServiceList};
use tokio::{
    runtime::Handle,
    sync::{Notify, mpsc, watch},
};

use crate::{
    admin_dialogs::{self, CdnDialog, SniDialog},
    app_adapters_view::AppAdaptersDialog,
    app_picker::AppPickerDialog,
    dialogs::{
        self, AddPeerDialog, AddressDialog, ExitDialog, MoveDialog, RuleDialog, RuleImportDialog,
        ServiceDialog,
    },
    first_run_view::FirstRunView,
    hubs_view::{self, RenameHubDialog},
    intent::{DialogKind, Intent},
    names_dialog::NamesDialog,
    network_names,
    preferences_view::PreferencesDialog,
    status_view::profile_from_key,
    style,
    time::LocalTime,
    tray::{self, Tray},
    window::Window,
};

/// The application id; GNOME finds the app's `.desktop` file by it.
pub const APP_ID: &str = "groupn.app";
/// Starts the app in the tray without its window, as the login start does.
const TRAY_OPTION: &str = "--tray";
/// The app's version, which Diagnostics and Preferences name.
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// How long quitting waits for the tray and the open calls to wind down.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(1);
const RUNTIME_THREADS: usize = 2;
/// How often the running apps are read again while the Rules view shows app rules, so a row's
/// "Running now" follows an app that was quit.
const APPS_INTERVAL: Duration = Duration::from_secs(5);
/// Where the running programs are read.
const PROC: &str = "/proc";

/// Something that happened off the main loop, or that a widget asks for. No `Debug`: ksni's
/// `Handle` has none.
pub enum Event {
    Status(StatusEvent),
    Tray(TrayAction),
    /// A tray host appeared (true) or went away (false).
    TrayOnline(bool),
    /// The tray service started, or why it could not.
    TrayStarted(Result<ksni::Handle<Tray>, String>),
    Ui(Box<Intent>),
}

/// What the user picked in the tray.
#[derive(Debug)]
pub enum TrayAction {
    Hero,
    Switch(Switch),
    CopyAddress,
    /// Copy a peer's address from Copy Peer Address.
    CopyPeerAddress(String),
    /// Copy a peer's name from Copy Peer Name.
    CopyPeerName(String),
    /// Open the window, with the activation token the click carried.
    Open(Option<String>),
    /// "All 14 Peers…": open the window on the Peers view.
    ShowPeers(Option<String>),
    /// A hub selected, connected or disconnected in the Hubs submenu.
    Hub(HubCall),
    /// Manage Hubs…: open the window on the Hubs page.
    ShowHubs(Option<String>),
    Quit,
}

/// Writes one line to stderr. A failed write is ignored, unlike `eprintln!`, which panics: the
/// terminal that started the app may be gone.
pub fn log(line: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// Starts the app and runs it until it quits.
pub fn run() -> glib::ExitCode {
    let arguments: Vec<String> = std::env::args().collect();
    let variable = std::env::var(agent::SOCKET_VARIABLE).ok();
    let socket = agent::resolve_socket(&arguments, variable.as_deref(), &std::env::temp_dir());
    let ssh_variable = std::env::var(ssh::SOCKET_VARIABLE).ok();
    let ssh = SshAgentClient::new(ssh::resolve_socket(&arguments, ssh_variable.as_deref()));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(RUNTIME_THREADS)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            log(format_args!("{PRODUCT_NAME}: cannot start: {error}"));
            return glib::ExitCode::FAILURE;
        }
    };

    let application = adw::Application::builder().application_id(APP_ID).build();
    let started: Rc<OnceCell<Rc<App>>> = Rc::default();
    let handle = runtime.handle().clone();
    let on_startup = Rc::clone(&started);
    application.connect_startup(move |application| {
        gtk::Window::set_default_icon_name(APP_ID);
        let app = App::start(
            application,
            handle.clone(),
            Gateway::new(socket.clone()),
            ssh.clone(),
        );
        let _ = on_startup.set(app);
    });
    let on_activate = Rc::clone(&started);
    // Started with --tray (the login start), the first activation leaves the window hidden; the
    // window still shows if no tray host turns up (`set_tray_online`).
    let quiet_start = Cell::new(arguments.iter().any(|argument| argument == TRAY_OPTION));
    // A second launch activates the running app, which brings its window back.
    application.connect_activate(move |_| {
        if quiet_start.replace(false) {
            return;
        }
        if let Some(app) = on_activate.get() {
            app.present(None);
        }
    });

    // GTK parses the arguments it is given; the app's own option was read above.
    let program = arguments
        .into_iter()
        .next()
        .unwrap_or_else(|| PRODUCT_NAME.to_owned());
    let code = application.run_with_args(&[program]);
    drop(started);
    runtime.shutdown_timeout(SHUTDOWN_WAIT);
    code
}

/// The dialogs open over the window.
#[derive(Default)]
struct Dialogs {
    exit: Option<ExitDialog>,
    address: Option<AddressDialog>,
    service: Option<ServiceDialog>,
    rule: Option<RuleDialog>,
    rule_import: Option<RuleImportDialog>,
    add_peer: Option<AddPeerDialog>,
    move_peer: Option<MoveDialog>,
    names: Option<NamesDialog>,
    revoke: Option<adw::AlertDialog>,
    admin_service: Option<ServiceDialog>,
    sni: Option<SniDialog>,
    cdn: Option<CdnDialog>,
    turn_off: Option<adw::AlertDialog>,
    preferences: Option<PreferencesDialog>,
    app_picker: Option<AppPickerDialog>,
    app_adapters: Option<AppAdaptersDialog>,
    bundle_code: Option<adw::Dialog>,
    rename_hub: Option<RenameHubDialog>,
    remove_hub: Option<(ProfileId, adw::AlertDialog)>,
}

/// The running app. No `Debug`: ksni's `Handle` has none.
pub struct App {
    application: adw::Application,
    runtime: Handle,
    gateway: Gateway,
    ssh: SshAgentClient,
    retry: Arc<Notify>,
    events: mpsc::UnboundedSender<Event>,
    shell: RefCell<Shell>,
    window: Window,
    dialogs: RefCell<Dialogs>,
    lan_timer: RefCell<Option<glib::SourceId>>,
    stale_timer: RefCell<Option<glib::SourceId>>,
    updates_timer: RefCell<Option<glib::SourceId>>,
    check_timer: RefCell<Option<glib::SourceId>>,
    marks: HashMap<TrayMark, Vec<ksni::Icon>>,
    tray: RefCell<Option<ksni::Handle<Tray>>>,
    tray_updates: watch::Sender<(TrayView, Vec<ksni::Icon>)>,
    tray_online: Cell<bool>,
    tray_host_reported: Cell<bool>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    rendering: Cell<bool>,
    announced: RefCell<Option<String>>,
    announcing: Cell<bool>,
    message_announced: RefCell<Option<String>>,
    reconnecting_announced: Cell<bool>,
    crash_announced: Cell<bool>,
    apps_timer: RefCell<Option<glib::SourceId>>,
    apps_reading: Cell<bool>,
    apps_resync: Cell<bool>,
    names_reading: Cell<bool>,
    rules_asked: Cell<bool>,
    adapter_announced: Cell<u64>,
    app_adapters_announced: Cell<u64>,
    carrier_announced: RefCell<Option<String>>,
}

impl App {
    fn start(
        application: &adw::Application,
        runtime: Handle,
        gateway: Gateway,
        ssh: SshAgentClient,
    ) -> Rc<Self> {
        let (events, receiver) = mpsc::unbounded_channel();
        let shell = Shell::new(
            StatusModel::new(Box::new(LocalTime)),
            LanModel::new(Box::new(LocalTime)),
            AdminModel::new(Box::new(LocalTime)),
            DiagnosticsModel::new(Box::new(LocalTime)),
        );
        let marks = tray::draw_marks();
        let view = shell.tray();
        let icons = marks.get(&view.mark).cloned().unwrap_or_default();
        let (tray_updates, tray_receiver) = watch::channel((view.clone(), icons.clone()));
        let window = Window::new(application, &events);
        let app = Rc::new(Self {
            application: application.clone(),
            runtime,
            gateway,
            ssh,
            retry: Arc::new(Notify::new()),
            events,
            shell: RefCell::new(shell),
            window,
            dialogs: RefCell::default(),
            lan_timer: RefCell::new(None),
            stale_timer: RefCell::new(None),
            updates_timer: RefCell::new(None),
            check_timer: RefCell::new(None),
            marks,
            tray: RefCell::new(None),
            tray_updates,
            tray_online: Cell::new(false),
            tray_host_reported: Cell::new(false),
            hold: RefCell::new(None),
            rendering: Cell::new(false),
            announced: RefCell::new(None),
            announcing: Cell::new(false),
            message_announced: RefCell::new(None),
            reconnecting_announced: Cell::new(false),
            crash_announced: Cell::new(false),
            apps_timer: RefCell::new(None),
            apps_reading: Cell::new(false),
            apps_resync: Cell::new(false),
            names_reading: Cell::new(false),
            rules_asked: Cell::new(false),
            adapter_announced: Cell::new(0),
            app_adapters_announced: Cell::new(0),
            carrier_announced: RefCell::new(None),
        });
        app.wire();
        app.add_actions();
        app.listen(receiver);
        app.follow_status();
        app.start_tray(
            Tray {
                view,
                icons,
                named: tray::named_icons_installed(),
                events: app.events.clone(),
            },
            tray_receiver,
        );
        app.render();
        app
    }

    /// Brings the window to the front, with a tray click's activation token when there is one.
    fn present(&self, token: Option<&str>) {
        if let Some(token) = token {
            self.window.window.set_startup_id(token);
        }
        self.window.window.present();
    }

    fn handle(self: &Rc<Self>, event: Event) {
        match event {
            Event::Status(StatusEvent::Status(status)) => {
                let has_profile = status.selection.is_some();
                let read = self.shell.borrow_mut().on_status(*status);
                self.render();
                self.read_adapter_names();
                self.check_app_adapters();
                if self.shell.borrow_mut().take_held_apps_changed() {
                    self.read_apps(true);
                }
                if let Some(read) = read {
                    self.read(read);
                } else if has_profile && !self.rules_asked.replace(true) {
                    // The rules are read once at start, so the wrappers follow them before the
                    // Rules view is ever shown.
                    self.read(Read::Rules);
                }
            }
            Event::Status(StatusEvent::Lost) => {
                self.shell.borrow_mut().on_stream_lost();
                self.render();
            }
            Event::Status(StatusEvent::Unreachable) => {
                self.shell.borrow_mut().on_unreachable();
                self.render();
            }
            Event::Tray(TrayAction::Hero) => self.hero(),
            Event::Tray(TrayAction::Switch(switch)) => self.switch(switch),
            Event::Tray(TrayAction::CopyAddress) => self.copy_address(),
            Event::Tray(TrayAction::CopyPeerAddress(address)) => {
                self.copy(&address, strings::ADDRESS_COPIED);
            }
            Event::Tray(TrayAction::CopyPeerName(name)) => {
                self.copy(&name, strings::NAME_COPIED);
            }
            Event::Tray(TrayAction::Open(token)) => self.present(token.as_deref()),
            Event::Tray(TrayAction::ShowPeers(token)) => {
                let read = self.shell.borrow_mut().show_view(View::Peers);
                self.render();
                if let Some(read) = read {
                    self.read(read);
                }
                self.present(token.as_deref());
            }
            Event::Tray(TrayAction::Hub(call)) => self.change_hub(call),
            Event::Tray(TrayAction::ShowHubs(token)) => {
                self.shell.borrow_mut().show_hubs();
                self.render();
                self.present(token.as_deref());
            }
            Event::Tray(TrayAction::Quit) => self.quit(),
            Event::TrayOnline(online) => {
                self.tray_host_reported.set(true);
                self.set_tray_online(online);
            }
            Event::TrayStarted(Ok(handle)) => {
                *self.tray.borrow_mut() = Some(handle);
                // A missing host reports itself before the service counts as started.
                if !self.tray_host_reported.get() {
                    self.set_tray_online(true);
                }
            }
            Event::TrayStarted(Err(error)) => {
                log(format_args!("tray: {error}"));
                self.set_tray_online(false);
            }
            Event::Ui(intent) => self.act(*intent),
        }
    }

    fn render(self: &Rc<Self>) {
        self.rendering.set(true);
        let shell = self.shell.borrow();
        self.window.render(&shell);
        self.render_dialogs(&shell);
        self.set_enabled("import-bundle", shell.can_show_import());
        self.set_enabled("copy-address", shell.status.address().is_some());
        self.set_enabled("refresh", shell.refresh().is_some());
        self.set_enabled("admin", shell.can_show_admin());
        self.set_enabled("diagnostics", shell.can_show_diagnostics());
        self.set_enabled("adapters", shell.can_show_diagnostics());
        self.set_enabled("hubs", shell.can_show_hubs());
        for action in ["import-rules", "export-rules"] {
            self.set_enabled(action, shell.rules.can_edit());
        }
        let announcement = announcement(&shell);
        let message = message_announcement(&shell);
        let reconnecting = shell.is_reconnecting();
        let crash_loop = shell.status.is_crash_banner_visible();
        let view = shell.tray();
        let started = shell.page() != Page::Starting;
        let adapter_changed = shell
            .adapters
            .changed()
            .map(|changed| (changed.serial, changed.text.clone()));
        let app_adapters_said = shell.app_adapters.said().clone();
        let network = shell
            .status
            .network(&shell.adapter_names)
            .map(|summary| (summary.name.clone(), summary.announcement()));
        drop(shell);
        self.rendering.set(false);
        if let Some((serial, text)) = adapter_changed
            && self.adapter_announced.replace(serial) != serial
        {
            self.window
                .window
                .announce(&text, gtk::AccessibleAnnouncementPriority::Medium);
        }
        let serial = app_adapters_said.serial;
        if self.app_adapters_announced.replace(serial) != serial {
            self.window.window.announce(
                &app_adapters_said.text,
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }
        let hub_changes = {
            let mut shell = self.shell.borrow_mut();
            let mut texts = shell.hubs.take_announcements();
            texts.extend(shell.lan.take_announcements());
            texts
        };
        for text in hub_changes {
            self.window
                .window
                .announce(&text, gtk::AccessibleAnnouncementPriority::Medium);
        }
        // Another adapter carrying the traffic is said; the row showing up is not.
        let carrier = network.as_ref().map(|(name, _)| name.clone());
        let before = self.carrier_announced.replace(carrier.clone());
        if let (Some(before), Some((name, text))) = (before, &network)
            && before != *name
        {
            self.window
                .window
                .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        }

        // Each note is announced once as its state begins, wherever the window is, apart from
        // the state title.
        if self.reconnecting_announced.replace(reconnecting) != reconnecting && reconnecting {
            self.window.window.announce(
                &strings::reconnecting_to_service(),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }
        if self.crash_announced.replace(crash_loop) != crash_loop && crash_loop {
            self.window.window.announce(
                &strings::crash_loop(),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
        }

        // The first page after start-up is not announced, since the window has just opened on
        // it; a first-run error after it is, though nothing was announced before it.
        let mut announced = self.announced.borrow_mut();
        if *announced != announcement {
            if self.announcing.get()
                && let Some(text) = &announcement
            {
                self.window
                    .window
                    .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
            }
            *announced = announcement;
        }
        if started {
            self.announcing.set(true);
        }
        drop(announced);
        let mut message_announced = self.message_announced.borrow_mut();
        if *message_announced != message {
            if let Some(text) = &message {
                self.window
                    .window
                    .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
            }
            *message_announced = message;
        }
        drop(message_announced);

        let icons = self.marks.get(&view.mark).cloned().unwrap_or_default();
        self.tray_updates.send_if_modified(|shown| {
            if shown.0 == view {
                return false;
            }
            *shown = (view, icons);
            true
        });
        self.sync_lan_timer();
        self.sync_names_read();
        self.sync_saved_read();
        self.sync_apps_timer();
        self.sync_stale_timer();
        let reads = self.shell.borrow_mut().admin.take_reads();
        for read in reads {
            self.read(Read::Admin(read));
        }
    }

    /// Draws each open dialog from its model, and closes one whose model is gone (the agent
    /// went away, or a save closed it).
    fn render_dialogs(&self, shell: &Shell) {
        let dialogs = self.dialogs.borrow();
        if let Some(dialog) = &dialogs.exit {
            match &shell.exit_picker {
                Some(picker) => dialog.render(picker),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.address {
            match &shell.address_change {
                Some(change) => dialog.render(change),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.service {
            match shell.local.editor() {
                Some(editor) => dialog.render(editor),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.rule {
            match shell.rules.editor() {
                Some(editor) => dialog.render(editor),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.rule_import {
            match shell.rules.preview() {
                Some(preview) => dialog.render(preview),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.add_peer {
            match &shell.admin.add_form {
                Some(form) => dialog.render(form),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.move_peer {
            match &shell.admin.move_form {
                Some(form) => dialog.render(form),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.names {
            match &shell.admin.names_form {
                Some(form) => dialog.render(form),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.revoke
            && shell.admin.revoking().is_none()
        {
            dialog.close();
        }
        if let Some(dialog) = &dialogs.admin_service {
            match shell.admin.services.editor() {
                Some(editor) => dialog.render(editor),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        let settings = &shell.admin.settings;
        if let Some(dialog) = &dialogs.sni {
            match &settings.sni_form {
                Some(form) => dialog.render(form),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.cdn {
            match &settings.cdn_form {
                Some(form) => dialog.render(form),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.turn_off
            && !settings.is_turning_off()
        {
            dialog.close();
        }
        if let (Some(dialog), Some(model)) = (&dialogs.preferences, &shell.preferences) {
            dialog.render(&shell.local_network, model, APP_VERSION);
        }
        if let Some(dialog) = &dialogs.rename_hub {
            match shell.hubs.rename() {
                Some(rename) => dialog.render(rename),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some((_, dialog)) = &dialogs.remove_hub
            && shell.hubs.removing().is_none()
        {
            dialog.close();
        }
        if let Some(dialog) = &dialogs.app_picker {
            match shell.rules.picker() {
                Some(picker) => dialog.render(picker),
                None => {
                    dialog.dialog.close();
                }
            }
        }
        if let Some(dialog) = &dialogs.app_adapters {
            if shell.app_adapters.is_dialog_open() {
                dialog.render(&shell.app_adapters, &shell.adapter_names);
            } else {
                dialog.dialog.close();
            }
        }
    }

    // The agent

    fn listen(self: &Rc<Self>, mut receiver: mpsc::UnboundedReceiver<Event>) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(event) = receiver.recv().await {
                let Some(app) = app.upgrade() else {
                    return;
                };
                app.handle(event);
            }
        });
    }

    fn follow_status(&self) {
        let gateway = self.gateway.clone();
        let retry = Arc::clone(&self.retry);
        let events = self.events.clone();
        self.runtime.spawn(async move {
            agent::follow_status(&gateway, &retry, |event| {
                let _ = events.send(Event::Status(event));
            })
            .await;
        });
    }

    /// Runs `work` on the runtime, then `done` with its answer on the main loop.
    fn call<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl Future<Output = Result<T, CallFailure>> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, Result<T, CallFailure>) + 'static,
    ) {
        let task = self.runtime.spawn(work);
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let answer = task.await.unwrap_or(Err(CallFailure::Fault));
            if let Some(app) = app.upgrade() {
                done(&app, answer);
            }
        });
    }

    fn hero(self: &Rc<Self>) {
        let Some(action) = self.shell.borrow_mut().status.begin_action() else {
            return;
        };
        self.render();
        let gateway = self.gateway.clone();
        self.call(
            async move {
                match action {
                    HeroAction::Connect => gateway.connect().await,
                    HeroAction::Disconnect | HeroAction::Cancel => gateway.disconnect().await,
                }
            },
            |app, answer| {
                app.shell.borrow_mut().status.finish_action(answer);
                app.render();
            },
        );
    }

    /// Sends a profile or exit route pick; the pickers show the agent's answer.
    fn switch(self: &Rc<Self>, switch: Switch) {
        let sent = self.shell.borrow_mut().status.begin_switch(switch);
        self.render();
        let Some(switch) = sent else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move {
                match switch {
                    Switch::Profile(profile) => gateway.set_profile(profile).await,
                    Switch::Exit(exit) => gateway.set_exit(exit).await,
                }
            },
            |app, answer| {
                app.shell.borrow_mut().status.finish_switch(answer);
                app.render();
            },
        );
    }

    // Hubs

    fn show_hubs(self: &Rc<Self>) {
        self.shell.borrow_mut().show_hubs();
        self.render();
    }

    /// Starts a change to the hubs; one that can't start only redraws, so a moved radio button
    /// goes back.
    fn change_hub(self: &Rc<Self>, call: HubCall) {
        let sent = self.shell.borrow_mut().hubs.begin(call);
        self.send_hub(sent);
    }

    /// Sends a change the hubs model started; the status stream brings what it did. A failure
    /// shows on the hub's row, and as a toast on any other page.
    fn send_hub(self: &Rc<Self>, sent: Option<HubCall>) {
        self.render();
        let Some(call) = sent else {
            return;
        };
        let id = call.hub();
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.change_hub(call).await },
            move |app, answer| {
                let refused = answer.is_err();
                app.shell.borrow_mut().hubs.finish(answer);
                let error = {
                    let shell = app.shell.borrow();
                    let is_elsewhere = shell.page() != Page::Hubs;
                    shell
                        .hubs
                        .error_text(Some(id))
                        .filter(|_| refused && is_elsewhere)
                };
                if let Some(error) = error {
                    app.window.toasts.add_toast(adw::Toast::new(&error));
                }
                app.render();
            },
        );
    }

    fn show_rename_hub(self: &Rc<Self>, id: ProfileId) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            if !shell.hubs.can_act() {
                return;
            }
            shell.hubs.open_rename(id);
            let Some(rename) = shell.hubs.rename() else {
                return;
            };
            RenameHubDialog::new(rename, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().rename_hub = Some(dialog);
    }

    fn show_remove_hub(self: &Rc<Self>, id: ProfileId) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            if !shell.hubs.can_act() {
                return;
            }
            shell.open_remove_hub(id);
            let Some(remove) = shell.hubs.removing() else {
                return;
            };
            hubs_view::remove_dialog(remove, &self.events)
        };
        dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().remove_hub = Some((id, dialog));
    }

    /// Reads a list the page on screen shows.
    fn read(self: &Rc<Self>, read: Read) {
        let gateway = self.gateway.clone();
        match read {
            Read::Lan => {
                let Some(token) = self.shell.borrow_mut().lan.begin_refresh() else {
                    return;
                };
                self.render();
                self.call(
                    async move { Ok(gateway.read_lan(token).await) },
                    move |app, answer| {
                        // The read itself never fails, so this is one that never ran.
                        let answer = answer.unwrap_or_else(|failure| Err(failure).into());
                        app.shell.borrow_mut().lan.finish_refresh(token, answer);
                        app.render();
                    },
                );
            }
            Read::LocalServices => {
                if !self.shell.borrow_mut().local.begin_load() {
                    return;
                }
                self.render();
                self.call(
                    async move { gateway.list_local_services().await },
                    |app, answer| {
                        app.shell.borrow_mut().local.finish_load(answer);
                        app.render();
                    },
                );
            }
            Read::Rules => {
                if !self.shell.borrow_mut().rules.begin_load() {
                    return;
                }
                self.render();
                self.call(async move { gateway.list_rules().await }, |app, answer| {
                    let loaded = answer.is_ok();
                    app.shell.borrow_mut().rules.finish_load(answer);
                    app.render();
                    if loaded {
                        app.read_apps(true);
                    }
                });
            }
            Read::Admin(read) => self.read_admin(read),
        }
    }

    /// Reads a list the Admin page shows: the SSH agent's keys, or the server's peers, free
    /// addresses or audit log.
    fn read_admin(self: &Rc<Self>, read: AdminRead) {
        let gateway = self.gateway.clone();
        match read {
            AdminRead::Keys => {
                if !self.shell.borrow_mut().admin.begin_load_keys() {
                    return;
                }
                self.render();
                let ssh = self.ssh.clone();
                self.call(async move { Ok(ssh.list_keys().await) }, |app, answer| {
                    let keys = answer.unwrap_or(Err(SshAgentError::Broken));
                    app.shell.borrow_mut().admin.finish_load_keys(keys);
                    app.render();
                });
            }
            AdminRead::Peers => {
                if !self.shell.borrow_mut().admin.begin_load_peers() {
                    return;
                }
                self.call(async move { gateway.list_peers().await }, |app, answer| {
                    app.shell.borrow_mut().admin.finish_load_peers(answer);
                    app.render();
                });
            }
            AdminRead::Free => {
                self.call(
                    async move { gateway.list_free_addresses().await },
                    |app, answer| {
                        app.shell.borrow_mut().admin.finish_free(answer);
                        app.render();
                    },
                );
            }
            AdminRead::Services => {
                if !self.shell.borrow_mut().admin.begin_load_services() {
                    return;
                }
                self.call(
                    async move {
                        let (peers, services) = gateway.list_lan().await?;
                        let services = services.into_iter().map(|view| view.entry).collect();
                        Ok((peers, ServiceList { services }))
                    },
                    |app, answer| {
                        app.shell.borrow_mut().admin.finish_load_services(answer);
                        app.render();
                    },
                );
            }
            AdminRead::Settings => {
                let started = self.shell.borrow_mut().admin.begin_load_settings();
                self.render();
                if !started {
                    return;
                }
                self.call(
                    async move { gateway.get_server_settings().await },
                    |app, answer| {
                        app.shell.borrow_mut().admin.finish_load_settings(answer);
                        app.render();
                    },
                );
            }
            AdminRead::Audit => {
                let started = self.shell.borrow_mut().admin.begin_load_audit();
                self.render();
                if !started {
                    return;
                }
                self.call(
                    async move { gateway.get_audit_log(admin::AUDIT_LIMIT).await },
                    |app, answer| {
                        app.shell.borrow_mut().admin.finish_load_audit(answer);
                        app.render();
                    },
                );
            }
        }
    }

    /// Has the SSH agent sign `request` and sends it. `done` takes the answer on the main loop
    /// and returns an exported bundle to save, if there is one.
    fn run_admin(
        self: &Rc<Self>,
        request: Option<AdminRequest>,
        done: impl FnOnce(&mut AdminModel, AdminRequest, &AdminAnswer) -> Option<BundleFiles> + 'static,
    ) {
        self.render();
        let Some(request) = request else {
            return;
        };
        let gateway = self.gateway.clone();
        let ssh = self.ssh.clone();
        let sent = request.clone();
        self.call(
            async move { Ok(gateway.admin(&ssh, sent).await) },
            move |app, answer| {
                let answer = answer.unwrap_or_else(|failure| Err(AdminFailure::Call(failure)));
                let bundle = done(&mut app.shell.borrow_mut().admin, request, &answer);
                app.render();
                if let Some(bundle) = bundle {
                    app.save_bundle(bundle);
                }
                app.sync_bundle_code();
            },
        );
    }

    /// The name a revoke, an export or a change of names is about.
    fn peer_of(request: &AdminRequest) -> String {
        match &request.action {
            AdminAction::RevokePeer { name }
            | AdminAction::ExportBundle { name }
            | AdminAction::SetPeerNames { name, .. } => name.to_string(),
            _ => String::new(),
        }
    }

    /// Saves an exported bundle: a node's one file where the user picks, a phone's profiles
    /// into a folder, never over a file already there.
    fn save_bundle(self: &Rc<Self>, bundle: BundleFiles) {
        let window = self.window.window.clone();
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let saved = if bundle.is_single() {
                save_one_file(&window, &bundle).await
            } else {
                save_into_folder(&window, &bundle).await
            };
            if let Some(app) = app.upgrade() {
                app.shell
                    .borrow_mut()
                    .admin
                    .finish_save_bundle(&bundle.peer, saved);
                app.render();
            }
        });
    }

    /// Reads the LAN now and every 30 s while a LAN page shows or the tray lists the peers, and
    /// the LAN can be read; a page that opens while the reads run reads now.
    fn sync_lan_timer(self: &Rc<Self>) {
        let wants = self.shell.borrow().lan.wants_reads();
        let read_now = self.shell.borrow_mut().lan.take_read_now();
        let running = self.lan_timer.borrow().is_some();
        if wants && running && read_now {
            self.read(Read::Lan);
        }
        if wants && !running {
            let app = Rc::downgrade(self);
            let timer = glib::timeout_add_local(lan::REFRESH_INTERVAL, move || {
                let Some(app) = app.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                app.read(Read::Lan);
                glib::ControlFlow::Continue
            });
            *self.lan_timer.borrow_mut() = Some(timer);
            self.read(Read::Lan);
        } else if !wants && let Some(timer) = self.lan_timer.borrow_mut().take() {
            timer.remove();
        }
    }

    /// Asks for the peers' names once the hubs changed: Status shows this device's own, with no
    /// LAN page or tray that reads the lists.
    fn sync_names_read(self: &Rc<Self>) {
        let Some(read) = self.shell.borrow_mut().lan.take_names_read() else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.list_peer_names().await },
            move |app, answer| {
                app.shell.borrow_mut().lan.finish_names_read(read, answer);
                app.render();
            },
        );
    }

    /// Reads the saved services list once a LAN page shows it while off or in the Internet
    /// profile.
    fn sync_saved_read(self: &Rc<Self>) {
        if !self.shell.borrow().lan.wants_saved_read() {
            return;
        }
        let Some(token) = self.shell.borrow_mut().lan.begin_saved_read() else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.list_services().await },
            move |app, answer| {
                app.shell.borrow_mut().lan.finish_saved_read(token, answer);
                app.render();
            },
        );
    }

    /// Reads the running apps again every few seconds while the Rules view shows app rules, or
    /// the adapters page apps with adapters of their own.
    fn sync_apps_timer(self: &Rc<Self>) {
        let wants = {
            let shell = self.shell.borrow();
            match shell.page() {
                Page::Main => shell.view() == View::Rules && shell.rules.apps_note().is_some(),
                Page::Adapters => !shell.app_adapters.is_empty(),
                _ => false,
            }
        };
        let running = self.apps_timer.borrow().is_some();
        if wants && !running {
            let app = Rc::downgrade(self);
            let timer = glib::timeout_add_local(APPS_INTERVAL, move || {
                let Some(app) = app.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                app.read_apps(false);
                glib::ControlFlow::Continue
            });
            *self.apps_timer.borrow_mut() = Some(timer);
        } else if !wants && let Some(timer) = self.apps_timer.borrow_mut().take() {
            timer.remove();
        }
    }

    /// Reads the menu's apps and the running programs off the main loop; with `sync`, also brings
    /// the wrapper entries in step with the rules shown and the apps with adapters of their own.
    fn read_apps(self: &Rc<Self>, sync: bool) {
        if self.apps_reading.replace(true) {
            // A sync asked for meanwhile runs once this read is back.
            if sync {
                self.apps_resync.set(true);
            }
            return;
        }
        let held = if sync {
            self.shell.borrow().held_apps()
        } else {
            None
        };
        self.call(
            async move {
                tokio::task::spawn_blocking(move || {
                    apps::read_catalog(
                        &Places::from_env(),
                        std::path::Path::new(PROC),
                        held.as_ref(),
                    )
                })
                .await
                .map_err(|_| CallFailure::Fault)
            },
            move |app, answer| {
                app.apps_reading.set(false);
                if let Ok(mut catalog) = answer {
                    let mut shell = app.shell.borrow_mut();
                    if !sync {
                        catalog.unwrappable = std::mem::take(&mut shell.apps.unwrappable);
                        catalog.wrapper_error = shell.apps.wrapper_error.take();
                    }
                    shell.apps = catalog;
                    let skip = Self::picker_skip();
                    let choices =
                        picker::choices(&shell.apps.entries, &shell.apps.processes, &skip);
                    let shell = &mut *shell;
                    let open = shell.rules.picker_mut().or(shell.app_adapters.picker_mut());
                    if let Some(picker) = open
                        && picker.is_loading()
                    {
                        picker.set_choices(choices);
                    }
                }
                app.render();
                if app.apps_resync.take() {
                    app.read_apps(true);
                }
            },
        );
    }

    /// The programs the picker leaves out of the running apps: shells, and this app.
    fn picker_skip() -> Vec<std::path::PathBuf> {
        let mut skip = std::fs::read_to_string("/etc/shells")
            .map(|text| picker::shells(&text))
            .unwrap_or_default();
        skip.extend(std::env::current_exe().ok());
        skip
    }

    /// Reads NetworkManager's adapter names when a present adapter has none yet.
    fn read_adapter_names(self: &Rc<Self>) {
        let wants = {
            let shell = self.shell.borrow();
            shell
                .adapter_names
                .wants_reload(shell.adapters.adapters(), std::time::Instant::now())
        };
        if !wants || self.names_reading.replace(true) {
            return;
        }
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let names = network_names::read().await;
            if let Some(app) = app.upgrade() {
                app.names_reading.set(false);
                app.shell
                    .borrow_mut()
                    .adapter_names
                    .replace(names, std::time::Instant::now());
                app.render();
            }
        });
    }

    /// Opens the adapters page, whose apps' rows need the running programs.
    fn show_adapters(self: &Rc<Self>) {
        self.shell.borrow_mut().show_adapters();
        self.render();
        self.read_apps(false);
    }

    /// Asks the agent once per stream whether it knows adapters for apps.
    fn check_app_adapters(self: &Rc<Self>) {
        if !self.shell.borrow_mut().app_adapters.begin_check() {
            return;
        }
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.knows_app_adapters().await },
            |app, answer| {
                app.shell.borrow_mut().app_adapters.finish_check(answer);
                app.render();
            },
        );
    }

    fn copy_address(&self) {
        let Some(address) = self.shell.borrow().status.address() else {
            return;
        };
        self.copy(&address.to_string(), strings::ADDRESS_COPIED);
    }

    fn copy(&self, text: &str, toast: &str) {
        self.window.window.clipboard().set_text(text);
        self.window.toasts.add_toast(adw::Toast::new(toast));
    }

    /// Opens a web service in the browser; a link nothing opens says so.
    fn open_link(&self, link: &str) {
        let toasts = self.window.toasts.clone();
        let failed = strings::open_failed(link);
        gtk::UriLauncher::new(link).launch(
            Some(&self.window.window),
            gio::Cancellable::NONE,
            move |result| {
                if result.is_err() {
                    toasts.add_toast(adw::Toast::new(&failed));
                }
            },
        );
    }

    // What the views and dialogs ask for

    fn act(self: &Rc<Self>, intent: Intent) {
        match intent {
            Intent::Connect => self.hero(),
            Intent::Switch(switch) => self.switch(switch),
            Intent::ShowHubs => self.show_hubs(),
            Intent::AddHub => {
                self.shell.borrow_mut().show_add_hub();
                self.render();
            }
            Intent::ChangeHub(call) => self.change_hub(call),
            Intent::CopyHubAddress(address) => self.copy(&address, strings::ADDRESS_COPIED),
            Intent::RenameHub(id) => self.show_rename_hub(id),
            Intent::HubNameInput(name) => {
                self.shell.borrow_mut().hubs.set_rename_input(&name);
                self.render();
            }
            Intent::SaveHubName => {
                let call = self.shell.borrow_mut().hubs.begin_rename();
                self.send_hub(call);
            }
            Intent::AskRemoveHub(id) => self.show_remove_hub(id),
            Intent::RemoveHub(id) => {
                let call = self.shell.borrow_mut().hubs.begin_remove(id);
                self.send_hub(call);
            }
            Intent::ShowExitDialog => self.show_exit_dialog(),
            Intent::ChooseExit(exit) => {
                if let Some(picker) = &mut self.shell.borrow_mut().exit_picker {
                    picker.chosen = exit;
                }
                self.render();
            }
            Intent::UseExit => self.use_exit(),
            Intent::ShowAddressDialog => self.show_address_dialog(),
            Intent::AddressInput(text) => {
                if let Some(change) = &mut self.shell.borrow_mut().address_change {
                    change.set_input(&text);
                }
                self.render();
            }
            Intent::ChangeAddress => self.change_address(),
            Intent::Read(read) => self.read(read),
            Intent::PeerQuery(query) => {
                self.shell.borrow_mut().lan.query = query;
                self.render();
            }
            Intent::ShowAllServices(all) => {
                self.shell.borrow_mut().lan.filter = if all {
                    ServiceFilter::All
                } else {
                    ServiceFilter::Reachable
                };
                self.render();
            }
            Intent::OpenPeer(key) => {
                self.shell.borrow_mut().open_peer(&key);
                self.render();
            }
            Intent::CopyAddress(address) => self.copy(&address, strings::ADDRESS_COPIED),
            Intent::CopyName(name) => self.copy(&name, strings::NAME_COPIED),
            Intent::ServiceAction(row) => match row.action {
                ServiceAction::Copy => self.act(Intent::CopyService(row)),
                ServiceAction::Open => self.act(Intent::OpenService(row)),
                ServiceAction::CheckAgain => self.read(Read::Lan),
                ServiceAction::None => {}
            },
            Intent::CopyService(row) => {
                self.copy(&row.endpoint, &strings::copied_endpoint(&row.endpoint));
            }
            Intent::OpenService(row) => {
                if let Some(link) = &row.link {
                    self.open_link(link);
                }
            }
            Intent::ShowLocalServices => {
                let read = self.shell.borrow_mut().show_local_services();
                self.render();
                if let Some(read) = read {
                    self.read(read);
                }
            }
            Intent::SetAnnounced(index, announced) => {
                let list = self
                    .shell
                    .borrow_mut()
                    .local
                    .begin_set_announced(index, announced);
                self.save_local(list);
            }
            Intent::RemoveService(index) => {
                let list = self.shell.borrow_mut().local.begin_remove(index);
                self.save_local(list);
            }
            Intent::EditService(index) => self.show_service_dialog(index),
            Intent::ServiceName(name) => self.edit_service(|editor| editor.set_name(&name)),
            Intent::ServiceProtocol(protocol) => {
                self.edit_service(|editor| editor.set_protocol(protocol));
            }
            Intent::ServicePort(port) => self.edit_service(|editor| editor.set_port(&port)),
            Intent::ServiceLevel(level) => self.edit_service(|editor| editor.set_level(level)),
            Intent::SetServiceLevel(row, choice) => {
                let changes = self.shell.borrow_mut().lan.begin_set_level(&row, choice);
                self.set_service_levels(changes);
            }
            Intent::SetServiceHubOnly(row, hub_only) => {
                let changes = self
                    .shell
                    .borrow_mut()
                    .lan
                    .begin_set_hub_only(&row, hub_only);
                self.set_service_levels(changes);
            }
            Intent::ShowServicesView => {
                if self.shell.borrow().is_switcher_visible() {
                    self.window
                        .views
                        .set_visible_child_name(View::Services.key());
                }
            }
            Intent::ShowAdapters => self.show_adapters(),
            Intent::SetAdapterRule(id, choice) => {
                let change = self.shell.borrow_mut().adapters.begin_set_rule(&id, choice);
                self.change_adapters(change);
            }
            Intent::MoveAdapter(id, up) => {
                let change = self.shell.borrow_mut().adapters.begin_move(&id, up);
                self.change_adapters(change);
            }
            Intent::CopyCommand(command) => self.copy(&command, strings::COMMAND_COPIED),
            Intent::ShowAppPicker => self.show_app_picker(),
            Intent::AppQuery(query) => self.edit_picker(|picker| picker.set_query(&query)),
            Intent::ChooseApp(id) => self.edit_picker(|picker| picker.choose(&id)),
            Intent::AppList(list) => self.edit_picker(|picker| picker.set_list(list)),
            Intent::AppThrough(index) => self.edit_picker(|picker| picker.set_through(index)),
            Intent::BrowseApp => self.browse_app(),
            Intent::AddApp => {
                let change = self.shell.borrow_mut().rules.begin_add_app();
                self.change_rules(change);
            }
            Intent::SaveService if self.dialogs.borrow().admin_service.is_some() => {
                let request = self.shell.borrow_mut().admin.begin_save_service();
                self.run_admin(request, |admin, _, answer| {
                    admin.finish_services_change(answer);
                    None
                });
            }
            Intent::SaveService => {
                let list = self.shell.borrow_mut().local.begin_save_editor();
                if list.is_some() {
                    self.save_local(list);
                }
            }
            Intent::EditRules => {
                if self.shell.borrow().is_switcher_visible() {
                    self.window.views.set_visible_child_name(View::Rules.key());
                }
            }
            Intent::RuleFilter(filter) => {
                self.shell.borrow_mut().rules.filter = filter;
                self.render();
            }
            Intent::EditRule(rule) => self.show_rule_dialog(rule),
            Intent::RuleValue(value) => self.edit_rule(|editor| editor.set_value(&value)),
            Intent::RuleMatch(choice) => self.edit_rule(|editor| editor.set_domain_match(choice)),
            Intent::RuleList(list) => self.edit_rule(|editor| editor.set_list(list)),
            Intent::RuleThrough(index) => self.edit_rule(|editor| editor.set_through(index)),
            Intent::SaveRule => {
                let change = self.shell.borrow_mut().rules.begin_save_editor();
                self.change_rules(change);
            }
            Intent::MoveRule(rule) => {
                let change = self.shell.borrow_mut().rules.begin_move(&rule);
                self.change_rules(change);
            }
            Intent::RemoveRule(rule) => {
                let change = self.shell.borrow_mut().rules.begin_remove(&rule);
                self.change_rules(change);
            }
            Intent::ConfirmImport => {
                let change = self.shell.borrow_mut().rules.begin_import();
                self.change_rules(change);
            }
            Intent::ShowDiagnostics => {
                self.shell.borrow_mut().show_diagnostics();
                self.render();
            }
            Intent::ExportDiagnostics => self.export_diagnostics(),
            Intent::SetLocalNetwork(on) => self.set_local_network(on),
            Intent::SetAutoUpdate(enabled) => self.set_auto_update(enabled),
            Intent::CheckForUpdates => self.check_for_updates(),
            Intent::DialogClosed(kind) => self.dialog_closed(kind),
            other => self.act_app_adapters(other),
        }
    }

    /// What Adapters for Apps and its dialog ask for.
    fn act_app_adapters(self: &Rc<Self>, intent: Intent) {
        match intent {
            Intent::ShowAppAdaptersPicker => {
                {
                    let mut shell = self.shell.borrow_mut();
                    let ruled = shell.rules.app_ids();
                    shell.app_adapters.open_picker(ruled);
                }
                self.show_app_adapters_dialog();
                self.read_apps(false);
            }
            Intent::EditAppAdapters(app) => {
                {
                    let mut shell = self.shell.borrow_mut();
                    let name = shell.apps.look(&app).name;
                    shell.app_adapters.open_order(&app, &name);
                }
                self.show_app_adapters_dialog();
            }
            Intent::ChooseAppAdapters => {
                self.edit_app_adapters(|model, _| model.choose_adapters());
            }
            Intent::BackToApps => self.edit_app_adapters(|model, _| model.back_to_picker()),
            Intent::AddAppAdapter(id) => {
                self.edit_app_adapters(|model, names| model.add_adapter(&id, names));
            }
            Intent::RemoveAppAdapter(id) => {
                self.edit_app_adapters(|model, names| model.remove_adapter(&id, names));
            }
            Intent::MoveAppAdapter(id, up) => {
                self.edit_app_adapters(|model, names| model.move_adapter(&id, up, names));
            }
            Intent::SaveAppAdapters => {
                let change = {
                    let shell = &mut *self.shell.borrow_mut();
                    shell.app_adapters.begin_save(&shell.adapter_names)
                };
                self.change_app_adapters(change);
            }
            Intent::ClearAppAdapters(app) => {
                let change = {
                    let shell = &mut *self.shell.borrow_mut();
                    let name = shell.apps.look(&app).name;
                    shell.app_adapters.begin_clear(&app, &name)
                };
                self.change_app_adapters(change);
            }
            other => self.act_admin(other),
        }
    }

    fn act_admin(self: &Rc<Self>, intent: Intent) {
        match intent {
            Intent::AdminSection(section) => {
                self.shell.borrow_mut().admin.open_section(section);
                self.render();
            }
            Intent::AdminSelectKey(index) => {
                self.shell.borrow_mut().admin.select_key(index);
                self.render();
            }
            Intent::AdminUnlock => {
                let request = self.shell.borrow_mut().admin.begin_unlock();
                self.run_admin(request, |admin, request, answer| {
                    admin.finish_unlock(request.key, answer);
                    None
                });
            }
            Intent::AdminLock => {
                self.shell.borrow_mut().admin.lock();
                self.render();
            }
            Intent::AdminAddPeer => self.show_add_peer_dialog(),
            Intent::AdminPeerName(name) => self.edit_add_form(|form| form.set_name(&name)),
            Intent::AdminPeerKind(kind) => self.edit_add_form(|form| form.set_kind(kind)),
            Intent::AdminPeerHost(host) => self.edit_add_form(|form| form.host.set_input(&host)),
            Intent::AdminPeerSubnets(subnets) => {
                self.edit_add_form(|form| form.set_subnets(&subnets));
            }
            Intent::AdminAdd => {
                let request = self.shell.borrow_mut().admin.begin_add();
                self.run_admin(request, |admin, _, answer| {
                    admin.finish_add(answer);
                    None
                });
            }
            Intent::AdminMovePeer(name) => self.show_move_dialog(&name),
            Intent::AdminMoveHost(host) => {
                if let Some(form) = &mut self.shell.borrow_mut().admin.move_form {
                    form.host.set_input(&host);
                }
                self.render();
            }
            Intent::AdminMove => {
                let request = self.shell.borrow_mut().admin.begin_move();
                self.run_admin(request, |admin, _, answer| {
                    admin.finish_move(answer);
                    None
                });
            }
            Intent::AdminShowNames(name) => self.show_names_dialog(&name),
            Intent::AdminNameInput(input) => self.edit_names(|form| form.set_input(&input)),
            Intent::AdminAddName => self.add_name(),
            Intent::AdminRemoveName(name) => self.edit_names(|form| form.remove(&name)),
            Intent::AdminSaveNames => {
                let request = self.shell.borrow_mut().admin.begin_save_names();
                self.run_admin(request, |admin, request, answer| {
                    admin.finish_save_names(&Self::peer_of(&request), answer);
                    None
                });
            }
            Intent::AdminAskRevoke(name) => self.show_revoke_dialog(&name),
            Intent::AdminRevoke(name) => {
                let request = self.shell.borrow_mut().admin.begin_revoke(&name);
                self.run_admin(request, |admin, request, answer| {
                    admin.finish_revoke(&Self::peer_of(&request), answer);
                    None
                });
            }
            Intent::AdminSaveBundle(name) => self.export_bundle(&name),
            Intent::AdminShowCode(name) => self.show_bundle_code(&name),
            Intent::AdminSaveAdded => {
                let added = self.shell.borrow().admin.added().map(str::to_owned);
                if let Some(name) = added {
                    self.export_bundle(&name);
                }
            }
            Intent::AdminDismissAdded => {
                self.shell.borrow_mut().admin.dismiss_added();
                self.render();
            }
            other => self.act_admin_areas(other),
        }
    }

    /// What admin's Services and Server Settings areas ask for.
    fn act_admin_areas(self: &Rc<Self>, intent: Intent) {
        match intent {
            Intent::AdminOpenPeerServices(name) => {
                self.shell.borrow_mut().admin.open_peer_services(&name);
                self.render();
            }
            Intent::AdminEditService(index) => self.show_admin_service_dialog(index),
            Intent::AdminRemoveService(index) => {
                let request = self.shell.borrow_mut().admin.begin_remove_service(index);
                self.run_admin(request, |admin, _, answer| {
                    admin.finish_services_change(answer);
                    None
                });
            }
            Intent::AdminShowSni => self.show_sni_dialog(),
            Intent::AdminSniInput(input) => {
                if let Some(form) = &mut self.shell.borrow_mut().admin.settings.sni_form {
                    form.set_input(&input);
                }
                self.render();
            }
            Intent::AdminChangeSni => {
                let request = self.shell.borrow_mut().admin.begin_change_sni();
                self.run_settings_change(request);
            }
            Intent::AdminShowCdn => self.show_cdn_dialog(),
            Intent::AdminCdnDomain(domain) => self.edit_cdn_form(|form| form.set_domain(&domain)),
            Intent::AdminCdnPort(port) => self.edit_cdn_form(|form| form.set_port(port)),
            Intent::AdminCdnEdge(edge) => self.edit_cdn_form(|form| form.set_edge(&edge)),
            Intent::AdminSetCdn => {
                let request = self.shell.borrow_mut().admin.begin_set_cdn();
                self.run_settings_change(request);
            }
            Intent::AdminAskTurnOffCdn => self.show_turn_off_dialog(),
            Intent::AdminTurnOffCdn => {
                let request = self.shell.borrow_mut().admin.begin_turn_off_cdn();
                self.run_settings_change(request);
            }
            Intent::AdminCopyRootStep => {
                let shell = self.shell.borrow();
                let step = shell.admin.settings.root_step().map(str::to_owned);
                drop(shell);
                if let Some(step) = step {
                    self.copy(&step, strings::ADMIN_COMMAND_COPIED);
                }
            }
            Intent::AdminDismissRootStep => {
                self.shell.borrow_mut().admin.settings.dismiss_root_step();
                self.render();
            }
            _ => {}
        }
    }

    fn run_settings_change(self: &Rc<Self>, request: Option<AdminRequest>) {
        self.run_admin(request, |admin, _, answer| {
            admin.finish_settings_change(answer);
            None
        });
    }

    fn show_admin_service_dialog(self: &Rc<Self>, index: Option<usize>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.open_service_editor(index);
            let Some(editor) = shell.admin.services.editor() else {
                return;
            };
            ServiceDialog::new(editor, DialogKind::AdminService, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().admin_service = Some(dialog);
    }

    fn show_sni_dialog(self: &Rc<Self>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.open_sni();
            let settings = &shell.admin.settings;
            let Some(form) = &settings.sni_form else {
                return;
            };
            SniDialog::new(form, settings.sni_impact(), &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().sni = Some(dialog);
    }

    fn show_cdn_dialog(self: &Rc<Self>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.open_cdn();
            let Some(form) = &shell.admin.settings.cdn_form else {
                return;
            };
            CdnDialog::new(form, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().cdn = Some(dialog);
    }

    fn edit_cdn_form(self: &Rc<Self>, change: impl FnOnce(&mut CdnForm)) {
        if let Some(form) = &mut self.shell.borrow_mut().admin.settings.cdn_form {
            change(form);
        }
        self.render();
    }

    fn show_turn_off_dialog(self: &Rc<Self>) {
        {
            let mut shell = self.shell.borrow_mut();
            shell.admin.ask_turn_off_cdn();
            if !shell.admin.settings.is_turning_off() {
                return;
            }
        }
        let dialog = admin_dialogs::turn_off_dialog(&self.events);
        dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().turn_off = Some(dialog);
    }

    fn export_bundle(self: &Rc<Self>, name: &str) {
        let request = self.shell.borrow_mut().admin.begin_export(name);
        self.run_admin(request, |admin, request, answer| {
            admin.finish_export(&Self::peer_of(&request), answer)
        });
    }

    /// Exports a GrouPN phone's bundle and shows it as a code until Done or two minutes.
    fn show_bundle_code(self: &Rc<Self>, name: &str) {
        let request = self.shell.borrow_mut().admin.begin_export(name);
        self.run_admin(request, |admin, request, answer| {
            admin.finish_show_code(&Self::peer_of(&request), answer);
            None
        });
    }

    /// Opens the code dialog once the model has a code, and closes it after two minutes.
    fn sync_bundle_code(self: &Rc<Self>) {
        let code = self.shell.borrow().admin.code().cloned();
        let Some(code) = code else {
            return;
        };
        if self.dialogs.borrow().bundle_code.is_some() {
            return;
        }
        let dialog = dialogs::bundle_code_dialog(&code, &self.events);
        dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().bundle_code = Some(dialog.clone());
        glib::timeout_add_local_once(BundleCode::SHOWN_FOR, move || {
            dialog.close();
        });
    }

    fn show_add_peer_dialog(self: &Rc<Self>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.open_add();
            let Some(form) = &shell.admin.add_form else {
                return;
            };
            AddPeerDialog::new(form, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().add_peer = Some(dialog);
        self.render();
    }

    fn edit_add_form(self: &Rc<Self>, change: impl FnOnce(&mut AddPeerForm)) {
        if let Some(form) = &mut self.shell.borrow_mut().admin.add_form {
            change(form);
        }
        self.render();
    }

    fn show_move_dialog(self: &Rc<Self>, name: &str) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.open_move(name);
            let Some(form) = &shell.admin.move_form else {
                return;
            };
            MoveDialog::new(form, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().move_peer = Some(dialog);
        self.render();
    }

    fn show_names_dialog(self: &Rc<Self>, name: &str) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.open_names(name);
            let Some(form) = &shell.admin.names_form else {
                return;
            };
            NamesDialog::new(name, form, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().names = Some(dialog);
        self.render();
    }

    fn edit_names(self: &Rc<Self>, change: impl FnOnce(&mut NamesForm)) {
        if let Some(form) = &mut self.shell.borrow_mut().admin.names_form {
            change(form);
        }
        self.render();
    }

    /// Adds the typed name; the focus stays in the field for the next one.
    fn add_name(self: &Rc<Self>) {
        let mut added = None;
        self.edit_names(|form| {
            form.add();
            added = form.take_announcement();
        });
        if let Some(dialog) = &self.dialogs.borrow().names {
            dialog.focus_field();
            if let Some(added) = added {
                dialog.announce(&added);
            }
        }
    }

    fn show_revoke_dialog(self: &Rc<Self>, name: &str) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            shell.admin.ask_revoke(name);
            let Some(row) = shell.admin.revoking() else {
                return;
            };
            dialogs::revoke_dialog(row, &self.events)
        };
        dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().revoke = Some(dialog);
    }

    fn show_exit_dialog(self: &Rc<Self>) {
        let picker = {
            let mut shell = self.shell.borrow_mut();
            if !shell.status.can_switch() {
                return;
            }
            let picker = shell.status.exit_picker();
            shell.exit_picker = Some(picker.clone());
            picker
        };
        let dialog = ExitDialog::new(&picker, &self.events);
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().exit = Some(dialog);
    }

    fn use_exit(self: &Rc<Self>) {
        let chosen = self
            .shell
            .borrow_mut()
            .exit_picker
            .take()
            .filter(|picker| picker.can_use())
            .map(|picker| picker.chosen);
        self.render();
        if let Some(exit) = chosen {
            self.switch(Switch::Exit(exit));
        }
    }

    fn show_address_dialog(self: &Rc<Self>) {
        let change = {
            let mut shell = self.shell.borrow_mut();
            let Some(change) = shell.status.address_change() else {
                return;
            };
            shell.address_change = Some(change.clone());
            change
        };
        let dialog = AddressDialog::new(&change, &self.events);
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().address = Some(dialog);
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.list_free_addresses().await },
            |app, answer| {
                if let Some(change) = &mut app.shell.borrow_mut().address_change {
                    change.finish_load(answer);
                }
                app.render();
            },
        );
    }

    fn change_address(self: &Rc<Self>) {
        let host = self
            .shell
            .borrow_mut()
            .address_change
            .as_mut()
            .and_then(|change| change.begin_change());
        self.render();
        let Some(host) = host else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.request_address(host).await },
            |app, answer| {
                let mut shell = app.shell.borrow_mut();
                let moved = shell
                    .address_change
                    .as_mut()
                    .is_some_and(|change| change.finish_change(answer));
                if moved {
                    shell.address_change = None;
                }
                drop(shell);
                app.render();
            },
        );
    }

    fn show_service_dialog(self: &Rc<Self>, index: Option<usize>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            if !shell.local.can_edit() || (index.is_none() && !shell.local.can_add()) {
                return;
            }
            shell.local.open_editor(index);
            let Some(editor) = shell.local.editor() else {
                return;
            };
            ServiceDialog::new(editor, DialogKind::Service, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().service = Some(dialog);
    }

    /// Changes the open service dialog's editor: admin's when its dialog is open, else This
    /// Device's.
    fn edit_service(self: &Rc<Self>, change: impl FnOnce(&mut LocalServiceEditor)) {
        let admin = self.dialogs.borrow().admin_service.is_some();
        let mut shell = self.shell.borrow_mut();
        let editor = if admin {
            shell.admin.services.editor_mut()
        } else {
            shell.local.editor_mut()
        };
        if let Some(editor) = editor {
            change(editor);
        }
        drop(shell);
        self.render();
    }

    /// Saves this device's whole list; a dropped change still redraws, so a moved switch goes
    /// back.
    fn save_local(self: &Rc<Self>, list: Option<Vec<LocalService>>) {
        self.render();
        let Some(list) = list else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.set_local_services(list).await },
            |app, answer| {
                app.shell.borrow_mut().local.finish_save(answer);
                app.render();
            },
        );
    }

    fn dialog_closed(self: &Rc<Self>, kind: DialogKind) {
        let mut dialogs = self.dialogs.borrow_mut();
        let mut shell = self.shell.borrow_mut();
        let mut hub = None;
        let mut app = None;
        let mut peer = None;
        match kind {
            DialogKind::RenameHub => {
                hub = dialogs.rename_hub.take().map(|dialog| dialog.hub);
                shell.hubs.close_dialogs();
            }
            DialogKind::RemoveHub => {
                hub = dialogs.remove_hub.take().map(|(id, _)| id);
                shell.hubs.close_dialogs();
            }
            DialogKind::Exit => {
                dialogs.exit = None;
                shell.exit_picker = None;
            }
            DialogKind::Address => {
                dialogs.address = None;
                shell.address_change = None;
            }
            DialogKind::Service => {
                dialogs.service = None;
                shell.local.close_editor();
            }
            DialogKind::Rule => {
                dialogs.rule = None;
                shell.rules.close_editor();
            }
            DialogKind::RuleImport => {
                dialogs.rule_import = None;
                shell.rules.close_preview();
            }
            DialogKind::AddPeer => {
                dialogs.add_peer = None;
                shell.admin.add_form = None;
            }
            DialogKind::MovePeer => {
                dialogs.move_peer = None;
                shell.admin.move_form = None;
            }
            DialogKind::PeerNames => {
                peer = dialogs.names.take().map(|dialog| dialog.peer);
                shell.admin.names_form = None;
            }
            DialogKind::Revoke => {
                dialogs.revoke = None;
                shell.admin.close_revoke();
            }
            DialogKind::AdminService => {
                dialogs.admin_service = None;
                shell.admin.services.close_editor();
            }
            DialogKind::Sni => {
                dialogs.sni = None;
                shell.admin.settings.sni_form = None;
            }
            DialogKind::Cdn => {
                dialogs.cdn = None;
                shell.admin.settings.cdn_form = None;
            }
            DialogKind::TurnOffCdn => {
                dialogs.turn_off = None;
                shell.admin.settings.close_turn_off();
            }
            DialogKind::AppPicker => {
                dialogs.app_picker = None;
                shell.rules.close_picker();
            }
            DialogKind::AppAdapters => {
                app = dialogs
                    .app_adapters
                    .take()
                    .and_then(|dialog| dialog.app.take());
                shell.app_adapters.close_dialog();
            }
            DialogKind::BundleCode => {
                dialogs.bundle_code = None;
                shell.admin.hide_code();
            }
            DialogKind::Preferences => {
                dialogs.preferences = None;
                shell.preferences = None;
                shell.local_network.clear_error();
                for timer in [&self.updates_timer, &self.check_timer] {
                    if let Some(timer) = timer.borrow_mut().take() {
                        timer.remove();
                    }
                }
            }
        }
        drop(shell);
        drop(dialogs);
        self.render();
        // The row may have been drawn again while its dialog was open, so the menu button that
        // opened it takes focus by its hub.
        if let Some(hub) = hub {
            self.window.hubs.focus_menu(hub);
        }
        if let Some(peer) = peer {
            self.window.admin.focus_peer(&peer);
        }
        if let Some(app) = app {
            if self.shell.borrow().page() == Page::Adapters {
                self.window.adapters.apps.focus_app(&app);
            } else {
                self.window.rules.focus_app(&app);
            }
        }
    }

    // Routing rules

    fn show_rule_dialog(self: &Rc<Self>, rule: Option<RoutingRule>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            if !shell.rules.can_edit() {
                return;
            }
            shell.rules.open_editor(rule.as_ref());
            let Some(editor) = shell.rules.editor() else {
                return;
            };
            RuleDialog::new(editor, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().rule = Some(dialog);
    }

    fn edit_rule(self: &Rc<Self>, change: impl FnOnce(&mut RuleEditor)) {
        if let Some(editor) = self.shell.borrow_mut().rules.editor_mut() {
            change(editor);
        }
        self.render();
    }

    /// Sends a change to the lists; the agent's answer and the lists read after it come back
    /// together.
    fn change_rules(self: &Rc<Self>, change: Option<RuleChange>) {
        self.render();
        let Some(change) = change else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { Ok(gateway.change_rules(change).await) },
            |app, answer| {
                let answer = answer.unwrap_or_else(|failure| ChangeAnswer {
                    change: Err(failure),
                    lists: None,
                });
                let kept = app.shell.borrow_mut().rules.finish_change(answer);
                app.render();
                if kept {
                    app.read_apps(true);
                }
            },
        );
    }

    // App rules and the picker

    fn show_app_picker(self: &Rc<Self>) {
        let dialog = {
            let mut shell = self.shell.borrow_mut();
            if !shell.rules.can_edit() {
                return;
            }
            shell.rules.open_picker();
            let Some(picker) = shell.rules.picker() else {
                return;
            };
            AppPickerDialog::new(picker, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().app_picker = Some(dialog);
        self.read_apps(false);
    }

    /// Changes the open app picker: the rule's, or the one an app's own adapters start with.
    fn edit_picker(self: &Rc<Self>, change: impl FnOnce(&mut AppPicker)) {
        {
            let shell = &mut *self.shell.borrow_mut();
            let open = shell.rules.picker_mut().or(shell.app_adapters.picker_mut());
            if let Some(picker) = open {
                change(picker);
            }
        }
        self.render();
    }

    fn show_app_adapters_dialog(self: &Rc<Self>) {
        let dialog = {
            let shell = self.shell.borrow();
            if !shell.app_adapters.is_dialog_open() {
                return;
            }
            AppAdaptersDialog::new(&shell.app_adapters, &shell.adapter_names, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().app_adapters = Some(dialog);
    }

    fn edit_app_adapters(
        self: &Rc<Self>,
        change: impl FnOnce(&mut AppAdaptersModel, &AdapterNames),
    ) {
        {
            let shell = &mut *self.shell.borrow_mut();
            change(&mut shell.app_adapters, &shell.adapter_names);
        }
        self.render();
    }

    /// Sends a change to an app's own adapters; the page follows the agent's next status.
    fn change_app_adapters(self: &Rc<Self>, change: Option<AppAdaptersChange>) {
        self.render();
        let Some(change) = change else {
            return;
        };
        let gateway = self.gateway.clone();
        let call = change.call.clone();
        self.call(
            async move { gateway.change_app_adapters(call).await },
            move |app, answer| {
                app.shell.borrow_mut().app_adapters.finish(change, answer);
                app.render();
            },
        );
    }

    /// Browse…: a program or a `.desktop` file, which becomes the choice.
    fn browse_app(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title(strings::APP_BROWSE_TITLE)
            .modal(true)
            .build();
        let parent = self.window.window.clone();
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // An error here means the dialog was dismissed.
            let Ok(file) = dialog.open_future(Some(&parent)).await else {
                return;
            };
            let Some(app) = app.upgrade() else {
                return;
            };
            let picked = file
                .path()
                .ok_or_else(|| strings::APP_NOT_A_PROGRAM.to_owned())
                .and_then(|path| picker::browsed(&path, &Places::from_env()));
            app.edit_picker(|picker| picker.take_browsed(picked));
        });
    }

    // Service levels and adapters

    /// Sends the changes a pick in a service's access menu makes, in order.
    fn set_service_levels(self: &Rc<Self>, changes: Option<Vec<ServiceLevelChange>>) {
        self.render();
        let Some(changes) = changes else {
            return;
        };
        let several = changes.len() > 1;
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.set_service_levels(changes).await },
            move |app, answer| {
                let refused = answer.is_err();
                app.shell.borrow_mut().lan.finish_set_level(answer);
                if refused {
                    let error = app.shell.borrow().lan.level_error().map(str::to_owned);
                    if let Some(error) = error {
                        app.window.toasts.add_toast(adw::Toast::new(&error));
                        app.window
                            .window
                            .announce(&error, gtk::AccessibleAnnouncementPriority::Medium);
                    }
                } else {
                    let changed = app.shell.borrow().lan.level_changed().map(str::to_owned);
                    if let Some(changed) = changed {
                        app.window
                            .window
                            .announce(&changed, gtk::AccessibleAnnouncementPriority::Medium);
                    }
                }
                app.render();
                // The first of two changes may have gone through when the second was refused.
                if !refused || several {
                    app.read(Read::Lan);
                }
            },
        );
    }

    /// Sends an adapter rule change; the page follows the agent's next status. A failure shows
    /// on the page and is said aloud.
    fn change_adapters(self: &Rc<Self>, change: Option<AdapterChange>) {
        self.render();
        let Some(change) = change else {
            return;
        };
        let gateway = self.gateway.clone();
        let sent = change.clone();
        self.call(
            async move { gateway.change_adapters(&sent).await },
            move |app, answer| {
                let error = {
                    let mut shell = app.shell.borrow_mut();
                    let shell = &mut *shell;
                    shell.adapters.finish(change, answer, &shell.adapter_names);
                    shell.adapters.error().map(str::to_owned)
                };
                if let Some(error) = &error {
                    app.window
                        .window
                        .announce(error, gtk::AccessibleAnnouncementPriority::Medium);
                }
                app.render();
            },
        );
    }

    /// The open and save dialogs' filters: rules files first, then every file.
    fn rules_filters() -> (gio::ListStore, gtk::FileFilter) {
        let rules = gtk::FileFilter::new();
        rules.set_name(Some(&strings::rules_file_type()));
        rules.add_suffix("txt");
        let all = gtk::FileFilter::new();
        all.set_name(Some(strings::ALL_FILES));
        all.add_pattern("*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&rules);
        filters.append(&all);
        (filters, rules)
    }

    fn choose_rules_file(self: &Rc<Self>) {
        if !self.shell.borrow().rules.can_edit() {
            return;
        }
        let (filters, rules) = Self::rules_filters();
        let dialog = gtk::FileDialog::builder()
            .title(strings::IMPORT_RULES_MENU.trim_end_matches('…'))
            .modal(true)
            .filters(&filters)
            .default_filter(&rules)
            .build();
        let window = self.window.window.clone();
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // An error here means the dialog was dismissed.
            let Ok(file) = dialog.open_future(Some(&window)).await else {
                return;
            };
            if let Some(app) = app.upgrade() {
                app.preview_rules_file(file);
            }
        });
    }

    /// Reads a picked rules file and asks the agent for a dry run, which the preview shows.
    fn preview_rules_file(self: &Rc<Self>, file: gio::File) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let name = file
                .basename()
                .map(|name| name.display().to_string())
                .unwrap_or_default();
            let content = file
                .load_contents_future()
                .await
                .ok()
                .map(|(bytes, _)| bytes.to_vec());
            let Some(app) = app.upgrade() else {
                return;
            };
            let content = app.shell.borrow_mut().rules.begin_preview(content);
            app.render();
            let Some(content) = content else {
                return;
            };
            let gateway = app.gateway.clone();
            let sent = content.clone();
            app.call(
                async move { gateway.import_rules(sent, true).await },
                move |app, answer| {
                    app.shell
                        .borrow_mut()
                        .rules
                        .finish_preview(&name, content, answer);
                    app.render();
                    app.show_import_dialog();
                },
            );
        });
    }

    fn show_import_dialog(self: &Rc<Self>) {
        let dialog = {
            let shell = self.shell.borrow();
            let Some(preview) = shell.rules.preview() else {
                return;
            };
            RuleImportDialog::new(preview, &self.events)
        };
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().rule_import = Some(dialog);
    }

    fn export_rules(self: &Rc<Self>) {
        if !self.shell.borrow_mut().rules.begin_export() {
            return;
        }
        self.render();
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.export_rules().await },
            |app, answer| {
                let file = app.shell.borrow_mut().rules.finish_export(answer);
                app.render();
                if let Some(file) = file {
                    app.save_rules_file(file);
                }
            },
        );
    }

    /// Asks where to save the agent's rules file and writes it there; the dialog asks before
    /// replacing a file.
    fn save_rules_file(self: &Rc<Self>, file: ExportedFile) {
        let (filters, rules) = Self::rules_filters();
        let dialog = gtk::FileDialog::builder()
            .title(strings::EXPORT_RULES_MENU.trim_end_matches('…'))
            .modal(true)
            .initial_name(&file.name)
            .filters(&filters)
            .default_filter(&rules)
            .build();
        let window = self.window.window.clone();
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let outcome = match dialog.save_future(Some(&window)).await {
                Ok(target) => {
                    let written = target
                        .replace_contents_future(
                            file.content,
                            None,
                            false,
                            gio::FileCreateFlags::REPLACE_DESTINATION,
                        )
                        .await;
                    if written.is_ok() {
                        SaveOutcome::Saved
                    } else {
                        SaveOutcome::Failed
                    }
                }
                Err(error) if error.matches(gtk::DialogError::Dismissed) => SaveOutcome::Cancelled,
                Err(_) => SaveOutcome::Failed,
            };
            if let Some(app) = app.upgrade() {
                app.shell.borrow_mut().rules.finish_save(outcome);
                app.render();
            }
        });
    }

    // Diagnostics

    fn export_diagnostics(self: &Rc<Self>) {
        if !self.shell.borrow().can_export_diagnostics()
            || !self.shell.borrow_mut().diagnostics.begin_export()
        {
            return;
        }
        self.render();
        let gateway = self.gateway.clone();
        let client = strings::diagnostics_client(APP_VERSION);
        self.call(
            async move { gateway.export_diagnostics(client).await },
            |app, answer| {
                let report = app.shell.borrow_mut().diagnostics.finish_export(answer);
                app.render();
                if let Some(report) = report {
                    app.save_diagnostics(report);
                }
            },
        );
    }

    /// Asks where to save the agent's report and writes its text as it is; the dialog asks
    /// before replacing a file.
    fn save_diagnostics(self: &Rc<Self>, report: DiagnosticsReport) {
        let text = gtk::FileFilter::new();
        text.set_name(Some(strings::DIAGNOSTICS_FILE_TYPE));
        text.add_mime_type("text/plain");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&text);
        let dialog = gtk::FileDialog::builder()
            .title(strings::EXPORT_DIAGNOSTICS.trim_end_matches('…'))
            .modal(true)
            .initial_name(&report.file_name)
            .filters(&filters)
            .default_filter(&text)
            .build();
        let window = self.window.window.clone();
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let outcome = match dialog.save_future(Some(&window)).await {
                Ok(target) => {
                    let written = target
                        .replace_contents_future(
                            report.text.into_bytes(),
                            None,
                            false,
                            gio::FileCreateFlags::REPLACE_DESTINATION,
                        )
                        .await;
                    if written.is_ok() {
                        SaveOutcome::Saved
                    } else {
                        SaveOutcome::Failed
                    }
                }
                Err(error) if error.matches(gtk::DialogError::Dismissed) => SaveOutcome::Cancelled,
                Err(_) => SaveOutcome::Failed,
            };
            if let Some(app) = app.upgrade() {
                app.shell.borrow_mut().diagnostics.finish_save(outcome);
                app.render();
            }
        });
    }

    // Preferences

    /// Opens Preferences, or brings it forward, and reads the agent now and every 30 s while
    /// it is open.
    fn show_preferences(self: &Rc<Self>) {
        if let Some(dialog) = &self.dialogs.borrow().preferences {
            dialog.dialog.present(Some(&self.window.window));
            return;
        }
        self.shell.borrow_mut().preferences = Some(UpdatesModel::new(Box::new(LocalTime)));
        let dialog = PreferencesDialog::new(&self.events);
        dialog.dialog.present(Some(&self.window.window));
        self.dialogs.borrow_mut().preferences = Some(dialog);
        let app = Rc::downgrade(self);
        let timer = glib::timeout_add_local(updates::REFRESH_INTERVAL, move || {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            app.read_updates();
            glib::ControlFlow::Continue
        });
        *self.updates_timer.borrow_mut() = Some(timer);
        self.render();
        self.read_updates();
    }

    fn read_updates(self: &Rc<Self>) {
        let reads = self
            .shell
            .borrow_mut()
            .preferences
            .as_mut()
            .is_some_and(UpdatesModel::begin_read);
        if !reads {
            return;
        }
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.read_updates().await },
            |app, answer| {
                if let Some(model) = &mut app.shell.borrow_mut().preferences {
                    model.finish_read(answer);
                }
                app.render();
            },
        );
    }

    fn set_local_network(self: &Rc<Self>, on: bool) {
        let sent = self.shell.borrow_mut().local_network.begin_set(on);
        self.render();
        let Some(on) = sent else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.set_lan_direct(on).await },
            |app, answer| {
                app.shell.borrow_mut().local_network.finish_set(answer);
                app.render();
            },
        );
    }

    fn set_auto_update(self: &Rc<Self>, enabled: bool) {
        let sent = self
            .shell
            .borrow_mut()
            .preferences
            .as_mut()
            .and_then(|model| model.begin_set_auto(enabled));
        self.render();
        let Some(enabled) = sent else {
            return;
        };
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.set_auto_update(enabled).await },
            |app, answer| {
                if let Some(model) = &mut app.shell.borrow_mut().preferences {
                    model.finish_set_auto(answer);
                }
                app.render();
                app.read_updates();
            },
        );
    }

    /// Asks the agent to check now, then reads every 3 s until the result changes or about
    /// 30 s have passed.
    fn check_for_updates(self: &Rc<Self>) {
        let began = self
            .shell
            .borrow_mut()
            .preferences
            .as_mut()
            .is_some_and(UpdatesModel::begin_check);
        if !began {
            return;
        }
        self.render();
        let gateway = self.gateway.clone();
        self.call(
            async move { gateway.check_for_updates().await },
            |app, answer| {
                if let Some(model) = &mut app.shell.borrow_mut().preferences {
                    model.finish_check(answer);
                }
                app.render();
                app.watch_check();
            },
        );
    }

    fn watch_check(self: &Rc<Self>) {
        let watching = |app: &Rc<Self>| {
            app.shell
                .borrow()
                .preferences
                .as_ref()
                .is_some_and(UpdatesModel::is_watching)
        };
        if !watching(self) || self.check_timer.borrow().is_some() {
            return;
        }
        self.read_updates();
        let app = Rc::downgrade(self);
        let timer = glib::timeout_add_local(updates::CHECK_INTERVAL, move || {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !watching(&app) {
                app.check_timer.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            app.read_updates();
            glib::ControlFlow::Continue
        });
        *self.check_timer.borrow_mut() = Some(timer);
    }

    /// Draws Status again when a connected stream that sends only turns stale, since no new
    /// status may come by then.
    fn sync_stale_timer(self: &Rc<Self>) {
        let due = self.shell.borrow().status.stale_due_in();
        let mut timer = self.stale_timer.borrow_mut();
        if let Some(source) = timer.take() {
            source.remove();
        }
        if let Some(due) = due {
            let app = Rc::downgrade(self);
            *timer = Some(glib::timeout_add_local_once(due, move || {
                if let Some(app) = app.upgrade() {
                    app.stale_timer.borrow_mut().take();
                    app.render();
                }
            }));
        }
    }

    // First run and Import Bundle

    fn choose_bundle(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&strings::bundle_file_type()));
        filter.add_suffix("groupn");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title(strings::CHOOSE_BUNDLE.trim_end_matches('…'))
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .build();
        let window = self.window.window.clone();
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // An error here means the dialog was dismissed.
            let Ok(file) = dialog.open_future(Some(&window)).await else {
                return;
            };
            if let Some(app) = app.upgrade() {
                app.load_bundle(file);
            }
        });
    }

    fn load_bundle(self: &Rc<Self>, file: gio::File) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let name = file
                .basename()
                .map(|name| name.display().to_string())
                .unwrap_or_default();
            let content = file
                .load_contents_future()
                .await
                .ok()
                .map(|(bytes, _)| bytes.to_vec());
            let Some(app) = app.upgrade() else {
                return;
            };
            let bundle = app.shell.borrow_mut().first_run.begin_load(name, content);
            app.render();
            let Some(bundle) = bundle else {
                return;
            };
            let gateway = app.gateway.clone();
            let sent = bundle.clone();
            app.call(
                async move { gateway.preview_bundle(sent).await },
                move |app, answer| {
                    app.shell.borrow_mut().finish_load_bundle(bundle, answer);
                    app.render();
                },
            );
        });
    }

    fn import(self: &Rc<Self>, connect: bool) {
        let Some(request) = self.shell.borrow_mut().begin_import(connect) else {
            return;
        };
        self.render();
        let gateway = self.gateway.clone();
        let connect_after = request.connect_after;
        self.call(
            async move { gateway.import_bundle(request).await },
            move |app, answer| {
                let imported = app.shell.borrow_mut().finish_import(answer);
                app.render();
                if imported && let Some(id) = connect_after {
                    let call = app.shell.borrow_mut().hubs.begin_added(id);
                    app.send_hub(call);
                }
            },
        );
    }

    /// The import page's second button: Import Only, Add Only, or Cancel where the bundle
    /// replaces a hub.
    fn import_second(self: &Rc<Self>) {
        let replaces = matches!(
            self.shell.borrow().first_run.import_kind(),
            ImportKind::Replace { .. }
        );
        if replaces {
            self.shell.borrow_mut().back();
            self.render();
        } else {
            self.import(false);
        }
    }

    // The tray

    fn start_tray(&self, tray: Tray, mut updates: watch::Receiver<(TrayView, Vec<ksni::Icon>)>) {
        let events = self.events.clone();
        self.runtime.spawn(async move {
            let handle = match tray.assume_sni_available(true).spawn().await {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = events.send(Event::TrayStarted(Err(error.to_string())));
                    return;
                }
            };
            let _ = events.send(Event::TrayStarted(Ok(handle.clone())));
            while updates.changed().await.is_ok() {
                let (view, icons) = updates.borrow_and_update().clone();
                let updated = handle
                    .update(move |tray| {
                        tray.view = view;
                        tray.icons = icons;
                    })
                    .await;
                if updated.is_none() {
                    return;
                }
            }
        });
    }

    fn set_tray_online(self: &Rc<Self>, online: bool) {
        log(format_args!("tray: online {online}"));
        self.tray_online.set(online);
        // The tray menu lists the peers, so they are read with no page shown while it exists.
        self.shell.borrow_mut().lan.set_background(online);
        self.sync_lan_timer();
        if online {
            self.hold
                .borrow_mut()
                .get_or_insert_with(|| self.application.hold());
        } else {
            self.hold.borrow_mut().take();
            // Without a tray a hidden window could never be reached again.
            if !self.window.window.is_visible() {
                self.present(None);
            }
        }
    }

    fn quit(&self) {
        if let Some(tray) = self.tray.borrow_mut().take() {
            // The service ends on the runtime, which `run` gives a moment before it stops.
            drop(tray.shutdown());
        }
        self.hold.borrow_mut().take();
        self.application.quit();
    }

    // Signals, actions and shortcuts

    fn wire(self: &Rc<Self>) {
        let window = &self.window;
        window.status.hero.connect_clicked(self.bind(Self::hero));
        window
            .status
            .copy_button
            .connect_clicked(self.bind(|app| app.copy_address()));
        let retry = Arc::clone(&self.retry);
        window
            .try_again
            .connect_clicked(move |_| retry.notify_one());
        for view in [&window.first_run, &window.import] {
            self.wire_first_run(view);
        }

        let app = Rc::downgrade(self);
        window.navigation.connect_popped(move |_, _| {
            let Some(app) = app.upgrade() else {
                return;
            };
            // A pop the render made itself follows the shell already.
            if app.rendering.get() || !app.shell.borrow().is_back_visible() {
                return;
            }
            app.shell.borrow_mut().back();
            app.render();
        });
        let app = Rc::downgrade(self);
        window
            .views
            .connect_visible_child_name_notify(move |views| {
                let Some(app) = app.upgrade() else {
                    return;
                };
                if app.rendering.get() {
                    return;
                }
                let Some(view) = views
                    .visible_child_name()
                    .and_then(|name| View::from_key(&name))
                else {
                    return;
                };
                let read = app.shell.borrow_mut().show_view(view);
                app.render();
                if let Some(read) = read {
                    app.read(read);
                }
            });
        let app = Rc::downgrade(self);
        window.breakpoint.connect_apply(move |_| {
            if let Some(app) = app.upgrade() {
                app.window.set_narrow(true);
                app.render();
            }
        });
        let app = Rc::downgrade(self);
        window.breakpoint.connect_unapply(move |_| {
            if let Some(app) = app.upgrade() {
                app.window.set_narrow(false);
                app.render();
            }
        });
        // Only one breakpoint applies at a time, and large text holds only inside narrow, so it
        // sets both; when it unapplies the narrow one applies again if it still holds.
        let app = Rc::downgrade(self);
        window.large_text.connect_apply(move |_| {
            if let Some(app) = app.upgrade() {
                app.window.set_narrow(true);
                app.window.set_large_text(true);
                app.render();
            }
        });
        let app = Rc::downgrade(self);
        window.large_text.connect_unapply(move |_| {
            if let Some(app) = app.upgrade() {
                app.window.set_narrow(false);
                app.window.set_large_text(false);
                app.render();
            }
        });
        let app = Rc::downgrade(self);
        window.window.connect_close_request(move |window| {
            let tray_online = app.upgrade().is_some_and(|app| app.tray_online.get());
            if tray_online {
                window.set_visible(false);
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });

        let app = Rc::downgrade(self);
        style::install(move || {
            if let Some(app) = app.upgrade() {
                app.window.status.redraw();
            }
        });
    }

    fn wire_first_run(self: &Rc<Self>, view: &FirstRunView) {
        view.choose_button
            .connect_clicked(self.bind(Self::choose_bundle));
        view.another_button
            .connect_clicked(self.bind(Self::choose_bundle));
        view.import_and_connect
            .connect_clicked(self.bind(|app| app.import(true)));
        view.import_only
            .connect_clicked(self.bind(Self::import_second));
        view.hub_name
            .connect_entry_activated(self.bind(|app| app.import(true)));
        let app = Rc::downgrade(self);
        view.hub_name.connect_changed(move |entry| {
            let Some(app) = app.upgrade() else {
                return;
            };
            if app.rendering.get() {
                return;
            }
            app.shell.borrow_mut().first_run.set_name(&entry.text());
            app.render();
        });
        let app = Rc::downgrade(self);
        view.drop_target.connect_drop(move |_, value, _, _| {
            let (Some(app), Some(file)) = (app.upgrade(), FirstRunView::dropped_file(value)) else {
                return false;
            };
            app.load_bundle(file);
            true
        });
        let app = Rc::downgrade(self);
        view.start_profiles
            .connect_active_name_notify(move |group| {
                let Some(app) = app.upgrade() else {
                    return;
                };
                if app.rendering.get() {
                    return;
                }
                if let Some(profile) = group
                    .active_name()
                    .and_then(|name| profile_from_key(name.as_str()))
                {
                    app.shell.borrow_mut().first_run.set_start_profile(profile);
                    app.render();
                }
            });
    }

    fn add_actions(self: &Rc<Self>) {
        self.add_action("import-bundle", &[], |app| {
            app.shell.borrow_mut().show_import();
            app.render();
        });
        self.add_action("copy-address", &["<Control><Shift>c"], |app| {
            app.copy_address()
        });
        self.add_action("refresh", &["<Control>r", "F5"], |app| {
            let read = app.shell.borrow().refresh();
            if let Some(read) = read {
                app.read(read);
            }
        });
        self.add_action("admin", &[], |app| {
            app.shell.borrow_mut().show_admin();
            app.render();
        });
        self.add_action("diagnostics", &[], |app| {
            app.shell.borrow_mut().show_diagnostics();
            app.render();
        });
        self.add_action("hubs", &[], Self::show_hubs);
        self.add_action("adapters", &[], Self::show_adapters);
        self.add_action("preferences", &[], Self::show_preferences);
        self.add_action("import-rules", &[], Self::choose_rules_file);
        self.add_action("export-rules", &[], Self::export_rules);
        self.add_action("quit", &["<Control>q"], |app| app.quit());
        self.add_action("close-window", &["<Control>w"], |app| {
            app.window.window.close()
        });
        self.add_action("about", &[], |app| {
            adw::AboutDialog::builder()
                .application_name(PRODUCT_NAME)
                .application_icon(APP_ID)
                .version(APP_VERSION)
                .build()
                .present(Some(&app.window.window));
        });
        for (index, view) in View::ALL.into_iter().enumerate() {
            let accel = format!("<Control>{}", index + 1);
            self.add_action(
                &format!("view-{}", view.key()),
                &[accel.as_str()],
                move |app| {
                    if app.shell.borrow().is_switcher_visible() {
                        app.window.views.set_visible_child_name(view.key());
                    }
                },
            );
        }
        // Keyboard Shortcuts arrives with its own milestone: shown in the menu, never enabled yet.
        let shortcuts = gio::SimpleAction::new("shortcuts", None);
        shortcuts.set_enabled(false);
        self.application.add_action(&shortcuts);
    }

    fn add_action(
        self: &Rc<Self>,
        name: &str,
        accels: &[&str],
        activate: impl Fn(&Rc<Self>) + 'static,
    ) {
        let action = gio::SimpleAction::new(name, None);
        let app = Rc::downgrade(self);
        action.connect_activate(move |_, _| {
            if let Some(app) = app.upgrade() {
                activate(&app);
            }
        });
        self.application.add_action(&action);
        if !accels.is_empty() {
            self.application
                .set_accels_for_action(&format!("app.{name}"), accels);
        }
    }

    fn set_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .application
            .lookup_action(name)
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(enabled);
        }
    }

    /// A signal handler that calls `f` while the app is alive, without keeping it alive.
    fn bind<W>(self: &Rc<Self>, f: impl Fn(&Rc<Self>) + 'static) -> impl Fn(&W) + 'static {
        let app = Rc::downgrade(self);
        move |_| {
            if let Some(app) = app.upgrade() {
                f(&app);
            }
        }
    }
}

/// What a screen reader hears when it changes: the state title on the views and on Hubs, whose
/// other hubs the hubs model speaks for, the reason a
/// bundle was refused on the bundle pages, and the unreachable page's title.
fn announcement(shell: &Shell) -> Option<String> {
    match shell.page() {
        Page::Main | Page::Hubs => Some(shell.status.title()),
        Page::FirstRun | Page::ImportBundle => shell
            .first_run
            .file_error()
            .or(shell.first_run.import_error())
            .map(str::to_owned),
        Page::Unreachable => Some(strings::unreachable_title()),
        Page::Starting
        | Page::PeerDetail
        | Page::LocalServices
        | Page::Admin
        | Page::Diagnostics
        | Page::Adapters => None,
    }
}

/// What a screen reader hears when a change ends: on the Rules view the notice or the error of
/// a change, an import or an export, or an app menu entry that couldn't be written; on Admin
/// why it locked or refused, or what a change did; on Diagnostics how the export ended; on Hubs
/// why a hub did not connect.
fn message_announcement(shell: &Shell) -> Option<String> {
    if shell.page() == Page::Hubs {
        return shell.hubs.error_text(None);
    }
    let rules = &shell.rules;
    let admin = &shell.admin;
    let wrapper_error = shell
        .apps
        .wrapper_error
        .as_deref()
        .filter(|_| rules.apps_note().is_some());
    let message = match shell.page() {
        Page::Main if shell.view() == View::Rules => {
            rules.notice().or(rules.error()).or(wrapper_error)
        }
        Page::Admin => match admin.section() {
            Section::Unlock => admin.unlock_error(),
            Section::Hub | Section::Peers | Section::Bundles => {
                admin.peers_error().or(admin.notice())
            }
            Section::Services | Section::PeerServices => {
                admin.services.error().or(admin.services.notice())
            }
            Section::Settings => admin.settings.error().or(admin.settings.notice()),
            Section::AuditLog => admin.audit_error(),
            Section::Unavailable => Some(admin.unavailable_body()),
        },
        Page::Diagnostics => shell.diagnostics.notice().or(shell.diagnostics.error()),
        _ => None,
    };
    message.map(str::to_owned)
}

/// Saves a node's bundle where the user picks; the dialog asks before replacing a file.
async fn save_one_file(window: &adw::ApplicationWindow, bundle: &BundleFiles) -> BundleSave {
    let Some(file) = bundle.files.first() else {
        return BundleSave::Failed;
    };
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&strings::bundle_file_type_for(&bundle.peer)));
    filter.add_suffix("groupn");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(strings::ADMIN_SAVE_BUNDLE.trim_end_matches('…'))
        .modal(true)
        .initial_name(&file.name)
        .filters(&filters)
        .default_filter(&filter)
        .build();
    match dialog.save_future(Some(window)).await {
        Ok(target) => {
            let written = target
                .replace_contents_future(
                    file.content.clone(),
                    None,
                    false,
                    gio::FileCreateFlags::REPLACE_DESTINATION | gio::FileCreateFlags::PRIVATE,
                )
                .await;
            if written.is_ok() {
                BundleSave::Saved
            } else {
                BundleSave::Failed
            }
        }
        Err(error) if error.matches(gtk::DialogError::Dismissed) => BundleSave::Cancelled,
        Err(_) => BundleSave::Failed,
    }
}

/// Saves a phone's profiles into a folder the user picks; a name already there stops the save
/// before anything is written.
async fn save_into_folder(window: &adw::ApplicationWindow, bundle: &BundleFiles) -> BundleSave {
    let dialog = gtk::FileDialog::builder()
        .title(strings::ADMIN_SAVE_BUNDLE.trim_end_matches('…'))
        .accept_label(strings::ADMIN_CHOOSE_FOLDER)
        .modal(true)
        .build();
    let folder = match dialog.select_folder_future(Some(window)).await {
        Ok(folder) => folder,
        Err(error) if error.matches(gtk::DialogError::Dismissed) => return BundleSave::Cancelled,
        Err(_) => return BundleSave::Failed,
    };
    let targets: Vec<gio::File> = bundle
        .files
        .iter()
        .map(|file| folder.child(&file.name))
        .collect();
    if targets
        .iter()
        .any(|target| target.query_exists(gio::Cancellable::NONE))
    {
        return BundleSave::Exists;
    }
    for (target, file) in targets.iter().zip(&bundle.files) {
        let written = target
            .replace_contents_future(
                file.content.clone(),
                None,
                false,
                gio::FileCreateFlags::PRIVATE,
            )
            .await;
        if written.is_err() {
            return BundleSave::Failed;
        }
    }
    BundleSave::Saved
}
