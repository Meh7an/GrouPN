//! Adapters for apps (design/screens/ScreenAppAdaptersMacLinux.dc.html): the second part of the
//! Network Adapters page, with the apps that prefer adapters of their own, and the dialog that
//! chooses an app, then puts its adapters in order. An app's rule opens the dialog at its second
//! step.

use std::cell::RefCell;

use adw::prelude::*;
use groupn_linux_core::{
    app_adapters::{AdapterOption, AppAdaptersModel, AppAdaptersRow, ChosenAdapter},
    apps::AppCatalog,
    network::AdapterNames,
    strings,
};
use gtk::{gdk, gio, glib};
use shared::AppId;

use crate::{
    admin_view::{label, name_row},
    app_picker::AppChooser,
    dialogs::{WIDTH, content, primary, show_error, text},
    intent::{self, DialogKind, Intent, Sink},
    lan_view::{self, MenuItem},
    rules_view::{add_note, app_icon},
};

const MENU_PREFIX: &str = "app-adapters-";

/// The page's second part.
pub struct AppAdaptersSection {
    pub root: gtk::Box,
    error: gtk::Label,
    wrapper_error: gtk::Label,
    list: gtk::ListBox,
    add: gtk::Button,
    sink: Sink,
    shown: RefCell<Vec<AppAdaptersRow>>,
}

impl AppAdaptersSection {
    pub fn new(sink: &Sink) -> Self {
        let title = gtk::Label::builder()
            .label(strings::APP_ADAPTERS_TITLE)
            .xalign(0.0)
            .css_classes(["title-4"])
            .accessible_role(gtk::AccessibleRole::Heading)
            .build();
        let heading = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(12)
            .build();
        heading.append(&title);
        heading.append(&label(strings::APP_ADAPTERS_INTRO, &["dim-label"]));
        let error = label("", &["groupn-error"]);
        let wrapper_error = label(strings::APP_ADAPTERS_WRAPPER_FAILED, &["groupn-error"]);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .visible(false)
            .build();
        list.update_property(&[gtk::accessible::Property::Label(
            strings::APP_ADAPTERS_TITLE,
        )]);
        let add = gtk::Button::builder()
            .label(strings::APP_ADAPTERS_ADD)
            .halign(gtk::Align::Start)
            .build();
        add.connect_clicked(intent::on(sink, Intent::ShowAppAdaptersPicker));

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        root.append(&heading);
        root.append(&error);
        root.append(&wrapper_error);
        root.append(&list);
        root.append(&add);
        Self {
            root,
            error,
            wrapper_error,
            list,
            add,
            sink: sink.clone(),
            shown: RefCell::new(Vec::new()),
        }
    }

    pub fn render(&self, model: &AppAdaptersModel, names: &AdapterNames, apps: &AppCatalog) {
        self.root.set_visible(model.is_known());
        self.error.set_visible(model.error().is_some());
        self.error.set_label(model.error().unwrap_or_default());
        self.wrapper_error
            .set_visible(apps.wrapper_error.is_some() && !model.is_empty());
        let rows = model.rows(names, apps);
        if *self.shown.borrow() == rows {
            return;
        }
        let focused = lan_view::focused_key(&self.list, MENU_PREFIX);
        self.list.remove_all();
        for row in &rows {
            self.list.append(&app_row(row, &self.sink));
        }
        let is_empty = rows.is_empty();
        self.list.set_visible(!is_empty);
        *self.shown.borrow_mut() = rows;
        if let Some(key) = focused
            && !lan_view::focus_named(&self.list, &key)
        {
            // The app was removed.
            if is_empty {
                self.add.grab_focus();
            } else {
                self.list.child_focus(gtk::DirectionType::TabForward);
            }
        }
    }

    /// Focuses the menu of `app`, whose dialog closed; false when it is not listed.
    pub fn focus_app(&self, app: &AppId) -> bool {
        lan_view::focus_named(&self.list, &format!("{MENU_PREFIX}{app}"))
    }
}

/// One app: its icon and name, "Prefers Wi-Fi, then Ethernet 2", the adapter it uses now, why
/// that isn't the first one, and its menu.
fn app_row(row: &AppAdaptersRow, sink: &Sink) -> adw::ActionRow {
    let subtitle: Vec<&str> = [Some(row.prefers.as_str()), row.uses.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let widget = adw::ActionRow::builder()
        .title(&row.name)
        .subtitle(subtitle.join("\n"))
        .use_markup(false)
        .build();
    name_row(&widget, &row.accessible_name);
    if let Some(note) = &row.note {
        add_note(&widget, &note.text, note.is_warning);
    }
    widget.add_prefix(&app_icon(row.icon.as_deref()));
    let suffix = gtk::Box::builder().valign(gtk::Align::Center).build();
    let mut items = vec![
        MenuItem {
            label: strings::APP_ADAPTERS_CHANGE.to_owned(),
            intent: Intent::EditAppAdapters(row.app.clone()),
        },
        MenuItem {
            label: row.remove_label.clone(),
            intent: Intent::ClearAppAdapters(row.app.clone()),
        },
    ];
    if let Some(command) = &row.start_command {
        items.push(MenuItem {
            label: strings::COPY_COMMAND.to_owned(),
            intent: Intent::CopyCommand(command.clone()),
        });
    }
    let menu = lan_view::attach_menu(&widget, &suffix, &row.menu_name, items, sink);
    menu.set_widget_name(&format!("{MENU_PREFIX}{}", row.app));
    widget.set_widget_name(&format!("{MENU_PREFIX}row-{}", row.app));
    widget.add_suffix(&suffix);
    widget
}

const CHOSEN_PREFIX: &str = "chosen-";
const MOVE_UP: &str = "up";
const MOVE_DOWN: &str = "down";
const REMOVE: &str = "remove";
/// The action group Add Adapter's menu uses.
const ADD_ACTIONS: &str = "add-adapter";
const ADD_ACTION: &str = "add";

fn chosen_key(action: &str, id: &str) -> String {
    format!("{CHOSEN_PREFIX}{action}-{id}")
}

/// The dialog: an app, then its adapters.
pub struct AppAdaptersDialog {
    pub dialog: adw::Dialog,
    /// The app whose adapters it shows, once chosen.
    pub app: RefCell<Option<AppId>>,
    navigation: adw::NavigationView,
    first: Option<(adw::NavigationPage, gtk::Button, AppChooser)>,
    second: adw::NavigationPage,
    intro: gtk::Label,
    error: gtk::Label,
    list: gtk::ListBox,
    add: gtk::MenuButton,
    hint: gtk::Label,
    restart: gtk::Label,
    save: gtk::Button,
    sink: Sink,
    shown: RefCell<Vec<ChosenAdapter>>,
    offered: RefCell<Vec<AdapterOption>>,
}

impl AppAdaptersDialog {
    pub fn new(model: &AppAdaptersModel, names: &AdapterNames, sink: &Sink) -> Self {
        let navigation = adw::NavigationView::new();
        let dialog = adw::Dialog::builder()
            .content_width(WIDTH)
            .child(&navigation)
            .build();
        dialog.connect_closed(intent::on(
            sink,
            Intent::DialogClosed(DialogKind::AppAdapters),
        ));
        let going_back = sink.clone();
        navigation.connect_popped(move |_, _| {
            intent::send(&going_back, Intent::BackToApps);
        });

        let first = model.picker().map(|_| {
            let chooser = AppChooser::new(sink);
            let next = primary(strings::APP_ADAPTERS_NEXT);
            next.connect_clicked(intent::on(sink, Intent::ChooseAppAdapters));
            let body = content();
            body.append(&chooser.root);
            let page = step(&dialog, &body, &next, true);
            page.set_title(strings::APP_ADAPTERS_CHOOSE);
            (page, next, chooser)
        });

        let save = primary("");
        save.connect_clicked(intent::on(sink, Intent::SaveAppAdapters));
        let intro = text("", &["dim-label"]);
        let error = text("", &["groupn-error"]);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let add = gtk::MenuButton::builder()
            .label(strings::APP_ADAPTERS_ADD_ONE)
            .halign(gtk::Align::Start)
            .build();
        // Named alone, or a screen reader would read the menu's items into its name.
        add.update_property(&[gtk::accessible::Property::Label(
            strings::APP_ADAPTERS_ADD_ONE,
        )]);
        let adding = gio::SimpleAction::new(ADD_ACTION, Some(glib::VariantTy::STRING));
        let added = sink.clone();
        adding.connect_activate(move |_, id| {
            if let Some(id) = id
                .and_then(glib::Variant::str)
                .and_then(|id| id.parse().ok())
            {
                intent::send(&added, Intent::AddAppAdapter(id));
            }
        });
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&adding);
        add.insert_action_group(ADD_ACTIONS, Some(&actions));
        let hint = text("", &["dim-label", "caption"]);
        let restart = text("", &["card", "groupn-note"]);
        let body = content();
        body.append(&intro);
        body.append(&error);
        body.append(&list);
        body.append(&add);
        body.append(&hint);
        body.append(&restart);
        // Reached from the first step, Back leads there, and Escape does too.
        let second = step(&dialog, &body, &save, first.is_none());

        match &first {
            Some((page, ..)) => navigation.add(page),
            None => navigation.add(&second),
        }
        let view = Self {
            dialog,
            app: RefCell::new(None),
            navigation,
            first,
            second,
            intro,
            error,
            list,
            add,
            hint,
            restart,
            save,
            sink: sink.clone(),
            shown: RefCell::new(Vec::new()),
            offered: RefCell::new(Vec::new()),
        };
        view.render(model, names);
        if let Some((_, next, chooser)) = &view.first {
            view.dialog.set_default_widget(Some(next));
            view.dialog.set_focus(Some(&chooser.search));
        } else {
            view.dialog.set_default_widget(Some(&view.save));
            view.dialog.set_focus(Some(&view.add));
        }
        view
    }

    pub fn render(&self, model: &AppAdaptersModel, names: &AdapterNames) {
        if let (Some((_, _, chooser)), Some(picker)) = (&self.first, model.picker()) {
            chooser.render(picker);
        }
        if let Some(order) = model.order() {
            *self.app.borrow_mut() = Some(order.app().clone());
            self.second.set_title(&order.title());
            self.intro.set_label(&order.intro());
            self.list
                .update_property(&[gtk::accessible::Property::Label(&order.list_name())]);
            self.save.set_label(&order.save_label());
            self.save.set_sensitive(order.can_save());
            show_error(&self.error, order.error());
            let hint = order.hint();
            self.hint.set_visible(hint.is_some());
            self.hint.set_label(&hint.unwrap_or_default());
            let restart = order.restart_note();
            self.restart.set_visible(restart.is_some());
            self.restart.set_label(&restart.unwrap_or_default());
            self.dialog.set_title(&order.title());
            let options = model.options(names);
            let can_add = !order.is_full() && !options.is_empty();
            self.render_options(options);
            // Turned on before the list is drawn, which may hand focus to it, and off after,
            // since the list takes its focus then.
            if can_add {
                self.add.set_sensitive(true);
            }
            self.render_chosen(model.chosen(names), can_add);
            self.add.set_sensitive(can_add);
        } else {
            self.dialog.set_title(strings::APP_ADAPTERS_CHOOSE);
        }
        self.follow(model);
    }

    /// Shows the step the model is at.
    fn follow(&self, model: &AppAdaptersModel) {
        let Some((first, next, _)) = &self.first else {
            return;
        };
        let is_second = self.navigation.visible_page().as_ref() == Some(&self.second);
        if model.order().is_some() && !is_second {
            self.navigation.push(&self.second);
            self.dialog.set_default_widget(Some(&self.save));
            self.add.grab_focus();
        } else if model.order().is_none() && is_second {
            self.navigation.pop_to_page(first);
        }
        if model.order().is_none() {
            self.dialog.set_default_widget(Some(next));
        }
    }

    fn render_options(&self, options: Vec<AdapterOption>) {
        if *self.offered.borrow() == options {
            return;
        }
        let menu = gio::Menu::new();
        for option in &options {
            let label = [option.name.as_str(), &option.state].join(strings::LINE_SEPARATOR);
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(
                Some(&format!("{ADD_ACTIONS}.{ADD_ACTION}")),
                Some(&option.id.as_str().to_variant()),
            );
            menu.append_item(&item);
        }
        self.add.set_menu_model(Some(&menu));
        *self.offered.borrow_mut() = options;
    }

    fn render_chosen(&self, chosen: Vec<ChosenAdapter>, can_add: bool) {
        if *self.shown.borrow() == chosen {
            return;
        }
        // Drawing the list again drops focus: it goes back to the same adapter's button, or to
        // another of its buttons when that one is off now, else to Add Adapter.
        let focused = lan_view::focused_key(&self.list, CHOSEN_PREFIX);
        let has_grown = chosen.len() > self.shown.borrow().len();
        self.list.remove_all();
        for adapter in &chosen {
            self.list.append(&chosen_row(adapter, &self.sink));
        }
        self.list.set_visible(!chosen.is_empty());
        let keys = match focused {
            Some(key) => {
                let id = key
                    .strip_prefix(CHOSEN_PREFIX)
                    .and_then(|rest| rest.split_once('-'))
                    .map(|(_, id)| id.to_owned())
                    .unwrap_or_default();
                let of_adapter = [MOVE_DOWN, MOVE_UP, REMOVE].map(|action| chosen_key(action, &id));
                [key].into_iter().chain(of_adapter).collect()
            }
            // The last one that fits turns off Add Adapter, which had focus.
            None if has_grown && !can_add => chosen
                .last()
                .map(|last| chosen_key(REMOVE, last.id.as_str()))
                .into_iter()
                .collect(),
            None => Vec::new(),
        };
        *self.shown.borrow_mut() = chosen;
        if !keys.is_empty() && !lan_view::focus_first(&self.list, &keys) {
            self.add.grab_focus();
        }
    }
}

/// One step of the dialog: its header with the main button, and Cancel where Back leads nowhere.
fn step(
    dialog: &adw::Dialog,
    body: &gtk::Box,
    main: &gtk::Button,
    has_cancel: bool,
) -> adw::NavigationPage {
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    if has_cancel {
        let cancel = gtk::Button::with_label(strings::CANCEL);
        let closing = dialog.clone();
        cancel.connect_clicked(move |_| {
            closing.close();
        });
        header.pack_start(&cancel);
    }
    header.pack_end(main);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(body)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&scrolled));
    adw::NavigationPage::builder().child(&view).build()
}

/// One chosen adapter: its place, name and state, and the buttons that move or remove it. Alt+Up
/// and Alt+Down move it too.
fn chosen_row(adapter: &ChosenAdapter, sink: &Sink) -> adw::ActionRow {
    let id = adapter.id.as_str();
    let row = adw::ActionRow::builder()
        .title(&adapter.name)
        .subtitle(&adapter.state)
        .use_markup(false)
        .build();
    name_row(&row, &adapter.accessible_name);
    row.set_widget_name(&chosen_key("row", id));
    let place = gtk::Label::builder()
        .label(adapter.place.to_string())
        .css_classes(["heading", "numeric"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    row.add_prefix(&place);
    let buttons = gtk::Box::builder().valign(gtk::Align::Center).build();
    for (action, icon, name, enabled, picked) in [
        (
            MOVE_UP,
            "go-up-symbolic",
            strings::app_adapter_move_up(&adapter.name),
            adapter.can_move_up,
            Intent::MoveAppAdapter(adapter.id.clone(), true),
        ),
        (
            MOVE_DOWN,
            "go-down-symbolic",
            strings::app_adapter_move_down(&adapter.name),
            adapter.can_move_down,
            Intent::MoveAppAdapter(adapter.id.clone(), false),
        ),
        (
            REMOVE,
            "window-close-symbolic",
            strings::app_adapter_remove(&adapter.name),
            true,
            Intent::RemoveAppAdapter(adapter.id.clone()),
        ),
    ] {
        let button = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(&name)
            .sensitive(enabled)
            .css_classes(["flat"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        button.set_widget_name(&chosen_key(action, id));
        button.connect_clicked(intent::on(sink, picked));
        buttons.append(&button);
    }
    row.add_suffix(&buttons);

    let shortcuts: Vec<&str> = [
        (adapter.can_move_up, "Alt+ArrowUp"),
        (adapter.can_move_down, "Alt+ArrowDown"),
    ]
    .into_iter()
    .filter_map(|(offered, keys)| offered.then_some(keys))
    .collect();
    if !shortcuts.is_empty() {
        row.update_property(&[gtk::accessible::Property::KeyShortcuts(
            &shortcuts.join(" "),
        )]);
    }
    let keys = gtk::EventControllerKey::new();
    let moves = sink.clone();
    let moved = adapter.id.clone();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let up = match key {
            gdk::Key::Up | gdk::Key::KP_Up => true,
            gdk::Key::Down | gdk::Key::KP_Down => false,
            _ => return glib::Propagation::Proceed,
        };
        if !modifiers.contains(gdk::ModifierType::ALT_MASK) {
            return glib::Propagation::Proceed;
        }
        intent::send(&moves, Intent::MoveAppAdapter(moved.clone(), up));
        glib::Propagation::Stop
    });
    row.add_controller(keys);
    row
}
