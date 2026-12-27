//! The dialogs over the views (design/screens/ScreenRouting.dc.html, ScreenServices.dc.html,
//! ScreenRules.dc.html, ScreenAdmin.dc.html): the exit route, Change My Address, Add or Edit a
//! service, Add or Edit a rule, the rules-file import preview, and admin's Add a Peer, Move and
//! Revoke. Each but Revoke's confirmation is an AdwDialog with
//! Cancel and the primary button in its header bar; the app keeps its model in the shell and
//! draws it again after every change.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    address::AddressChange,
    admin::{AddPeerForm, AdminPeerRow, BundleCode, MoveForm},
    lan::levels,
    local::{LocalServiceEditor, PROTOCOLS},
    names,
    rules::{LISTS, MATCHES, RuleEditor, RuleImportPreview, Through},
    status::ExitPicker,
    strings,
};
use shared::{AccessLevel, DeviceKind, DomainMatch, Exit, Overlay, Protocol, RuleListKind};

use crate::{
    admin_view::name_titled,
    intent::{self, DialogKind, Intent, Sink},
};

pub(crate) const WIDTH: i32 = 380;
const MARGIN: i32 = 16;

/// A dialog's frame: the header with Cancel and the primary button, and the content.
pub(crate) fn frame(
    title: &str,
    primary: &gtk::Button,
    content: &gtk::Box,
    kind: DialogKind,
    sink: &Sink,
) -> adw::Dialog {
    let (dialog, _) = framed(title, primary, content, kind, sink);
    dialog
}

/// A dialog whose change reaches every node: Cancel is the default, so Enter never sends it.
/// Enter in a field cancels too; the primary button is clicked or reached with Tab.
pub(crate) fn cautious_frame(
    title: &str,
    primary: &gtk::Button,
    content: &gtk::Box,
    kind: DialogKind,
    sink: &Sink,
) -> adw::Dialog {
    let (dialog, cancel) = framed(title, primary, content, kind, sink);
    dialog.set_default_widget(Some(&cancel));
    dialog
}

/// Closes `dialog` when Enter is pressed in `entry`.
pub(crate) fn enter_closes(entry: &adw::EntryRow, dialog: &adw::Dialog) {
    let closing = dialog.clone();
    entry.connect_entry_activated(move |_| {
        closing.close();
    });
}

fn framed(
    title: &str,
    primary: &gtk::Button,
    content: &gtk::Box,
    kind: DialogKind,
    sink: &Sink,
) -> (adw::Dialog, gtk::Button) {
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
    (dialog, cancel)
}

pub(crate) fn content() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(MARGIN)
        .margin_bottom(MARGIN)
        .margin_start(MARGIN)
        .margin_end(MARGIN)
        .build()
}

pub(crate) fn text(label: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(label)
        .xalign(0.0)
        .wrap(true)
        .css_classes(classes.to_vec())
        .build()
}

/// A dialog's main button. With large text it shortens its label where it would widen the dialog
/// past the window.
pub(crate) fn primary(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .can_shrink(true)
        .css_classes(["suggested-action"])
        .build()
}

/// Shows `error` in `label`, hiding it when there is none. A screen reader hears an error as it
/// appears or changes, while focus stays in the field.
pub(crate) fn show_error(label: &gtk::Label, error: Option<&str>) {
    let new = error.filter(|text| !label.is_visible() || label.label() != *text);
    label.set_visible(error.is_some());
    label.set_label(error.unwrap_or_default());
    if let Some(text) = new {
        announce(label, text);
    }
}

/// Says `text` to a screen reader through the window `widget` is in. GTK drops an
/// announcement from a widget that no screen reader has read yet, as a label just shown.
pub(crate) fn announce(widget: &impl IsA<gtk::Widget>, text: &str) {
    if let Some(root) = widget.root() {
        root.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
    }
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
            name_titled(&row);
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
        let chosen = match picker.chosen {
            Exit::Reality => &view.reality,
            Exit::Cdn => &view.cdn,
        };
        view.dialog.set_focus(Some(chosen));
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
    suggestions: adw::WrapBox,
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

        let suggestions = suggestion_box();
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

        render_suggestions(
            &self.suggestions,
            &self.shown,
            &self.entry,
            &change.prefix(),
            change.suggestions(),
        );
    }
}

/// The free numbers' row, which wraps so a narrow window never clips the dialog.
fn suggestion_box() -> adw::WrapBox {
    adw::WrapBox::builder()
        .child_spacing(6)
        .line_spacing(6)
        .build()
}

/// Draws the free numbers under an address field as buttons that fill it in, once they change.
fn render_suggestions(
    container: &adw::WrapBox,
    shown: &RefCell<Option<Vec<String>>>,
    entry: &adw::EntryRow,
    prefix: &str,
    suggestions: Vec<String>,
) {
    if shown.borrow().as_ref() == Some(&suggestions) {
        return;
    }
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    container.set_visible(!suggestions.is_empty());
    if !suggestions.is_empty() {
        container.append(&text(strings::FREE_ADDRESSES, &["dim-label", "caption"]));
    }
    for number in &suggestions {
        let button = gtk::Button::builder()
            .label(number)
            .css_classes(["flat", "numeric"])
            .build();
        let address = format!("{prefix}{number}");
        button.update_property(&[gtk::accessible::Property::Label(
            &strings::use_free_address(&address),
        )]);
        let entry = entry.clone();
        let number = number.clone();
        button.connect_clicked(move |_| {
            entry.set_text(&number);
            entry.grab_focus();
        });
        container.append(&button);
    }
    *shown.borrow_mut() = Some(suggestions);
}

/// "10.66.0.", the hub's overlay shown before an admin address field.
fn overlay_prefix(overlay: Overlay) -> String {
    let [a, b, c, _] = overlay.server_address().octets();
    format!("{a}.{b}.{c}.")
}

/// Marks a field's row as wrong while it has an error.
pub(crate) fn mark_error(row: &impl IsA<gtk::Widget>, error: bool) {
    if error {
        row.add_css_class("error");
    } else {
        row.remove_css_class("error");
    }
}

/// An address field with the overlay's prefix before it.
fn host_entry(
    title: &str,
    input: &str,
    overlay: Overlay,
    sink: &Sink,
    typed: fn(String) -> Intent,
) -> adw::EntryRow {
    let entry = adw::EntryRow::builder()
        .title(title)
        .text(input)
        .input_purpose(gtk::InputPurpose::Digits)
        .build();
    entry.add_prefix(&text(&overlay_prefix(overlay), &["monospace", "numeric"]));
    let sink = sink.clone();
    entry.connect_changed(move |entry| {
        intent::send(&sink, typed(entry.text().to_string()));
    });
    entry
}

pub(crate) fn boxed_list(rows: &[&gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for row in rows {
        list.append(*row);
    }
    list
}

/// Admin's Add a Peer dialog: name, kind, address from the free ones, and a node's subnets.
pub struct AddPeerDialog {
    pub dialog: adw::Dialog,
    name: adw::EntryRow,
    kind: adw::ToggleGroup,
    kind_hint: gtk::Label,
    host: adw::EntryRow,
    subnets: adw::EntryRow,
    subnets_hint: gtk::Label,
    name_error: gtk::Label,
    host_error: gtk::Label,
    subnets_error: gtk::Label,
    error: gtk::Label,
    suggestions: adw::WrapBox,
    add: gtk::Button,
    shown: RefCell<Option<Vec<String>>>,
    updating: Rc<Cell<bool>>,
    /// Add goes insensitive while a change is signed, which drops keyboard focus when Add had
    /// it; focus comes back to the field the answer is about.
    busy: Cell<bool>,
}

impl AddPeerDialog {
    pub fn new(form: &AddPeerForm, sink: &Sink) -> Self {
        let add = primary(strings::ADMIN_ADD_BUTTON);
        add.connect_clicked(intent::on(sink, Intent::AdminAdd));
        let updating = Rc::new(Cell::new(true));

        let name = adw::EntryRow::builder()
            .title(strings::ADMIN_PEER_NAME_LABEL)
            .text(form.name())
            .build();
        let typed = sink.clone();
        name.connect_changed(move |entry| {
            intent::send(&typed, Intent::AdminPeerName(entry.text().to_string()));
        });
        name.connect_entry_activated(intent::on(sink, Intent::AdminAdd));

        let kind = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .build();
        for choice in PEER_KINDS {
            kind.add(
                adw::Toggle::builder()
                    .name(kind_key(choice))
                    .label(groupn_linux_core::lan::text::kind_name(choice))
                    .build(),
            );
        }
        kind.set_active_name(Some(kind_key(form.kind())));
        kind.update_property(&[gtk::accessible::Property::Label(
            strings::ADMIN_PEER_KIND_LABEL,
        )]);
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        kind.connect_active_name_notify(move |group| {
            if guard.get() {
                return;
            }
            let choice = PEER_KINDS
                .into_iter()
                .find(|&choice| group.active_name().as_deref() == Some(kind_key(choice)));
            if let Some(choice) = choice {
                intent::send(&picked, Intent::AdminPeerKind(choice));
            }
        });
        let kind_row = adw::ActionRow::builder()
            .title(strings::ADMIN_PEER_KIND_LABEL)
            .build();
        kind_row.add_suffix(&kind);

        let host = host_entry(
            strings::ADMIN_ADDRESS_LABEL,
            form.host.input(),
            form.overlay(),
            sink,
            Intent::AdminPeerHost,
        );
        host.connect_entry_activated(intent::on(sink, Intent::AdminAdd));
        let subnets = adw::EntryRow::builder()
            .title(strings::ADMIN_SUBNETS_LABEL)
            .text(form.subnets())
            .build();
        let typed = sink.clone();
        subnets.connect_changed(move |entry| {
            intent::send(&typed, Intent::AdminPeerSubnets(entry.text().to_string()));
        });
        subnets.connect_entry_activated(intent::on(sink, Intent::AdminAdd));

        let fields = boxed_list(&[
            name.upcast_ref(),
            kind_row.upcast_ref(),
            host.upcast_ref(),
            subnets.upcast_ref(),
        ]);
        let name_error = text("", &["groupn-error", "caption"]);
        let host_error = text("", &["groupn-error", "caption"]);
        let subnets_error = text("", &["groupn-error", "caption"]);
        let error = text("", &["groupn-error"]);
        let kind_hint = text("", &["dim-label", "caption"]);
        let subnets_hint = text(strings::ADMIN_SUBNETS_HINT, &["dim-label", "caption"]);
        let suggestions = suggestion_box();
        let content = content();
        content.append(&error);
        content.append(&fields);
        content.append(&text(
            strings::ADMIN_PEER_NAME_HINT,
            &["dim-label", "caption"],
        ));
        content.append(&name_error);
        content.append(&kind_hint);
        content.append(&host_error);
        content.append(&suggestions);
        content.append(&subnets_hint);
        content.append(&subnets_error);
        content.append(&text(
            strings::ADMIN_ADD_PEER_NOTE,
            &["dim-label", "caption"],
        ));

        let dialog = frame(
            strings::ADMIN_ADD_PEER_TITLE,
            &add,
            &content,
            DialogKind::AddPeer,
            sink,
        );
        dialog.set_focus(Some(&name));
        let view = Self {
            dialog,
            name,
            kind,
            kind_hint,
            host,
            subnets,
            subnets_hint,
            name_error,
            host_error,
            subnets_error,
            error,
            suggestions,
            add,
            shown: RefCell::new(None),
            updating,
            busy: Cell::new(false),
        };
        view.updating.set(false);
        view.render(form);
        view
    }

    pub fn render(&self, form: &AddPeerForm) {
        let name_error = form.name_error();
        let host_error = form.host.error();
        let subnets_error = form.subnets_error();
        show_error(&self.name_error, name_error.as_deref());
        show_error(&self.host_error, host_error.as_deref());
        show_error(&self.subnets_error, subnets_error.as_deref());
        show_error(&self.error, form.error());
        mark_error(&self.name, name_error.is_some());
        mark_error(&self.host, host_error.is_some());
        mark_error(&self.subnets, subnets_error.is_some());
        // A filled-in suggestion or the lowest free number arrives from the model.
        if self.host.text() != form.host.input() {
            self.host.set_text(form.host.input());
        }
        self.updating.set(true);
        self.kind.set_active_name(Some(kind_key(form.kind())));
        self.updating.set(false);
        self.kind_hint.set_label(&if form.is_node() {
            strings::admin_peer_kind_node_hint()
        } else {
            strings::ADMIN_PEER_KIND_PHONE_HINT.to_owned()
        });
        self.subnets.set_visible(form.is_node());
        self.subnets_hint.set_visible(form.is_node());
        self.add.set_sensitive(form.can_add());
        // Read-only rather than insensitive: a focused text field made insensitive loses focus.
        for field in [&self.name, &self.host, &self.subnets] {
            field.set_editable(!form.is_busy());
        }
        self.kind.set_sensitive(!form.is_busy());
        if self.busy.replace(form.is_busy()) && !form.is_busy() {
            let refused = if host_error.is_some() && name_error.is_none() {
                &self.host
            } else {
                &self.name
            };
            refused.grab_focus();
        }
        render_suggestions(
            &self.suggestions,
            &self.shown,
            &self.host,
            &overlay_prefix(form.overlay()),
            form.host.suggestions(),
        );
    }
}

/// Admin's Move dialog: the peer's address now and the number to move it to.
pub struct MoveDialog {
    pub dialog: adw::Dialog,
    host: adw::EntryRow,
    host_error: gtk::Label,
    error: gtk::Label,
    suggestions: adw::WrapBox,
    move_button: gtk::Button,
    shown: RefCell<Option<Vec<String>>>,
    /// Move goes insensitive while the move is signed, which drops keyboard focus when Move
    /// had it; focus comes back to the field after.
    busy: Cell<bool>,
}

impl MoveDialog {
    pub fn new(form: &MoveForm, sink: &Sink) -> Self {
        let move_button = primary(strings::ADMIN_MOVE_BUTTON);
        move_button.connect_clicked(intent::on(sink, Intent::AdminMove));
        let host = host_entry(
            strings::ADMIN_ADDRESS_LABEL,
            form.host.input(),
            form.row.overlay,
            sink,
            Intent::AdminMoveHost,
        );
        host.connect_entry_activated(intent::on(sink, Intent::AdminMove));
        let host_error = text("", &["groupn-error", "caption"]);
        let error = text("", &["groupn-error"]);
        let suggestions = suggestion_box();
        let content = content();
        content.append(&text(&form.intro(), &[]));
        content.append(&error);
        content.append(&boxed_list(&[host.upcast_ref()]));
        content.append(&host_error);
        content.append(&suggestions);
        content.append(&text(strings::ADMIN_SIGNS_NOTE, &["dim-label", "caption"]));
        let dialog = frame(
            &form.title(),
            &move_button,
            &content,
            DialogKind::MovePeer,
            sink,
        );
        dialog.set_focus(Some(&host));
        let view = Self {
            dialog,
            host,
            host_error,
            error,
            suggestions,
            move_button,
            shown: RefCell::new(None),
            busy: Cell::new(false),
        };
        view.render(form);
        view
    }

    pub fn render(&self, form: &MoveForm) {
        let host_error = form.host.error();
        show_error(&self.host_error, host_error.as_deref());
        show_error(&self.error, form.error());
        mark_error(&self.host, host_error.is_some());
        self.host.set_editable(!form.is_busy());
        if self.busy.replace(form.is_busy()) && !form.is_busy() {
            self.host.grab_focus();
        }
        self.move_button.set_sensitive(form.can_move());
        render_suggestions(
            &self.suggestions,
            &self.shown,
            &self.host,
            &overlay_prefix(form.row.overlay),
            form.host.suggestions(),
        );
    }
}

/// Makes Cancel, the response `cancel`, what Return answers to a question. libadwaita focuses
/// the last response whichever is the default, once the dialog is shown, and Return presses the
/// focused button.
pub(crate) fn default_to_cancel(dialog: &adw::AlertDialog, cancel: &str) {
    dialog.set_default_response(Some(cancel));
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

/// The Revoke confirmation: Cancel is the default, so Return never revokes by accident.
pub fn revoke_dialog(row: &AdminPeerRow, sink: &Sink) -> adw::AlertDialog {
    const CANCEL: &str = "cancel";
    const REVOKE: &str = "revoke";
    let dialog = adw::AlertDialog::builder()
        .heading(strings::admin_revoke_title(&row.name))
        .body(format!(
            "{}\n\n{}",
            row.revoke_body(),
            strings::ADMIN_SIGNS_NOTE
        ))
        .close_response(CANCEL)
        .build();
    dialog.add_response(CANCEL, strings::CANCEL);
    dialog.add_response(REVOKE, &strings::admin_revoke_button(&row.name));
    dialog.set_response_appearance(REVOKE, adw::ResponseAppearance::Destructive);
    default_to_cancel(&dialog, CANCEL);
    let answered = sink.clone();
    let name = row.name.clone();
    dialog.connect_response(None, move |_, response| {
        if response == REVOKE {
            intent::send(&answered, Intent::AdminRevoke(name.clone()));
        }
    });
    dialog.connect_closed(intent::on(sink, Intent::DialogClosed(DialogKind::Revoke)));
    dialog
}

/// A GrouPN phone's bundle code, black on white whatever the theme, so any camera reads it.
pub fn bundle_code_dialog(code: &BundleCode, sink: &Sink) -> adw::Dialog {
    const SIDE: i32 = 320;
    let done = gtk::Button::with_label(strings::ADMIN_CODE_DONE);
    done.add_css_class("suggested-action");
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.pack_end(&done);
    let content = content();
    let body = gtk::Label::builder()
        .label(strings::ADMIN_CODE_BODY)
        .wrap(true)
        .xalign(0.0)
        .build();
    let area = gtk::DrawingArea::builder()
        .content_width(SIDE)
        .content_height(SIDE)
        .halign(gtk::Align::Center)
        .build();
    area.update_property(&[gtk::accessible::Property::Label(
        &strings::admin_code_image(&code.peer),
    )]);
    let drawn = code.clone();
    area.set_draw_func(move |_, cairo, width, height| {
        let side = drawn.size + 2 * BundleCode::QUIET_ZONE;
        let module = f64::from(width.min(height)) / side as f64;
        cairo.set_source_rgb(1.0, 1.0, 1.0);
        cairo.paint().ok();
        cairo.set_source_rgb(0.0, 0.0, 0.0);
        for row in 0..drawn.size {
            for column in (0..drawn.size).filter(|column| drawn.is_dark(row, *column)) {
                cairo.rectangle(
                    (column + BundleCode::QUIET_ZONE) as f64 * module,
                    (row + BundleCode::QUIET_ZONE) as f64 * module,
                    module,
                    module,
                );
            }
        }
        cairo.fill().ok();
    });
    content.append(&body);
    content.append(&area);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title(code.title())
        .content_width(WIDTH)
        .child(&view)
        .default_widget(&done)
        .build();
    let closing = dialog.clone();
    done.connect_clicked(move |_| {
        closing.close();
    });
    dialog.connect_closed(intent::on(
        sink,
        Intent::DialogClosed(DialogKind::BundleCode),
    ));
    dialog
}

const PEER_KINDS: [DeviceKind; 2] = [DeviceKind::Node, DeviceKind::App];

fn kind_key(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Node => "node",
        DeviceKind::App => "phone",
    }
}

/// The Add a Service and Edit dialogs, for This Device's list (`DialogKind::Service`) or for
/// another peer's from admin (`DialogKind::AdminService`).
pub struct ServiceDialog {
    pub dialog: adw::Dialog,
    name: adw::EntryRow,
    port: adw::EntryRow,
    protocol: adw::ToggleGroup,
    /// "Access for Peers", on this device's dialog only.
    levels: Vec<(AccessLevel, gtk::CheckButton)>,
    name_error: gtk::Label,
    port_error: gtk::Label,
    save_error: gtk::Label,
    save: gtk::Button,
    updating: Rc<Cell<bool>>,
    /// The fields are read-only while a change is saved, as an insensitive field would drop
    /// keyboard focus; focus comes back to the name after a refusal.
    saving: Cell<bool>,
}

impl ServiceDialog {
    pub fn new(editor: &LocalServiceEditor, kind: DialogKind, sink: &Sink) -> Self {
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

        if kind == DialogKind::AdminService {
            content.append(&text(strings::ADMIN_SIGNS_NOTE, &["dim-label", "caption"]));
        }
        // This device's own services carry the level peers get by default; admin's dialog
        // keeps a service's level as it is.
        let mut level_buttons: Vec<(AccessLevel, gtk::CheckButton)> = Vec::new();
        if kind == DialogKind::Service {
            let group = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(6)
                .accessible_role(gtk::AccessibleRole::RadioGroup)
                .build();
            group.update_property(&[gtk::accessible::Property::Label(
                strings::LEVEL_DIALOG_LABEL,
            )]);
            group.append(&text(strings::LEVEL_DIALOG_LABEL, &["heading"]));
            group.append(&text(strings::LEVEL_DIALOG_HINT, &["dim-label", "caption"]));
            for level in levels::LEVELS {
                let button = gtk::CheckButton::with_label(&levels::peer_choice(level));
                if let Some((_, first)) = level_buttons.first() {
                    button.set_group(Some(first));
                }
                let picked = sink.clone();
                let guard = Rc::clone(&updating);
                button.connect_toggled(move |button| {
                    if button.is_active() && !guard.get() {
                        intent::send(&picked, Intent::ServiceLevel(level));
                    }
                });
                group.append(&button);
                level_buttons.push((level, button));
            }
            content.append(&group);
        }

        let dialog = frame(&editor.title(), &save, &content, kind, sink);
        dialog.set_focus(Some(&name));
        let view = Self {
            dialog,
            name,
            port,
            protocol,
            levels: level_buttons,
            name_error,
            port_error,
            save_error,
            save,
            updating,
            saving: Cell::new(false),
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
        for (level, button) in &self.levels {
            if *level == editor.level() && !button.is_active() {
                button.set_active(true);
            }
        }
        self.updating.set(false);
        self.save.set_sensitive(editor.can_save());
        let saving = editor.is_saving();
        self.name.set_editable(!saving);
        self.port.set_editable(!saving);
        self.protocol.set_sensitive(!saving);
        for (_, button) in &self.levels {
            button.set_sensitive(!saving);
        }
        if self.saving.replace(saving) && !saving {
            self.name.grab_focus();
        }
    }
}

/// The Through field of the rule dialogs: the hub an *always* rule goes through, with what the
/// pick means under it. It shows only where there is a hub to pick.
pub(crate) struct ThroughField {
    pub root: gtk::Box,
    row: adw::ComboRow,
    note: gtk::Label,
    labels: RefCell<Vec<String>>,
    updating: Rc<Cell<bool>>,
}

impl ThroughField {
    pub fn new(sink: &Sink, picked: fn(usize) -> Intent) -> Self {
        let row = adw::ComboRow::builder()
            .title(strings::RULE_THROUGH)
            .build();
        let updating = Rc::new(Cell::new(false));
        let guard = Rc::clone(&updating);
        let sink = sink.clone();
        row.connect_selected_notify(move |row| {
            if !guard.get()
                && let Ok(index) = usize::try_from(row.selected())
            {
                intent::send(&sink, picked(index));
            }
        });
        let note = text("", &["dim-label", "caption"]);
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        root.append(&boxed_list(&[row.upcast_ref()]));
        root.append(&note);
        Self {
            root,
            row,
            note,
            labels: RefCell::new(Vec::new()),
            updating,
        }
    }

    pub fn render(&self, through: Option<&Through>, saving: bool) {
        self.root.set_visible(through.is_some());
        let Some(through) = through else {
            return;
        };
        self.updating.set(true);
        let labels = through.labels();
        if *self.labels.borrow() != labels {
            self.row.set_model(Some(&gtk::StringList::new(&labels)));
            *self.labels.borrow_mut() = labels.into_iter().map(str::to_owned).collect();
        }
        if let Ok(chosen) = u32::try_from(through.chosen())
            && self.row.selected() != chosen
        {
            self.row.set_selected(chosen);
        }
        self.updating.set(false);
        self.note.set_visible(through.note().is_some());
        self.note.set_label(through.note().unwrap_or_default());
        self.row.set_sensitive(!saving);
    }
}

/// The Add Rule and Edit dialogs: the value, how a domain matches (hidden for an address and for
/// ports), the list, with the chosen list's meaning under it, and the hub it goes through.
pub struct RuleDialog {
    pub dialog: adw::Dialog,
    value: adw::EntryRow,
    ports_note: gtk::Label,
    through: ThroughField,
    match_row: adw::ActionRow,
    domain_match: adw::ToggleGroup,
    list: adw::ToggleGroup,
    list_description: gtk::Label,
    value_error: gtk::Label,
    save_error: gtk::Label,
    save: gtk::Button,
    updating: Rc<Cell<bool>>,
}

impl RuleDialog {
    pub fn new(editor: &RuleEditor, sink: &Sink) -> Self {
        let save = primary(editor.save_label());
        save.connect_clicked(intent::on(sink, Intent::SaveRule));
        let updating = Rc::new(Cell::new(true));

        let value = adw::EntryRow::builder()
            .title(strings::RULE_VALUE_LABEL)
            .text(editor.value())
            .build();
        let typed = sink.clone();
        value.connect_changed(move |entry| {
            intent::send(&typed, Intent::RuleValue(entry.text().to_string()));
        });
        value.connect_entry_activated(intent::on(sink, Intent::SaveRule));

        let domain_match = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .build();
        for choice in MATCHES {
            let toggle = adw::Toggle::builder()
                .name(match_key(choice))
                .label(RuleEditor::match_label(choice))
                .tooltip(RuleEditor::match_name(choice))
                .build();
            domain_match.add(toggle);
        }
        domain_match
            .update_property(&[gtk::accessible::Property::Label(strings::RULE_MATCH_LABEL)]);
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        domain_match.connect_active_name_notify(move |group| {
            if guard.get() {
                return;
            }
            let choice = MATCHES
                .into_iter()
                .find(|&choice| group.active_name().as_deref() == Some(match_key(choice)));
            if let Some(choice) = choice {
                intent::send(&picked, Intent::RuleMatch(choice));
            }
        });
        let match_row = adw::ActionRow::builder()
            .title(strings::RULE_MATCH_LABEL)
            .build();
        match_row.add_suffix(&domain_match);

        let list = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .build();
        for choice in LISTS {
            list.add(
                adw::Toggle::builder()
                    .name(list_key(choice))
                    .label(names::rule_list(choice))
                    .build(),
            );
        }
        list.update_property(&[gtk::accessible::Property::Label(strings::RULE_LIST_LABEL)]);
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        list.connect_active_name_notify(move |group| {
            if guard.get() {
                return;
            }
            let choice = LISTS
                .into_iter()
                .find(|&choice| group.active_name().as_deref() == Some(list_key(choice)));
            if let Some(choice) = choice {
                intent::send(&picked, Intent::RuleList(choice));
            }
        });
        let list_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        list_row.append(&text(strings::RULE_LIST_LABEL, &["heading"]));
        list.set_hexpand(true);
        list_row.append(&list);
        let list_description = text("", &["dim-label", "caption"]);
        list_row.append(&list_description);

        let fields = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        fields.append(&value);
        fields.append(&match_row);

        let value_error = text("", &["groupn-error", "caption"]);
        let save_error = text("", &["groupn-error"]);
        let content = content();
        content.append(&save_error);
        content.append(&fields);
        content.append(&value_error);
        content.append(&text(strings::RULES_HINT, &["dim-label", "caption"]));
        let ports_note = text(strings::RULE_PORTS_NOTE, &["dim-label", "caption"]);
        content.append(&ports_note);
        content.append(&list_row);
        let through = ThroughField::new(sink, Intent::RuleThrough);
        content.append(&through.root);

        let dialog = frame(&editor.title(), &save, &content, DialogKind::Rule, sink);
        dialog.set_focus(Some(&value));
        let view = Self {
            dialog,
            value,
            ports_note,
            through,
            match_row,
            domain_match,
            list,
            list_description,
            value_error,
            save_error,
            save,
            updating,
        };
        view.render(editor);
        view
    }

    pub fn render(&self, editor: &RuleEditor) {
        let value_error = editor.value_error();
        show_error(&self.value_error, value_error.as_deref());
        show_error(&self.save_error, editor.save_error());
        if value_error.is_some() {
            self.value.add_css_class("error");
        } else {
            self.value.remove_css_class("error");
        }
        self.match_row.set_visible(editor.is_match_shown());
        self.ports_note.set_visible(editor.is_ports_note_shown());
        self.through.render(editor.through(), editor.is_saving());
        self.updating.set(true);
        self.domain_match
            .set_active_name(Some(match_key(editor.domain_match())));
        self.list.set_active_name(Some(list_key(editor.list())));
        self.updating.set(false);
        self.list_description
            .set_label(&RuleEditor::list_description(editor.list()));
        self.save.set_sensitive(editor.can_save());
        for field in [
            self.value.upcast_ref::<gtk::Widget>(),
            self.domain_match.upcast_ref(),
            self.list.upcast_ref(),
        ] {
            field.set_sensitive(!editor.is_saving());
        }
    }
}

/// The import preview: what the file adds, the lines it skips behind Show Skipped Lines, and
/// Import N Rules.
pub struct RuleImportDialog {
    pub dialog: adw::Dialog,
    import: gtk::Button,
}

impl RuleImportDialog {
    pub fn new(preview: &RuleImportPreview, sink: &Sink) -> Self {
        let import = primary(&preview.import_label);
        import.connect_clicked(intent::on(sink, Intent::ConfirmImport));
        let content = content();
        content.append(&text(&preview.summary, &[]));
        if let Some(adapters) = &preview.adapters {
            content.append(&text(adapters, &[]));
        }
        if let Some(skipped) = &preview.skipped_summary {
            content.append(&text(skipped, &["dim-label"]));
            let lines = adw::ExpanderRow::builder()
                .title(strings::IMPORT_SHOW_SKIPPED)
                .build();
            for line in &preview.skipped_lines {
                lines.add_row(
                    &adw::ActionRow::builder()
                        .title(line)
                        .use_markup(false)
                        .build(),
                );
            }
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            list.append(&lines);
            content.append(&list);
        }
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&content)
            .build();
        let frame_content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame_content.append(&scrolled);
        let dialog = frame(
            &preview.title,
            &import,
            &frame_content,
            DialogKind::RuleImport,
            sink,
        );
        let view = Self { dialog, import };
        view.render(preview);
        view.dialog.set_focus(Some(&view.import));
        view
    }

    pub fn render(&self, preview: &RuleImportPreview) {
        self.import.set_sensitive(preview.can_import());
    }
}

fn match_key(domain_match: DomainMatch) -> &'static str {
    match domain_match {
        DomainMatch::WithSubdomains => "subdomains",
        DomainMatch::Exact => "exact",
    }
}

fn list_key(list: RuleListKind) -> &'static str {
    match list {
        RuleListKind::Always => "always",
        RuleListKind::Never => "never",
    }
}

fn protocol_key(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    }
}
