//! Admin's Names dialog of a peer (design/screens/ScreenPeerNamesEditMacLinux.dc.html): the names
//! set by hand with a Remove button each, a field that adds one, and Save Names, which signs the
//! whole list once.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use groupn_linux_core::{
    admin::{EditedName, NamesForm},
    strings,
};

use crate::{
    dialogs::{WIDTH, announce, boxed_list, content, frame, mark_error, primary, show_error, text},
    intent::{self, DialogKind, Intent, Sink},
    lan_view,
};

/// What the Remove button of every name is named with, before the name.
const REMOVE_PREFIX: &str = "remove-";

pub struct NamesDialog {
    pub dialog: adw::Dialog,
    /// The peer it is about, whose menu takes the focus back.
    pub peer: String,
    error: gtk::Label,
    list: gtk::ListBox,
    none: gtk::ListBox,
    field: gtk::ListBox,
    input: adw::EntryRow,
    count: gtk::Label,
    add: gtk::Button,
    input_error: gtk::Label,
    hint: gtk::Label,
    limit: gtk::Label,
    note: gtk::Label,
    save: gtk::Button,
    sink: Sink,
    shown: RefCell<Vec<(EditedName, adw::ActionRow)>>,
    saving: Cell<bool>,
}

impl NamesDialog {
    pub fn new(peer: &str, form: &NamesForm, sink: &Sink) -> Self {
        let save = primary(strings::ADMIN_NAMES_SAVE);
        save.connect_clicked(intent::on(sink, Intent::AdminSaveNames));

        let error = text("", &["groupn-error"]);
        let list = boxed_list(&[]);
        list.update_property(&[gtk::accessible::Property::Label(&form.title())]);
        let none = adw::ActionRow::builder()
            .title(form.none_text())
            .use_markup(false)
            .css_classes(["dim-label"])
            .build();
        let none = boxed_list(&[none.upcast_ref()]);

        let count = gtk::Label::builder()
            .css_classes(["dim-label", "caption", "numeric"])
            .build();
        let add = gtk::Button::builder()
            .label(strings::ADD)
            .valign(gtk::Align::Center)
            .build();
        add.connect_clicked(intent::on(sink, Intent::AdminAddName));
        let input = adw::EntryRow::builder()
            .title(strings::ADMIN_NAMES_FIELD)
            .build();
        input.add_suffix(&count);
        input.add_suffix(&add);
        let typed = sink.clone();
        input.connect_changed(move |entry| {
            intent::send(&typed, Intent::AdminNameInput(entry.text().to_string()));
        });
        input.connect_entry_activated(intent::on(sink, Intent::AdminAddName));
        let field = boxed_list(&[input.upcast_ref()]);

        let input_error = text("", &["groupn-error", "caption"]);
        let hint = text(strings::ADMIN_PEER_NAME_HINT, &["dim-label", "caption"]);
        let limit = text("", &[]);
        let note = text("", &["dim-label", "caption"]);
        let body = content();
        for widget in [
            text(&form.intro(), &["dim-label"]).upcast_ref::<gtk::Widget>(),
            error.upcast_ref(),
            list.upcast_ref(),
            none.upcast_ref(),
            field.upcast_ref(),
            input_error.upcast_ref(),
            hint.upcast_ref(),
            limit.upcast_ref(),
            note.upcast_ref(),
        ] {
            body.append(widget);
        }
        // Eight names are taller than a small window.
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .vexpand(true)
            .child(&body)
            .build();
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.append(&scrolled);
        let dialog = frame(&form.title(), &save, &outer, DialogKind::PeerNames, sink);
        dialog.set_focus(Some(&input));

        let view = Self {
            dialog,
            peer: peer.to_owned(),
            error,
            list,
            none,
            field,
            input,
            count,
            add,
            input_error,
            hint,
            limit,
            note,
            save,
            sink: sink.clone(),
            shown: RefCell::new(Vec::new()),
            saving: Cell::new(false),
        };
        view.render(form);
        view
    }

    pub fn render(&self, form: &NamesForm) {
        show_error(&self.error, form.error());
        show_error(&self.input_error, form.input_error());
        mark_error(&self.input, form.input_error().is_some());
        self.hint
            .set_visible(form.limit().is_none() && form.input_error().is_none());
        self.count.set_label(&form.count());
        if self.input.text() != form.input() {
            self.input.set_text(form.input());
        }
        self.limit.set_visible(form.limit().is_some());
        self.limit.set_label(&form.limit().unwrap_or_default());
        self.note.set_label(form.note());
        self.add.set_sensitive(form.can_add());
        self.save.set_sensitive(form.can_save());
        self.render_names(form);
        self.list.set_sensitive(form.can_edit());
        // Read-only rather than insensitive: a focused text field made insensitive loses focus.
        self.input.set_editable(!form.is_saving());

        let was_saving = self.saving.replace(form.is_saving());
        if form.is_saving() && !was_saving {
            announce(&self.note, form.note());
        } else if was_saving && !form.is_saving() {
            // Save Names had the focus and was off: it goes to the name that was refused, else to
            // the field.
            let refused = form.names().into_iter().find(|name| name.error.is_some());
            let keys = refused.map(|name| remove_key(&name.name));
            if !lan_view::focus_first(&self.list, keys.as_slice()) {
                self.focus_field();
            }
        }
        self.fit();
    }

    /// Makes the dialog as tall as what it holds now: on its own it keeps the height it opened
    /// with, and a name added would push the last lines out of sight.
    fn fit(&self) {
        let Some(child) = self.dialog.child() else {
            return;
        };
        let width = match child.width() {
            0 => WIDTH,
            width => width,
        };
        let (_, height, ..) = child.measure(gtk::Orientation::Vertical, width);
        self.dialog.set_content_height(height);
    }

    fn render_names(&self, form: &NamesForm) {
        let names = form.names();
        let is_full = form.limit().is_some();
        let was_full = !self.field.is_visible();
        self.field.set_visible(!is_full);
        self.hand_on_focus(&names);
        let mut shown = self.shown.borrow_mut();
        shown.retain(|(name, row)| {
            let stays = names.contains(name);
            if !stays {
                self.list.remove(row);
            }
            stays
        });
        for (place, name) in names.iter().enumerate() {
            if shown.get(place).is_some_and(|(known, _)| known == name) {
                continue;
            }
            let row = self.name_row(name);
            self.list
                .insert(&row, i32::try_from(place).unwrap_or(i32::MAX));
            shown.insert(place, (name.clone(), row));
            if let Some(error) = &name.error {
                announce(&self.list, error);
            }
        }
        self.none.set_visible(names.is_empty());
        self.list.set_visible(!names.is_empty());
        if is_full && !was_full {
            self.save.grab_focus();
        }
    }

    /// When the name whose Remove button has the focus is about to leave, the next one's takes it,
    /// else the field. This comes before the row goes: GTK loses a focus set right after.
    fn hand_on_focus(&self, names: &[EditedName]) {
        let Some(focused) = lan_view::focused_key(&self.list, REMOVE_PREFIX) else {
            return;
        };
        let stays = |name: &EditedName| names.contains(name);
        let next = {
            let shown = self.shown.borrow();
            let place = shown
                .iter()
                .position(|(name, _)| remove_key(&name.name) == focused);
            if place.is_none_or(|place| stays(&shown[place].0)) {
                return;
            }
            let mut after = shown.iter().skip(place.unwrap_or_default());
            after
                .find(|(name, _)| stays(name))
                .map(|(name, _)| remove_key(&name.name))
        };
        if !lan_view::focus_first(&self.list, next.as_slice()) {
            self.focus_field();
        }
    }

    fn name_row(&self, name: &EditedName) -> adw::ActionRow {
        let remove = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(strings::REMOVE_SERVICE)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        remove.update_property(&[gtk::accessible::Property::Label(
            &strings::admin_name_remove(&name.name),
        )]);
        remove.set_widget_name(&remove_key(&name.name));
        remove.connect_clicked(intent::on(
            &self.sink,
            Intent::AdminRemoveName(name.name.clone()),
        ));
        let row = adw::ActionRow::builder()
            .title(&name.name)
            .use_markup(false)
            .build();
        if let Some(error) = &name.error {
            lan_view::add_line(&row, error, &["groupn-error", "caption"]);
            crate::admin_view::name_row(
                &row,
                &[name.name.as_str(), error].join(strings::NAME_SEPARATOR),
            );
        }
        row.add_suffix(&remove);
        row
    }

    /// Puts the focus back in the field after a name was added with its button, or on Save Names
    /// once there is no room for another.
    pub fn focus_field(&self) {
        if self.field.is_visible() {
            self.input.grab_focus();
        } else {
            self.save.grab_focus();
        }
    }

    /// Says to a screen reader that a name was added.
    pub fn announce(&self, text: &str) {
        announce(&self.list, text);
    }
}

fn remove_key(name: &str) -> String {
    format!("{REMOVE_PREFIX}{name}")
}
