//! The Services view and this device's services (design/screens/ScreenServices.dc.html): the
//! peers' services grouped by peer with an All or Reachable filter, and the link to the page
//! where this device's own services are announced, hidden, added, edited and removed.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    lan::{LanModel, ServiceFilter, ServiceGroup},
    local::{LocalServiceRow, LocalServices},
    shell::Read,
    strings,
};

use crate::{
    admin_view::{banner, name_row},
    intent::{self, Intent, Sink},
    lan_view::{self, LanMessage, MenuItem},
    peers_view::{column, page_stack, render_stale, scrolled},
    status_view::stacked_orientation,
};

const FILTER_ALL: &str = "all";
const FILTER_REACHABLE: &str = "reachable";

/// The Services view.
pub struct ServicesView {
    pub root: gtk::Box,
    message: LanMessage,
    stale: adw::Banner,
    pages: gtk::Stack,
    filter: adw::ToggleGroup,
    count: gtk::Label,
    count_line: gtk::Box,
    groups: gtk::Box,
    none_reachable: gtk::Label,
    saved_note: gtk::Label,
    refresh: gtk::Button,
    link: adw::ActionRow,
    sink: Sink,
    updating: Rc<Cell<bool>>,
    shown: RefCell<(Vec<ServiceGroup>, bool, Option<String>)>,
}

impl ServicesView {
    pub fn new(sink: &Sink) -> Self {
        let message = LanMessage::new(sink, "network-server-symbolic");
        let stale = banner("");

        let filter = adw::ToggleGroup::builder().homogeneous(true).build();
        for name in [FILTER_ALL, FILTER_REACHABLE] {
            filter.add(adw::Toggle::builder().name(name).build());
        }
        filter.set_active_name(Some(FILTER_ALL));
        filter.update_property(&[gtk::accessible::Property::Label(
            strings::SERVICES_FILTER_NAME,
        )]);
        let top = gtk::Box::builder().spacing(8).build();
        filter.set_hexpand(true);
        top.append(&filter);
        let refresh = lan_view::refresh_button(sink);
        top.append(&refresh);
        let saved_note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["card", "groupn-note"])
            .accessible_role(gtk::AccessibleRole::Status)
            .build();

        let groups = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .build();
        groups.update_property(&[gtk::accessible::Property::Label(
            strings::SERVICES_LIST_NAME,
        )]);
        let none_reachable = gtk::Label::builder()
            .label(strings::NONE_REACHABLE)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();
        let count = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["dim-label", "caption"])
            .build();
        let (count_line, _) = lan_view::count_line(&count, sink);
        let content = column();
        content.append(&saved_note);
        content.append(&top);
        content.append(&count_line);
        content.append(&groups);
        content.append(&none_reachable);

        let announce = lan_view::pill(strings::ANNOUNCE_FROM_DEVICE);
        announce.connect_clicked(intent::on(sink, Intent::ShowLocalServices));
        let empty = adw::StatusPage::builder()
            .icon_name("network-server-symbolic")
            .title(strings::SERVICES_EMPTY_TITLE)
            .description(strings::SERVICES_EMPTY_BODY)
            .child(&announce)
            .vexpand(true)
            .build();

        let pages = page_stack();
        pages.set_vexpand(true);
        pages.add_named(&message.root, Some("message"));
        pages.add_named(&scrolled(&content), Some("list"));
        pages.add_named(&empty, Some("empty"));

        // The agent keeps this device's services in any state, so the link always shows.
        let link = adw::ActionRow::builder()
            .title(strings::LOCAL_SERVICES_TITLE)
            .activatable(true)
            .build();
        link.add_suffix(
            &gtk::Image::builder()
                .icon_name("go-next-symbolic")
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        link.connect_activated(intent::on(sink, Intent::ShowLocalServices));
        let links = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .margin_start(16)
            .margin_end(16)
            .margin_bottom(16)
            .build();
        links.append(&link);
        let link_clamp = adw::Clamp::builder()
            .maximum_size(560)
            .child(&links)
            .build();

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&stale);
        root.append(&pages);
        root.append(&link_clamp);

        let view = Self {
            root,
            message,
            stale,
            pages,
            filter,
            count,
            count_line,
            groups,
            none_reachable,
            saved_note,
            refresh,
            link,
            sink: sink.clone(),
            updating: Rc::new(Cell::new(false)),
            shown: RefCell::new((Vec::new(), true, None)),
        };
        view.wire_filter();
        view
    }

    fn wire_filter(&self) {
        let sink = self.sink.clone();
        let updating = Rc::clone(&self.updating);
        self.filter.connect_active_name_notify(move |group| {
            if updating.get() {
                return;
            }
            let all = group.active_name().is_none_or(|name| name == FILTER_ALL);
            intent::send(&sink, Intent::ShowAllServices(all));
        });
    }

    /// Stacks the filter's toggles for large text in a narrow window.
    pub fn set_stacked(&self, stacked: bool) {
        self.filter.set_orientation(stacked_orientation(stacked));
    }

    pub fn render(&self, lan: &LanModel, local: &LocalServices) {
        self.message.render(&lan.services_message());
        render_stale(&self.stale, lan.error().filter(|_| lan.has_stale_error()));
        let page = if lan.is_services_message_visible() {
            "message"
        } else if lan.is_services_empty() {
            "empty"
        } else {
            "list"
        };
        self.pages.set_visible_child_name(page);
        self.link.set_subtitle(&local.link_subtitle());
        let saved = lan.is_saved_list();
        self.saved_note.set_visible(saved);
        self.saved_note.set_label(lan.saved_note());
        self.refresh.set_visible(!saved);

        self.updating.set(true);
        if let Some(toggle) = self.filter.toggle_by_name(FILTER_ALL) {
            toggle.set_label(Some(&lan.all_label()));
        }
        if let Some(toggle) = self.filter.toggle_by_name(FILTER_REACHABLE) {
            toggle.set_label(Some(&lan.reachable_label()));
        }
        self.filter.set_active_name(Some(match lan.filter {
            ServiceFilter::All => FILTER_ALL,
            ServiceFilter::Reachable => FILTER_REACHABLE,
        }));
        self.updating.set(false);
        self.none_reachable.set_visible(lan.is_none_reachable());
        let count = lan.services_count_line();
        self.count_line.set_visible(count.is_some());
        self.count.set_label(count.as_deref().unwrap_or_default());

        let groups = lan.service_groups();
        let levels = !lan.is_changing_level();
        let shown = (groups, levels, lan.hub_name().map(str::to_owned));
        if *self.shown.borrow() == shown {
            return;
        }
        // Drawing the list again (a level change, a refresh) would drop focus: it goes back to
        // the same row's menu button.
        let focused = lan_view::focused_key(&self.groups, lan_view::SERVICE_MENU_PREFIX);
        lan_view::clear(&self.groups);
        for group in &shown.0 {
            let widget = adw::PreferencesGroup::builder()
                .title(&group.heading)
                .build();
            for row in &group.rows {
                let hub = shown.2.as_deref();
                widget.add(&lan_view::service_row(row, levels, hub, &self.sink));
            }
            self.groups.append(&widget);
        }
        if let Some(key) = focused {
            lan_view::focus_named(&self.groups, &key);
        }
        *self.shown.borrow_mut() = shown;
    }
}

/// This device's services, pushed over the views with Back.
pub struct LocalServicesPage {
    pub page: adw::NavigationPage,
    pages: gtk::Stack,
    failed: adw::StatusPage,
    list: gtk::ListBox,
    empty: gtk::Label,
    add: gtk::Button,
    full: gtk::Label,
    error: gtk::Label,
    sink: Sink,
    shown: RefCell<Option<(Vec<LocalServiceRow>, u64, bool)>>,
}

impl LocalServicesPage {
    pub fn new(sink: &Sink, tag: &str) -> Self {
        let intro = gtk::Label::builder()
            .label(strings::local_services_intro())
            .xalign(0.0)
            .wrap(true)
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(
            strings::LOCAL_SERVICES_TITLE,
        )]);
        let empty = gtk::Label::builder()
            .label(strings::LOCAL_SERVICES_EMPTY)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();
        let add = gtk::Button::builder()
            .label(strings::ADD_SERVICE)
            .halign(gtk::Align::Start)
            .build();
        add.connect_clicked(intent::on(sink, Intent::EditService(None)));
        let full = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        let hint = gtk::Label::builder()
            .label(strings::LOCAL_SERVICES_HINT)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        let error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["groupn-error"])
            .build();

        let content = column();
        content.append(&intro);
        content.append(&error);
        content.append(&list);
        content.append(&empty);
        content.append(&add);
        content.append(&full);
        content.append(&hint);

        let loading = adw::Spinner::builder()
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let try_again = lan_view::pill(strings::TRY_AGAIN);
        try_again.connect_clicked(intent::on(sink, Intent::Read(Read::LocalServices)));
        let failed = adw::StatusPage::builder()
            .icon_name("network-server-symbolic")
            .title(strings::LOCAL_SERVICES_FAILED_TITLE)
            .child(&try_again)
            .vexpand(true)
            .build();

        let pages = page_stack();
        pages.add_named(&loading, Some("loading"));
        pages.add_named(&failed, Some("failed"));
        pages.add_named(&scrolled(&content), Some("list"));

        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&pages));
        let page = adw::NavigationPage::builder()
            .child(&view)
            .title(strings::LOCAL_SERVICES_TITLE)
            .tag(tag)
            .build();

        Self {
            page,
            pages,
            failed,
            list,
            empty,
            add,
            full,
            error,
            sink: sink.clone(),
            shown: RefCell::new(None),
        }
    }

    pub fn render(&self, local: &LocalServices) {
        let page = if local.is_load_failed() {
            "failed"
        } else if local.is_loaded() {
            "list"
        } else {
            "loading"
        };
        self.pages.set_visible_child_name(page);
        self.failed.set_description(local.error());
        self.error
            .set_visible(local.is_loaded() && local.error().is_some());
        self.error.set_label(local.error().unwrap_or_default());
        self.empty.set_visible(local.is_empty());
        self.add.set_sensitive(local.can_add());
        self.full.set_visible(local.is_full());
        self.full.set_label(&local.full_note());

        let rows = local.rows();
        self.list.set_visible(!rows.is_empty());
        let shown = Some((rows, local.rows_shown(), local.can_edit()));
        if *self.shown.borrow() == shown {
            return;
        }
        self.list.remove_all();
        if let Some((rows, _, can_edit)) = &shown {
            for row in rows {
                self.list.append(&local_row(row, *can_edit, &self.sink));
            }
        }
        *self.shown.borrow_mut() = shown;
    }
}

fn local_row(row: &LocalServiceRow, can_edit: bool, sink: &Sink) -> adw::ActionRow {
    let widget = adw::ActionRow::builder()
        .title(&row.name)
        .subtitle(&row.detail)
        .use_markup(false)
        .build();
    name_row(&widget, &row.accessible_name);
    let switch = gtk::Switch::builder()
        .active(row.announced)
        .valign(gtk::Align::Center)
        .sensitive(can_edit)
        .build();
    switch.update_property(&[gtk::accessible::Property::Label(&row.switch_name)]);
    let index = row.index;
    let sends = sink.clone();
    switch.connect_active_notify(move |switch| {
        intent::send(&sends, Intent::SetAnnounced(index, switch.is_active()));
    });
    let suffix = gtk::Box::builder()
        .spacing(4)
        .valign(gtk::Align::Center)
        .sensitive(can_edit)
        .build();
    suffix.append(&switch);
    lan_view::attach_menu(
        &widget,
        &suffix,
        &row.options_name,
        vec![
            MenuItem {
                label: strings::EDIT_SERVICE.to_owned(),
                intent: Intent::EditService(Some(index)),
            },
            MenuItem {
                label: strings::REMOVE_SERVICE.to_owned(),
                intent: Intent::RemoveService(index),
            },
        ],
        sink,
    );
    widget.add_suffix(&suffix);
    widget
}
