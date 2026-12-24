//! The Preferences dialog (DESIGN.md, Linux): an AdwPreferencesDialog with the Updates group,
//! the agent's automatic updates with Check Now, and the About group with the versions.

use std::{cell::Cell, rc::Rc};

use adw::prelude::*;
use groupn_linux_core::{
    strings,
    updates::{Tone, UpdatesModel},
};

use crate::{
    admin_view::{label, name_from_values, name_row, name_titled, restore_focus},
    dialogs::show_error,
    intent::{self, DialogKind, Intent, Sink},
};

pub struct PreferencesDialog {
    pub dialog: adw::PreferencesDialog,
    check: gtk::Button,
    auto: adw::SwitchRow,
    installed: adw::ActionRow,
    installed_value: gtk::Label,
    result: adw::ActionRow,
    icon: gtk::Image,
    spinner: adw::Spinner,
    old: adw::ActionRow,
    note: gtk::Label,
    error: gtk::Label,
    versions_value: gtk::Label,
    rendering: Rc<Cell<bool>>,
}

impl PreferencesDialog {
    pub fn new(sink: &Sink) -> Self {
        let rendering = Rc::new(Cell::new(false));
        let check = gtk::Button::builder()
            .label(strings::CHECK_NOW)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        check.connect_clicked(intent::on(sink, Intent::CheckForUpdates));

        let auto = adw::SwitchRow::builder()
            .title(strings::AUTO_UPDATE_TITLE)
            .subtitle(strings::AUTO_UPDATE_SUBTITLE)
            .build();
        let sends = sink.clone();
        let quiet = Rc::clone(&rendering);
        // Render sets the switch to the model's value, which is no change of the user's.
        auto.connect_active_notify(move |row| {
            if !quiet.get() {
                intent::send(&sends, Intent::SetAutoUpdate(row.is_active()));
            }
        });

        let installed_value = label("", &["dim-label"]);
        let installed = adw::ActionRow::builder()
            .title(strings::INSTALLED_TITLE)
            .build();
        installed.add_suffix(&installed_value);

        let icon = gtk::Image::new();
        let spinner = adw::Spinner::new();
        spinner.update_property(&[gtk::accessible::Property::Label(Tone::Progress.label())]);
        let result = adw::ActionRow::new();
        result.add_suffix(&icon);
        result.add_suffix(&spinner);

        let old = adw::ActionRow::builder()
            .title(strings::updates_need_newer_service())
            .build();
        name_titled(&old);
        let note = label(strings::UPDATES_ROLLBACK_NOTE, &["dim-label", "caption"]);
        let error = label("", &["groupn-error"]);

        let updates = adw::PreferencesGroup::builder()
            .title(strings::UPDATES_TITLE)
            .description(strings::updates_description())
            .header_suffix(&check)
            .build();
        updates.add(&auto);
        updates.add(&installed);
        updates.add(&result);
        updates.add(&old);
        updates.add(&note);
        updates.add(&error);

        let versions_value = label("", &["dim-label"]);
        let versions = adw::ActionRow::builder()
            .title(strings::VERSIONS_TITLE)
            .build();
        versions.add_suffix(&versions_value);
        name_from_values(
            versions.upcast_ref(),
            strings::VERSIONS_TITLE,
            &[&versions_value],
        );
        let about = adw::PreferencesGroup::builder()
            .title(strings::ABOUT_TITLE)
            .build();
        about.add(&versions);

        let page = adw::PreferencesPage::new();
        page.add(&updates);
        page.add(&about);
        let dialog = adw::PreferencesDialog::builder()
            .title(strings::PREFERENCES_TITLE)
            .build();
        dialog.add(&page);
        dialog.connect_closed(intent::on(
            sink,
            Intent::DialogClosed(DialogKind::Preferences),
        ));

        Self {
            dialog,
            check,
            auto,
            installed,
            installed_value,
            result,
            icon,
            spinner,
            old,
            note,
            error,
            versions_value,
            rendering,
        }
    }

    pub fn render(&self, model: &UpdatesModel, app_version: &str) {
        self.rendering.set(true);
        let old = model.is_old_agent();
        self.old.set_visible(old);
        self.check.set_visible(!old);
        self.check.set_sensitive(model.can_check());
        self.auto.set_visible(!old);
        if let Some(enabled) = model.enabled() {
            self.auto.set_active(enabled);
        }
        self.auto.set_sensitive(model.can_set());
        self.installed.set_visible(!old);
        self.render_installed(model, app_version);
        self.note.set_visible(!old);
        self.render_result(model, old);
        show_error(&self.error, model.error());
        self.versions_value.set_label(&model.versions(app_version));
        self.rendering.set(false);
        // The switch and Check Now turn off while the agent answers, which drops their focus.
        if model.can_set() {
            restore_focus(
                &self.dialog,
                &[self.auto.clone().upcast(), self.check.clone().upcast()],
            );
        }
    }

    /// The installed row: the service's version, and under it that this app is newer, if it is.
    fn render_installed(&self, model: &UpdatesModel, app_version: &str) {
        let value = model.installed().unwrap_or_default();
        let note = model.older_service(app_version).unwrap_or_default();
        self.installed_value.set_label(&value);
        self.installed.set_subtitle(&note);
        let name: Vec<&str> = [strings::INSTALLED_TITLE, &value, &note]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect();
        name_row(&self.installed, &name.join(", "));
    }

    /// The result row: when the agent last checked, the result in words, and an icon by its
    /// tone, or a spinner while a release installs.
    fn render_result(&self, model: &UpdatesModel, old: bool) {
        let title = model.checked_title();
        self.result.set_visible(!old && title.is_some());
        self.result.set_title(&title.unwrap_or_default());
        let line = model.result();
        self.result.set_subtitle(
            line.as_ref()
                .map(|line| line.sentence.as_str())
                .unwrap_or_default(),
        );
        let tone = line.map(|line| line.tone);
        self.spinner.set_visible(tone == Some(Tone::Progress));
        match tone.and_then(|tone| icon(tone).map(|icon| (tone, icon))) {
            Some((tone, (name, class))) => {
                self.icon.set_icon_name(Some(name));
                self.icon.set_css_classes(&[class]);
                self.icon
                    .update_property(&[gtk::accessible::Property::Label(tone.label())]);
                self.icon.set_visible(true);
            }
            None => self.icon.set_visible(false),
        }
        name_titled(&self.result);
    }
}

/// The icon and its style class for a tone; the spinner stands for progress.
fn icon(tone: Tone) -> Option<(&'static str, &'static str)> {
    match tone {
        Tone::Done => Some(("emblem-ok-symbolic", "success")),
        Tone::Info => Some(("dialog-information-symbolic", "dim-label")),
        Tone::Warning => Some(("dialog-warning-symbolic", "warning")),
        Tone::Error => Some(("dialog-error-symbolic", "error")),
        Tone::Progress => None,
    }
}
