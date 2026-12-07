//! First run's single page (design/screens/ScreenFirstRun.dc.html): choose or drop the bundle,
//! review it, then import. The app builds two: the first-run page and Import Bundle.

use adw::prelude::*;
use groupn_linux_core::{
    first_run::{FirstRun, FirstRunStep},
    names, strings,
};
use gtk::{gdk, gio, glib};

use crate::{
    admin_view::{name_from_values, restore_focus},
    status_view::profile_key,
};

const MARGIN: i32 = 16;

/// The page's widgets. The app wires the buttons, the drop target and the profile picker.
pub struct FirstRunView {
    pub root: gtk::ScrolledWindow,
    pub choose_button: gtk::Button,
    pub another_button: gtk::Button,
    pub drop_target: gtk::DropTarget,
    pub start_profiles: adw::ToggleGroup,
    pub import_and_connect: gtk::Button,
    pub import_only: gtk::Button,
    drop_zone: gtk::Box,
    no_bundle_hint: gtk::Label,
    file_box: gtk::Box,
    file_name: gtk::Label,
    file_error: gtk::Label,
    review: gtk::Box,
    device: gtk::Label,
    address: gtk::Label,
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
        let facts = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        facts.append(&review_row(strings::REVIEW_DEVICE, &device));
        facts.append(&review_row(strings::REVIEW_KIND, &kind));
        facts.append(&review_row(strings::REVIEW_ADDRESS, &address));
        facts.append(&review_row(strings::REVIEW_PROFILES, &profiles));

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
            .css_classes(["pill", "suggested-action"])
            .build();
        let import_only = gtk::Button::builder()
            .label(strings::IMPORT_ONLY)
            .css_classes(["pill"])
            .build();
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .build();
        buttons.append(&import_only);
        buttons.append(&import_and_connect);

        let review = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        review.append(&facts);
        review.append(
            &gtk::Label::builder()
                .label(strings::START_WITH)
                .xalign(0.0)
                .css_classes(["heading"])
                .build(),
        );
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
            drop_zone,
            no_bundle_hint,
            file_box,
            file_name,
            file_error,
            review,
            device,
            address,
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
        self.import_error
            .set_label(page.import_error().unwrap_or_default());
        self.import_error.set_visible(page.import_error().is_some());

        self.spinner.set_visible(page.is_working());
        self.choose_button.set_sensitive(page.can_choose());
        self.another_button.set_sensitive(page.can_choose());
        self.import_and_connect.set_sensitive(page.can_import());
        self.import_only.set_sensitive(page.can_import());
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
