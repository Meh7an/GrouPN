//! The Add an App Rule dialog (the M3.4 canvas, "Add an app rule"): a search over the menu's
//! apps and the ones running now, each with its icon, name and where it is; Browse for a
//! program or a `.desktop` file; the list to add it to, and the hub it goes through where there
//! are several; and Add, named for the app. The dialog for an app's own adapters starts with the
//! same [`AppChooser`].

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    apps::picker::{AppChoice, AppPicker},
    strings,
};
use shared::RuleListKind;

use crate::{
    admin_view::name_row,
    dialogs::{ThroughField, announce, content, frame, primary, show_error, text},
    intent::{self, DialogKind, Intent, Sink},
    rules_view::app_icon,
};

/// How tall the list is: about four rows, as the design draws it.
const LIST_HEIGHT: i32 = 240;

/// The search, the list of apps and Browse.
pub struct AppChooser {
    pub root: gtk::Box,
    pub search: gtk::SearchEntry,
    stack: gtk::Stack,
    list: gtk::ListBox,
    no_match: gtk::Label,
    error: gtk::Label,
    updating: Rc<Cell<bool>>,
    shown: RefCell<Option<Vec<AppChoice>>>,
    browsed: Cell<Option<u64>>,
}

impl AppChooser {
    pub fn new(sink: &Sink) -> Self {
        let updating = Rc::new(Cell::new(false));
        let search = gtk::SearchEntry::builder()
            .placeholder_text(strings::APP_SEARCH_LABEL)
            .build();
        search.update_property(&[gtk::accessible::Property::Label(strings::APP_SEARCH_LABEL)]);
        let typed = sink.clone();
        search.connect_search_changed(move |entry| {
            intent::send(&typed, Intent::AppQuery(entry.text().to_string()));
        });

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["boxed-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(strings::APPS_ON_DEVICE)]);
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        list.connect_row_selected(move |_, row| {
            if guard.get() {
                return;
            }
            if let Some(id) = row.and_then(|row| row.widget_name().parse().ok()) {
                intent::send(&picked, Intent::ChooseApp(id));
            }
        });
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(LIST_HEIGHT)
            .max_content_height(LIST_HEIGHT)
            .child(&list)
            .build();

        let loading = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .valign(gtk::Align::Center)
            .height_request(LIST_HEIGHT)
            .build();
        loading.append(
            &adw::Spinner::builder()
                .width_request(24)
                .height_request(24)
                .build(),
        );
        loading.append(&text(strings::APPS_LOADING, &["dim-label"]));
        let no_match = text("", &["heading"]);
        no_match.set_justify(gtk::Justification::Center);
        no_match.set_xalign(0.5);
        let no_match_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .valign(gtk::Align::Center)
            .height_request(LIST_HEIGHT)
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        no_match_box.append(&no_match);
        let hint = text(strings::APP_NO_MATCH_HINT, &["dim-label", "caption"]);
        hint.set_justify(gtk::Justification::Center);
        hint.set_xalign(0.5);
        no_match_box.append(&hint);

        let stack = gtk::Stack::new();
        stack.add_named(&loading, Some("loading"));
        stack.add_named(&scrolled, Some("list"));
        stack.add_named(&no_match_box, Some("none"));

        let browse = gtk::Button::builder()
            .label(strings::APP_BROWSE)
            .halign(gtk::Align::Start)
            .build();
        browse.connect_clicked(intent::on(sink, Intent::BrowseApp));

        let error = text("", &["groupn-error"]);
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        root.append(&search);
        root.append(&error);
        root.append(&stack);
        root.append(&browse);
        Self {
            root,
            search,
            stack,
            list,
            no_match,
            error,
            updating,
            shown: RefCell::new(None),
            browsed: Cell::new(None),
        }
    }

    pub fn render(&self, picker: &AppPicker) {
        self.updating.set(true);
        let page = if picker.is_loading() {
            "loading"
        } else if picker.is_no_match() {
            "none"
        } else {
            "list"
        };
        let appears = page == "none" && self.stack.visible_child_name().as_deref() != Some(page);
        self.stack.set_visible_child_name(page);
        let title = picker.no_match_title();
        self.no_match.set_label(&title);
        if appears {
            announce(&self.no_match, &title);
        }
        show_error(&self.error, picker.error());
        if picker.is_none_chosen() {
            self.search.add_css_class("error");
        } else {
            self.search.remove_css_class("error");
        }
        if let Some((serial, text)) = picker.browse_pick()
            && self.browsed.replace(Some(serial)) != Some(serial)
        {
            announce(&self.root, text);
        }

        let visible: Vec<AppChoice> = picker.visible().into_iter().cloned().collect();
        let shown = Some(visible);
        if *self.shown.borrow() != shown {
            self.list.remove_all();
            for choice in shown.iter().flatten() {
                self.list.append(&choice_row(choice));
            }
            *self.shown.borrow_mut() = shown;
        }
        let chosen = picker.chosen().map(|choice| choice.id.to_string());
        let mut listed = false;
        let mut row = self.list.first_child();
        while let Some(widget) = row {
            if let Some(list_row) = widget.downcast_ref::<gtk::ListBoxRow>()
                && Some(list_row.widget_name().as_str()) == chosen.as_deref()
            {
                listed = true;
                if !list_row.is_selected() {
                    self.list.select_row(Some(list_row));
                }
            }
            row = widget.next_sibling();
        }
        if !listed {
            self.list.unselect_all();
        }
        self.updating.set(false);
    }
}

pub struct AppPickerDialog {
    pub dialog: adw::Dialog,
    chooser: AppChooser,
    always: gtk::CheckButton,
    never: gtk::CheckButton,
    through: ThroughField,
    add: gtk::Button,
    updating: Rc<Cell<bool>>,
}

impl AppPickerDialog {
    pub fn new(picker: &AppPicker, sink: &Sink) -> Self {
        let add = primary(&picker.add_label());
        add.connect_clicked(intent::on(sink, Intent::AddApp));
        let updating = Rc::new(Cell::new(false));
        let chooser = AppChooser::new(sink);

        let always = gtk::CheckButton::with_label(&strings::rule_add_to_always());
        let never = gtk::CheckButton::builder()
            .label(strings::RULE_ADD_TO_NEVER)
            .group(&always)
            .build();
        for (button, list_kind) in [
            (&always, RuleListKind::Always),
            (&never, RuleListKind::Never),
        ] {
            let picked = sink.clone();
            let guard = Rc::clone(&updating);
            button.connect_toggled(move |button| {
                if button.is_active() && !guard.get() {
                    intent::send(&picked, Intent::AppList(list_kind));
                }
            });
        }
        let lists = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .accessible_role(gtk::AccessibleRole::RadioGroup)
            .build();
        lists.update_property(&[gtk::accessible::Property::Label(strings::APP_ADD_TO)]);
        lists.append(&text(strings::APP_ADD_TO, &["heading"]));
        lists.append(&always);
        lists.append(&never);

        let body = content();
        body.append(&chooser.root);
        body.append(&lists);
        let through = ThroughField::new(sink, Intent::AppThrough);
        body.append(&through.root);
        // The hub field makes the dialog taller than a small window.
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&body)
            .build();
        let frame_content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame_content.append(&scrolled);

        let dialog = frame(
            strings::APP_PICKER_TITLE,
            &add,
            &frame_content,
            DialogKind::AppPicker,
            sink,
        );
        dialog.set_focus(Some(&chooser.search));
        let view = Self {
            dialog,
            chooser,
            always,
            never,
            through,
            add,
            updating,
        };
        view.render(picker);
        view
    }

    pub fn render(&self, picker: &AppPicker) {
        self.chooser.render(picker);
        self.updating.set(true);
        let (on, off) = match picker.list() {
            RuleListKind::Always => (&self.always, &self.never),
            RuleListKind::Never => (&self.never, &self.always),
        };
        if !on.is_active() {
            on.set_active(true);
        }
        off.set_sensitive(!picker.is_saving());
        on.set_sensitive(!picker.is_saving());
        self.through.render(picker.through(), picker.is_saving());
        self.add.set_label(&picker.add_label());
        self.add.set_sensitive(!picker.is_saving());
        self.updating.set(false);
    }
}

/// One app: icon, name, and where it is or that it runs; the row's widget name is the app's id,
/// which choosing it sends. One that can't be chosen says why and is off.
fn choice_row(choice: &AppChoice) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(&choice.name)
        .subtitle(&choice.line)
        .use_markup(false)
        .subtitle_lines(1)
        .sensitive(choice.refusal.is_none())
        .build();
    row.set_widget_name(choice.id.as_str());
    row.add_prefix(&app_icon(choice.icon.as_deref()));
    name_row(&row, &choice.accessible_name());
    row
}
