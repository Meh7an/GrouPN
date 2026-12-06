//! The dialogs over the views (design/screens/ScreenRouting.dc.html, ScreenServices.dc.html):
//! the exit route, Change My Address, and Add or Edit a service. Each is an AdwDialog with
//! Cancel and the primary button in its header bar; the app keeps its model in the shell and
//! draws it again after every change.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    address::AddressChange,
    local::{LocalServiceEditor, PROTOCOLS},
    names,
    status::ExitPicker,
    strings,
};
use shared::{Exit, Protocol};

use crate::{
    intent::{self, DialogKind, Intent, Sink},
    lan_view,
};

const WIDTH: i32 = 380;
const MARGIN: i32 = 16;

/// A dialog's frame: the header with Cancel and the primary button, and the content.
fn frame(
    title: &str,
    primary: &gtk::Button,
    content: &gtk::Box,
    kind: DialogKind,
    sink: &Sink,
) -> adw::Dialog {
    let cancel = gtk::Button::with_label(strings::CANCEL);
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.pack_start(&cancel);
    header.pack_end(primary);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(content));
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(WIDTH)
        .child(&view)
        .default_widget(primary)
        .build();
    let closing = dialog.clone();
    cancel.connect_clicked(move |_| {
        closing.close();
    });
    dialog.connect_closed(intent::on(sink, Intent::DialogClosed(kind)));
    dialog
}

fn content() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(MARGIN)
        .margin_bottom(MARGIN)
        .margin_start(MARGIN)
        .margin_end(MARGIN)
        .build()
}

fn text(label: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(label)
        .xalign(0.0)
        .wrap(true)
        .css_classes(classes.to_vec())
        .build()
}

fn primary(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .css_classes(["suggested-action"])
        .build()
}

/// Shows `error` in `label`, hiding it when there is none.
fn show_error(label: &gtk::Label, error: Option<&str>) {
    label.set_visible(error.is_some());
    label.set_label(error.unwrap_or_default());
}

/// The exit route dialog: every route, the CDN off with its reason until the server has it.
pub struct ExitDialog {
    pub dialog: adw::Dialog,
    reality: gtk::CheckButton,
    cdn: gtk::CheckButton,
    use_button: gtk::Button,
    updating: Rc<Cell<bool>>,
}

impl ExitDialog {
    pub fn new(picker: &ExitPicker, sink: &Sink) -> Self {
        let use_button = primary(&picker.use_label());
        use_button.connect_clicked(intent::on(sink, Intent::UseExit));
        let reality = gtk::CheckButton::new();
        let cdn = gtk::CheckButton::builder().group(&reality).build();
        let updating = Rc::new(Cell::new(false));
        let routes = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        for (exit, check, description) in [
            (Exit::Reality, &reality, strings::EXIT_REALITY_DESCRIPTION),
            (Exit::Cdn, &cdn, strings::EXIT_CDN_DESCRIPTION),
        ] {
            let subtitle = if picker.is_offered(exit) {
                description.to_owned()
            } else {
                format!("{description}\n{}", strings::EXIT_NOT_SET_UP)
            };
            let row = adw::ActionRow::builder()
                .title(names::exit(exit))
                .subtitle(&subtitle)
                .activatable_widget(check)
                .sensitive(picker.is_offered(exit))
                .build();
            row.add_prefix(check);
            routes.append(&row);
            let sink = sink.clone();
            let updating = Rc::clone(&updating);
            check.connect_toggled(move |check| {
                if check.is_active() && !updating.get() {
                    intent::send(&sink, Intent::ChooseExit(exit));
                }
            });
        }
        let content = content();
        content.append(&text(strings::EXIT_PICKER_INTRO, &["dim-label"]));
        content.append(&routes);
        content.append(&text(strings::EXIT_PICKER_NOTE, &["dim-label", "caption"]));
        let dialog = frame(
            strings::EXIT_PICKER_TITLE,
            &use_button,
            &content,
            DialogKind::Exit,
            sink,
        );
        let view = Self {
            dialog,
            reality,
            cdn,
            use_button,
            updating,
        };
        view.render(picker);
        view
    }

    pub fn render(&self, picker: &ExitPicker) {
        self.updating.set(true);
        match picker.chosen {
            Exit::Reality => self.reality.set_active(true),
            Exit::Cdn => self.cdn.set_active(true),
        }
        self.updating.set(false);
        self.use_button.set_label(&picker.use_label());
        self.use_button.set_sensitive(picker.can_use());
    }
}

/// The Change My Address dialog: "10.66.0." before a number field, free numbers to pick, and
/// the agent's answer.
pub struct AddressDialog {
    pub dialog: adw::Dialog,
    entry: adw::EntryRow,
    field_error: gtk::Label,
    error: gtk::Label,
    suggestions: gtk::Box,
    changing: gtk::Box,
    change: gtk::Button,
    shown: RefCell<Option<Vec<String>>>,
}

impl AddressDialog {
    pub fn new(change: &AddressChange, sink: &Sink) -> Self {
        let button = primary(strings::CHANGE_ADDRESS);
        button.connect_clicked(intent::on(sink, Intent::ChangeAddress));

        let entry = adw::EntryRow::builder()
            .title(strings::NEW_ADDRESS)
            .input_purpose(gtk::InputPurpose::Digits)
            .build();
        entry.add_prefix(&text(&change.prefix(), &["monospace", "numeric"]));
        let typed = sink.clone();
        entry.connect_changed(move |entry| {
            intent::send(&typed, Intent::AddressInput(entry.text().to_string()));
        });
        entry.connect_entry_activated(intent::on(sink, Intent::ChangeAddress));
        let field = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        field.append(&entry);

        let suggestions = gtk::Box::builder().spacing(6).build();
        let changing = gtk::Box::builder().spacing(8).visible(false).build();
        changing.append(&adw::Spinner::new());
        changing.append(&text(strings::ADDRESS_CHANGING, &[]));

        let field_error = text("", &["groupn-error", "caption"]);
        let error = text("", &["groupn-error"]);
        let content = content();
        content.append(&text(&change.intro(), &[]));
        content.append(&error);
        content.append(&field);
        content.append(&field_error);
        content.append(&suggestions);
        content.append(&text(strings::NEW_ADDRESS_HINT, &["dim-label", "caption"]));
        content.append(&text(
            strings::ADDRESS_CHANGE_RESTARTS,
            &["dim-label", "caption"],
        ));
        content.append(&changing);

        let dialog = frame(
            strings::ADDRESS_CHANGE_TITLE,
            &button,
            &content,
            DialogKind::Address,
            sink,
        );
        dialog.set_focus(Some(&entry));
        let view = Self {
            dialog,
            entry,
            field_error,
            error,
            suggestions,
            changing,
            change: button,
            shown: RefCell::new(None),
        };
        view.render(change);
        view
    }

    pub fn render(&self, change: &AddressChange) {
        show_error(&self.field_error, change.field_error());
        show_error(&self.error, change.error());
        if change.field_error().is_some() {
            self.entry.add_css_class("error");
        } else {
            self.entry.remove_css_class("error");
        }
        self.entry.set_sensitive(change.can_edit());
        self.suggestions.set_sensitive(change.can_edit());
        self.change.set_sensitive(change.can_change());
        self.changing.set_visible(change.is_changing());

        let suggestions = change.suggestions();
        if self.shown.borrow().as_ref() == Some(&suggestions) {
            return;
        }
        lan_view::clear(&self.suggestions);
        self.suggestions.set_visible(!suggestions.is_empty());
        if !suggestions.is_empty() {
            self.suggestions
                .append(&text(strings::FREE_ADDRESSES, &["dim-label", "caption"]));
        }
        for number in &suggestions {
            let button = gtk::Button::builder()
                .label(number)
                .css_classes(["flat", "numeric"])
                .build();
            let address = format!("{}{number}", change.prefix());
            button.update_property(&[gtk::accessible::Property::Label(
                &strings::use_free_address(&address),
            )]);
            let entry = self.entry.clone();
            let number = number.clone();
            button.connect_clicked(move |_| {
                entry.set_text(&number);
                entry.grab_focus();
            });
            self.suggestions.append(&button);
        }
        *self.shown.borrow_mut() = Some(suggestions);
    }
}

/// The Add a Service and Edit dialogs.
pub struct ServiceDialog {
    pub dialog: adw::Dialog,
    name: adw::EntryRow,
    port: adw::EntryRow,
    protocol: adw::ToggleGroup,
    name_error: gtk::Label,
    port_error: gtk::Label,
    save_error: gtk::Label,
    save: gtk::Button,
    updating: Rc<Cell<bool>>,
}

impl ServiceDialog {
    pub fn new(editor: &LocalServiceEditor, sink: &Sink) -> Self {
        let save = primary(editor.save_label());
        save.connect_clicked(intent::on(sink, Intent::SaveService));
        let updating = Rc::new(Cell::new(true));

        let name = adw::EntryRow::builder()
            .title(strings::SERVICE_NAME_LABEL)
            .text(editor.name())
            .build();
        let typed = sink.clone();
        name.connect_changed(move |entry| {
            intent::send(&typed, Intent::ServiceName(entry.text().to_string()));
        });
        name.connect_entry_activated(intent::on(sink, Intent::SaveService));

        let protocol = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .build();
        for choice in PROTOCOLS {
            protocol.add(
                adw::Toggle::builder()
                    .name(protocol_key(choice))
                    .label(groupn_linux_core::lan::text::protocol_name(choice))
                    .build(),
            );
        }
        protocol.set_active_name(Some(protocol_key(editor.protocol())));
        protocol.update_property(&[gtk::accessible::Property::Label(
            strings::SERVICE_PROTOCOL_LABEL,
        )]);
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        protocol.connect_active_name_notify(move |group| {
            if guard.get() {
                return;
            }
            let choice = PROTOCOLS
                .into_iter()
                .find(|&choice| group.active_name().as_deref() == Some(protocol_key(choice)));
            if let Some(choice) = choice {
                intent::send(&picked, Intent::ServiceProtocol(choice));
            }
        });
        let protocol_row = adw::ActionRow::builder()
            .title(strings::SERVICE_PROTOCOL_LABEL)
            .build();
        protocol_row.add_suffix(&protocol);

        let port = adw::EntryRow::builder()
            .title(strings::SERVICE_PORT_LABEL)
            .text(editor.port())
            .input_purpose(gtk::InputPurpose::Digits)
            .build();
        let typed = sink.clone();
        port.connect_changed(move |entry| {
            intent::send(&typed, Intent::ServicePort(entry.text().to_string()));
        });
        port.connect_entry_activated(intent::on(sink, Intent::SaveService));

        let fields = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        fields.append(&name);
        fields.append(&protocol_row);
        fields.append(&port);

        let name_error = text("", &["groupn-error", "caption"]);
        let port_error = text("", &["groupn-error", "caption"]);
        let save_error = text("", &["groupn-error"]);
        let content = content();
        content.append(&save_error);
        content.append(&fields);
        content.append(&name_error);
        content.append(&port_error);

        let dialog = frame(&editor.title(), &save, &content, DialogKind::Service, sink);
        dialog.set_focus(Some(&name));
        let view = Self {
            dialog,
            name,
            port,
            protocol,
            name_error,
            port_error,
            save_error,
            save,
            updating,
        };
        view.updating.set(false);
        view.render(editor);
        view
    }

    pub fn render(&self, editor: &LocalServiceEditor) {
        let name_error = editor.name_error();
        let port_error = editor.port_error();
        show_error(&self.name_error, name_error.as_deref());
        show_error(&self.port_error, port_error.as_deref());
        show_error(&self.save_error, editor.save_error());
        for (row, error) in [(&self.name, &name_error), (&self.port, &port_error)] {
            if error.is_some() {
                row.add_css_class("error");
            } else {
                row.remove_css_class("error");
            }
        }
        self.updating.set(true);
        self.protocol
            .set_active_name(Some(protocol_key(editor.protocol())));
        self.updating.set(false);
        self.save.set_sensitive(editor.can_save());
        for field in [
            self.name.upcast_ref::<gtk::Widget>(),
            self.port.upcast_ref(),
            self.protocol.upcast_ref(),
        ] {
            field.set_sensitive(!editor.is_saving());
        }
    }
}

fn protocol_key(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    }
}
