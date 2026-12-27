//! The main window: an AdwNavigationView whose root page holds the header bar with the view
//! switcher and the primary menu, and the pages (starting, unreachable, first run, the views).
//! Import Bundle, Hubs, a peer's page, this device's services, Admin, Diagnostics and Network
//! Adapters are pushed over it with Back; Add Hub is Import Bundle's page pushed over Hubs, an
//! admin area is pushed over Admin's hub, and a peer's services over admin's Services.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use groupn_linux_core::{
    admin::Section,
    shell::{Page, Shell, View},
    strings,
};
use gtk::{gio, glib};
use shared::PRODUCT_NAME;

use crate::{
    adapters_view::AdaptersPage,
    admin_view::{AdminPage, banner, reveal},
    diagnostics_view::DiagnosticsPage,
    first_run_view::FirstRunView,
    hubs_view::HubsPage,
    intent::Sink,
    peers_view::{PeerPage, PeersView},
    rules_view::RulesView,
    services_view::{LocalServicesPage, ServicesView},
    status_view::StatusView,
};

const DEFAULT_WIDTH: i32 = 400;
const DEFAULT_HEIGHT: i32 = 760;
const MIN_WIDTH: i32 = 360;
const MIN_HEIGHT: i32 = 560;
/// Below this width the four view titles no longer fit in the header bar, so the switcher moves
/// to a bar at the bottom.
const NARROW_MAX_WIDTH_SP: f64 = 550.0;
/// Below this width in text units (large text in a narrow window) the profile picker and the
/// info rows stack, so nothing needs a sideways scroll. It holds only where the narrow one does.
const LARGE_TEXT_MAX_WIDTH_SP: f64 = 300.0;
const IMPORT_TAG: &str = "import";
const HUBS_TAG: &str = "hubs";
const PEER_TAG: &str = "peer";
const LOCAL_TAG: &str = "local-services";
const ADMIN_TAG: &str = "admin";
const ADMIN_AREA_TAG: &str = "admin-area";
const ADMIN_DETAIL_TAG: &str = "admin-detail";
const DIAGNOSTICS_TAG: &str = "diagnostics";
const ADAPTERS_TAG: &str = "adapters";

/// The note over a page while the status stream comes back, and the page's content it dims.
struct Grace {
    content: gtk::Widget,
    banner: adw::Banner,
}

pub struct Window {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub views: adw::ViewStack,
    pub status: StatusView,
    pub peers: PeersView,
    pub services: ServicesView,
    pub rules: RulesView,
    pub first_run: FirstRunView,
    pub import: FirstRunView,
    pub import_page: adw::NavigationPage,
    pub hubs: HubsPage,
    pub peer: PeerPage,
    pub local: LocalServicesPage,
    pub admin: AdminPage,
    pub diagnostics: DiagnosticsPage,
    pub adapters: AdaptersPage,
    pub navigation: adw::NavigationView,
    graces: Vec<Grace>,
    in_grace: Cell<bool>,
    grace_focus: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    root_page: adw::NavigationPage,
    pub try_again: gtk::Button,
    pub breakpoint: adw::Breakpoint,
    pub large_text: adw::Breakpoint,
    header: adw::HeaderBar,
    switcher: adw::ViewSwitcher,
    switcher_bar: adw::ViewSwitcherBar,
    window_title: adw::WindowTitle,
    menu_button: gtk::MenuButton,
    quit_section: gio::Menu,
    quit_label: RefCell<String>,
    pages: gtk::Stack,
    narrow: Cell<bool>,
    large: Cell<bool>,
}

impl Window {
    pub fn new(app: &adw::Application, sink: &Sink) -> Self {
        let status = StatusView::new(sink);
        let peers = PeersView::new(sink);
        let services = ServicesView::new(sink);
        let rules = RulesView::new(sink);
        let first_run = FirstRunView::new();
        let import = FirstRunView::new();
        let hubs = HubsPage::new(sink, HUBS_TAG);
        let peer = PeerPage::new(sink, PEER_TAG);
        let local = LocalServicesPage::new(sink, LOCAL_TAG);
        let admin = AdminPage::new(sink, ADMIN_TAG, ADMIN_AREA_TAG, ADMIN_DETAIL_TAG);
        let diagnostics = DiagnosticsPage::new(sink, DIAGNOSTICS_TAG);
        let adapters = AdaptersPage::new(sink, ADAPTERS_TAG);

        // Each view and page is as narrow as its own content, not the widest one's, so large
        // text never asks for a wider window than the view on screen needs.
        let views = adw::ViewStack::builder().hhomogeneous(false).build();
        for (view, child, title, icon) in [
            (
                View::Status,
                status.root.upcast_ref::<gtk::Widget>(),
                strings::VIEW_STATUS,
                "network-vpn-symbolic",
            ),
            (
                View::Peers,
                peers.root.upcast_ref(),
                strings::VIEW_PEERS,
                "system-users-symbolic",
            ),
            (
                View::Services,
                services.root.upcast_ref(),
                strings::VIEW_SERVICES,
                "network-server-symbolic",
            ),
            (
                View::Rules,
                rules.root.upcast_ref(),
                strings::VIEW_RULES,
                "view-list-symbolic",
            ),
        ] {
            views.add_titled_with_icon(child, Some(view.key()), title, icon);
        }

        let switcher = adw::ViewSwitcher::builder()
            .stack(&views)
            .policy(adw::ViewSwitcherPolicy::Wide)
            .build();
        let switcher_bar = adw::ViewSwitcherBar::builder().stack(&views).build();
        let window_title = adw::WindowTitle::new(PRODUCT_NAME, "");

        let quit_section = gio::Menu::new();
        let menu = primary_menu(&quit_section);
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .primary(true)
            .tooltip_text(strings::MAIN_MENU)
            .build();
        let header = adw::HeaderBar::new();
        header.pack_end(&menu_button);

        let starting = adw::StatusPage::builder()
            .title(strings::starting())
            .paintable(&adw::SpinnerPaintable::new(None::<&gtk::Widget>))
            .build();
        let try_again = gtk::Button::builder()
            .label(strings::TRY_AGAIN)
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let retry_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        retry_box.append(&try_again);
        retry_box.append(
            &gtk::Label::builder()
                .label(strings::RETRY_NOTE)
                .wrap(true)
                .justify(gtk::Justification::Center)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        retry_box.append(
            &gtk::Label::builder()
                .label(strings::UNREACHABLE_HINT)
                .wrap(true)
                .justify(gtk::Justification::Center)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        let unreachable = adw::StatusPage::builder()
            .icon_name("network-offline-symbolic")
            .title(strings::unreachable_title())
            .description(strings::unreachable_body())
            .child(&retry_box)
            .build();

        let pages = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .hhomogeneous(false)
            .build();
        pages.add_named(&starting, Some("starting"));
        pages.add_named(&unreachable, Some("unreachable"));
        pages.add_named(&first_run.root, Some("first-run"));
        pages.add_named(&views, Some("main"));

        let root_view = adw::ToolbarView::new();
        root_view.add_top_bar(&header);
        root_view.set_content(Some(&pages));
        root_view.add_bottom_bar(&switcher_bar);
        let root_page = adw::NavigationPage::new(&root_view, PRODUCT_NAME);

        let import_view = adw::ToolbarView::new();
        import_view.add_top_bar(&adw::HeaderBar::new());
        import_view.set_content(Some(&import.root));
        let import_page = adw::NavigationPage::builder()
            .child(&import_view)
            .title(strings::IMPORT_BUNDLE_TITLE)
            .tag(IMPORT_TAG)
            .build();

        let navigation = adw::NavigationView::new();
        navigation.add(&root_page);
        // Pages stay in the view while popped: GTK 4.22 logs a critical when a page holding a
        // GtkStack is rooted again after a screen reader read it.
        for page in [
            &import_page,
            &hubs.page,
            &peer.page,
            &local.page,
            &admin.page,
            &admin.area,
            &admin.detail,
            &diagnostics.page,
            &adapters.page,
        ] {
            navigation.add(page);
        }
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&navigation));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(PRODUCT_NAME)
            .default_width(DEFAULT_WIDTH)
            .default_height(DEFAULT_HEIGHT)
            .width_request(MIN_WIDTH)
            .height_request(MIN_HEIGHT)
            .content(&toasts)
            .build();
        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            NARROW_MAX_WIDTH_SP,
            adw::LengthUnit::Sp,
        ));
        window.add_breakpoint(breakpoint.clone());
        // libadwaita applies the last breakpoint that holds, so this one comes after.
        let large_text = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            LARGE_TEXT_MAX_WIDTH_SP,
            adw::LengthUnit::Sp,
        ));
        window.add_breakpoint(large_text.clone());

        let graces = [
            &root_page,
            &import_page,
            &hubs.page,
            &peer.page,
            &local.page,
            &admin.page,
            &admin.area,
            &admin.detail,
            &diagnostics.page,
            &adapters.page,
        ]
        .into_iter()
        .filter_map(|page| page.child().and_downcast::<adw::ToolbarView>())
        .filter_map(|view| {
            let banner = banner(&strings::reconnecting_to_service());
            view.add_top_bar(&banner);
            view.content().map(|content| Grace { content, banner })
        })
        .collect();

        Self {
            window,
            toasts,
            views,
            status,
            peers,
            services,
            rules,
            first_run,
            import,
            import_page,
            hubs,
            peer,
            local,
            admin,
            diagnostics,
            adapters,
            navigation,
            graces,
            in_grace: Cell::new(false),
            grace_focus: RefCell::new(None),
            root_page,
            try_again,
            breakpoint,
            large_text,
            header,
            switcher,
            switcher_bar,
            window_title,
            menu_button,
            quit_section,
            quit_label: RefCell::new(String::new()),
            pages,
            narrow: Cell::new(false),
            large: Cell::new(false),
        }
    }

    /// Notes whether the narrow breakpoint applies; the next render moves the switcher.
    pub fn set_narrow(&self, narrow: bool) {
        self.narrow.set(narrow);
    }

    /// Notes whether the large-text breakpoint applies; the next render stacks the wide rows.
    pub fn set_large_text(&self, large: bool) {
        self.large.set(large);
    }

    /// The view the switcher shows now.
    pub fn shown_view(&self) -> View {
        self.views
            .visible_child_name()
            .and_then(|name| View::from_key(&name))
            .unwrap_or_default()
    }

    pub fn render(&self, shell: &Shell) {
        // Before any view turns its controls off, which drops keyboard focus.
        if shell.is_reconnecting() && !self.in_grace.get() {
            let focused = GtkWindowExt::focus(&self.window);
            *self.grace_focus.borrow_mut() = focused.map(|widget| widget.downgrade());
        }
        let page = shell.page();
        let on_views = matches!(
            page,
            Page::Main
                | Page::ImportBundle
                | Page::Hubs
                | Page::PeerDetail
                | Page::LocalServices
                | Page::Admin
                | Page::Diagnostics
                | Page::Adapters
        );
        let shown = match page {
            Page::Starting => "starting",
            Page::Unreachable => "unreachable",
            Page::FirstRun => "first-run",
            Page::Main
            | Page::ImportBundle
            | Page::Hubs
            | Page::PeerDetail
            | Page::LocalServices
            | Page::Admin
            | Page::Diagnostics
            | Page::Adapters => "main",
        };
        let page_changed = self.pages.visible_child_name().as_deref() != Some(shown);
        self.pages.set_visible_child_name(shown);

        let wide_switcher = on_views && !self.narrow.get();
        if wide_switcher {
            self.header.set_title_widget(Some(&self.switcher));
        } else {
            self.window_title.set_title(&if page == Page::FirstRun {
                strings::first_run_title()
            } else {
                PRODUCT_NAME.to_owned()
            });
            self.header.set_title_widget(Some(&self.window_title));
        }
        self.switcher_bar.set_reveal(on_views && self.narrow.get());
        self.menu_button.set_visible(on_views);

        self.follow_pages(shell);
        if shell.view() != self.shown_view() {
            self.views.set_visible_child_name(shell.view().key());
        }

        self.status.set_stacked(self.large.get());
        self.peers.set_stacked(self.large.get());
        self.services.set_stacked(self.large.get());
        self.rules.set_stacked(self.large.get());
        self.hubs.set_stacked(self.large.get());
        self.status.render(
            &shell.status,
            &shell.adapter_names,
            shell.lan.own_name().as_deref(),
        );
        self.peers.render(&shell.lan);
        self.services.render(&shell.lan, &shell.local);
        self.rules.render(shell);
        self.adapters.render(shell);
        self.hubs.render(&shell.hubs, shell.rules.lists());
        self.peer.render(&shell.lan);
        self.local.render(&shell.local);
        self.admin.render(&shell.admin, shell.lan.knows_names());
        self.diagnostics
            .render(&shell.diagnostics, shell.can_export_diagnostics());
        self.first_run.render(&shell.first_run);
        self.import.render(&shell.first_run);
        if shell.page() == Page::ImportBundle {
            self.import_page.set_title(&shell.import_title());
        }
        self.render_grace(shell.is_reconnecting());
        // A page shows before its controls turn on, which leaves focus on whatever was on first
        // or nowhere, so focus starts again at its first control once its content is drawn. A
        // view switched by its shortcut leaves focus on the view now hidden, so the same holds.
        let first = if shown == "main" {
            self.views.visible_child()
        } else {
            self.pages.visible_child()
        };
        let focus_lost = GtkWindowExt::focus(&self.window).is_none_or(|focus| !focus.is_mapped());
        let on_root = self.navigation.visible_page().as_ref() == Some(&self.root_page);
        let refocus = page_changed || (focus_lost && on_root && !self.in_grace.get());
        if refocus && let Some(first) = first {
            GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
            first.child_focus(gtk::DirectionType::TabForward);
        }

        let quit_label = shell.status.quit_label();
        if *self.quit_label.borrow() != quit_label {
            self.quit_section.remove_all();
            self.quit_section
                .append(Some(&quit_label), Some("app.quit"));
            *self.quit_label.borrow_mut() = quit_label;
        }
    }

    /// Shows the reconnecting note over every page and dims each page's content while the
    /// stream comes back. Focus inside the dimmed content is lost, so it goes back to the
    /// widget `render` saved once the status returns, when that widget can still take it.
    fn render_grace(&self, grace: bool) {
        for page in &self.graces {
            reveal(&page.banner, grace);
        }
        if self.in_grace.replace(grace) == grace {
            return;
        }
        for page in &self.graces {
            page.content.set_sensitive(!grace);
        }
        if !grace
            && let Some(widget) = self.grace_focus.take().and_then(|widget| widget.upgrade())
            && widget.is_mapped()
            && widget.is_sensitive()
        {
            widget.grab_focus();
        }
    }

    /// Makes the navigation stack match the shell's page: one step pushes or pops with its
    /// animation, anything else replaces the stack.
    fn follow_pages(&self, shell: &Shell) {
        let mut wanted = vec![self.root_page.clone()];
        match shell.page() {
            Page::ImportBundle => {
                if shell.is_import_over_hubs() {
                    wanted.push(self.hubs.page.clone());
                }
                wanted.push(self.import_page.clone());
            }
            Page::Hubs => wanted.push(self.hubs.page.clone()),
            Page::PeerDetail => wanted.push(self.peer.page.clone()),
            Page::LocalServices => wanted.push(self.local.page.clone()),
            Page::Admin => {
                wanted.push(self.admin.page.clone());
                let section = shell.admin.section();
                if section.is_area() {
                    wanted.push(self.admin.area.clone());
                }
                if section == Section::PeerServices {
                    wanted.push(self.admin.detail.clone());
                }
            }
            Page::Diagnostics => wanted.push(self.diagnostics.page.clone()),
            Page::Adapters => wanted.push(self.adapters.page.clone()),
            Page::Starting | Page::Unreachable | Page::FirstRun | Page::Main => {}
        }
        let stack = self.navigation.navigation_stack();
        let current: Vec<adw::NavigationPage> = (0..stack.n_items())
            .filter_map(|index| stack.item(index).and_downcast())
            .collect();
        if current == wanted {
            return;
        }
        if wanted.len() == current.len() + 1 && wanted.starts_with(&current) {
            if let Some(page) = wanted.last() {
                self.navigation.push(page);
            }
        } else if current.len() == wanted.len() + 1 && current.starts_with(&wanted) {
            self.navigation.pop();
        } else {
            self.navigation.replace(&wanted);
        }
    }
}

/// The primary menu (DESIGN.md, Linux): Import Bundle…, Hubs, Network Adapters, Diagnostics,
/// Admin, Preferences, Keyboard Shortcuts, About GrouPN, Quit. Keyboard Shortcuts exists with its
/// action disabled until its milestone.
fn primary_menu(quit_section: &gio::Menu) -> gio::Menu {
    let menu = gio::Menu::new();
    let import = gio::Menu::new();
    import.append(Some(strings::MENU_IMPORT_BUNDLE), Some("app.import-bundle"));
    menu.append_section(None, &import);
    let more = gio::Menu::new();
    more.append(Some(strings::HUBS_TITLE), Some("app.hubs"));
    more.append(Some(strings::ADAPTERS_MENU), Some("app.adapters"));
    more.append(Some(strings::MENU_DIAGNOSTICS), Some("app.diagnostics"));
    more.append(Some(strings::MENU_ADMIN), Some("app.admin"));
    menu.append_section(None, &more);
    let app_items = gio::Menu::new();
    app_items.append(Some(strings::MENU_PREFERENCES), Some("app.preferences"));
    app_items.append(Some(strings::MENU_SHORTCUTS), Some("app.shortcuts"));
    app_items.append(Some(&strings::menu_about()), Some("app.about"));
    menu.append_section(None, &app_items);
    menu.append_section(None, quit_section);
    menu
}
