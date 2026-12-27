//! The Admin page (design/screens/ScreenAdmin.dc.html), pushed from the primary menu: the
//! unavailable and unlock states and the hub on one page, the area opened from the hub (Peers,
//! Bundles, Services, Server Settings, Audit Log) pushed over it, and a peer's services pushed
//! over Services, so Back leads one step back each time.

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use groupn_linux_core::{
    admin::{AdminModel, AdminPeerRow, AdminRead, AuditRow, KeyRow, Section},
    shell::Read,
    strings,
};

use crate::{
    admin_services_view::ServicesArea,
    admin_settings_view::SettingsArea,
    intent::{self, Intent, Sink},
    lan_view::{self, MenuItem},
    peers_view::{column, page_stack, scrolled},
};

/// What the key list was last drawn from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeysShown {
    keys: Vec<KeyRow>,
    selected: Option<usize>,
    unlocking: bool,
}

/// What the peers list was last drawn from, so a render that changes nothing keeps focus.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PeersShown {
    bundles: bool,
    rows: Vec<AdminPeerRow>,
    can_change: bool,
    can_name: bool,
}

/// What the menu button of every peer is named with, before the peer's name.
const PEER_MENU_PREFIX: &str = "peer-menu-";

pub struct AdminPage {
    pub page: adw::NavigationPage,
    pub area: adw::NavigationPage,
    /// A peer's services, pushed over the Services area.
    pub detail: adw::NavigationPage,
    services: ServicesArea,
    settings: SettingsArea,
    sections: gtk::Stack,
    unavailable: adw::StatusPage,
    unlock_error: gtk::Label,
    keys: adw::PreferencesGroup,
    no_keys: gtk::Label,
    look_again: gtk::Button,
    signing_hint: gtk::Label,
    unlock: gtk::Button,
    unlocked_as: gtk::Label,
    peers_row: adw::ActionRow,
    hub_error: gtk::Label,
    /// How to manage another hub; shown where there are several.
    other_hub: gtk::Box,
    areas: gtk::Stack,
    bundles_intro: gtk::Label,
    peers_error: gtk::Label,
    notice: gtk::Label,
    added: gtk::Box,
    added_text: gtk::Label,
    add: gtk::Button,
    peers: adw::PreferencesGroup,
    peers_empty: gtk::Label,
    old_hub: gtk::Box,
    old_hub_text: gtk::Label,
    signs_note: gtk::Label,
    audit_error: gtk::Label,
    audit: adw::PreferencesGroup,
    audit_empty: gtk::Label,
    sink: Sink,
    shown_keys: RefCell<Option<KeysShown>>,
    key_rows: RefCell<Vec<gtk::Widget>>,
    shown_peers: RefCell<Option<PeersShown>>,
    peer_rows: RefCell<Vec<gtk::Widget>>,
    shown_audit: RefCell<Option<Vec<AuditRow>>>,
    audit_rows: RefCell<Vec<gtk::Widget>>,
}

impl AdminPage {
    pub fn new(sink: &Sink, tag: &str, area_tag: &str, detail_tag: &str) -> Self {
        let unavailable = adw::StatusPage::builder()
            .icon_name("network-offline-symbolic")
            .title(strings::ADMIN_UNAVAILABLE_TITLE)
            .vexpand(true)
            .build();

        let unlock_error = label("", &["groupn-error"]);
        let keys = adw::PreferencesGroup::builder()
            .title(strings::ADMIN_KEY_LABEL)
            .build();
        let no_keys = label("", &["dim-label"]);
        let look_again = gtk::Button::builder()
            .label(strings::ADMIN_LOOK_AGAIN)
            .halign(gtk::Align::Start)
            .build();
        look_again.connect_clicked(intent::on(sink, Intent::Read(Read::Admin(AdminRead::Keys))));
        let signing_hint = label("", &["dim-label"]);
        let unlock = lan_view::pill(strings::ADMIN_UNLOCK_BUTTON);
        unlock.connect_clicked(intent::on(sink, Intent::AdminUnlock));
        let unlock_page = column();
        unlock_page.append(&label(&strings::admin_unlock_intro(), &[]));
        unlock_page.append(&unlock_error);
        unlock_page.append(&keys);
        unlock_page.append(&no_keys);
        unlock_page.append(&look_again);
        unlock_page.append(&unlock);
        unlock_page.append(&signing_hint);

        let unlocked_as = label("", &[]);
        unlocked_as.set_hexpand(true);
        let lock = gtk::Button::builder()
            .label(strings::ADMIN_LOCK)
            .valign(gtk::Align::Center)
            .build();
        lock.connect_clicked(intent::on(sink, Intent::AdminLock));
        let unlocked = gtk::Box::builder().spacing(12).build();
        unlocked.append(&unlocked_as);
        unlocked.append(&lock);
        let hub_error = label("", &["groupn-error"]);
        let peers_row = hub_row(strings::ADMIN_HUB_PEERS, "", Section::Peers, sink);
        let areas_group = adw::PreferencesGroup::new();
        areas_group.add(&peers_row);
        areas_group.add(&hub_row(
            strings::ADMIN_HUB_BUNDLES,
            strings::ADMIN_HUB_BUNDLES_DETAIL,
            Section::Bundles,
            sink,
        ));
        areas_group.add(&hub_row(
            strings::ADMIN_HUB_SERVICES,
            strings::ADMIN_HUB_SERVICES_DETAIL,
            Section::Services,
            sink,
        ));
        areas_group.add(&hub_row(
            strings::ADMIN_HUB_SETTINGS,
            strings::ADMIN_HUB_SETTINGS_DETAIL,
            Section::Settings,
            sink,
        ));
        areas_group.add(&hub_row(
            strings::ADMIN_HUB_AUDIT,
            strings::ADMIN_HUB_AUDIT_DETAIL,
            Section::AuditLog,
            sink,
        ));
        let hub_page = column();
        hub_page.append(&unlocked);
        hub_page.append(&hub_error);
        hub_page.append(&areas_group);
        let change_hub = gtk::Button::builder()
            .label(strings::CHANGE_HUB)
            .halign(gtk::Align::Start)
            .build();
        change_hub.connect_clicked(intent::on(sink, Intent::ShowHubs));
        let other_hub = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        other_hub.append(&label(
            strings::ADMIN_OTHER_HUB_NOTE,
            &["dim-label", "caption"],
        ));
        other_hub.append(&change_hub);
        hub_page.append(&other_hub);

        let sections = page_stack();
        sections.add_named(&unavailable, Some("unavailable"));
        sections.add_named(&scrolled(&unlock_page), Some("unlock"));
        sections.add_named(&scrolled(&hub_page), Some("hub"));
        let page = navigation_page(&sections, strings::ADMIN_UNLOCK_TITLE, tag);

        let bundles_intro = label(strings::ADMIN_BUNDLES_INTRO, &[]);
        let peers_error = label("", &["groupn-error"]);
        let notice = label("", &["dim-label"]);
        let added_text = label("", &[]);
        added_text.set_hexpand(true);
        let save_added = gtk::Button::builder()
            .label(strings::ADMIN_SAVE_BUNDLE)
            .valign(gtk::Align::Center)
            .css_classes(["suggested-action"])
            .build();
        let dismiss = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(strings::DISMISS)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        dismiss.update_property(&[gtk::accessible::Property::Label(strings::DISMISS)]);
        dismiss.connect_clicked(intent::on(sink, Intent::AdminDismissAdded));
        let added = gtk::Box::builder().spacing(8).css_classes(["card"]).build();
        added_text.set_margin_start(12);
        added_text.set_margin_top(8);
        added_text.set_margin_bottom(8);
        added.append(&added_text);
        added.append(&save_added);
        added.append(&dismiss);
        save_added.connect_clicked(intent::on(sink, Intent::AdminSaveAdded));
        let add = gtk::Button::builder()
            .label(strings::ADMIN_ADD_PEER)
            .halign(gtk::Align::Start)
            .css_classes(["suggested-action"])
            .build();
        add.connect_clicked(intent::on(sink, Intent::AdminAddPeer));
        let peers = adw::PreferencesGroup::new();
        let peers_empty = label(strings::ADMIN_PEERS_EMPTY, &["dim-label"]);
        let old_hub_text = label("", &[]);
        old_hub_text.set_hexpand(true);
        let old_hub = gtk::Box::builder().spacing(8).visible(false).build();
        old_hub.append(
            &gtk::Image::builder()
                .icon_name("help-about-symbolic")
                .valign(gtk::Align::Start)
                .margin_top(2)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        old_hub.append(&old_hub_text);
        let signs_note = label(strings::ADMIN_SIGNS_NOTE, &["dim-label", "caption"]);
        let peers_page = column();
        for widget in [
            bundles_intro.upcast_ref::<gtk::Widget>(),
            peers_error.upcast_ref(),
            notice.upcast_ref(),
            added.upcast_ref(),
            add.upcast_ref(),
            peers.upcast_ref(),
            peers_empty.upcast_ref(),
            old_hub.upcast_ref(),
            signs_note.upcast_ref(),
        ] {
            peers_page.append(widget);
        }

        let audit_error = label("", &["groupn-error"]);
        let audit = adw::PreferencesGroup::new();
        let audit_empty = label(strings::AUDIT_EMPTY, &["dim-label"]);
        let audit_page = column();
        audit_page.append(&audit_error);
        audit_page.append(&audit);
        audit_page.append(&audit_empty);
        audit_page.append(&label(strings::AUDIT_NOTE, &["dim-label", "caption"]));

        let services = ServicesArea::new(sink);
        let settings = SettingsArea::new(sink);
        let areas = page_stack();
        areas.add_named(&scrolled(&peers_page), Some("peers"));
        areas.add_named(&services.list, Some("services"));
        areas.add_named(&settings.content, Some("settings"));
        areas.add_named(&scrolled(&audit_page), Some("audit"));
        let area = navigation_page(&areas, strings::ADMIN_PEERS_TITLE, area_tag);
        let detail_content = page_stack();
        detail_content.add_named(&services.peer, Some("services"));
        let detail = navigation_page(&detail_content, strings::ADMIN_SERVICES_TITLE, detail_tag);

        Self {
            page,
            area,
            detail,
            services,
            settings,
            sections,
            unavailable,
            unlock_error,
            keys,
            no_keys,
            look_again,
            signing_hint,
            unlock,
            unlocked_as,
            peers_row,
            hub_error,
            other_hub,
            areas,
            bundles_intro,
            peers_error,
            notice,
            added,
            added_text,
            add,
            peers,
            peers_empty,
            old_hub,
            old_hub_text,
            signs_note,
            audit_error,
            audit,
            audit_empty,
            sink: sink.clone(),
            shown_keys: RefCell::new(None),
            key_rows: RefCell::new(Vec::new()),
            shown_peers: RefCell::new(None),
            peer_rows: RefCell::new(Vec::new()),
            shown_audit: RefCell::new(None),
            audit_rows: RefCell::new(Vec::new()),
        }
    }

    /// `knows_names` says whether the agent knows names of peers; where it does, a hub that takes
    /// none by hand is an older one.
    pub fn render(&self, admin: &AdminModel, knows_names: bool) {
        let section = admin.section();
        self.sections.set_visible_child_name(match section {
            Section::Unavailable => "unavailable",
            Section::Unlock => "unlock",
            _ => "hub",
        });
        self.page.set_title(
            &if section == Section::Unavailable || section == Section::Unlock {
                strings::ADMIN_UNLOCK_TITLE.to_owned()
            } else {
                admin
                    .hub_name()
                    .map_or_else(|| strings::ADMIN_TITLE.to_owned(), strings::admin_title_for)
            },
        );
        self.other_hub.set_visible(admin.hub_name().is_some());
        self.unavailable
            .set_description(Some(admin.unavailable_body()));
        self.render_unlock(admin);

        self.unlocked_as.set_label(&admin.unlocked_as());
        let peers_detail = admin.hub_peers_detail();
        if self.peers_row.subtitle().as_deref() != Some(peers_detail.as_str()) {
            self.peers_row.set_subtitle(&peers_detail);
            name_titled(&self.peers_row);
        }
        let hub_error = admin.peers_error().filter(|_| section == Section::Hub);
        show(&self.hub_error, hub_error);

        if section == Section::PeerServices {
            self.area.set_title(strings::ADMIN_SERVICES_TITLE);
            self.detail.set_title(&admin.title());
        } else if section.is_area() {
            self.area.set_title(&admin.title());
        }
        if section.is_area() {
            self.areas.set_visible_child_name(match section {
                Section::AuditLog => "audit",
                Section::Services | Section::PeerServices => "services",
                Section::Settings => "settings",
                _ => "peers",
            });
        }
        self.render_peers(admin, section == Section::Bundles);
        let old_hub = admin
            .old_names_hub(knows_names)
            .filter(|_| section == Section::Peers);
        self.old_hub.set_visible(old_hub.is_some());
        self.old_hub_text.set_label(&old_hub.unwrap_or_default());
        self.services.render(admin);
        self.settings.render(admin);
        self.render_audit(admin);
        match section {
            Section::Hub => restore_focus(&self.page, &[self.peers_row.clone().upcast()]),
            Section::Unlock => {
                let mut targets = self.key_rows.borrow().clone();
                targets.push(self.unlock.clone().upcast());
                targets.push(self.look_again.clone().upcast());
                restore_focus(&self.page, &targets);
            }
            Section::Peers | Section::Bundles => {
                let mut targets = vec![self.add.clone().upcast()];
                targets.extend(self.peer_rows.borrow().iter().cloned());
                restore_focus(&self.area, &targets);
            }
            Section::AuditLog => restore_focus(&self.area, &self.audit_rows.borrow()),
            _ => {}
        }
    }

    fn render_unlock(&self, admin: &AdminModel) {
        show(&self.unlock_error, admin.unlock_error());
        show(&self.signing_hint, admin.signing_hint());
        let no_keys = admin.has_no_keys();
        self.keys.set_visible(!admin.keys().is_empty());
        show(&self.no_keys, no_keys.then(|| admin.no_keys_text()));
        self.look_again.set_visible(no_keys);
        self.unlock.set_sensitive(admin.can_unlock());

        let shown = KeysShown {
            keys: admin.keys(),
            selected: admin.selected_key(),
            unlocking: admin.is_unlocking(),
        };
        if self.shown_keys.borrow().as_ref() == Some(&shown) {
            return;
        }
        for row in self.key_rows.borrow_mut().drain(..) {
            self.keys.remove(&row);
        }
        // Grouping turns a check into a radio, a role GTK cannot change once it is on screen, so
        // the whole group is built before any row is added.
        let checks: Vec<gtk::CheckButton> = shown
            .keys
            .iter()
            .enumerate()
            .map(|(index, _)| {
                gtk::CheckButton::builder()
                    .active(shown.selected == Some(index))
                    .sensitive(!shown.unlocking)
                    .build()
            })
            .collect();
        if let Some((first, rest)) = checks.split_first() {
            for check in rest {
                check.set_group(Some(first));
            }
        }
        for (index, (key, check)) in shown.keys.iter().zip(&checks).enumerate() {
            let row = adw::ActionRow::builder()
                .title(&key.title)
                .subtitle(&key.detail)
                .activatable_widget(check)
                .build();
            name_titled(&row);
            row.add_prefix(check);
            let sink = self.sink.clone();
            check.connect_toggled(move |check| {
                if check.is_active() {
                    intent::send(&sink, Intent::AdminSelectKey(index));
                }
            });
            self.keys.add(&row);
            self.key_rows.borrow_mut().push(row.upcast());
        }
        *self.shown_keys.borrow_mut() = Some(shown);
    }

    fn render_peers(&self, admin: &AdminModel, bundles: bool) {
        self.bundles_intro.set_visible(bundles);
        show(&self.peers_error, admin.peers_error());
        show(&self.notice, admin.notice());
        let added = admin.added_notice();
        self.added.set_visible(added.is_some());
        self.added_text
            .set_label(added.as_deref().unwrap_or_default());
        self.added.set_sensitive(admin.can_change());
        self.add.set_visible(!bundles);
        self.add.set_sensitive(admin.can_change());
        self.signs_note.set_visible(!bundles);
        self.peers_empty
            .set_visible(admin.peers().is_empty() && admin.peers_error().is_none());

        let shown = PeersShown {
            bundles,
            rows: admin.peers().to_vec(),
            can_change: admin.can_change(),
            can_name: admin.can_name_peers(),
        };
        if self.shown_peers.borrow().as_ref() == Some(&shown) {
            return;
        }
        // Drawing the peers again would drop focus: it goes back to the same peer's menu.
        let focused = lan_view::focused_key(&self.peers, PEER_MENU_PREFIX);
        for row in self.peer_rows.borrow_mut().drain(..) {
            self.peers.remove(&row);
        }
        self.peers.set_visible(!shown.rows.is_empty());
        for peer in &shown.rows {
            let row = self.peer_row(peer, &shown);
            self.peers.add(&row);
            self.peer_rows.borrow_mut().push(row.upcast());
        }
        *self.shown_peers.borrow_mut() = Some(shown);
        if let Some(key) = focused {
            lan_view::focus_first(&self.peers, &[key]);
        }
    }

    /// Puts the focus on the peer's menu, which opened the dialog that closed.
    pub fn focus_peer(&self, peer: &str) {
        lan_view::focus_first(&self.peers, &[format!("{PEER_MENU_PREFIX}{peer}")]);
    }

    fn peer_row(&self, peer: &AdminPeerRow, shown: &PeersShown) -> adw::ActionRow {
        let can_change = shown.can_change;
        let row = adw::ActionRow::builder()
            .title(format!("{} · {}", peer.name, peer.kind_label()))
            .subtitle(peer.detail())
            .subtitle_selectable(true)
            .build();
        if let Some(also) = peer.also() {
            lan_view::add_line(&row, &also, &["caption"]);
        }
        name_row(&row, &peer.accessible_name());
        let suffix = gtk::Box::builder().spacing(6).build();
        if shown.bundles {
            if peer.groupn_app {
                let show = gtk::Button::builder()
                    .label(strings::ADMIN_SHOW_CODE)
                    .valign(gtk::Align::Center)
                    .sensitive(can_change)
                    .build();
                show.connect_clicked(intent::on(
                    &self.sink,
                    Intent::AdminShowCode(peer.name.clone()),
                ));
                suffix.append(&show);
            }
            let save = gtk::Button::builder()
                .label(strings::ADMIN_SAVE_BUNDLE)
                .valign(gtk::Align::Center)
                .sensitive(can_change)
                .build();
            save.connect_clicked(intent::on(
                &self.sink,
                Intent::AdminSaveBundle(peer.name.clone()),
            ));
            suffix.append(&save);
        } else {
            let options = strings::admin_peer_options(&peer.name);
            let names = shown.can_name.then(|| MenuItem {
                label: strings::ADMIN_NAMES.to_owned(),
                intent: Intent::AdminShowNames(peer.name.clone()),
            });
            let items = names.into_iter().chain([
                MenuItem {
                    label: strings::ADMIN_MOVE.to_owned(),
                    intent: Intent::AdminMovePeer(peer.name.clone()),
                },
                MenuItem {
                    label: strings::ADMIN_REVOKE.to_owned(),
                    intent: Intent::AdminAskRevoke(peer.name.clone()),
                },
            ]);
            let menu = lan_view::attach_menu(&row, &suffix, &options, items.collect(), &self.sink);
            menu.set_widget_name(&format!("{PEER_MENU_PREFIX}{}", peer.name));
            suffix.set_sensitive(can_change);
        }
        row.add_suffix(&suffix);
        row
    }

    fn render_audit(&self, admin: &AdminModel) {
        show(&self.audit_error, admin.audit_error());
        self.audit_empty.set_visible(admin.is_audit_empty());
        let rows = admin.audit().to_vec();
        if self.shown_audit.borrow().as_ref() == Some(&rows) {
            return;
        }
        for row in self.audit_rows.borrow_mut().drain(..) {
            self.audit.remove(&row);
        }
        self.audit.set_visible(!rows.is_empty());
        for line in &rows {
            let row = adw::ActionRow::builder()
                .title(&line.title)
                .subtitle(&line.detail)
                .build();
            if line.refused {
                let icon = gtk::Image::builder()
                    .icon_name("dialog-warning-symbolic")
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .css_classes(["groupn-error"])
                    .build();
                row.add_prefix(&icon);
            }
            name_row(&row, &line.accessible_name());
            self.audit.add(&row);
            self.audit_rows.borrow_mut().push(row.upcast());
        }
        *self.shown_audit.borrow_mut() = Some(rows);
    }
}

pub(crate) fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .css_classes(classes.to_vec())
        .build()
}

/// Shows `text` in `label`, hiding it when there is none.
pub(crate) fn show(label: &gtk::Label, text: Option<&str>) {
    label.set_visible(text.is_some());
    label.set_label(text.unwrap_or_default());
}

/// A bordered card for a warning that stays on its page (a node's note, the root step), with
/// its first line.
pub(crate) fn warning_card() -> (gtk::Box, gtk::Label) {
    let first = label("", &[]);
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["card", "groupn-warning"])
        .build();
    card.append(&first);
    (card, first)
}

/// Gives keyboard focus back to the first of `targets` that can take it when `page` shows and
/// focus is lost: a focused button goes insensitive while a change is signed, or is hidden or
/// rebuilt after it, which leaves focus nowhere, on a widget no longer on screen, on `page`
/// itself, or on a scrolled window, which takes it while its content has nothing to focus yet,
/// and Esc with nowhere to go.
pub(crate) fn restore_focus(page: &impl IsA<gtk::Widget>, targets: &[gtk::Widget]) {
    if !page.is_mapped() {
        return;
    }
    let Some(window) = page.root().and_downcast::<gtk::Window>() else {
        return;
    };
    let focused = GtkWindowExt::focus(&window);
    let page = page.upcast_ref::<gtk::Widget>();
    if focused.is_some_and(|focus| {
        focus.is_mapped()
            && focus.is_sensitive()
            && focus != *page
            && !focus.is::<gtk::ScrolledWindow>()
    }) {
        return;
    }
    if let Some(target) = targets
        .iter()
        .find(|target| target.is_mapped() && target.is_sensitive())
    {
        target.grab_focus();
    }
}

/// Gives a row the whole name a screen reader reads. A row is labelled by its title alone, and
/// GTK exposes no description for its subtitle, so the address or the detail would be lost.
pub(crate) fn name_row(row: &adw::ActionRow, name: &str) {
    row.reset_relation(gtk::AccessibleRelation::LabelledBy);
    row.update_property(&[gtk::accessible::Property::Label(name)]);
}

/// A banner that starts hidden. Use `reveal` to show it.
pub(crate) fn banner(title: &str) -> adw::Banner {
    let banner = adw::Banner::new(title);
    reveal(&banner, false);
    banner
}

/// Shows or hides a banner, for screen readers as well: a hidden banner keeps its title on the
/// accessibility tree, where a screen reader would read a warning that is not on screen.
pub(crate) fn reveal(banner: &adw::Banner, shown: bool) {
    banner.set_revealed(shown);
    banner.update_state(&[gtk::accessible::State::Hidden(!shown)]);
}

/// Names a plain row "My Address, 10.66.0.21" from its title and the text of `values`, again
/// each time a value changes: a row that takes focus has no name of its own. A title that
/// changes too goes in `values`, with `title` empty.
pub(crate) fn name_from_values(row: &gtk::ListBoxRow, title: &str, values: &[&gtk::Label]) {
    let title = title.to_owned();
    let labels: Vec<_> = values.iter().map(|value| value.downgrade()).collect();
    let named = row.downgrade();
    let name = move || {
        let Some(row) = named.upgrade() else {
            return;
        };
        let parts: Vec<String> = std::iter::once(title.clone())
            .chain(
                labels
                    .iter()
                    .filter_map(|label| label.upgrade())
                    .map(|label| label.label().to_string()),
            )
            .filter(|text| !text.is_empty())
            .collect();
        row.update_property(&[gtk::accessible::Property::Label(&parts.join(", "))]);
    };
    name();
    let name = Rc::new(name);
    for value in values {
        let name = name.clone();
        value.connect_label_notify(move |_| name());
    }
}

/// "Peers, Add, re-address or revoke · 6 peers".
pub(crate) fn name_titled(row: &adw::ActionRow) {
    let subtitle = row.subtitle().unwrap_or_default();
    let name = if subtitle.is_empty() {
        row.title().to_string()
    } else {
        format!("{}, {subtitle}", row.title())
    };
    name_row(row, &name);
}

fn hub_row(title: &str, subtitle: &str, section: Section, sink: &Sink) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row.connect_activated(intent::on(sink, Intent::AdminSection(section)));
    name_titled(&row);
    row
}

/// A pushed page with a header bar whose Refresh runs the app's refresh action.
fn navigation_page(content: &gtk::Stack, title: &str, tag: &str) -> adw::NavigationPage {
    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(strings::REFRESH)
        .valign(gtk::Align::Center)
        .action_name("app.refresh")
        .css_classes(["flat"])
        .build();
    refresh.update_property(&[gtk::accessible::Property::Label(strings::REFRESH)]);
    let header = adw::HeaderBar::new();
    header.pack_end(&refresh);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(content));
    adw::NavigationPage::builder()
        .child(&view)
        .title(title)
        .tag(tag)
        .build()
}
