//! First run's single page (design/screens/ScreenFirstRun.dc.html): choose or drop the bundle,
//! review it, then import. The app builds two: the first-run page and Import Bundle, which also
//! adds another hub or replaces one (design/screens/ScreenAddHub.dc.html).

use adw::prelude::*;
use groupn_linux_core::{
    first_run::{FirstRun, FirstRunStep, ImportKind},
    names, strings,
};
use gtk::{gdk, gio, glib};

use crate::{
    admin_view::{name_from_values, restore_focus, show},
    dialogs::{boxed_list, mark_error, show_error, text},
    status_view::profile_key,
};

const MARGIN: i32 = 16;

/// The page's widgets. The app wires the buttons, the drop target, the hub's name and the
/// profile picker.
pub struct FirstRunView {
    pub root: gtk::ScrolledWindow,
    pub choose_button: gtk::Button,
    pub another_button: gtk::Button,
    pub drop_target: gtk::DropTarget,
    pub start_profiles: adw::ToggleGroup,
    pub import_and_connect: gtk::Button,
    /// Import Only, or Add Only for another hub, or Cancel where the bundle replaces one.
    pub import_only: gtk::Button,
    /// The added hub's name on this device.
    pub hub_name: adw::EntryRow,
    intro: gtk::Label,
    drop_zone: gtk::Box,
    no_bundle_hint: gtk::Label,
    file_box: gtk::Box,
    file_name: gtk::Label,
    file_error: gtk::Label,
    review: gtk::Box,
    hub_name_box: gtk::Box,
    hub_name_error: gtk::Label,
    limit: gtk::Label,
    replace_note: gtk::Label,
    add_note: gtk::Label,
    device: gtk::Label,
    kind_row: gtk::ListBoxRow,
    address: gtk::Label,
    address_row: gtk::ListBoxRow,
    address_now: gtk::Label,
    address_now_row: gtk::ListBoxRow,
    new_address: gtk::Label,
    new_address_row: gtk::ListBoxRow,
    profiles_row: gtk::ListBoxRow,
    start_with: gtk::Label,
    keys_notice: gtk::Label,
    import_error: gtk::Label,
    spinner: adw::Spinner,
}

impl FirstRunView {
    pub fn new() -> Self {
        let intro = gtk::Label::builder()
            .label(strings::FIRST_RUN_INTRO)
            .xalign(0.0)
            .wrap(true)
            .build();

        let choose_button = gtk::Button::builder()
            .label(strings::CHOOSE_BUNDLE)
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let drop_zone = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .css_classes(["card", "groupn-drop-zone"])
            .build();
        drop_zone.append(
            &gtk::Image::builder()
                .icon_name("document-open-symbolic")
                .pixel_size(48)
                .css_classes(["dim-label"])
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        drop_zone.append(&gtk::Label::new(Some(strings::DROP_HERE)));
        drop_zone.append(&choose_button);
        let no_bundle_hint = gtk::Label::builder()
            .label(strings::NO_BUNDLE_HINT)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();

        let file_name = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["heading"])
            .build();
        let file_error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["groupn-error"])
            .build();
        let another_button = gtk::Button::builder()
            .label(strings::CHOOSE_ANOTHER_FILE)
            .halign(gtk::Align::Start)
            .build();
        let file_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        file_box.append(&file_name);
        file_box.append(&file_error);
        file_box.append(&another_button);

        let device = review_value();
        let kind = review_value();
        kind.set_label(strings::KIND_NODE_THIS_COMPUTER);
        let address = review_value();
        address.add_css_class("monospace");
        address.add_css_class("numeric");
        let profiles = review_value();
        profiles.set_label(strings::PROFILES_ALL);
        let address_now = review_value();
        let new_address = review_value();
        for value in [&address_now, &new_address] {
            value.add_css_class("monospace");
            value.add_css_class("numeric");
        }
        let kind_row = review_row(strings::REVIEW_KIND, &kind);
        let address_row = review_row(strings::REVIEW_ADDRESS, &address);
        let address_now_row = review_row(strings::ADDRESS_NOW, &address_now);
        let new_address_row = review_row(strings::REVIEW_NEW_ADDRESS, &new_address);
        let profiles_row = review_row(strings::REVIEW_PROFILES, &profiles);
        let facts = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        facts.append(&review_row(strings::REVIEW_DEVICE, &device));
        for row in [
            &kind_row,
            &address_row,
            &address_now_row,
            &new_address_row,
            &profiles_row,
        ] {
            facts.append(row);
        }

        let hub_name = adw::EntryRow::builder()
            .title(strings::NAME_ON_DEVICE)
            .build();
        let hub_name_error = text("", &["groupn-error", "caption"]);
        let hub_name_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        hub_name_box.append(&boxed_list(&[hub_name.upcast_ref()]));
        hub_name_box.append(&hub_name_error);
        hub_name_box.append(&text(
            strings::NAME_ON_DEVICE_HINT,
            &["dim-label", "caption"],
        ));
        let limit = text("", &["card", "groupn-note"]);
        let replace_note = text("", &["card", "groupn-note"]);
        let add_note = text("", &["card", "groupn-note"]);

        let start_profiles = adw::ToggleGroup::builder().homogeneous(true).build();
        for profile in names::PROFILES {
            start_profiles.add(
                adw::Toggle::builder()
                    .name(profile_key(profile))
                    .label(names::profile(profile))
                    .build(),
            );
        }
        start_profiles.update_property(&[gtk::accessible::Property::Label(strings::START_WITH)]);
        let keys_notice = gtk::Label::builder()
            .label(strings::keys_notice())
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();
        let import_error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["groupn-error"])
            .build();
        let import_and_connect = gtk::Button::builder()
            .label(strings::IMPORT_AND_CONNECT)
            .can_shrink(true)
            .css_classes(["pill", "suggested-action"])
            .build();
        let import_only = gtk::Button::builder()
            .label(strings::IMPORT_ONLY)
            .css_classes(["pill"])
            .build();
        // Large text puts the buttons on two lines instead of cutting a hub's name.
        let buttons = adw::WrapBox::builder()
            .child_spacing(12)
            .line_spacing(12)
            .align(0.5)
            .build();
        buttons.append(&import_only);
        buttons.append(&import_and_connect);

        let review = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        review.append(&limit);
        review.append(&hub_name_box);
        review.append(&replace_note);
        review.append(&facts);
        review.append(&add_note);
        let start_with = gtk::Label::builder()
            .label(strings::START_WITH)
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        review.append(&start_with);
        review.append(&start_profiles);
        review.append(&keys_notice);
        review.append(&import_error);
        review.append(&buttons);

        let spinner = adw::Spinner::builder()
            .halign(gtk::Align::Center)
            .height_request(32)
            .build();

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(MARGIN)
            .margin_top(MARGIN)
            .margin_bottom(MARGIN)
            .margin_start(MARGIN)
            .margin_end(MARGIN)
            .build();
        content.append(&intro);
        content.append(&drop_zone);
        content.append(&no_bundle_hint);
        content.append(&file_box);
        content.append(&review);
        content.append(&spinner);
        let clamp = adw::Clamp::builder()
            .maximum_size(560)
            .child(&content)
            .build();
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        let drop_target = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        root.add_controller(drop_target.clone());

        Self {
            root,
            choose_button,
            another_button,
            drop_target,
            start_profiles,
            import_and_connect,
            import_only,
            hub_name,
            intro,
            drop_zone,
            no_bundle_hint,
            file_box,
            file_name,
            file_error,
            review,
            hub_name_box,
            hub_name_error,
            limit,
            replace_note,
            add_note,
            device,
            kind_row,
            address,
            address_row,
            address_now,
            address_now_row,
            new_address,
            new_address_row,
            profiles_row,
            start_with,
            keys_notice,
            import_error,
            spinner,
        }
    }

    pub fn render(&self, page: &FirstRun) {
        let step = page.step();
        self.drop_zone.set_visible(step == FirstRunStep::Choose);
        self.no_bundle_hint
            .set_visible(step == FirstRunStep::Choose);
        self.file_box.set_visible(step != FirstRunStep::Choose);
        self.file_name.set_label(page.file_name());
        self.file_error
            .set_label(page.file_error().unwrap_or_default());
        self.file_error.set_visible(page.file_error().is_some());
        self.review.set_visible(step == FirstRunStep::Review);
        self.device.set_label(page.device());
        self.address.set_label(page.address());
        self.render_kind(page);
        self.import_error
            .set_label(page.import_error().unwrap_or_default());
        self.import_error.set_visible(page.import_error().is_some());

        self.spinner.set_visible(page.is_working());
        self.choose_button.set_sensitive(page.can_choose());
        self.another_button.set_sensitive(page.can_choose());
        self.import_and_connect.set_sensitive(page.can_import());
        self.import_only.set_sensitive(match page.import_kind() {
            ImportKind::Replace { .. } => !page.is_working(),
            ImportKind::First | ImportKind::Add(_) => page.can_import(),
        });
        self.start_profiles
            .set_active_name(Some(profile_key(page.start_profile())));
        restore_focus(
            &self.root,
            &[
                self.another_button.clone().upcast(),
                self.choose_button.clone().upcast(),
                self.import_and_connect.clone().upcast(),
            ],
        );
    }

    /// Shows what the reviewed bundle does: a first hub, another one, or new keys for one that
    /// is here.
    fn render_kind(&self, page: &FirstRun) {
        let kind = page.import_kind();
        let is_first = *kind == ImportKind::First;
        let is_add = matches!(kind, ImportKind::Add(_));
        let is_replace = matches!(kind, ImportKind::Replace { .. });
        for (widget, is_shown) in [
            (self.intro.upcast_ref::<gtk::Widget>(), is_first),
            (self.kind_row.upcast_ref(), is_first),
            (self.start_with.upcast_ref(), is_first),
            (self.start_profiles.upcast_ref(), is_first),
            (self.hub_name_box.upcast_ref(), is_add),
            (self.address_row.upcast_ref(), !is_replace),
            (self.profiles_row.upcast_ref(), !is_replace),
            (self.keys_notice.upcast_ref(), !is_replace),
            (self.address_now_row.upcast_ref(), is_replace),
            (self.new_address_row.upcast_ref(), is_replace),
        ] {
            widget.set_visible(is_shown);
        }
        show(&self.limit, page.limit_note());
        let note = page.hub_note();
        show(&self.add_note, note.as_deref().filter(|_| is_add));
        show(&self.replace_note, note.as_deref().filter(|_| is_replace));

        if is_add && self.hub_name.text() != page.name() {
            self.hub_name.set_text(page.name());
        }
        self.hub_name.set_sensitive(!page.is_working());
        let name_error = page.name_error();
        show_error(&self.hub_name_error, name_error.as_deref());
        mark_error(&self.hub_name, name_error.is_some());

        let (primary, second) = match kind {
            ImportKind::First => (strings::IMPORT_AND_CONNECT.to_owned(), strings::IMPORT_ONLY),
            ImportKind::Add(_) => (strings::ADD_AND_CONNECT.to_owned(), strings::ADD_ONLY),
            ImportKind::Replace {
                name, address_now, ..
            } => {
                self.address_now.set_label(address_now);
                self.new_address.set_label(page.address());
                (strings::replace_hub(name), strings::CANCEL)
            }
        };
        self.import_and_connect.set_label(&primary);
        self.import_only.set_label(second);
        self.keys_notice.set_label(&if is_add {
            strings::ADD_HUB_KEYS.to_owned()
        } else {
            strings::keys_notice()
        });
    }

    /// The file a drop carries, if it is one.
    pub fn dropped_file(value: &glib::Value) -> Option<gio::File> {
        value.get::<gio::File>().ok()
    }
}

fn review_value() -> gtk::Label {
    gtk::Label::builder()
        .xalign(1.0)
        .hexpand(true)
        .wrap(true)
        .selectable(true)
        .build()
}

fn review_row(title: &str, value: &gtk::Label) -> gtk::ListBoxRow {
    let line = gtk::Box::builder()
        .spacing(12)
        .margin_start(12)
        .margin_end(12)
        .margin_top(10)
        .margin_bottom(10)
        .build();
    line.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["dim-label"])
            .build(),
    );
    line.append(value);
    let row = gtk::ListBoxRow::builder()
        .child(&line)
        .activatable(false)
        .build();
    name_from_values(&row, title, &[value]);
    row
}
