//! Admin's Services area, opened from the hub's Services row: every peer with how many services
//! it announces, then one peer's services pushed over it, with the node note, Add Service…, and
//! each service's Edit… and Remove.

use std::cell::RefCell;

use adw::prelude::*;
use groupn_linux_core::{
    admin::{AdminModel, AdminServiceRow, Section, ServicesPeerRow},
    strings,
};

use crate::{
    admin_view::{label, name_row, restore_focus, show, warning_card},
    intent::{self, Intent, Sink},
    lan_view::{self, MenuItem},
    peers_view::{column, scrolled},
};

/// What a peer's services were last drawn from, so a render that changes nothing keeps focus.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ServicesShown {
    rows: Vec<AdminServiceRow>,
    can_change: bool,
}

pub struct ServicesArea {
    /// The list of peers, shown in the area page.
    pub list: gtk::ScrolledWindow,
    /// One peer's services, shown in the page pushed over the list.
    pub peer: gtk::ScrolledWindow,
    list_error: gtk::Label,
    peers: adw::PreferencesGroup,
    node_note: gtk::Box,
    node_note_text: gtk::Label,
    error: gtk::Label,
    notice: gtk::Label,
    add: gtk::Button,
    full_note: gtk::Label,
    services: adw::PreferencesGroup,
    empty: gtk::Label,
    sink: Sink,
    shown_peers: RefCell<Option<Vec<ServicesPeerRow>>>,
    peer_rows: RefCell<Vec<gtk::Widget>>,
    shown_services: RefCell<Option<ServicesShown>>,
    service_rows: RefCell<Vec<gtk::Widget>>,
}

impl ServicesArea {
    pub fn new(sink: &Sink) -> Self {
        let list_error = label("", &["groupn-error"]);
        let peers = adw::PreferencesGroup::new();
        let list_page = column();
        list_page.append(&label(strings::ADMIN_SERVICES_INTRO, &[]));
        list_page.append(&list_error);
        list_page.append(&peers);

        let (node_note, node_note_text) = warning_card();
        let error = label("", &["groupn-error"]);
        let notice = label("", &["dim-label"]);
        let add = gtk::Button::builder()
            .label(strings::ADD_SERVICE)
            .halign(gtk::Align::Start)
            .css_classes(["suggested-action"])
            .build();
        add.connect_clicked(intent::on(sink, Intent::AdminEditService(None)));
        let full_note = label("", &["dim-label", "caption"]);
        let services = adw::PreferencesGroup::new();
        let empty = label("", &["dim-label"]);
        let peer_page = column();
        for widget in [
            node_note.upcast_ref::<gtk::Widget>(),
            error.upcast_ref(),
            notice.upcast_ref(),
            add.upcast_ref(),
            full_note.upcast_ref(),
            services.upcast_ref(),
            empty.upcast_ref(),
            label(strings::ADMIN_SIGNS_NOTE, &["dim-label", "caption"]).upcast_ref(),
        ] {
            peer_page.append(widget);
        }

        Self {
            list: scrolled(&list_page),
            peer: scrolled(&peer_page),
            list_error,
            peers,
            node_note,
            node_note_text,
            error,
            notice,
            add,
            full_note,
            services,
            empty,
            sink: sink.clone(),
            shown_peers: RefCell::new(None),
            peer_rows: RefCell::new(Vec::new()),
            shown_services: RefCell::new(None),
            service_rows: RefCell::new(Vec::new()),
        }
    }

    pub fn render(&self, admin: &AdminModel) {
        let services = &admin.services;
        let on_list = admin.section() == Section::Services;
        show(&self.list_error, services.error().filter(|_| on_list));
        self.render_peers(services.rows());

        let note = services.node_note();
        self.node_note.set_visible(note.is_some());
        self.node_note_text
            .set_label(note.as_deref().unwrap_or_default());
        show(&self.error, services.error().filter(|_| !on_list));
        show(&self.notice, services.notice());
        let can_change = admin.can_change();
        self.add.set_sensitive(can_change && !services.is_full());
        let full = services.is_full().then(|| services.full_note());
        show(&self.full_note, full.as_deref());
        let empty = services.is_empty().then(|| services.empty_text());
        show(&self.empty, empty.as_deref());
        self.render_services(ServicesShown {
            rows: services.service_rows(),
            can_change,
        });

        let first_peer = self.peer_rows.borrow().first().cloned();
        restore_focus(&self.list, first_peer.as_slice());
        let mut targets = vec![self.add.clone().upcast()];
        targets.extend(self.service_rows.borrow().first().cloned());
        restore_focus(&self.peer, &targets);
    }

    fn render_peers(&self, rows: &[ServicesPeerRow]) {
        if self.shown_peers.borrow().as_deref() == Some(rows) {
            return;
        }
        for row in self.peer_rows.borrow_mut().drain(..) {
            self.peers.remove(&row);
        }
        self.peers.set_visible(!rows.is_empty());
        for peer in rows {
            let row = adw::ActionRow::builder()
                .title(peer.title())
                .subtitle(peer.detail())
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            row.connect_activated(intent::on(
                &self.sink,
                Intent::AdminOpenPeerServices(peer.name.clone()),
            ));
            name_row(&row, &peer.accessible_name());
            self.peers.add(&row);
            self.peer_rows.borrow_mut().push(row.upcast());
        }
        *self.shown_peers.borrow_mut() = Some(rows.to_vec());
    }

    fn render_services(&self, shown: ServicesShown) {
        if self.shown_services.borrow().as_ref() == Some(&shown) {
            return;
        }
        for row in self.service_rows.borrow_mut().drain(..) {
            self.services.remove(&row);
        }
        self.services.set_visible(!shown.rows.is_empty());
        for service in &shown.rows {
            let row = adw::ActionRow::builder()
                .title(service.name())
                .subtitle(service.endpoint())
                .build();
            name_row(&row, &service.accessible_name());
            let suffix = gtk::Box::builder().spacing(6).build();
            lan_view::attach_menu(
                &row,
                &suffix,
                &service.options_name(),
                vec![
                    MenuItem {
                        label: strings::EDIT_SERVICE.to_owned(),
                        intent: Intent::AdminEditService(Some(service.index)),
                    },
                    MenuItem {
                        label: strings::REMOVE_SERVICE.to_owned(),
                        intent: Intent::AdminRemoveService(service.index),
                    },
                ],
                &self.sink,
            );
            suffix.set_sensitive(shown.can_change);
            row.add_suffix(&suffix);
            self.services.add(&row);
            self.service_rows.borrow_mut().push(row.upcast());
        }
        *self.shown_services.borrow_mut() = Some(shown);
    }
}
