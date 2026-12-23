//! Admin's Server Settings dialogs: Change the REALITY SNI, Turn On or Change the CDN Fallback,
//! and the Turn Off confirmation. Each change reaches every node, so Cancel is the default in
//! all three and Enter never sends one; each states what the change does before the key signs.

use std::{cell::Cell, rc::Rc};

use adw::prelude::*;
use groupn_linux_core::{
    admin::{CdnForm, SniForm},
    strings,
};
use shared::CdnPort;

use crate::{
    dialogs::{
        boxed_list, cautious_frame, content, default_to_cancel, enter_closes, mark_error, primary,
        show_error, text,
    },
    intent::{self, DialogKind, Intent, Sink},
};

/// The Change the REALITY SNI dialog.
pub struct SniDialog {
    pub dialog: adw::Dialog,
    input: adw::EntryRow,
    input_error: gtk::Label,
    error: gtk::Label,
    change: gtk::Button,
    busy: Cell<bool>,
}

impl SniDialog {
    pub fn new(form: &SniForm, impact: &str, sink: &Sink) -> Self {
        let change = primary(strings::ADMIN_SNI_BUTTON);
        change.connect_clicked(intent::on(sink, Intent::AdminChangeSni));
        let input = adw::EntryRow::builder()
            .title(strings::ADMIN_SNI_FIELD)
            .text(form.input())
            .input_purpose(gtk::InputPurpose::Url)
            .build();
        let typed = sink.clone();
        input.connect_changed(move |entry| {
            intent::send(&typed, Intent::AdminSniInput(entry.text().to_string()));
        });
        let input_error = text("", &["groupn-error", "caption"]);
        let error = text("", &["groupn-error"]);
        let content = content();
        content.append(&text(&form.now(), &[]));
        content.append(&text(impact, &[]));
        content.append(&error);
        content.append(&boxed_list(&[input.upcast_ref()]));
        content.append(&input_error);
        content.append(&caption(strings::ADMIN_SIGNS_NOTE));
        let dialog = cautious_frame(
            strings::ADMIN_SNI_TITLE,
            &change,
            &content,
            DialogKind::Sni,
            sink,
        );
        enter_closes(&input, &dialog);
        dialog.set_focus(Some(&input));
        let view = Self {
            dialog,
            input,
            input_error,
            error,
            change,
            busy: Cell::new(false),
        };
        view.render(form);
        view
    }

    pub fn render(&self, form: &SniForm) {
        let input_error = form.input_error();
        show_error(&self.input_error, input_error);
        mark_error(&self.input, input_error.is_some());
        show_error(&self.error, form.error());
        self.input.set_editable(!form.is_busy());
        if self.busy.replace(form.is_busy()) && !form.is_busy() {
            self.input.grab_focus();
        }
        self.change.set_sensitive(form.can_save());
    }
}

/// The Turn On the CDN Fallback and Change the CDN Fallback dialogs.
pub struct CdnDialog {
    pub dialog: adw::Dialog,
    domain: adw::EntryRow,
    domain_error: gtk::Label,
    port: adw::ComboRow,
    edge: adw::EntryRow,
    edge_error: gtk::Label,
    error: gtk::Label,
    save: gtk::Button,
    updating: Rc<Cell<bool>>,
    busy: Cell<bool>,
}

impl CdnDialog {
    pub fn new(form: &CdnForm, sink: &Sink) -> Self {
        let save = primary(form.save_label());
        save.connect_clicked(intent::on(sink, Intent::AdminSetCdn));
        let updating = Rc::new(Cell::new(true));

        let domain = adw::EntryRow::builder()
            .title(strings::ADMIN_CDN_DOMAIN_LABEL)
            .text(form.domain())
            .input_purpose(gtk::InputPurpose::Url)
            .build();
        let typed = sink.clone();
        domain.connect_changed(move |entry| {
            intent::send(&typed, Intent::AdminCdnDomain(entry.text().to_string()));
        });

        let ports: Vec<String> = CdnPort::ALLOWED.iter().map(u16::to_string).collect();
        let port_names: Vec<&str> = ports.iter().map(String::as_str).collect();
        let port = adw::ComboRow::builder()
            .title(strings::ADMIN_CDN_PORT_LABEL)
            .model(&gtk::StringList::new(&port_names))
            .build();
        if let Some(index) = CdnPort::ALLOWED.iter().position(|&p| p == form.port()) {
            port.set_selected(u32::try_from(index).unwrap_or_default());
        }
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        port.connect_selected_notify(move |row| {
            if guard.get() {
                return;
            }
            let chosen = usize::try_from(row.selected())
                .ok()
                .and_then(|index| CdnPort::ALLOWED.get(index));
            if let Some(&chosen) = chosen {
                intent::send(&picked, Intent::AdminCdnPort(chosen));
            }
        });

        let edge = adw::EntryRow::builder()
            .title(strings::ADMIN_CDN_EDGE_LABEL)
            .text(form.edge())
            .input_purpose(gtk::InputPurpose::Url)
            .build();
        let typed = sink.clone();
        edge.connect_changed(move |entry| {
            intent::send(&typed, Intent::AdminCdnEdge(entry.text().to_string()));
        });

        let domain_error = text("", &["groupn-error", "caption"]);
        let edge_error = text("", &["groupn-error", "caption"]);
        let error = text("", &["groupn-error"]);
        let content = content();
        content.append(&text(strings::ADMIN_CDN_IMPACT, &[]));
        content.append(&error);
        content.append(&boxed_list(&[domain.upcast_ref()]));
        content.append(&domain_error);
        content.append(&caption(strings::ADMIN_CDN_DOMAIN_HINT));
        content.append(&boxed_list(&[port.upcast_ref()]));
        if form.is_port_locked() {
            content.append(&caption(strings::ADMIN_CDN_PORT_LOCKED));
        }
        content.append(&boxed_list(&[edge.upcast_ref()]));
        content.append(&edge_error);
        content.append(&caption(strings::ADMIN_CDN_EDGE_HINT));
        content.append(&caption(strings::ADMIN_SIGNS_NOTE));
        let dialog = cautious_frame(form.title(), &save, &content, DialogKind::Cdn, sink);
        enter_closes(&domain, &dialog);
        enter_closes(&edge, &dialog);
        dialog.set_focus(Some(&domain));
        let view = Self {
            dialog,
            domain,
            domain_error,
            port,
            edge,
            edge_error,
            error,
            save,
            updating,
            busy: Cell::new(false),
        };
        view.updating.set(false);
        view.render(form);
        view
    }

    pub fn render(&self, form: &CdnForm) {
        let domain_error = form.domain_error();
        let edge_error = form.edge_error();
        show_error(&self.domain_error, domain_error);
        show_error(&self.edge_error, edge_error);
        mark_error(&self.domain, domain_error.is_some());
        mark_error(&self.edge, edge_error.is_some());
        show_error(&self.error, form.error());
        self.port.set_sensitive(form.can_pick_port());
        let busy = form.is_busy();
        self.domain.set_editable(!busy);
        self.edge.set_editable(!busy);
        if self.busy.replace(busy) && !busy {
            self.domain.grab_focus();
        }
        self.save.set_sensitive(form.can_save());
    }
}

/// A hint or note under a field.
fn caption(label: &str) -> gtk::Label {
    text(label, &["dim-label", "caption"])
}

/// The Turn Off confirmation: Cancel is the default, so Enter never turns it off.
pub fn turn_off_dialog(sink: &Sink) -> adw::AlertDialog {
    const CANCEL: &str = "cancel";
    const TURN_OFF: &str = "turn-off";
    let dialog = adw::AlertDialog::builder()
        .heading(strings::ADMIN_CDN_OFF_TITLE)
        .body(format!(
            "{}\n\n{}",
            strings::ADMIN_CDN_OFF_BODY,
            strings::ADMIN_SIGNS_NOTE
        ))
        .close_response(CANCEL)
        .build();
    dialog.add_response(CANCEL, strings::CANCEL);
    dialog.add_response(TURN_OFF, strings::ADMIN_CDN_OFF_BUTTON);
    dialog.set_response_appearance(TURN_OFF, adw::ResponseAppearance::Destructive);
    default_to_cancel(&dialog, CANCEL);
    let answered = sink.clone();
    dialog.connect_response(None, move |_, response| {
        if response == TURN_OFF {
            intent::send(&answered, Intent::AdminTurnOffCdn);
        }
    });
    dialog.connect_closed(intent::on(
        sink,
        Intent::DialogClosed(DialogKind::TurnOffCdn),
    ));
    dialog
}
