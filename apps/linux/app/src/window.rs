//! The main window: an AdwNavigationView whose root page holds the header bar with the view
//! switcher and the primary menu, and the pages (starting, unreachable, first run, the views).
//! Import Bundle is pushed over it with Back.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use groupn_linux_core::{
    shell::{Page, Shell},
    strings,
};
use gtk::gio;
use shared::PRODUCT_NAME;

use crate::{first_run_view::FirstRunView, status_view::StatusView};

const DEFAULT_WIDTH: i32 = 400;
const DEFAULT_HEIGHT: i32 = 760;
const MIN_WIDTH: i32 = 360;
const MIN_HEIGHT: i32 = 560;
/// Below this width the four view titles no longer fit in the header bar, so the switcher moves
/// to a bar at the bottom.
const NARROW_MAX_WIDTH_SP: f64 = 550.0;
const IMPORT_TAG: &str = "import";

/// The views' names in the view stack, in switcher order (Ctrl+1 to Ctrl+4).
pub const VIEWS: [&str; 4] = ["status", "peers", "services", "rules"];

pub struct Window {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub views: adw::ViewStack,
    pub status: StatusView,
    pub first_run: FirstRunView,
    pub import: FirstRunView,
    pub import_page: adw::NavigationPage,
    pub navigation: adw::NavigationView,
    pub try_again: gtk::Button,
    pub breakpoint: adw::Breakpoint,
    header: adw::HeaderBar,
    switcher: adw::ViewSwitcher,
    switcher_bar: adw::ViewSwitcherBar,
    window_title: adw::WindowTitle,
    menu_button: gtk::MenuButton,
    quit_section: gio::Menu,
    quit_label: RefCell<String>,
    pages: gtk::Stack,
    narrow: Cell<bool>,
}

impl Window {
    pub fn new(app: &adw::Application) -> Self {
        let status = StatusView::new();
        let first_run = FirstRunView::new();
        let import = FirstRunView::new();

        let views = adw::ViewStack::new();
        views.add_titled_with_icon(
            &status.root,
            Some(VIEWS[0]),
            strings::VIEW_STATUS,
            "network-vpn-symbolic",
        );
        for (name, title, icon) in [
            (VIEWS[1], strings::VIEW_PEERS, "system-users-symbolic"),
            (VIEWS[2], strings::VIEW_SERVICES, "network-server-symbolic"),
            (VIEWS[3], strings::VIEW_RULES, "view-list-symbolic"),
        ] {
            views.add_titled_with_icon(&not_yet_page(icon), Some(name), title, icon);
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

        Self {
            window,
            toasts,
            views,
            status,
            first_run,
            import,
            import_page,
            navigation,
            try_again,
            breakpoint,
            header,
            switcher,
            switcher_bar,
            window_title,
            menu_button,
            quit_section,
            quit_label: RefCell::new(String::new()),
            pages,
            narrow: Cell::new(false),
        }
    }

    /// Notes whether the narrow breakpoint applies; the next render moves the switcher.
    pub fn set_narrow(&self, narrow: bool) {
        self.narrow.set(narrow);
    }

    pub fn render(&self, shell: &Shell) {
        let page = shell.page();
        let on_views = matches!(page, Page::Main | Page::ImportBundle);
        self.pages.set_visible_child_name(match page {
            Page::Starting => "starting",
            Page::Unreachable => "unreachable",
            Page::FirstRun => "first-run",
            Page::Main | Page::ImportBundle => "main",
        });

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

        let import_shown = self
            .navigation
            .visible_page_tag()
            .is_some_and(|tag| tag == IMPORT_TAG);
        if page == Page::ImportBundle && !import_shown {
            self.navigation.push(&self.import_page);
        } else if page != Page::ImportBundle && import_shown {
            self.navigation.pop();
        }

        self.status.render(&shell.status);
        self.first_run.render(&shell.first_run);
        self.import.render(&shell.first_run);

        let quit_label = shell.status.quit_label();
        if *self.quit_label.borrow() != quit_label {
            self.quit_section.remove_all();
            self.quit_section
                .append(Some(&quit_label), Some("app.quit"));
            *self.quit_label.borrow_mut() = quit_label;
        }
    }
}

/// The primary menu (DESIGN.md, Linux): Import Bundle…, Diagnostics, Admin, Preferences,
/// Keyboard Shortcuts, About GrouPN, Quit. The later items exist with their actions disabled.
fn primary_menu(quit_section: &gio::Menu) -> gio::Menu {
    let menu = gio::Menu::new();
    let import = gio::Menu::new();
    import.append(Some(strings::MENU_IMPORT_BUNDLE), Some("app.import-bundle"));
    menu.append_section(None, &import);
    let more = gio::Menu::new();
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

fn not_yet_page(icon: &str) -> adw::StatusPage {
    adw::StatusPage::builder()
        .icon_name(icon)
        .title(strings::NOT_YET_TITLE)
        .description(strings::NOT_YET_BODY)
        .build()
}
