//! The Peers view and a peer's page (design/screens/ScreenAllPeers.dc.html): search, the count,
//! what a hub that is not listed as usual needs said, one row per peer; the page shows presence,
//! the addresses, published subnets and services.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    lan::{
        AddressEntry, DeviceNames, HubNotice, LanModel, PeerDetail, PeerNameRow, PeerRow,
        SubnetGroup,
    },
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
    hubs_link: gtk::Button,
    notices: gtk::Box,
    list: gtk::ListBox,
    no_match: gtk::Label,
    sink: Sink,
    stacked: Cell<bool>,
    /// The rows, and whether they were drawn stacked.
    shown: RefCell<(Vec<PeerRow>, bool)>,
    shown_notices: RefCell<Vec<HubNotice>>,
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
        let (count_line, hubs_link) = lan_view::count_line(&count, sink);
        content.append(&count_line);
        let notices = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .visible(false)
            .build();
        content.append(&notices);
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
            hubs_link,
            notices,
            list,
            no_match,
            sink: sink.clone(),
            stacked: Cell::new(false),
            shown: RefCell::new((Vec::new(), false)),
            shown_notices: RefCell::new(Vec::new()),
        }
    }

    /// Puts each row's addresses under its text, for large text in a narrow window.
    pub fn set_stacked(&self, stacked: bool) {
        self.stacked.set(stacked);
    }

    pub fn render(&self, lan: &LanModel) {
        self.message.render(&lan.peers_message());
        render_stale(&self.stale, lan.stale_peers_error());
        let page = if lan.is_peers_message_visible() {
            "message"
        } else if lan.is_peers_empty() {
            "empty"
        } else {
            "list"
        };
        self.pages.set_visible_child_name(page);
        self.count.set_label(&lan.peers_count_line());
        self.hubs_link.set_visible(lan.hubs_link().is_some());
        self.hubs_link
            .set_label(lan.hubs_link().unwrap_or_default());
        self.render_notices(lan.hub_notices());
        let appears = lan.is_no_match() && !self.no_match.is_visible();
        self.no_match.set_visible(lan.is_no_match());
        self.no_match.set_label(&lan.no_match_text());
        // Said once as the search stops matching, not on every key typed after.
        if appears {
            announce(&self.no_match, &lan.no_match_text());
        }

        let rows = lan.peer_rows();
        self.list.set_visible(!rows.is_empty());
        let shown = (rows, self.stacked.get());
        if *self.shown.borrow() == shown {
            return;
        }
        self.list.remove_all();
        for row in &shown.0 {
            self.list.append(&peer_row(row, shown.1, &self.sink));
        }
        *self.shown.borrow_mut() = shown;
    }

    fn render_notices(&self, notices: Vec<HubNotice>) {
        if *self.shown_notices.borrow() == notices {
            return;
        }
        lan_view::clear(&self.notices);
        for notice in &notices {
            self.notices.append(&hub_notice(notice));
        }
        self.notices.set_visible(!notices.is_empty());
        *self.shown_notices.borrow_mut() = notices;
    }
}

/// "office can't be reached" with what that means for its peers, under the count.
fn hub_notice(notice: &HubNotice) -> gtk::Box {
    // The "i" in a circle; GNOME draws `dialog-information-symbolic` as a light bulb.
    let (icon, title_classes): (_, &[&str]) = if notice.is_warning {
        ("dialog-warning-symbolic", &["heading", "groupn-error"])
    } else {
        ("help-about-symbolic", &["heading"])
    };
    let image = gtk::Image::builder()
        .icon_name(icon)
        .valign(gtk::Align::Start)
        .margin_top(2)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    if notice.is_warning {
        image.add_css_class("groupn-error");
    }
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .build();
    text.append(&wrapped(&notice.title, title_classes));
    text.append(&wrapped(&notice.body, &["dim-label"]));
    let row = gtk::Box::builder().spacing(8).build();
    row.append(&image);
    row.append(&text);
    row
}

fn wrapped(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(classes.to_vec())
        .build()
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
    /// Holds `address` and `path`, or an entry per address with the subnets under them.
    addresses: adw::PreferencesGroup,
    address: adw::ActionRow,
    path: adw::ActionRow,
    names: adw::PreferencesGroup,
    subnets: adw::PreferencesGroup,
    services: adw::PreferencesGroup,
    services_note: gtk::Label,
    phone_note: gtk::Label,
    sink: Sink,
    shown: RefCell<Option<(PeerDetail, bool, Option<String>)>>,
    address_text: Rc<RefCell<String>>,
    entry_rows: RefCell<Vec<gtk::Widget>>,
    shown_names: RefCell<DeviceNames>,
    name_rows: RefCell<Vec<gtk::Widget>>,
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
        let addresses = adw::PreferencesGroup::new();
        addresses.add(&address);
        addresses.add(&path);

        let names = adw::PreferencesGroup::builder()
            .title(strings::PEER_NAMES)
            .visible(false)
            .build();
        let subnets = adw::PreferencesGroup::new();
        let services = adw::PreferencesGroup::new();
        let services_note = wrapped("", &["dim-label"]);
        let phone_note = gtk::Label::builder()
            .label(strings::PHONE_NOTE)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();

        let content = column();
        content.append(&name);
        content.append(&subtitle);
        content.append(&addresses);
        content.append(&names);
        content.append(&subnets);
        content.append(&services);
        content.append(&services_note);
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
            addresses,
            address,
            path,
            names,
            subnets,
            services,
            services_note,
            phone_note,
            sink: sink.clone(),
            shown: RefCell::new(None),
            address_text,
            entry_rows: RefCell::new(Vec::new()),
            shown_names: RefCell::new(DeviceNames::None),
            name_rows: RefCell::new(Vec::new()),
            subnet_rows: RefCell::new(Vec::new()),
            service_rows: RefCell::new(Vec::new()),
        }
    }

    pub fn render(&self, lan: &LanModel) {
        self.message.render(&lan.peers_message());
        render_stale(&self.stale, lan.stale_peers_error());
        let detail = lan.detail();
        let page = match &detail {
            _ if lan.is_peers_message_visible() => "message",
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
        self.show_addresses(detail);
        self.show_names(&detail.names);
        self.services.set_title(&detail.services_title);
        self.services_note
            .set_visible(detail.services_note.is_some());
        self.services_note
            .set_label(detail.services_note.as_deref().unwrap_or_default());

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
        self.phone_note.set_visible(detail.is_phone_note_visible);
    }

    /// The names that lead to the peer, each with Copy, or why none works here.
    fn show_names(&self, names: &DeviceNames) {
        if *self.shown_names.borrow() == *names {
            return;
        }
        // Drawing the names again would drop focus: it goes back to the same Copy button.
        let focused = lan_view::focused_key(&self.names, COPY_PREFIX);
        for row in self.name_rows.borrow_mut().drain(..) {
            self.names.remove(&row);
        }
        self.names.set_visible(*names != DeviceNames::None);
        let (intro, rows): (&str, Vec<gtk::Widget>) = match names {
            DeviceNames::None => ("", Vec::new()),
            DeviceNames::Unsupported => {
                let notice = hub_notice(&HubNotice {
                    title: strings::PEER_NAMES_OFF_TITLE.to_owned(),
                    body: strings::PEER_NAMES_OFF_BODY.to_owned(),
                    is_warning: false,
                });
                ("", vec![notice.upcast()])
            }
            DeviceNames::Names { intro, rows } => (
                intro.as_str(),
                rows.iter()
                    .map(|name| name_entry(name, &self.sink).upcast())
                    .collect(),
            ),
        };
        self.names.set_description(Some(intro));
        for row in rows {
            self.names.add(&row);
            self.name_rows.borrow_mut().push(row);
        }
        if let Some(key) = focused {
            lan_view::focus_named(&self.names, &key);
        }
        *self.shown_names.borrow_mut() = names.clone();
    }

    /// With one hub, Address and Path with the subnets in a group of their own; with several, an
    /// entry per address with the subnets under them.
    fn show_addresses(&self, detail: &PeerDetail) {
        let is_single = detail.entries.is_empty();
        self.address.set_visible(is_single);
        self.address.set_subtitle(&detail.address);
        name_titled(&self.address);
        self.address_text.replace(detail.address.clone());
        self.path.set_visible(is_single && detail.path.is_some());
        self.path
            .set_subtitle(detail.path.as_deref().unwrap_or_default());
        name_titled(&self.path);

        // Drawing the entries again would drop focus: it goes back to the same Copy button.
        let focused = lan_view::focused_key(&self.addresses, COPY_PREFIX);
        for row in self.entry_rows.borrow_mut().drain(..) {
            self.addresses.remove(&row);
        }
        for row in self.subnet_rows.borrow_mut().drain(..) {
            self.subnets.remove(&row);
        }
        self.subnets
            .set_visible(is_single && !detail.subnets.is_empty());
        if is_single {
            for group in &detail.subnets {
                self.subnets.set_title(&group.label);
                self.subnets.set_description(Some(&group.hint));
                for subnet in &group.subnets {
                    let row = adw::ActionRow::builder()
                        .title(subnet)
                        .css_classes(["monospace"])
                        .build();
                    self.subnets.add(&row);
                    self.subnet_rows.borrow_mut().push(row.upcast());
                }
            }
            return;
        }
        let entries = detail
            .entries
            .iter()
            .map(|entry| address_entry(entry, &self.sink));
        let subnets = detail.subnets.iter().map(subnet_entry);
        for row in entries.chain(subnets) {
            self.addresses.add(&row);
            self.entry_rows.borrow_mut().push(row.upcast());
        }
        if let Some(key) = focused {
            lan_view::focus_named(&self.addresses, &key);
        }
    }
}

/// What the Copy button of every address and name is named with, before what it copies.
const COPY_PREFIX: &str = "copy-";

/// "On office", the address there and how it is reached, with Copy.
fn address_entry(entry: &AddressEntry, sink: &Sink) -> adw::PreferencesRow {
    let copied = Intent::CopyAddress(entry.address.clone());
    let copy = copy_button(&entry.address, &entry.copy_name, copied, sink);
    labelled_row(&entry.label, &entry.address, &entry.state, Some(&copy))
}

/// The Copy button for `text`, which a screen reader hears as `name`.
fn copy_button(text: &str, name: &str, copied: Intent, sink: &Sink) -> gtk::Button {
    let copy = gtk::Button::builder()
        .label(strings::ACTION_COPY)
        .valign(gtk::Align::Center)
        .build();
    // Its own label names a button before the property does.
    copy.reset_relation(gtk::AccessibleRelation::LabelledBy);
    copy.update_property(&[gtk::accessible::Property::Label(name)]);
    copy.set_widget_name(&format!("{COPY_PREFIX}{text}"));
    copy.connect_clicked(intent::on(sink, copied));
    copy
}

/// A name that leads to the peer over what it is, with Copy.
fn name_entry(name: &PeerNameRow, sink: &Sink) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&name.name)
        .subtitle(&name.note)
        .use_markup(false)
        .build();
    name_row(
        &row,
        &[name.name.as_str(), &name.note].join(strings::NAME_SEPARATOR),
    );
    let copied = Intent::CopyName(name.name.clone());
    row.add_suffix(&copy_button(&name.name, &name.copy_name, copied, sink));
    row
}

fn subnet_entry(group: &SubnetGroup) -> adw::PreferencesRow {
    labelled_row(&group.label, &group.subnets.join("\n"), &group.hint, None)
}

/// A row with a caption over a value in fixed-width digits and a line under it.
fn labelled_row(
    label: &str,
    value: &str,
    note: &str,
    action: Option<&gtk::Button>,
) -> adw::PreferencesRow {
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    text.append(&wrapped(label, &["dim-label", "caption"]));
    let shown = wrapped(value, &["monospace"]);
    shown.set_selectable(true);
    text.append(&shown);
    text.append(&wrapped(note, &["dim-label", "caption"]));
    let content = gtk::Box::builder()
        .spacing(12)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&text);
    if let Some(action) = action {
        content.append(action);
    }
    let row = adw::PreferencesRow::builder()
        .activatable(false)
        .child(&content)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(
        &[label, value, note].join(strings::NAME_SEPARATOR),
    )]);
    row
}

/// A row's addresses, each after its hub's name where hubs are named, and "2 more".
fn row_addresses(row: &PeerRow, side: gtk::Align) -> gtk::Box {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .valign(gtk::Align::Center)
        .build();
    for shown in &row.addresses {
        let line = gtk::Box::builder().spacing(6).halign(side).build();
        if let Some(hub) = &shown.hub {
            // Without a width of its own, a long row squeezes a short name until it breaks.
            let chars = i32::try_from(hub.chars().count())
                .map_or(HUB_NAME_CHARS, |count| count.min(HUB_NAME_CHARS));
            line.append(
                &gtk::Label::builder()
                    .label(hub)
                    .xalign(if side == gtk::Align::Start { 0.0 } else { 1.0 })
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .width_chars(chars)
                    .max_width_chars(HUB_NAME_CHARS)
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
        }
        line.append(
            &gtk::Label::builder()
                .label(&shown.address)
                .css_classes(["dim-label", "monospace", "numeric"])
                .build(),
        );
        column.append(&line);
    }
    if let Some(more) = &row.more {
        column.append(
            &gtk::Label::builder()
                .label(more)
                .halign(side)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
    column
}

/// How wide a hub's name may get beside an address before it wraps.
const HUB_NAME_CHARS: i32 = 12;

fn peer_row(row: &PeerRow, stacked: bool, sink: &Sink) -> adw::ActionRow {
    let widget = adw::ActionRow::builder()
        .title(&row.name)
        .subtitle(&row.line)
        .activatable(true)
        .use_markup(false)
        .build();
    if let Some(also) = &row.also {
        lan_view::add_line(&widget, also, &["caption"]);
    }
    name_row(&widget, &row.accessible_name);
    widget.add_prefix(&lan_view::presence_dot(row.dot));
    let under = stacked && lan_view::add_under(&widget, &row_addresses(row, gtk::Align::Start));
    if !under {
        widget.add_suffix(&row_addresses(row, gtk::Align::End));
    }
    widget.add_suffix(
        &gtk::Image::builder()
            .icon_name("go-next-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    widget.connect_activated(intent::on(sink, Intent::OpenPeer(row.key.clone())));
    widget
}

/// A failed read while older lists still show: a banner above them.
pub fn render_stale(banner: &adw::Banner, error: Option<&str>) {
    reveal(banner, error.is_some());
    if let Some(error) = error {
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
