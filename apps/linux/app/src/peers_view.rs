//! The Peers view and a peer's page (design/screens/ScreenPeers.dc.html): search, the count,
//! one row per peer; the page shows presence, the address, published subnets and services.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use groupn_linux_core::{
    lan::{LanModel, PeerDetail, PeerRow},
    strings,
};
use gtk::glib;

use crate::{
    admin_view::{banner, name_row, name_titled, reveal},
    dialogs::announce,
    intent::{self, Intent, Sink},
    lan_view::{self, LanMessage},
};

const MARGIN: i32 = 16;
const CLAMP: i32 = 560;

/// The Peers view.
pub struct PeersView {
    pub root: gtk::Box,
    message: LanMessage,
    stale: adw::Banner,
    pages: gtk::Stack,
    count: gtk::Label,
    change_hub: gtk::Button,
    list: gtk::ListBox,
    no_match: gtk::Label,
    sink: Sink,
    shown: RefCell<Vec<PeerRow>>,
}

impl PeersView {
    pub fn new(sink: &Sink) -> Self {
        let message = LanMessage::new(sink, "system-users-symbolic");
        let stale = banner("");

        let search = gtk::SearchEntry::builder()
            .placeholder_text(strings::SEARCH_PEERS)
            .hexpand(true)
            .build();
        search.update_property(&[gtk::accessible::Property::Label(strings::SEARCH_PEERS)]);
        let query = sink.clone();
        search.connect_search_changed(move |entry| {
            intent::send(&query, Intent::PeerQuery(entry.text().to_string()));
        });
        let top = gtk::Box::builder().spacing(8).build();
        top.append(&search);
        top.append(&lan_view::refresh_button(sink));

        let count = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["dim-label", "caption"])
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(strings::PEERS_LIST_NAME)]);
        let no_match = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();

        let content = column();
        content.append(&top);
        let (count_line, change_hub) = lan_view::count_line(&count, sink);
        content.append(&count_line);
        content.append(&list);
        content.append(&no_match);
        let empty = adw::StatusPage::builder()
            .icon_name("system-users-symbolic")
            .title(strings::PEERS_EMPTY_TITLE)
            .description(strings::PEERS_EMPTY_BODY)
            .vexpand(true)
            .build();

        let pages = page_stack();
        pages.add_named(&message.root, Some("message"));
        pages.add_named(&scrolled(&content), Some("list"));
        pages.add_named(&empty, Some("empty"));

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&stale);
        root.append(&pages);
        add_find_shortcut(&root, &search);

        Self {
            root,
            message,
            stale,
            pages,
            count,
            change_hub,
            list,
            no_match,
            sink: sink.clone(),
            shown: RefCell::new(Vec::new()),
        }
    }

    pub fn render(&self, lan: &LanModel) {
        self.message.render(lan);
        render_stale(&self.stale, lan);
        let page = if lan.is_message_visible() {
            "message"
        } else if lan.is_peers_empty() {
            "empty"
        } else {
            "list"
        };
        self.pages.set_visible_child_name(page);
        self.count.set_label(&lan.peers_count_line());
        self.change_hub.set_visible(lan.hub_name().is_some());
        let appears = lan.is_no_match() && !self.no_match.is_visible();
        self.no_match.set_visible(lan.is_no_match());
        self.no_match.set_label(&lan.no_match_text());
        // Said once as the search stops matching, not on every key typed after.
        if appears {
            announce(&self.no_match, &lan.no_match_text());
        }

        let rows = lan.peer_rows();
        self.list.set_visible(!rows.is_empty());
        if *self.shown.borrow() == rows {
            return;
        }
        self.list.remove_all();
        for row in &rows {
            self.list.append(&peer_row(row, &self.sink));
        }
        *self.shown.borrow_mut() = rows;
    }
}

/// A peer's page, pushed over the views with Back.
pub struct PeerPage {
    pub page: adw::NavigationPage,
    message: LanMessage,
    stale: adw::Banner,
    pages: gtk::Stack,
    gone: adw::StatusPage,
    name: gtk::Label,
    subtitle: gtk::Label,
    address: adw::ActionRow,
    path: adw::ActionRow,
    subnets: adw::PreferencesGroup,
    services: adw::PreferencesGroup,
    phone_note: gtk::Label,
    sink: Sink,
    shown: RefCell<Option<(PeerDetail, bool, Option<String>)>>,
    address_text: Rc<RefCell<String>>,
    subnet_rows: RefCell<Vec<gtk::Widget>>,
    service_rows: RefCell<Vec<gtk::Widget>>,
}

impl PeerPage {
    pub fn new(sink: &Sink, tag: &str) -> Self {
        let message = LanMessage::new(sink, "system-users-symbolic");
        let stale = banner("");
        let gone = adw::StatusPage::builder()
            .icon_name("system-users-symbolic")
            .vexpand(true)
            .build();

        let name = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["title-2"])
            .build();
        let subtitle = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();

        let copy = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(strings::COPY_ADDRESS)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        copy.update_property(&[gtk::accessible::Property::Label(strings::COPY_ADDRESS)]);
        let address_text = Rc::new(RefCell::new(String::new()));
        let copied = Rc::clone(&address_text);
        let copy_sink = sink.clone();
        copy.connect_clicked(move |_| {
            intent::send(&copy_sink, Intent::CopyAddress(copied.borrow().clone()));
        });
        let address = adw::ActionRow::builder()
            .title(strings::PEER_ADDRESS)
            .css_classes(["property"])
            .subtitle_selectable(true)
            .build();
        address.add_suffix(&copy);
        let path = adw::ActionRow::builder()
            .title(strings::PEER_PATH)
            .css_classes(["property"])
            .build();
        let address_group = adw::PreferencesGroup::new();
        address_group.add(&address);
        address_group.add(&path);

        let subnets = adw::PreferencesGroup::new();
        let services = adw::PreferencesGroup::builder()
            .title(strings::PEER_SERVICES)
            .build();
        let phone_note = gtk::Label::builder()
            .label(strings::PHONE_NOTE)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();

        let content = column();
        content.append(&name);
        content.append(&subtitle);
        content.append(&address_group);
        content.append(&subnets);
        content.append(&services);
        content.append(&phone_note);

        let pages = page_stack();
        pages.add_named(&message.root, Some("message"));
        pages.add_named(&gone, Some("gone"));
        pages.add_named(&scrolled(&content), Some("detail"));

        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&stale);
        body.append(&pages);
        let view = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.pack_end(&lan_view::refresh_button(sink));
        view.add_top_bar(&header);
        view.set_content(Some(&body));
        let page = adw::NavigationPage::builder()
            .child(&view)
            .title(strings::VIEW_PEERS)
            .tag(tag)
            .build();

        Self {
            page,
            message,
            stale,
            pages,
            gone,
            name,
            subtitle,
            address,
            path,
            subnets,
            services,
            phone_note,
            sink: sink.clone(),
            shown: RefCell::new(None),
            address_text,
            subnet_rows: RefCell::new(Vec::new()),
            service_rows: RefCell::new(Vec::new()),
        }
    }

    pub fn render(&self, lan: &LanModel) {
        self.message.render(lan);
        render_stale(&self.stale, lan);
        let detail = lan.detail();
        let page = match &detail {
            _ if lan.is_message_visible() => "message",
            Some(detail) if detail.is_gone => "gone",
            Some(_) | None => "detail",
        };
        self.pages.set_visible_child_name(page);
        let levels = !lan.is_changing_level();
        let shown = detail.map(|detail| (detail, levels, lan.hub_name().map(str::to_owned)));
        if *self.shown.borrow() == shown {
            return;
        }
        if let Some((detail, levels, hub)) = &shown {
            self.show(detail, *levels, hub.as_deref());
        }
        *self.shown.borrow_mut() = shown;
    }

    fn show(&self, detail: &PeerDetail, levels: bool, hub: Option<&str>) {
        self.page.set_title(&detail.name);
        self.gone.set_title(&detail.name);
        self.gone.set_description(Some(&detail.gone_text));
        self.name.set_label(&detail.name);
        self.subtitle.set_label(&detail.subtitle);
        self.address.set_subtitle(&detail.address);
        name_titled(&self.address);
        self.address_text.replace(detail.address.clone());
        self.path.set_visible(detail.path.is_some());
        self.path
            .set_subtitle(detail.path.as_deref().unwrap_or_default());
        name_titled(&self.path);

        for row in self.subnet_rows.borrow_mut().drain(..) {
            self.subnets.remove(&row);
        }
        self.subnets.set_visible(!detail.subnets.is_empty());
        self.subnets.set_title(detail.subnets_label);
        self.subnets.set_description(Some(&detail.subnet_hint));
        for subnet in &detail.subnets {
            let row = adw::ActionRow::builder()
                .title(subnet)
                .css_classes(["monospace"])
                .build();
            self.subnets.add(&row);
            self.subnet_rows.borrow_mut().push(row.upcast());
        }

        // Drawing the services again (a level change, a refresh) would drop focus: it goes back
        // to the same row's menu button.
        let focused = lan_view::focused_key(&self.services, lan_view::SERVICE_MENU_PREFIX);
        for row in self.service_rows.borrow_mut().drain(..) {
            self.services.remove(&row);
        }
        self.services.set_visible(detail.is_services_visible);
        for service in &detail.services {
            let row = lan_view::service_row(service, levels, hub, &self.sink);
            self.services.add(&row);
            self.service_rows.borrow_mut().push(row.upcast());
        }
        if detail.is_no_services_visible {
            let row = adw::ActionRow::builder()
                .title(&detail.no_services_text)
                .css_classes(["dim-label"])
                .build();
            self.services.add(&row);
            self.service_rows.borrow_mut().push(row.upcast());
        }
        if let Some(key) = focused {
            lan_view::focus_named(&self.services, &key);
        }
        self.phone_note.set_visible(detail.is_phone);
    }
}

fn peer_row(row: &PeerRow, sink: &Sink) -> adw::ActionRow {
    let widget = adw::ActionRow::builder()
        .title(&row.name)
        .subtitle(&row.line)
        .activatable(true)
        .use_markup(false)
        .build();
    name_row(&widget, &row.accessible_name);
    widget.add_prefix(&lan_view::presence_dot(row.is_online));
    widget.add_suffix(
        &gtk::Label::builder()
            .label(&row.address)
            .css_classes(["dim-label", "monospace", "numeric"])
            .build(),
    );
    widget.add_suffix(
        &gtk::Image::builder()
            .icon_name("go-next-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    widget.connect_activated(intent::on(sink, Intent::OpenPeer(row.name.clone())));
    widget
}

/// A failed read while older lists still show: a banner above them.
pub fn render_stale(banner: &adw::Banner, lan: &LanModel) {
    reveal(banner, lan.has_stale_error());
    if let Some(error) = lan.error() {
        banner.set_title(error);
    }
}

/// A stack of a view's states, each as narrow as its own content, so a hidden state never
/// widens the window under large text.
pub fn page_stack() -> gtk::Stack {
    gtk::Stack::builder().hhomogeneous(false).build()
}

pub fn column() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(MARGIN)
        .margin_bottom(MARGIN)
        .margin_start(MARGIN)
        .margin_end(MARGIN)
        .build()
}

pub fn scrolled(content: &gtk::Box) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder()
        .maximum_size(CLAMP)
        .child(content)
        .build();
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build()
}

/// Ctrl+F focuses the search field while the view shows.
fn add_find_shortcut(root: &gtk::Box, search: &gtk::SearchEntry) {
    let search = search.clone();
    let shortcut = gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>f"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if !search.is_mapped() {
                return glib::Propagation::Proceed;
            }
            search.grab_focus();
            glib::Propagation::Stop
        })),
    );
    let controller = gtk::ShortcutController::new();
    controller.set_scope(gtk::ShortcutScope::Global);
    controller.add_shortcut(shortcut);
    root.add_controller(controller);
}
