//! The Rules view (design/screens/ScreenRules.dc.html): a line saying what the rules do now,
//! Add Rule and the import and export menu, the Always, Never or All filter, and both lists as
//! one, most specific first, each row with its tag and a menu to edit, move or remove it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    rules::{RuleFilter, RuleRow, RulesModel},
    shell::Read,
    strings,
};
use gtk::gio;

use crate::{
    admin_view::name_row,
    intent::{self, Intent, Sink},
    lan_view::{self, MenuItem},
    peers_view::{column, page_stack, scrolled},
    status_view::stacked_orientation,
};

const ICON: &str = "view-list-symbolic";

/// The Rules view.
pub struct RulesView {
    pub root: gtk::Box,
    top: gtk::Box,
    state_line: gtk::Label,
    error: gtk::Label,
    notice: gtk::Label,
    controls: gtk::Box,
    add: gtk::Button,
    filter: adw::ToggleGroup,
    pages: gtk::Stack,
    failed: adw::StatusPage,
    list: gtk::ListBox,
    filtered_empty: gtk::Label,
    sink: Sink,
    updating: Rc<Cell<bool>>,
    shown: RefCell<Option<(Vec<RuleRow>, bool)>>,
}

impl RulesView {
    pub fn new(sink: &Sink) -> Self {
        let state_line = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["groupn-state-line"])
            .build();
        let error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["groupn-error"])
            .build();
        let notice = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();

        let add = gtk::Button::builder()
            .label(strings::ADD_RULE)
            .css_classes(["suggested-action"])
            .build();
        add.connect_clicked(intent::on(sink, Intent::EditRule(None)));
        let file_menu = gio::Menu::new();
        file_menu.append(Some(strings::IMPORT_RULES_MENU), Some("app.import-rules"));
        file_menu.append(Some(strings::EXPORT_RULES_MENU), Some("app.export-rules"));
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(strings::RULES_MORE)
            .menu_model(&file_menu)
            .halign(gtk::Align::End)
            .hexpand(true)
            .css_classes(["flat"])
            .build();
        more.update_property(&[gtk::accessible::Property::Label(strings::RULES_MORE)]);
        let buttons = gtk::Box::builder().spacing(8).build();
        buttons.append(&add);
        buttons.append(&more);

        let filter = adw::ToggleGroup::builder().homogeneous(true).build();
        for choice in RuleFilter::ALL {
            filter.add(adw::Toggle::builder().name(choice.key()).build());
        }
        filter.set_active_name(Some(RuleFilter::All.key()));
        filter.update_property(&[gtk::accessible::Property::Label(strings::RULES_FILTER_NAME)]);
        let controls = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        controls.append(&buttons);
        controls.append(&filter);

        let top = column();
        top.set_margin_bottom(0);
        top.append(&state_line);
        top.append(&error);
        top.append(&notice);
        top.append(&controls);
        let top_clamp = adw::Clamp::builder().maximum_size(560).child(&top).build();

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(strings::RULES_LIST_NAME)]);
        let filtered_empty = gtk::Label::builder()
            .label(strings::RULES_FILTERED_EMPTY)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label"])
            .build();
        let content = column();
        content.append(&list);
        content.append(&filtered_empty);

        let loading = adw::Spinner::builder()
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let try_again = lan_view::pill(strings::TRY_AGAIN);
        try_again.connect_clicked(intent::on(sink, Intent::Read(Read::Rules)));
        let failed = adw::StatusPage::builder()
            .icon_name(ICON)
            .title(strings::RULES_FAILED_TITLE)
            .child(&try_again)
            .vexpand(true)
            .build();
        let empty = adw::StatusPage::builder()
            .icon_name(ICON)
            .title(strings::RULES_EMPTY_TITLE)
            .description(strings::rules_empty_body())
            .vexpand(true)
            .build();

        let pages = page_stack();
        pages.set_vexpand(true);
        pages.add_named(&loading, Some("loading"));
        pages.add_named(&failed, Some("failed"));
        pages.add_named(&empty, Some("empty"));
        pages.add_named(&scrolled(&content), Some("list"));

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&top_clamp);
        root.append(&pages);

        let view = Self {
            root,
            top,
            state_line,
            error,
            notice,
            controls,
            add,
            filter,
            pages,
            failed,
            list,
            filtered_empty,
            sink: sink.clone(),
            updating: Rc::new(Cell::new(false)),
            shown: RefCell::new(None),
        };
        view.wire_filter();
        view
    }

    fn wire_filter(&self) {
        let sink = self.sink.clone();
        let updating = Rc::clone(&self.updating);
        self.filter.connect_active_name_notify(move |group| {
            if updating.get() {
                return;
            }
            let filter = group
                .active_name()
                .and_then(|name| RuleFilter::from_key(&name))
                .unwrap_or_default();
            intent::send(&sink, Intent::RuleFilter(filter));
        });
    }

    /// Stacks the filter's toggles for large text in a narrow window.
    pub fn set_stacked(&self, stacked: bool) {
        self.filter.set_orientation(stacked_orientation(stacked));
    }

    pub fn render(&self, rules: &RulesModel) {
        let page = if rules.is_load_failed() {
            "failed"
        } else if !rules.is_loaded() {
            "loading"
        } else if rules.is_empty() {
            "empty"
        } else {
            "list"
        };
        self.pages.set_visible_child_name(page);
        self.failed.set_description(rules.error());

        self.state_line.set_label(rules.state_line());
        if rules.is_bypassed() {
            self.state_line.add_css_class("bypassed");
            self.state_line.remove_css_class("dim-label");
        } else {
            self.state_line.remove_css_class("bypassed");
            self.state_line.add_css_class("dim-label");
        }
        let error = rules.error().filter(|_| rules.is_loaded());
        self.error.set_visible(error.is_some());
        self.error.set_label(error.unwrap_or_default());
        self.notice.set_visible(rules.notice().is_some());
        self.notice.set_label(rules.notice().unwrap_or_default());
        self.top.set_visible(!rules.is_load_failed());
        self.controls.set_visible(rules.is_loaded());
        self.add.set_sensitive(rules.can_edit());

        self.updating.set(true);
        self.filter.set_visible(rules.is_filter_shown());
        for choice in RuleFilter::ALL {
            if let Some(toggle) = self.filter.toggle_by_name(choice.key()) {
                toggle.set_label(Some(&rules.label(choice)));
            }
        }
        self.filter.set_active_name(Some(rules.filter.key()));
        self.updating.set(false);
        self.filtered_empty.set_visible(rules.is_filtered_empty());

        let rows = rules.rows();
        self.list.set_visible(!rows.is_empty());
        let shown = Some((rows, rules.can_edit()));
        if *self.shown.borrow() == shown {
            return;
        }
        self.list.remove_all();
        if let Some((rows, can_edit)) = &shown {
            for row in rows {
                self.list.append(&rule_row(row, *can_edit, &self.sink));
            }
        }
        *self.shown.borrow_mut() = shown;
    }
}

/// A rule's row: its tag, the value (monospace for an address), how it matches and what it
/// overrides, and its menu.
fn rule_row(row: &RuleRow, can_edit: bool, sink: &Sink) -> adw::ActionRow {
    let widget = adw::ActionRow::builder()
        .title(&row.value)
        .subtitle(&row.detail)
        .use_markup(false)
        .build();
    if row.is_address() {
        widget.add_css_class("groupn-address");
    }
    name_row(&widget, &row.accessible_name);
    let tag = gtk::Label::builder()
        .label(row.tag)
        .valign(gtk::Align::Center)
        .css_classes([
            "groupn-rule-tag",
            if row.is_always() { "always" } else { "never" },
        ])
        .build();
    tag.update_property(&[gtk::accessible::Property::Label(row.tag_name)]);
    widget.add_prefix(&tag);
    let suffix = gtk::Box::builder()
        .valign(gtk::Align::Center)
        .sensitive(can_edit)
        .build();
    lan_view::attach_menu(
        &widget,
        &suffix,
        &row.options_name,
        vec![
            MenuItem {
                label: strings::RULE_EDIT.to_owned(),
                intent: Intent::EditRule(Some(row.rule.clone())),
            },
            MenuItem {
                label: row.move_label.clone(),
                intent: Intent::MoveRule(row.rule.clone()),
            },
            MenuItem {
                label: row.remove_label.clone(),
                intent: Intent::RemoveRule(row.rule.clone()),
            },
        ],
        sink,
    );
    widget.add_suffix(&suffix);
    widget
}
