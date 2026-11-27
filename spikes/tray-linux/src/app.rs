//! The GTK side: one libadwaita window, the tray service, and a timer thread that stands in for
//! the agent's status stream.

use std::{cell::RefCell, env, rc::Rc, thread, time::Duration};

use adw::prelude::*;
use gtk::{gio, glib};
use ksni::blocking::{Handle, TrayMethods};

use crate::{
    status::{PRODUCT_NAME, PROFILES, Status},
    tray::SpikeTray,
};

const APP_ID: &str = "groupn.spike.Tray";
const AUTO_FLIP_PERIOD: Duration = Duration::from_secs(8);
// Activation settles asynchronously after present(), so checking at once would undercount.
const FRONTING_CHECK_DELAY: Duration = Duration::from_millis(400);

thread_local! {
    // Only the GTK main thread ever touches the UI; other threads reach it through `dispatch`.
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

/// A user intent or an event, raised on any thread and handled on the GTK main loop.
#[derive(Debug)]
pub enum Action {
    ToggleConnected,
    SetProfile(usize),
    ToggleAutoFlip,
    AutoFlipTick,
    ShowWindow(Option<String>),
    TrayOnline(bool),
    Quit,
}

/// Hands `action` to the GTK main loop. Safe to call from any thread.
pub fn dispatch(action: Action) {
    glib::idle_add_once(move || with_ui(|ui| ui.handle(action)));
}

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        let ui = Rc::new(Ui::build(app));
        UI.set(Some(Rc::clone(&ui)));
        ui.start_tray();
        start_auto_flip_thread();
    });
    // Also runs when the app is launched a second time, so that brings the window back.
    app.connect_activate(|_| with_ui(|ui| ui.present(None)));
    app.run()
}

fn with_ui(f: impl FnOnce(&Ui)) {
    let ui = UI.with_borrow(Clone::clone);
    if let Some(ui) = ui {
        f(&ui);
    }
}

fn start_auto_flip_thread() {
    thread::spawn(|| {
        loop {
            thread::sleep(AUTO_FLIP_PERIOD);
            dispatch(Action::AutoFlipTick);
        }
    });
}

#[derive(Debug, Default)]
struct Model {
    status: Status,
    tray_online: bool,
    tray_error: Option<String>,
    auto_flips: u32,
    presents: u32,
    presents_with_token: u32,
    presents_in_front: u32,
    // Keeps the app alive with no window while a tray icon is there to bring it back.
    hold: Option<gio::ApplicationHoldGuard>,
}

// No Debug: ksni's blocking Handle does not implement it.
struct Ui {
    app: adw::Application,
    window: adw::ApplicationWindow,
    status_page: adw::StatusPage,
    connect_button: gtk::Button,
    auto_flip_check: gtk::CheckButton,
    facts: gtk::Label,
    tray: RefCell<Option<Handle<SpikeTray>>>,
    model: RefCell<Model>,
}

impl Ui {
    fn build(app: &adw::Application) -> Self {
        let status_page = adw::StatusPage::builder()
            .icon_name("network-vpn-symbolic")
            .build();
        let connect_button = gtk::Button::builder()
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let auto_flip_check = gtk::CheckButton::builder()
            .label("Simulate state changes")
            .halign(gtk::Align::Center)
            .build();
        let facts = gtk::Label::builder()
            .wrap(true)
            .selectable(true)
            .justify(gtk::Justification::Center)
            .css_classes(["dim-label", "caption"])
            .build();
        let quit_button = gtk::Button::builder()
            .label("Quit")
            .halign(gtk::Align::Center)
            .build();

        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.append(&connect_button);
        content.append(&auto_flip_check);
        content.append(&facts);
        content.append(&quit_button);
        status_page.set_child(Some(&content));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&status_page));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(format!("{PRODUCT_NAME} tray spike"))
            .default_width(480)
            .default_height(600)
            .content(&toolbar)
            .build();

        connect_button.connect_clicked(|_| with_ui(|ui| ui.handle(Action::ToggleConnected)));
        auto_flip_check.connect_toggled(|check| {
            with_ui(|ui| {
                if check.is_active() != ui.model.borrow().status.auto_flip {
                    ui.handle(Action::ToggleAutoFlip);
                }
            });
        });
        quit_button.connect_clicked(|_| with_ui(|ui| ui.handle(Action::Quit)));
        window.connect_close_request(|window| {
            let mut tray_online = false;
            with_ui(|ui| tray_online = ui.model.borrow().tray_online);
            if tray_online {
                window.set_visible(false);
                glib::Propagation::Stop
            } else {
                // No tray: the window is the app's only surface, so closing it quits.
                glib::Propagation::Proceed
            }
        });

        let ui = Self {
            app: app.clone(),
            window,
            status_page,
            connect_button,
            auto_flip_check,
            facts,
            tray: RefCell::new(None),
            model: RefCell::new(Model::default()),
        };
        ui.render();
        ui
    }

    fn start_tray(&self) {
        let tray = SpikeTray {
            status: self.model.borrow().status,
        };
        match tray.assume_sni_available(true).spawn() {
            Ok(handle) => {
                *self.tray.borrow_mut() = Some(handle);
                self.set_tray_online(true);
            }
            Err(error) => {
                eprintln!("tray: spawn failed: {error}");
                self.model.borrow_mut().tray_error = Some(error.to_string());
                self.set_tray_online(false);
            }
        }
    }

    fn handle(&self, action: Action) {
        if !matches!(action, Action::AutoFlipTick) {
            eprintln!("action: {action:?}");
        }
        match action {
            Action::ToggleConnected => self.update(|m| m.status.connected = !m.status.connected),
            Action::SetProfile(index) if index < PROFILES.len() => {
                self.update(|m| m.status.profile = index);
            }
            Action::SetProfile(index) => eprintln!("tray: ignored profile index {index}"),
            Action::ToggleAutoFlip => self.update(|m| m.status.auto_flip = !m.status.auto_flip),
            Action::AutoFlipTick => self.update(|m| {
                if m.status.auto_flip {
                    m.auto_flips += 1;
                    m.status.connected = !m.status.connected;
                }
            }),
            Action::ShowWindow(token) => self.present(token.as_deref()),
            Action::TrayOnline(online) => self.set_tray_online(online),
            Action::Quit => self.quit(),
        }
    }

    fn update(&self, change: impl FnOnce(&mut Model)) {
        change(&mut self.model.borrow_mut());
        self.render();
        self.push_to_tray();
    }

    fn set_tray_online(&self, online: bool) {
        eprintln!("tray: online {online}");
        self.update(|m| {
            m.tray_online = online;
            if online {
                m.tray_error = None;
                m.hold.get_or_insert_with(|| self.app.hold());
            } else {
                m.hold = None;
            }
        });
        if !online && !self.window.is_visible() {
            // Without a tray a hidden window could never be reached again.
            self.present(None);
        }
    }

    fn present(&self, token: Option<&str>) {
        if let Some(token) = token {
            self.window.set_startup_id(token);
        }
        self.window.present();
        self.update(|m| {
            m.presents += 1;
            if token.is_some() {
                m.presents_with_token += 1;
            }
        });
        let window = self.window.clone();
        let with_token = token.is_some();
        glib::timeout_add_local_once(FRONTING_CHECK_DELAY, move || {
            let active = window.is_active();
            eprintln!("window: presented, token {with_token}, active {active}");
            if active {
                with_ui(|ui| ui.update(|m| m.presents_in_front += 1));
            }
        });
    }

    fn quit(&self) {
        if let Some(tray) = self.tray.borrow_mut().take() {
            tray.shutdown().wait();
        }
        self.model.borrow_mut().hold = None;
        self.app.quit();
    }

    fn push_to_tray(&self) {
        let status = self.model.borrow().status;
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.update(move |tray| tray.status = status);
        }
    }

    fn render(&self) {
        let model = self.model.borrow();
        self.status_page.set_title(&model.status.summary());
        self.status_page.set_description(Some(&tray_line(&model)));
        self.connect_button.set_label(if model.status.connected {
            "Disconnect"
        } else {
            "Connect"
        });
        self.facts.set_label(&facts_text(&model));
        let auto_flip = model.status.auto_flip;
        // set_active fires `toggled`, whose handler borrows the model again.
        drop(model);
        self.auto_flip_check.set_active(auto_flip);
    }
}

fn tray_line(model: &Model) -> String {
    match (&model.tray_error, model.tray_online) {
        (Some(error), _) => format!("No tray: {error}"),
        (None, true) => "Tray icon registered; closing the window hides it".to_owned(),
        (None, false) => "No tray host; closing the window quits".to_owned(),
    }
}

fn facts_text(model: &Model) -> String {
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let session = env::var("XDG_SESSION_TYPE").unwrap_or_default();
    format!(
        "Window shown {} times, {} with an activation token, {} in front.\n\
         Background state changes: {}.\n\
         {desktop} on {session}; GTK {}.{}.{}; libadwaita {}.{}.{}",
        model.presents,
        model.presents_with_token,
        model.presents_in_front,
        model.auto_flips,
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version(),
        adw::major_version(),
        adw::minor_version(),
        adw::micro_version(),
    )
}
