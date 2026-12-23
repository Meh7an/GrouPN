//! The Hubs page (design/screens/ScreenHubs.dc.html): one radio row per hub with its state, a
//! Connect or Disconnect button and a menu, Add Hub in the header bar, and the Rename dialog and
//! the Remove question. Pushed over the views with Back.
//!
//! Each row takes keyboard focus as the radio button, so the arrow keys only move focus and
//! Space selects: selecting a hub that is off would drop the VPN in Full.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use groupn_linux_core::{
    hubs::{HubCall, HubRow, HubState, HubsModel, RemoveHub, RenameHub},
    strings,
};
use shared::{ProfileId, RuleLists};

use crate::{
    admin_view::{label, show},
    dialogs::{self, mark_error, show_error},
    intent::{self, DialogKind, Intent, Sink},
    lan_view::{self, MenuEntry, MenuItem},
    peers_view::{column, scrolled},
    status_view::stacked_orientation,
};

const KEY_PREFIX: &str = "hub-";
const ROW_KEY: &str = "row";
const ACTION_KEY: &str = "action";
const MENU_KEY: &str = "menu";

/// What the rows were last drawn from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    rows: Vec<HubRow>,
    selection_shown: u64,
    stacked: bool,
}

pub struct HubsPage {
    pub page: adw::NavigationPage,
    add: gtk::Button,
    summary: gtk::Label,
    limit: gtk::Label,
    list: gtk::ListBox,
    /// Never shown: the group every row's button joins, so a lone hub's still draws as a radio
    /// button.
    group: gtk::CheckButton,
    stacked: Cell<bool>,
    sink: Sink,
    shown: RefCell<Option<Shown>>,
}

impl HubsPage {
    pub fn new(sink: &Sink, tag: &str) -> Self {
        let add = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(strings::ADD_HUB)
            .build();
        add.update_property(&[gtk::accessible::Property::Label(strings::ADD_HUB)]);
        add.connect_clicked(intent::on(sink, Intent::AddHub));
        let header = adw::HeaderBar::new();
        header.pack_end(&add);

        let summary = label("", &["dim-label"]);
        let limit = label("", &[]);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .accessible_role(gtk::AccessibleRole::RadioGroup)
            .build();
        list.update_property(&[gtk::accessible::Property::Label(strings::HUBS_LIST_NAME)]);
        list.connect_row_activated(|_, row| {
            if let Some(radio) = radio_of(row) {
                radio.set_active(true);
            }
        });
        let content = column();
        content.append(&summary);
        content.append(&list);
        content.append(&limit);
        content.append(&label(strings::HUBS_INTRO, &["dim-label", "caption"]));

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&scrolled(&content)));
        let page = adw::NavigationPage::builder()
            .child(&view)
            .title(strings::HUBS_TITLE)
            .tag(tag)
            .build();
        Self {
            page,
            add,
            summary,
            limit,
            list,
            group: gtk::CheckButton::new(),
            stacked: Cell::new(false),
            sink: sink.clone(),
            shown: RefCell::new(None),
        }
    }

    /// Puts each row's button and menu under its text, for large text in a narrow window.
    pub fn set_stacked(&self, stacked: bool) {
        self.stacked.set(stacked);
    }

    pub fn render(&self, hubs: &HubsModel, rules: &RuleLists) {
        self.add.set_sensitive(hubs.can_add());
        self.summary.set_label(&hubs.summary());
        show(&self.limit, hubs.limit_note().as_deref());

        let shown = Shown {
            rows: hubs.rows(rules),
            selection_shown: hubs.selection_shown(),
            stacked: self.stacked.get(),
        };
        if self.shown.borrow().as_ref() == Some(&shown) {
            return;
        }
        let focused = lan_view::focused_key(&self.list, KEY_PREFIX);
        let place = focused.as_deref().and_then(|key| self.place_of(key));
        self.list.remove_all();
        for row in &shown.rows {
            self.list
                .append(&hub_row(row, &self.group, shown.stacked, &self.sink));
        }
        *self.shown.borrow_mut() = Some(shown);
        if let Some(key) = focused
            && !lan_view::focus_named(&self.list, &key)
        {
            self.focus_place(place.unwrap_or_default());
        }
    }

    /// Gives focus back to a hub's menu button, as after the dialog it opened.
    pub fn focus_menu(&self, id: ProfileId) {
        if self.page.is_mapped() {
            lan_view::focus_named(&self.list, &key(MENU_KEY, id));
        }
    }

    /// Where the hub of a widget named `key` is in the list.
    fn place_of(&self, key: &str) -> Option<usize> {
        self.shown
            .borrow()
            .as_ref()?
            .rows
            .iter()
            .position(|row| key.ends_with(&row.id.to_text()))
    }

    /// Focuses the row at `place`: the same hub when only its button went away, or the one after
    /// a removed hub, or the last.
    fn focus_place(&self, place: usize) {
        let count = self
            .shown
            .borrow()
            .as_ref()
            .map_or(0, |shown| shown.rows.len());
        let place = place.min(count.saturating_sub(1));
        if let Some(row) = i32::try_from(place)
            .ok()
            .and_then(|place| self.list.row_at_index(place))
        {
            row.grab_focus();
        }
    }
}

fn key(kind: &str, id: ProfileId) -> String {
    format!("{KEY_PREFIX}{kind}-{}", id.to_text())
}

/// The radio button drawn in a row.
fn radio_of(row: &gtk::ListBoxRow) -> Option<gtk::CheckButton> {
    row.child()?.first_child()?.first_child().and_downcast()
}

/// One hub: the radio button, its name, its state and what to know about it, the button and the
/// menu. The row is the radio button to a screen reader and the keyboard; the one drawn in it
/// takes the pointer.
fn hub_row(hub: &HubRow, group: &gtk::CheckButton, stacked: bool, sink: &Sink) -> gtk::ListBoxRow {
    // Not only unfocusable: the active button of a group would still take Tab, and keep it.
    let radio = gtk::CheckButton::builder()
        .group(group)
        .can_focus(false)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    radio.set_active(hub.is_selected);
    let picked = sink.clone();
    let id = hub.id;
    radio.connect_toggled(move |radio| {
        if radio.is_active() {
            intent::send(&picked, Intent::ChangeHub(HubCall::Select(id)));
        }
    });

    let is_down = hub.state == HubState::Unreachable;
    let state = label(
        &hub.state_line,
        &[
            "caption",
            if is_down { "groupn-error" } else { "dim-label" },
        ],
    );
    let state_box = gtk::Box::builder().spacing(4).build();
    if is_down {
        state_box.append(
            &gtk::Image::builder()
                .icon_name("dialog-warning-symbolic")
                .pixel_size(12)
                .css_classes(["groupn-error"])
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
    }
    state_box.append(&state);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let name = label(&hub.name, &["heading"]);
    name.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    text.append(&name);
    text.append(&state_box);
    if let Some(note) = &hub.note {
        let class = if note.is_error {
            "groupn-error"
        } else {
            "dim-label"
        };
        text.append(&label(&note.text, &["caption", class]));
    }

    let actions = gtk::Box::builder()
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    if let Some(action) = hub.action {
        let button = gtk::Button::builder()
            .label(action.label())
            .valign(gtk::Align::Center)
            .name(key(ACTION_KEY, hub.id))
            .build();
        // Its visible label alone would name it; dropping that relation lets the fuller name hold.
        button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        button.update_property(&[gtk::accessible::Property::Label(&hub.action_name)]);
        button.connect_clicked(intent::on(sink, Intent::ChangeHub(action.call(hub.id))));
        actions.append(&button);
    }

    let head = gtk::Box::builder().spacing(12).hexpand(true).build();
    head.append(&radio);
    head.append(&text);
    let line = gtk::Box::builder()
        .orientation(stacked_orientation(stacked))
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(8)
        .height_request(40)
        .build();
    line.append(&head);
    line.append(&actions);
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .activatable(true)
        .name(key(ROW_KEY, hub.id))
        .accessible_role(gtk::AccessibleRole::Radio)
        .build();
    let description = match &hub.note {
        Some(note) => format!("{}. {}", hub.state_line, note.text),
        None => hub.state_line.clone(),
    };
    row.update_property(&[
        gtk::accessible::Property::Label(&hub.name),
        gtk::accessible::Property::Description(&description),
    ]);
    row.update_state(&[gtk::accessible::State::Checked(if hub.is_selected {
        gtk::AccessibleTristate::True
    } else {
        gtk::AccessibleTristate::False
    })]);
    let menu =
        lan_view::attach_menu_entries(&row, &actions, &hub.options_name, hub_menu(hub), sink);
    menu.set_widget_name(&key(MENU_KEY, hub.id));
    row
}

fn hub_menu(hub: &HubRow) -> Vec<MenuEntry> {
    let mut entries = Vec::new();
    if !hub.is_selected {
        entries.push(MenuEntry::Item(MenuItem {
            label: strings::select_hub(&hub.name),
            intent: Intent::ChangeHub(HubCall::Select(hub.id)),
        }));
    }
    entries.push(MenuEntry::Item(MenuItem {
        label: strings::copy_address_on(&hub.name),
        intent: Intent::CopyHubAddress(hub.address.clone()),
    }));
    entries.push(MenuEntry::Item(MenuItem {
        label: strings::rename_hub_item(&hub.name),
        intent: Intent::RenameHub(hub.id),
    }));
    entries.push(MenuEntry::Separator);
    entries.push(if hub.is_selected {
        MenuEntry::Off(strings::remove_hub_selected(&hub.name))
    } else {
        MenuEntry::Item(MenuItem {
            label: strings::remove_hub_item(&hub.name),
            intent: Intent::AskRemoveHub(hub.id),
        })
    });
    entries
}

/// The Rename dialog: the name with its rules, and what is wrong with it or why the agent
/// refused it.
pub struct RenameHubDialog {
    pub dialog: adw::Dialog,
    pub hub: ProfileId,
    name: adw::EntryRow,
    error: gtk::Label,
    save: gtk::Button,
}

impl RenameHubDialog {
    pub fn new(rename: &RenameHub, sink: &Sink) -> Self {
        let save = dialogs::primary(strings::RENAME_HUB);
        save.connect_clicked(intent::on(sink, Intent::SaveHubName));
        let name = adw::EntryRow::builder()
            .title(strings::HUB_NAME_LABEL)
            .text(rename.input())
            .build();
        let typed = sink.clone();
        name.connect_changed(move |entry| {
            intent::send(&typed, Intent::HubNameInput(entry.text().to_string()));
        });
        name.connect_entry_activated(intent::on(sink, Intent::SaveHubName));
        let error = dialogs::text("", &["groupn-error", "caption"]);
        let content = dialogs::content();
        content.append(&dialogs::boxed_list(&[name.upcast_ref()]));
        content.append(&error);
        content.append(&dialogs::text(
            strings::HUB_NAME_HINT,
            &["dim-label", "caption"],
        ));
        content.append(&dialogs::text(
            &strings::rename_hub_note(&rename.name),
            &["dim-label", "caption"],
        ));
        let dialog = dialogs::frame(
            &strings::rename_hub_title(&rename.name),
            &save,
            &content,
            DialogKind::RenameHub,
            sink,
        );
        dialog.set_focus(Some(&name));
        let view = Self {
            dialog,
            hub: rename.id,
            name,
            error,
            save,
        };
        view.render(rename);
        view
    }

    pub fn render(&self, rename: &RenameHub) {
        let error = rename.error();
        show_error(&self.error, error.as_deref());
        mark_error(&self.name, error.is_some());
        self.name.set_sensitive(!rename.is_saving());
        self.save.set_sensitive(rename.can_save());
    }
}

/// The button called `label` under `widget`.
fn find_button(widget: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && button.label().is_some_and(|text| text == label)
    {
        return Some(button.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_button(&current, label) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

/// The Remove question: Cancel is the default, so Return never removes by accident.
pub fn remove_dialog(remove: &RemoveHub, sink: &Sink) -> adw::AlertDialog {
    const CANCEL: &str = "cancel";
    const REMOVE: &str = "remove";
    let dialog = adw::AlertDialog::builder()
        .heading(strings::remove_hub_title(&remove.name))
        .body(&remove.body)
        .close_response(CANCEL)
        .build();
    dialog.add_response(CANCEL, strings::CANCEL);
    dialog.add_response(REMOVE, &strings::remove_hub(&remove.name));
    dialog.set_response_appearance(REMOVE, adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some(CANCEL));
    // libadwaita focuses the last response whichever is the default, once the dialog is shown,
    // and Return presses the focused button.
    dialog.connect_map(|dialog| {
        let shown = dialog.downgrade();
        gtk::glib::idle_add_local_once(move || {
            let cancel = shown
                .upgrade()
                .and_then(|dialog| find_button(dialog.upcast_ref(), strings::CANCEL));
            if let Some(cancel) = cancel {
                cancel.grab_focus();
            }
        });
    });
    let answered = sink.clone();
    let id = remove.id;
    dialog.connect_response(None, move |_, response| {
        if response == REMOVE {
            intent::send(&answered, Intent::RemoveHub(id));
        }
    });
    dialog.connect_closed(intent::on(
        sink,
        Intent::DialogClosed(DialogKind::RemoveHub),
    ));
    dialog
}
