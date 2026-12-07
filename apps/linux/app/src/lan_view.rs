//! Pieces the LAN pages share: the message page shown instead of the lists, service rows with
//! their action and menu, row menus, and the presence dot.

use adw::prelude::*;
use groupn_linux_core::{
    lan::{LanModel, ServiceAction, ServiceRow},
    shell::Read,
    status::Switch,
    strings,
};
use gtk::gdk;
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

    pub fn render(&self, lan: &LanModel) {
        let loading = lan.is_loading();
        self.root.set_title(lan.message_title());
        self.root.set_description(Some(&lan.message_body()));
        self.connect.set_visible(lan.is_connect_visible());
        self.switch_to_lan
            .set_visible(lan.is_switch_to_lan_visible());
        self.try_again.set_visible(lan.is_try_again_visible());
        self.spinner.set_visible(loading);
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

/// A filled dot for online, a hollow one for offline; the row's text says it too.
pub fn presence_dot(online: bool) -> gtk::Box {
    gtk::Box::builder()
        .valign(gtk::Align::Center)
        .css_classes(["groupn-dot", if online { "online" } else { "offline" }])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
}

/// A flat menu item in a row's popover.
pub struct MenuItem {
    pub label: String,
    pub intent: Intent,
}

/// Gives `row` a menu button with `items`, and opens the same menu on right-click, a long
/// press, Shift+F10 and the Menu key.
pub fn attach_menu(
    row: &impl IsA<gtk::Widget>,
    suffix: &gtk::Box,
    name: &str,
    items: Vec<MenuItem>,
    sink: &Sink,
) {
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
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let shift_f10 = key == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        if key == gdk::Key::Menu || shift_f10 {
            button.popup();
            gtk::glib::Propagation::Stop
        } else {
            gtk::glib::Propagation::Proceed
        }
    });
    row.add_controller(keys);
}

/// A service's row: name, "TCP 445 · Reachable", the note, its one action, and a menu with
/// Copy and, for a web service, Open in Browser.
pub fn service_row(row: &ServiceRow, sink: &Sink) -> adw::ActionRow {
    let subtitle = match &row.note {
        Some(note) => format!("{}\n{note}", row.detail),
        None => row.detail.clone(),
    };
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
    let action = gtk::Button::builder()
        .label(row.action_label)
        .valign(gtk::Align::Center)
        .tooltip_text(&row.action_name)
        .build();
    action.update_property(&[gtk::accessible::Property::Label(&row.action_name)]);
    action.connect_clicked(intent::on(sink, Intent::ServiceAction(row.clone())));
    suffix.append(&action);
    let mut items = vec![MenuItem {
        label: row.copy_label(),
        intent: Intent::CopyService(row.clone()),
    }];
    if row.link.is_some() {
        items.push(MenuItem {
            label: strings::ACTION_OPEN.to_owned(),
            intent: Intent::OpenService(row.clone()),
        });
    }
    if row.action == ServiceAction::CheckAgain {
        items.push(MenuItem {
            label: strings::ACTION_CHECK_AGAIN.to_owned(),
            intent: Intent::Read(Read::Lan),
        });
    }
    attach_menu(
        &widget,
        &suffix,
        &strings::service_options(&row.name),
        items,
        sink,
    );
    widget.add_suffix(&suffix);
    widget
}

/// Removes every child of a box.
pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}
