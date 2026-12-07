//! Admin's Server Settings area, opened from the hub's Server Settings row: the REALITY SNI and
//! the CDN fallback as the server has them now, each with its change buttons, and the root step
//! the server needs after the CDN fallback turned on or off.

use adw::prelude::*;
use groupn_linux_core::{
    admin::{AdminModel, AdminRead},
    shell::Read,
    strings,
};

use crate::{
    admin_view::{label, name_titled, restore_focus, show, warning_card},
    intent::{self, Intent, Sink},
    peers_view::{column, scrolled},
};

pub struct SettingsArea {
    pub content: gtk::ScrolledWindow,
    error: gtk::Label,
    notice: gtk::Label,
    root_step: gtk::Box,
    root_step_command: gtk::Label,
    loading: gtk::Label,
    failed: adw::StatusPage,
    values: gtk::Box,
    sni: adw::ActionRow,
    change_sni: gtk::Button,
    cdn: adw::ActionRow,
    set_cdn: gtk::Button,
    turn_off: gtk::Button,
}

impl SettingsArea {
    pub fn new(sink: &Sink) -> Self {
        let error = label("", &["groupn-error"]);
        let notice = label("", &["dim-label"]);

        let (root_step, root_step_title) = warning_card();
        root_step_title.set_label(strings::ADMIN_ROOT_STEP_TITLE);
        root_step_title.add_css_class("heading");
        // Pango would hyphenate a broken word, which reads as part of the command.
        let no_hyphens = gtk::pango::AttrList::new();
        no_hyphens.insert(gtk::pango::AttrInt::new_insert_hyphens(false));
        let root_step_command = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .attributes(&no_hyphens)
            .selectable(true)
            .css_classes(["monospace"])
            .build();
        let copy = gtk::Button::builder()
            .label(strings::ADMIN_COPY_COMMAND)
            .halign(gtk::Align::Start)
            .build();
        copy.connect_clicked(intent::on(sink, Intent::AdminCopyRootStep));
        let dismiss = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(strings::DISMISS)
            .css_classes(["flat"])
            .build();
        dismiss.update_property(&[gtk::accessible::Property::Label(strings::DISMISS)]);
        dismiss.connect_clicked(intent::on(sink, Intent::AdminDismissRootStep));
        let buttons = gtk::Box::builder().spacing(8).build();
        buttons.append(&copy);
        buttons.append(&dismiss);
        root_step.append(&label(strings::ADMIN_ROOT_STEP_BODY, &[]));
        root_step.append(&root_step_command);
        root_step.append(&buttons);

        let loading = label(strings::ADMIN_SETTINGS_LOADING, &["dim-label"]);
        let try_again = gtk::Button::builder()
            .label(strings::TRY_AGAIN)
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .build();
        try_again.connect_clicked(intent::on(
            sink,
            Intent::Read(Read::Admin(AdminRead::Settings)),
        ));
        let failed = adw::StatusPage::builder()
            .icon_name("dialog-warning-symbolic")
            .title(strings::ADMIN_SETTINGS_FAILED_TITLE)
            .child(&try_again)
            .build();

        let sni = adw::ActionRow::builder()
            .title(strings::ADMIN_SNI_LABEL)
            .subtitle_selectable(true)
            .build();
        let sni_group = adw::PreferencesGroup::new();
        sni_group.add(&sni);
        let change_sni = button(strings::ADMIN_SNI_CHANGE);
        change_sni.connect_clicked(intent::on(sink, Intent::AdminShowSni));

        let cdn = adw::ActionRow::builder()
            .title(strings::ADMIN_CDN_LABEL)
            .subtitle_selectable(true)
            .build();
        let cdn_group = adw::PreferencesGroup::new();
        cdn_group.add(&cdn);
        let set_cdn = button("");
        set_cdn.connect_clicked(intent::on(sink, Intent::AdminShowCdn));
        let turn_off = button(strings::ADMIN_CDN_TURN_OFF);
        turn_off.add_css_class("destructive-action");
        turn_off.connect_clicked(intent::on(sink, Intent::AdminAskTurnOffCdn));
        let cdn_buttons = gtk::Box::builder().spacing(8).build();
        cdn_buttons.append(&set_cdn);
        cdn_buttons.append(&turn_off);

        let values = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        values.append(&sni_group);
        values.append(&label(strings::ADMIN_SNI_HINT, &["dim-label", "caption"]));
        values.append(&change_sni);
        values.append(&cdn_group);
        values.append(&cdn_buttons);

        let page = column();
        for widget in [
            label(strings::ADMIN_SETTINGS_INTRO, &[]).upcast_ref::<gtk::Widget>(),
            error.upcast_ref(),
            notice.upcast_ref(),
            root_step.upcast_ref(),
            loading.upcast_ref(),
            failed.upcast_ref(),
            values.upcast_ref(),
        ] {
            page.append(widget);
        }

        Self {
            content: scrolled(&page),
            error,
            notice,
            root_step,
            root_step_command,
            loading,
            failed,
            values,
            sni,
            change_sni,
            cdn,
            set_cdn,
            turn_off,
        }
    }

    pub fn render(&self, admin: &AdminModel) {
        let settings = &admin.settings;
        let load_failed = settings.is_load_failed();
        self.failed.set_visible(load_failed);
        if load_failed {
            self.failed.set_description(settings.error());
        }
        show(&self.error, settings.error().filter(|_| !load_failed));
        show(&self.notice, settings.notice());
        self.root_step.set_visible(settings.root_step().is_some());
        self.root_step_command
            .set_label(settings.root_step().unwrap_or_default());
        self.loading
            .set_visible(settings.is_loading() && !settings.is_loaded());

        self.values.set_visible(settings.is_loaded());
        set_subtitle(&self.sni, settings.sni());
        let cdn = [settings.cdn_summary(), settings.cdn_detail()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(strings::LINE_SEPARATOR);
        set_subtitle(&self.cdn, &cdn);
        let can_change = admin.can_change_settings();
        self.change_sni.set_sensitive(can_change);
        self.set_cdn.set_label(settings.cdn_set_label());
        self.set_cdn.set_sensitive(can_change);
        self.turn_off.set_visible(settings.is_cdn_on());
        self.turn_off.set_sensitive(can_change);
        restore_focus(
            &self.content,
            &[
                self.set_cdn.clone().upcast(),
                self.change_sni.clone().upcast(),
            ],
        );
    }
}

fn button(text: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(text)
        .halign(gtk::Align::Start)
        .build()
}

/// Sets a value row's subtitle and its whole name, only when it changed, so focus stays.
fn set_subtitle(row: &adw::ActionRow, subtitle: &str) {
    if row.subtitle().as_deref() != Some(subtitle) {
        row.set_subtitle(subtitle);
        name_titled(row);
    }
}
