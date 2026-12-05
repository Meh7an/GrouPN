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
    agent::{self, Gateway, StatusEvent},
    shell::{Page, Shell},
    status::{HeroAction, StatusModel, TrayMark, TrayView},
    strings,
};
use gtk::{gio, glib};
use ksni::TrayMethods;
use shared::PRODUCT_NAME;
use tokio::{
    runtime::Handle,
    sync::{Notify, mpsc, watch},
};

use crate::{
    first_run_view::FirstRunView,
    status_view::profile_from_key,
    style,
    time::LocalTime,
    tray::{self, Tray},
    window::{VIEWS, Window},
};

/// The application id; GNOME finds the app's `.desktop` file by it.
pub const APP_ID: &str = "groupn.app";
/// How long quitting waits for the tray and the open calls to wind down.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(1);
const RUNTIME_THREADS: usize = 2;

/// Something that happened off the main loop. No `Debug`: ksni's `Handle` has none.
pub enum Event {
    Status(StatusEvent),
    Tray(TrayAction),
    /// A tray host appeared (true) or went away (false).
    TrayOnline(bool),
    /// The tray service started, or why it could not.
    TrayStarted(Result<ksni::Handle<Tray>, String>),
}

/// What the user picked in the tray.
#[derive(Debug)]
pub enum TrayAction {
    Hero,
    CopyAddress,
    /// Open the window, with the activation token the click carried.
    Open(Option<String>),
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
        let app = App::start(application, handle.clone(), Gateway::new(socket.clone()));
        let _ = on_startup.set(app);
    });
    let on_activate = Rc::clone(&started);
    // A second launch activates the running app, which brings its window back.
    application.connect_activate(move |_| {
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

/// The running app. No `Debug`: ksni's `Handle` has none.
pub struct App {
    application: adw::Application,
    runtime: Handle,
    gateway: Gateway,
    retry: Arc<Notify>,
    events: mpsc::UnboundedSender<Event>,
    shell: RefCell<Shell>,
    window: Window,
    marks: HashMap<TrayMark, Vec<ksni::Icon>>,
    tray: RefCell<Option<ksni::Handle<Tray>>>,
    tray_updates: watch::Sender<(TrayView, Vec<ksni::Icon>)>,
    tray_online: Cell<bool>,
    tray_host_reported: Cell<bool>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    rendering: Cell<bool>,
    announced: RefCell<Option<String>>,
}

impl App {
    fn start(application: &adw::Application, runtime: Handle, gateway: Gateway) -> Rc<Self> {
        let (events, receiver) = mpsc::unbounded_channel();
        let shell = Shell::new(StatusModel::new(Box::new(LocalTime)));
        let marks = tray::draw_marks();
        let view = shell.status.tray();
        let icons = marks.get(&view.mark).cloned().unwrap_or_default();
        let (tray_updates, tray_receiver) = watch::channel((view.clone(), icons.clone()));
        let app = Rc::new(Self {
            application: application.clone(),
            runtime,
            gateway,
            retry: Arc::new(Notify::new()),
            events,
            shell: RefCell::new(shell),
            window: Window::new(application),
            marks,
            tray: RefCell::new(None),
            tray_updates,
            tray_online: Cell::new(false),
            tray_host_reported: Cell::new(false),
            hold: RefCell::new(None),
            rendering: Cell::new(false),
            announced: RefCell::new(None),
        });
        app.wire();
        app.add_actions();
        app.listen(receiver);
        app.follow_status();
        app.start_tray(
            Tray {
                view,
                icons,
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
                self.shell.borrow_mut().on_status(*status);
                self.render();
            }
            Event::Status(StatusEvent::Unreachable) => {
                self.shell.borrow_mut().on_unreachable();
                self.render();
            }
            Event::Tray(TrayAction::Hero) => self.hero(),
            Event::Tray(TrayAction::CopyAddress) => self.copy_address(),
            Event::Tray(TrayAction::Open(token)) => self.present(token.as_deref()),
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
        }
    }

    fn render(&self) {
        self.rendering.set(true);
        let shell = self.shell.borrow();
        self.window.render(&shell);
        self.set_enabled("import-bundle", shell.can_show_import());
        self.set_enabled("copy-address", shell.status.address().is_some());
        let announcement = announcement(&shell);
        let view = shell.status.tray();
        drop(shell);
        self.rendering.set(false);

        let mut announced = self.announced.borrow_mut();
        if *announced != announcement {
            if announced.is_some()
                && let Some(text) = &announcement
            {
                self.window
                    .window
                    .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
            }
            *announced = announcement;
        }
        drop(announced);

        let icons = self.marks.get(&view.mark).cloned().unwrap_or_default();
        self.tray_updates.send_if_modified(|shown| {
            if shown.0 == view {
                return false;
            }
            *shown = (view, icons);
            true
        });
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
            agent::follow_status(&gateway, &retry, agent::RETRY_INTERVAL, |event| {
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

    fn copy_address(&self) {
        let Some(address) = self.shell.borrow().status.address() else {
            return;
        };
        self.window
            .window
            .clipboard()
            .set_text(&address.to_string());
        self.window
            .toasts
            .add_toast(adw::Toast::new(strings::ADDRESS_COPIED));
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
                    app.shell.borrow_mut().first_run.finish_load(bundle, answer);
                    app.render();
                },
            );
        });
    }

    fn import(self: &Rc<Self>, connect: bool) {
        let Some(request) = self.shell.borrow_mut().first_run.begin_import(connect) else {
            return;
        };
        self.render();
        let gateway = self.gateway.clone();
        self.call(
            async move {
                gateway
                    .import_bundle(request.bundle, request.start_profile, request.connect)
                    .await
            },
            |app, answer| {
                let imported = app.shell.borrow_mut().first_run.finish_import(answer);
                if imported {
                    app.shell.borrow_mut().back();
                }
                app.render();
            },
        );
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

    fn set_tray_online(&self, online: bool) {
        log(format_args!("tray: online {online}"));
        self.tray_online.set(online);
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
            if app.shell.borrow().page() == Page::ImportBundle {
                app.shell.borrow_mut().back();
                app.render();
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
            .connect_clicked(self.bind(|app| app.import(false)));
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
        self.add_action("quit", &["<Control>q"], |app| app.quit());
        self.add_action("close-window", &["<Control>w"], |app| {
            app.window.window.close()
        });
        self.add_action("about", &[], |app| {
            adw::AboutDialog::builder()
                .application_name(PRODUCT_NAME)
                .application_icon("network-vpn")
                .version(env!("CARGO_PKG_VERSION"))
                .build()
                .present(Some(&app.window.window));
        });
        for (index, name) in VIEWS.into_iter().enumerate() {
            let accel = format!("<Control>{}", index + 1);
            self.add_action(&format!("view-{name}"), &[accel.as_str()], move |app| {
                if app.shell.borrow().is_switcher_visible() {
                    app.window.views.set_visible_child_name(name);
                }
            });
        }
        // Each arrives with its own milestone: shown in the menu, never enabled yet.
        for name in ["diagnostics", "admin", "preferences", "shortcuts"] {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(false);
            self.application.add_action(&action);
        }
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

/// What a screen reader hears when it changes: the state title on the views, the reason a
/// bundle was refused on the bundle pages, and the unreachable page's title.
fn announcement(shell: &Shell) -> Option<String> {
    match shell.page() {
        Page::Main => Some(shell.status.title()),
        Page::FirstRun | Page::ImportBundle => shell
            .first_run
            .file_error()
            .or(shell.first_run.import_error())
            .map(str::to_owned),
        Page::Unreachable => Some(strings::unreachable_title()),
        Page::Starting => None,
    }
}
