//! The Rules view (design/screens/ScreenRules.dc.html and the M3.4 canvas's app rules): a line
//! saying what the rules do now, the note on app rules while one exists, Add Rule (a domain or
//! address, or an app) and the import and export menu, the All, Always, Never or Apps filter,
//! and both lists as one, most specific first, each row with its tag and a menu to edit, move or
//! remove it. An app rule's row shows the app's icon and name, where it is, and what to do when
//! the app runs outside its rule or has no menu entry.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    rules::{AppRowText, RuleFilter, RuleRow},
    shell::{Read, Shell},
    strings,
};
use gtk::gio;
use shared::{APP_RULE_PREFIX, AppId};

use crate::{
    admin_view::name_row,
    intent::{self, Intent, Sink},
    lan_view::{self, MenuItem},
    peers_view::{column, page_stack, scrolled},
    status_view::stacked_orientation,
};

const ICON: &str = "view-list-symbolic";
/// The action group Add Rule's menu uses.
const ADD_ACTIONS: &str = "add-rule";
/// The icon of an app the menu has no entry or icon for.
pub const GENERIC_APP_ICON: &str = "application-x-executable-symbolic";

/// A row as drawn: the rule, and for an app rule its texts and icon.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Drawn {
    row: RuleRow,
    app: Option<(AppRowText, Option<String>)>,
    /// The app whose own adapters the row's menu opens, where it can have some.
    adapters_of: Option<AppId>,
}

/// The Rules view.
pub struct RulesView {
    pub root: gtk::Box,
    top: gtk::Box,
    state_line: gtk::Label,
    apps_note: gtk::Label,
    wrapper_error: gtk::Label,
    error: gtk::Label,
    notice: gtk::Label,
    controls: gtk::Box,
    add: gtk::MenuButton,
    filter: adw::ToggleGroup,
    pages: gtk::Stack,
    failed: adw::StatusPage,
    list: gtk::ListBox,
    filtered_empty: gtk::Label,
    sink: Sink,
    updating: Rc<Cell<bool>>,
    shown: RefCell<Option<Vec<Drawn>>>,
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
        let apps_note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["card", "groupn-note"])
            .build();
        let wrapper_error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["groupn-error"])
            .build();

        let add_menu = gio::Menu::new();
        let add_actions = gio::SimpleActionGroup::new();
        for (name, label, chosen) in [
            ("domain", strings::ADD_RULE_DOMAIN, Intent::EditRule(None)),
            ("app", strings::ADD_RULE_APP, Intent::ShowAppPicker),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let sink = sink.clone();
            action.connect_activate(move |_, _| intent::send(&sink, chosen.clone()));
            add_actions.add_action(&action);
            add_menu.append(Some(label), Some(&format!("{ADD_ACTIONS}.{name}")));
        }
        let add = gtk::MenuButton::builder()
            .label(strings::ADD_RULE)
            .menu_model(&add_menu)
            .css_classes(["suggested-action"])
            .build();
        add.insert_action_group(ADD_ACTIONS, Some(&add_actions));
        // Named alone, or a screen reader would read the menu's items into its name.
        add.update_property(&[gtk::accessible::Property::Label(strings::ADD_RULE)]);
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
        top.append(&apps_note);
        top.append(&wrapper_error);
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
            apps_note,
            wrapper_error,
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

    /// Focuses the menu of the rule for `app`, which opened its adapters.
    pub fn focus_app(&self, app: &AppId) {
        lan_view::focus_named(&self.list, &format!("{MENU_PREFIX}{APP_RULE_PREFIX}{app}"));
    }

    pub fn render(&self, shell: &Shell) {
        let (rules, apps) = (&shell.rules, &shell.apps);
        let note = rules.apps_note();
        self.apps_note.set_visible(note.is_some());
        if let Some(note) = &note {
            self.apps_note.set_label(&note.text);
            if note.is_warning {
                self.apps_note.add_css_class("groupn-warning");
            } else {
                self.apps_note.remove_css_class("groupn-warning");
            }
        }
        let wrapper_error = apps.wrapper_error.as_deref().filter(|_| note.is_some());
        self.wrapper_error.set_visible(wrapper_error.is_some());
        self.wrapper_error
            .set_label(wrapper_error.unwrap_or_default());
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
        self.filtered_empty.set_label(rules.filtered_empty_text());

        let rows: Vec<Drawn> = rules
            .rows()
            .into_iter()
            .map(|row| {
                let app = row.app().map(|id| {
                    let look = apps.look(id);
                    let prefers = shell.app_adapters.prefers(id, &shell.adapter_names);
                    let text = row.app_text(
                        &look,
                        apps.runs_outside(id, row.list, prefers.is_some()),
                        rules.is_not_enforceable(id),
                        prefers,
                    );
                    (text, look.icon)
                });
                let adapters_of = row
                    .app()
                    .filter(|_| shell.app_adapters.is_known())
                    .filter(|_| app.as_ref().is_some_and(|(text, _)| text.can_have_adapters))
                    .cloned();
                Drawn {
                    row,
                    app,
                    adapters_of,
                }
            })
            .collect();
        self.list.set_visible(!rows.is_empty());
        let shown = Some(rows);
        if *self.shown.borrow() == shown {
            return;
        }
        // Drawing the list again (a move, a removal, new lists) would drop focus: it goes back to
        // the same rule's row or menu, or to the first row when that rule is gone.
        let had_focus = self.list.focus_child().is_some();
        let focused = lan_view::focused_key(&self.list, MENU_PREFIX);
        self.list.remove_all();
        for drawn in shown.iter().flatten() {
            self.list.append(&rule_row(drawn, &self.sink));
        }
        *self.shown.borrow_mut() = shown;
        let refocused = focused.is_some_and(|key| lan_view::focus_named(&self.list, &key));
        if had_focus
            && !refocused
            && let Some(first) = self.list.first_child()
        {
            first.child_focus(gtk::DirectionType::TabForward);
        }
    }
}

const MENU_PREFIX: &str = "rule-";

/// An app's icon: a theme name, a file, or the generic one.
pub fn app_icon(icon: Option<&str>) -> gtk::Image {
    let image = match icon {
        Some(path) if path.starts_with('/') => gtk::Image::from_file(path),
        Some(name) => gtk::Image::from_icon_name(name),
        None => gtk::Image::from_icon_name(GENERIC_APP_ICON),
    };
    image.set_pixel_size(24);
    image.set_valign(gtk::Align::Center);
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    image
}

/// Puts `text`, such as what a rule's hub does now, under the row's subtitle, with an icon and,
/// as a warning, the warning color. An AdwActionRow has no place for a third line of its own, so
/// it goes in the box that holds the subtitle, or into the subtitle should libadwaita ever build
/// its rows another way.
pub fn add_note(widget: &adw::ActionRow, text: &str, is_warning: bool) {
    let Some(texts) = subtitle_box(widget.upcast_ref()) else {
        let subtitle = widget.subtitle().unwrap_or_default();
        widget.set_subtitle(format!("{subtitle}\n{text}").trim_start());
        return;
    };
    let (icon, class) = if is_warning {
        ("dialog-warning-symbolic", "groupn-bypassed-text")
    } else {
        ("dialog-information-symbolic", "dim-label")
    };
    let line = gtk::Box::builder().spacing(4).css_classes([class]).build();
    line.append(
        &gtk::Image::builder()
            .icon_name(icon)
            .pixel_size(12)
            .valign(gtk::Align::Start)
            .margin_top(2)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    line.append(
        &gtk::Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["caption"])
            .build(),
    );
    texts.append(&line);
}

/// The box around the subtitle label under `widget`.
fn subtitle_box(widget: &gtk::Widget) -> Option<gtk::Box> {
    if widget.is::<gtk::Label>() && widget.has_css_class("subtitle") {
        return widget.parent().and_downcast();
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = subtitle_box(&current) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

/// A rule's row: its tag, the value (monospace for an address), how it matches and what it
/// overrides, what its hub does now, and its menu; an app rule's row shows the app instead, and
/// has no Edit.
fn rule_row(drawn: &Drawn, sink: &Sink) -> adw::ActionRow {
    let row = &drawn.row;
    let (title, subtitle, name, options, remove) = match &drawn.app {
        Some((text, _)) => (
            text.title.clone(),
            [
                Some(text.line.as_str()),
                text.prefers.as_deref(),
                text.note.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n"),
            text.accessible_name.clone(),
            text.options_name.clone(),
            text.remove_label.clone(),
        ),
        None => (
            row.value.clone(),
            row.detail.clone(),
            row.accessible_name.clone(),
            row.options_name.clone(),
            row.remove_label.clone(),
        ),
    };
    let widget = adw::ActionRow::builder()
        .title(&title)
        .subtitle(&subtitle)
        .use_markup(false)
        .build();
    if row.is_address() && drawn.app.is_none() {
        widget.add_css_class("groupn-address");
    }
    name_row(&widget, &name);
    if let Some(problem) = &row.problem {
        add_note(&widget, &problem.text, problem.is_warning);
    }
    let tag = gtk::Label::builder()
        .label(row.tag)
        .valign(gtk::Align::Center)
        .css_classes([
            "groupn-rule-tag",
            if row.is_inactive {
                "inactive"
            } else if row.is_always() {
                "always"
            } else {
                "never"
            },
        ])
        .build();
    tag.update_property(&[gtk::accessible::Property::Label(row.tag_name)]);
    // Each prefix goes before the ones added earlier, so the icon comes first to sit after the
    // tag.
    if let Some((_, icon)) = &drawn.app {
        widget.add_prefix(&app_icon(icon.as_deref()));
    }
    widget.add_prefix(&tag);
    // The menu button stays sensitive while a change is on its way, so focus can come back to
    // it when the list is drawn again; its items do nothing until then.
    let suffix = gtk::Box::builder().valign(gtk::Align::Center).build();
    let mut items = Vec::new();
    if drawn.app.is_none() {
        items.push(MenuItem {
            label: strings::RULE_EDIT.to_owned(),
            intent: Intent::EditRule(Some(row.rule.clone())),
        });
    }
    items.push(MenuItem {
        label: row.move_label.clone(),
        intent: Intent::MoveRule(row.rule.clone()),
    });
    if let Some(app) = &drawn.adapters_of {
        items.push(MenuItem {
            label: strings::APP_ADAPTERS_OF_RULE.to_owned(),
            intent: Intent::EditAppAdapters(app.clone()),
        });
    }
    items.push(MenuItem {
        label: remove,
        intent: Intent::RemoveRule(row.rule.clone()),
    });
    if let Some(command) = drawn
        .app
        .as_ref()
        .and_then(|(text, _)| text.start_command.clone())
    {
        items.push(MenuItem {
            label: strings::COPY_COMMAND.to_owned(),
            intent: Intent::CopyCommand(command),
        });
    }
    let menu = lan_view::attach_menu(&widget, &suffix, &options, items, sink);
    menu.set_widget_name(&format!("{MENU_PREFIX}{}", row.value));
    widget.set_widget_name(&format!("{MENU_PREFIX}row-{}", row.value));
    widget.add_suffix(&suffix);
    widget
}
