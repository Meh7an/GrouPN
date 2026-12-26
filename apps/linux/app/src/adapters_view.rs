//! The Network Adapters page (the M3.4 canvas, "Network row and network adapters"): the adapters
//! in the order the agent tries them, how far their rules apply here, and a rule menu per row
//! with Automatic, Preferred and Never, and Move Up and Move Down for a preferred adapter (also
//! Alt+Up and Alt+Down on its row). Below them, the apps with adapters of their own. Pushed over
//! the views with Back.

use std::cell::RefCell;

use adw::prelude::*;
use groupn_linux_core::{
    network::{AdapterChoice, AdapterRow},
    shell::Shell,
    strings,
};
use gtk::gdk;

use crate::{
    admin_view::{label, name_row},
    app_adapters_view::AppAdaptersSection,
    intent::{self, Intent, Sink},
    lan_view::{self, MenuEntry, MenuItem},
    peers_view::{column, page_stack, scrolled},
};

pub struct AdaptersPage {
    pub page: adw::NavigationPage,
    pages: gtk::Stack,
    note: gtk::Label,
    error: gtk::Label,
    list: gtk::ListBox,
    pub apps: AppAdaptersSection,
    sink: Sink,
    shown: RefCell<Option<(Vec<AdapterRow>, bool)>>,
}

impl AdaptersPage {
    pub fn new(sink: &Sink, tag: &str) -> Self {
        let intro = label(&strings::adapters_intro(), &["dim-label"]);
        let note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["card", "groupn-note"])
            .build();
        let error = label("", &["groupn-error"]);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.update_property(&[gtk::accessible::Property::Label(
            &strings::adapter_list_name(),
        )]);

        let empty = adw::StatusPage::builder()
            .icon_name("network-wired-symbolic")
            .title(strings::ADAPTERS_EMPTY_TITLE)
            .description(strings::adapters_empty_body())
            .build();
        let pages = page_stack();
        pages.add_named(&list, Some("list"));
        pages.add_named(&empty, Some("empty"));

        let content = column();
        content.append(&intro);
        content.append(&note);
        content.append(&error);
        content.append(&pages);
        let apps = AppAdaptersSection::new(sink);
        content.append(&apps.root);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scrolled(&content)));
        let page = adw::NavigationPage::builder()
            .child(&view)
            .title(strings::ADAPTERS_TITLE)
            .tag(tag)
            .build();

        Self {
            page,
            pages,
            note,
            error,
            list,
            apps,
            sink: sink.clone(),
            shown: RefCell::new(None),
        }
    }

    pub fn render(&self, shell: &Shell) {
        let (adapters, names) = (&shell.adapters, &shell.adapter_names);
        self.apps.render(&shell.app_adapters, names, &shell.apps);
        self.pages
            .set_visible_child_name(if adapters.is_empty() { "empty" } else { "list" });
        self.note.set_label(&adapters.enforcement_note());
        if adapters.is_not_applied() {
            self.note.add_css_class("groupn-warning");
        } else {
            self.note.remove_css_class("groupn-warning");
        }
        self.error.set_visible(adapters.error().is_some());
        self.error.set_label(adapters.error().unwrap_or_default());

        let rows = adapters.rows(names);
        let shown = Some((rows, !adapters.is_busy()));
        if *self.shown.borrow() != shown {
            // Drawing the list again (a rule change, a move, a new status) would drop focus: it
            // goes back to the same adapter's menu, wherever its row is now.
            let focused = lan_view::focused_key(&self.list, MENU_PREFIX);
            self.list.remove_all();
            if let Some((rows, enabled)) = &shown {
                for row in rows {
                    self.list.append(&adapter_row(row, *enabled, &self.sink));
                }
            }
            *self.shown.borrow_mut() = shown;
            if let Some(key) = focused {
                lan_view::focus_named(&self.list, &key);
            }
        }
    }
}

const MENU_PREFIX: &str = "adapter-";

fn menu_key(id: &str) -> String {
    format!("{MENU_PREFIX}{id}")
}

/// One adapter: its kind's icon, name, "enp0s5 · Preferred, 1st", what it carries or why it is
/// skipped, and its rule menu.
fn adapter_row(row: &AdapterRow, enabled: bool, sink: &Sink) -> adw::ActionRow {
    let widget = adw::ActionRow::builder()
        .title(&row.name)
        .subtitle(format!("{}\n{}", row.rule_line, row.state_line))
        .use_markup(false)
        .build();
    name_row(&widget, &row.accessible_name);
    let icon = gtk::Image::builder()
        .icon_name(row.icon_name())
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    if !row.is_present {
        icon.add_css_class("dim-label");
    }
    widget.add_prefix(&icon);
    // The menu button stays sensitive while a change is on its way, so focus can come back to
    // it when the list is drawn again; the model ignores a second change until then.
    let suffix = gtk::Box::builder().valign(gtk::Align::Center).build();
    let id = row.id.clone();
    let mut entries: Vec<MenuEntry> = AdapterChoice::ALL
        .into_iter()
        .map(|choice| MenuEntry::Choice {
            label: choice.label().to_owned(),
            checked: row.choice == choice,
            enabled,
            intent: Intent::SetAdapterRule(id.clone(), choice),
        })
        .collect();
    if row.can_move_up || row.can_move_down {
        entries.push(MenuEntry::Separator);
    }
    if row.can_move_up {
        entries.push(MenuEntry::Item(MenuItem {
            label: strings::MOVE_UP.to_owned(),
            intent: Intent::MoveAdapter(id.clone(), true),
        }));
    }
    if row.can_move_down {
        entries.push(MenuEntry::Item(MenuItem {
            label: strings::MOVE_DOWN.to_owned(),
            intent: Intent::MoveAdapter(id.clone(), false),
        }));
    }
    let menu = lan_view::attach_menu_entries(&widget, &suffix, &row.menu_name, entries, sink);
    menu.set_widget_name(&menu_key(&id.to_string()));
    widget.set_widget_name(&format!("{MENU_PREFIX}row-{id}"));
    widget.add_suffix(&suffix);

    let (up, down) = (row.can_move_up, row.can_move_down);
    let shortcuts: Vec<&str> = [(up, "Alt+ArrowUp"), (down, "Alt+ArrowDown")]
        .into_iter()
        .filter_map(|(offered, keys)| offered.then_some(keys))
        .collect();
    if !shortcuts.is_empty() {
        widget.update_property(&[gtk::accessible::Property::KeyShortcuts(
            &shortcuts.join(" "),
        )]);
    }
    let keys = gtk::EventControllerKey::new();
    let moves = sink.clone();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        if !modifiers.contains(gdk::ModifierType::ALT_MASK) {
            return gtk::glib::Propagation::Proceed;
        }
        let wanted = match key {
            gdk::Key::Up | gdk::Key::KP_Up if up => Some(true),
            gdk::Key::Down | gdk::Key::KP_Down if down => Some(false),
            _ => None,
        };
        match wanted {
            Some(upward) => {
                intent::send(&moves, Intent::MoveAdapter(id.clone(), upward));
                gtk::glib::Propagation::Stop
            }
            None => gtk::glib::Propagation::Proceed,
        }
    });
    widget.add_controller(keys);
    widget
}
