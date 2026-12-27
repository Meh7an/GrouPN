//! Pieces the LAN pages share: the message page shown instead of the lists, service rows with
//! their action and menu, row menus, and the presence dot.

use adw::prelude::*;
use groupn_linux_core::{
    lan::{Dot, LevelChoice, MessagePage, ServiceAction, ServiceRow},
    shell::Read,
    status::Switch,
    strings,
};
use gtk::{gdk, gio};
use shared::Profile;

use crate::{
    admin_view::name_row,
    intent::{self, Intent, Sink},
};

/// What a LAN page shows while it has no lists: not connected, the Internet profile, loading,
/// or a failed first read, with the one action that helps.
pub struct LanMessage {
    pub root: adw::StatusPage,
    connect: gtk::Button,
    switch_to_lan: gtk::Button,
    try_again: gtk::Button,
    spinner: adw::Spinner,
}

impl LanMessage {
    pub fn new(sink: &Sink, icon: &str) -> Self {
        let connect = pill(strings::ACTION_CONNECT);
        connect.connect_clicked(intent::on(sink, Intent::Connect));
        let switch_to_lan = pill(strings::SWITCH_TO_LAN);
        switch_to_lan.connect_clicked(intent::on(
            sink,
            Intent::Switch(Switch::Profile(Profile::Lan)),
        ));
        let try_again = pill(strings::TRY_AGAIN);
        try_again.connect_clicked(intent::on(sink, Intent::Read(Read::Lan)));
        let spinner = adw::Spinner::builder()
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .build();
        let actions = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .halign(gtk::Align::Center)
            .build();
        for child in [
            connect.upcast_ref::<gtk::Widget>(),
            switch_to_lan.upcast_ref(),
            try_again.upcast_ref(),
            spinner.upcast_ref(),
        ] {
            actions.append(child);
        }
        let root = adw::StatusPage::builder()
            .icon_name(icon)
            .vexpand(true)
            .child(&actions)
            .build();
        Self {
            root,
            connect,
            switch_to_lan,
            try_again,
            spinner,
        }
    }

    pub fn render(&self, message: &MessagePage) {
        self.root.set_title(message.title);
        self.root.set_description(Some(&message.body));
        self.connect.set_visible(message.is_connect_visible);
        self.switch_to_lan
            .set_visible(message.is_switch_to_lan_visible);
        self.try_again.set_visible(message.is_try_again_visible);
        self.spinner.set_visible(message.is_loading);
    }
}

pub fn pill(label: &str) -> gtk::Button {
    let text = gtk::Label::builder()
        .label(label)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    gtk::Button::builder()
        .child(&text)
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build()
}

/// The Refresh button of a LAN page (Ctrl+R and F5 do the same).
pub fn refresh_button(sink: &Sink) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(strings::REFRESH)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(strings::REFRESH)]);
    button.connect_clicked(intent::on(sink, Intent::Read(Read::Lan)));
    button
}

/// The count line over a list that belongs to the selected hub: `count` with Change Hub beside
/// it, which opens the Hubs page.
pub fn count_line(count: &gtk::Label, sink: &Sink) -> (gtk::Box, gtk::Button) {
    let change = gtk::Button::builder()
        .label(strings::CHANGE_HUB)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    change.connect_clicked(intent::on(sink, Intent::ShowHubs));
    count.set_hexpand(true);
    count.set_wrap(true);
    let line = gtk::Box::builder().spacing(8).build();
    line.append(count);
    line.append(&change);
    (line, change)
}

/// A filled dot for online, a dotted ring for unknown, a solid one for offline; the row's text
/// says it too.
pub fn presence_dot(dot: Dot) -> gtk::Box {
    let class = match dot {
        Dot::Online => "online",
        Dot::Unknown => "unknown",
        Dot::Offline => "offline",
    };
    gtk::Box::builder()
        .valign(gtk::Align::Center)
        .css_classes(["groupn-dot", class])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
}

/// Adds a line under a row's subtitle, in a style of its own: an action row dims its subtitle as
/// a whole. Without the box libadwaita keeps a row's texts in, the line joins the subtitle.
pub fn add_line(row: &adw::ActionRow, line: &str, classes: &[&str]) {
    match find_class(row.upcast_ref(), "title") {
        Some(texts) => texts.append(
            &gtk::Label::builder()
                .label(line)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(classes.to_vec())
                .build(),
        ),
        None => {
            let subtitle = row.subtitle().unwrap_or_default();
            row.set_subtitle(&[subtitle.as_str(), line].join("\n"));
        }
    }
}

/// Puts `widget` under a row's texts. Whether it did: not without the box libadwaita keeps them in.
pub fn add_under(row: &adw::ActionRow, widget: &gtk::Box) -> bool {
    let texts = find_class(row.upcast_ref(), "title");
    if let Some(texts) = &texts {
        texts.append(widget);
    }
    texts.is_some()
}

/// The first box under `widget` with the style class `class`.
fn find_class(widget: &gtk::Widget, class: &str) -> Option<gtk::Box> {
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = current.downcast_ref::<gtk::Box>()
            && found.has_css_class(class)
        {
            return Some(found.clone());
        }
        if let Some(found) = find_class(&current, class) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

/// A flat menu item in a row's popover.
pub struct MenuItem {
    pub label: String,
    pub intent: Intent,
}

/// One entry of a row's popover.
pub enum MenuEntry {
    Item(MenuItem),
    /// An item that can't be picked now, with the reason in its label.
    Off(String),
    /// A check item, which sends its intent when picked; off, it shows its state only.
    Check {
        label: String,
        checked: bool,
        enabled: bool,
        intent: Intent,
    },
    /// A dim caption over the choices after it: "Access on This Device".
    Heading(String),
    /// One of a group of radio choices; only the unchecked ones send their intent.
    Choice {
        label: String,
        checked: bool,
        enabled: bool,
        intent: Intent,
    },
    Separator,
}

/// Gives `row` a menu button with `items`, and opens the same menu on right-click, a long
/// press, Shift+F10 and the Menu key.
pub fn attach_menu(
    row: &impl IsA<gtk::Widget>,
    suffix: &gtk::Box,
    name: &str,
    items: Vec<MenuItem>,
    sink: &Sink,
) -> gtk::MenuButton {
    attach_item_menu(row, suffix, name, items, sink)
}

/// The action group a row's menu with choices uses.
const ROW_ACTIONS: &str = "row";

/// [`attach_menu`] with headings, radio choices and separators: a native popover menu, so arrow
/// keys move through the choices and Enter picks one, and a screen reader hears radio menu
/// items. Its actions live on the row.
pub fn attach_menu_entries(
    row: &impl IsA<gtk::Widget>,
    suffix: &gtk::Box,
    name: &str,
    entries: Vec<MenuEntry>,
    sink: &Sink,
) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    let actions = gio::SimpleActionGroup::new();
    let mut section = gio::Menu::new();
    let mut heading: Option<String> = None;
    let mut choices: Vec<Intent> = Vec::new();
    let mut checked: Option<usize> = None;
    let mut choices_enabled = true;
    for (index, entry) in entries.into_iter().enumerate() {
        match entry {
            MenuEntry::Item(item) => {
                let action = gio::SimpleAction::new(&format!("item-{index}"), None);
                let sink = sink.clone();
                action.connect_activate(move |_, _| intent::send(&sink, item.intent.clone()));
                actions.add_action(&action);
                section.append(
                    Some(&item.label),
                    Some(&format!("{ROW_ACTIONS}.item-{index}")),
                );
            }
            MenuEntry::Off(label) => {
                let action = gio::SimpleAction::new(&format!("item-{index}"), None);
                action.set_enabled(false);
                actions.add_action(&action);
                section.append(Some(&label), Some(&format!("{ROW_ACTIONS}.item-{index}")));
            }
            MenuEntry::Check {
                label,
                checked: is_checked,
                enabled,
                intent: picked,
            } => {
                let action = gio::SimpleAction::new_stateful(
                    &format!("item-{index}"),
                    None,
                    &is_checked.to_variant(),
                );
                action.set_enabled(enabled);
                let sink = sink.clone();
                action.connect_activate(move |_, _| intent::send(&sink, picked.clone()));
                actions.add_action(&action);
                section.append(Some(&label), Some(&format!("{ROW_ACTIONS}.item-{index}")));
            }
            MenuEntry::Heading(text) => {
                end_section(&menu, &section, heading.take());
                section = gio::Menu::new();
                heading = Some(text);
            }
            MenuEntry::Choice {
                label,
                checked: is_checked,
                enabled,
                intent: chosen,
            } => {
                let place = choices.len();
                if is_checked {
                    checked = Some(place);
                }
                choices_enabled &= enabled;
                choices.push(chosen);
                let item = gio::MenuItem::new(Some(&label), None);
                item.set_action_and_target_value(
                    Some(&format!("{ROW_ACTIONS}.choice")),
                    Some(&place.to_string().to_variant()),
                );
                section.append_item(&item);
            }
            MenuEntry::Separator => {
                end_section(&menu, &section, heading.take());
                section = gio::Menu::new();
            }
        }
    }
    end_section(&menu, &section, heading.take());
    if !choices.is_empty() {
        let state = checked.map(|place| place.to_string()).unwrap_or_default();
        let action = gio::SimpleAction::new_stateful(
            "choice",
            Some(gtk::glib::VariantTy::STRING),
            &state.to_variant(),
        );
        action.set_enabled(choices_enabled);
        let sink = sink.clone();
        action.connect_activate(move |_, parameter| {
            let picked = parameter
                .and_then(|value| value.str())
                .and_then(|text| text.parse::<usize>().ok());
            if let Some(place) = picked.filter(|&place| Some(place) != checked)
                && let Some(chosen) = choices.get(place)
            {
                intent::send(&sink, chosen.clone());
            }
        });
        actions.add_action(&action);
    }
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(name)
        .valign(gtk::Align::Center)
        .menu_model(&menu)
        .css_classes(["flat"])
        .build();
    // Not on the row, where a screen reader would offer the menu's items as the row's own actions.
    button.insert_action_group(ROW_ACTIONS, Some(&actions));
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    suffix.append(&button);
    open_on_row_gestures(row, &button);
    button
}

fn end_section(menu: &gio::Menu, section: &gio::Menu, heading: Option<String>) {
    if section.n_items() > 0 {
        menu.append_section(heading.as_deref(), section);
    }
}

/// Builds the flat popover of [`attach_menu`].
fn attach_item_menu(
    row: &impl IsA<gtk::Widget>,
    suffix: &gtk::Box,
    name: &str,
    items: Vec<MenuItem>,
    sink: &Sink,
) -> gtk::MenuButton {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let popover = gtk::Popover::builder()
        .child(&list)
        .css_classes(["menu"])
        .build();
    for item in items {
        let button = gtk::Button::builder()
            .child(&gtk::Label::builder().label(&item.label).xalign(0.0).build())
            .css_classes(["flat"])
            .build();
        let sink = sink.clone();
        let shown = popover.clone();
        button.connect_clicked(move |_| {
            shown.popdown();
            intent::send(&sink, item.intent.clone());
        });
        list.append(&button);
    }
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(name)
        .valign(gtk::Align::Center)
        .popover(&popover)
        .css_classes(["flat"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(name)]);
    suffix.append(&button);
    open_on_row_gestures(row, &button);
    button
}

/// Opens `button`'s menu on right-click, a long press, Shift+F10 and the Menu key on `row`.
fn open_on_row_gestures(row: &impl IsA<gtk::Widget>, button: &gtk::MenuButton) {
    let opener = button.clone();
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    click.connect_pressed(move |_, _, _, _| opener.popup());
    row.add_controller(click);
    let opener = button.clone();
    let press = gtk::GestureLongPress::new();
    press.connect_pressed(move |_, _, _| opener.popup());
    row.add_controller(press);
    let opener = button.clone();
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let shift_f10 = key == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        if key == gdk::Key::Menu || shift_f10 {
            opener.popup();
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    row.add_controller(keys);
}

/// What every service row's menu button name starts with.
pub const SERVICE_MENU_PREFIX: &str = "service-";

/// The widget name of a service row's menu button, so focus can go back to it after the list
/// is drawn again.
pub fn service_menu_key(row: &ServiceRow) -> String {
    format!("{SERVICE_MENU_PREFIX}{}-{}", row.peer, row.port)
}

/// A service's row: name, "TCP 445 · Reachable", the access line, the note, its one action, and
/// a menu with Copy, Open in Browser for a web service, and this device's access level.
/// `levels` is whether the level choices take a change now; `hub` names the selected hub where
/// there are several, for a level of its own.
pub fn service_row(
    row: &ServiceRow,
    levels: bool,
    hub: Option<&str>,
    sink: &Sink,
) -> adw::ActionRow {
    let subtitle = [
        Some(row.detail.as_str()),
        Some(row.access_line.as_str()),
        row.note.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    let widget = adw::ActionRow::builder()
        .title(&row.name)
        .subtitle(&subtitle)
        .title_selectable(false)
        .use_markup(false)
        .build();
    name_row(&widget, &row.accessible_name);
    let suffix = gtk::Box::builder()
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    let mut entries = Vec::new();
    if row.action != ServiceAction::None {
        let action = gtk::Button::builder()
            .label(row.action_label)
            .valign(gtk::Align::Center)
            .tooltip_text(&row.action_name)
            .build();
        action.update_property(&[gtk::accessible::Property::Label(&row.action_name)]);
        action.connect_clicked(intent::on(sink, Intent::ServiceAction(row.clone())));
        suffix.append(&action);
        entries.push(MenuEntry::Item(MenuItem {
            label: row.copy_label(),
            intent: Intent::CopyService(row.clone()),
        }));
    }
    if row.link.is_some() {
        entries.push(MenuEntry::Item(MenuItem {
            label: strings::ACTION_OPEN.to_owned(),
            intent: Intent::OpenService(row.clone()),
        }));
    }
    if row.action == ServiceAction::CheckAgain {
        entries.push(MenuEntry::Item(MenuItem {
            label: strings::ACTION_CHECK_AGAIN.to_owned(),
            intent: Intent::Read(Read::Lan),
        }));
    }
    if !entries.is_empty() {
        entries.push(MenuEntry::Separator);
    }
    entries.push(MenuEntry::Heading(strings::ACCESS_MENU_HEADING.to_owned()));
    for choice in LevelChoice::ALL {
        entries.push(MenuEntry::Choice {
            label: row.level_label(choice),
            checked: row.level_choice == choice,
            enabled: levels,
            intent: Intent::SetServiceLevel(Box::new(row.clone()), choice),
        });
    }
    if let Some(hub) = hub {
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::Check {
            label: strings::level_only_while_selected(hub),
            checked: row.is_for_hub,
            enabled: levels && row.level_choice != LevelChoice::Default,
            intent: Intent::SetServiceHubOnly(Box::new(row.clone()), !row.is_for_hub),
        });
    }
    let menu = attach_menu_entries(
        &widget,
        &suffix,
        &strings::service_options(&row.name),
        entries,
        sink,
    );
    menu.set_widget_name(&service_menu_key(row));
    widget.set_widget_name(&format!(
        "{SERVICE_MENU_PREFIX}row-{}-{}",
        row.peer, row.port
    ));
    widget.add_suffix(&suffix);
    widget
}

/// Gives focus to the menu button named `key` under `container`, as after the list it was in
/// was drawn again. Returns whether it was found.
pub fn focus_named(container: &impl IsA<gtk::Widget>, key: &str) -> bool {
    match find_named(container.upcast_ref(), key) {
        Some(target) => {
            target.grab_focus();
            true
        }
        None => false,
    }
}

/// Puts keyboard focus on the first widget under `container` that `keys` name and that is not
/// off; false when there is none.
pub fn focus_first(container: &impl IsA<gtk::Widget>, keys: &[String]) -> bool {
    let target = keys
        .iter()
        .filter_map(|key| find_named(container.upcast_ref(), key))
        .find(|widget| widget.is_sensitive());
    target.is_some_and(|widget| widget.grab_focus())
}

/// The name of the widget under `container` that holds keyboard focus or contains it, among
/// those named with `prefix`: a row's menu button, also while its menu is open. Taken before a
/// list is drawn again, so [`focus_named`] can put focus back on the same row after.
pub fn focused_key(container: &impl IsA<gtk::Widget>, prefix: &str) -> Option<String> {
    let window = container.root().and_downcast::<gtk::Window>()?;
    let mut widget = GtkWindowExt::focus(&window);
    while let Some(current) = widget {
        let name = current.widget_name();
        if name.starts_with(prefix) {
            return Some(name.to_string());
        }
        if current == *container.upcast_ref::<gtk::Widget>() {
            return None;
        }
        widget = current.parent();
    }
    None
}

fn find_named(widget: &gtk::Widget, key: &str) -> Option<gtk::Widget> {
    if widget.widget_name() == key {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_named(&current, key) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

/// Removes every child of a box.
pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}
