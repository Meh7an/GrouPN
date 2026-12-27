//! The Status view (design/screens/ScreenStatus.dc.html): the banners, the hero with its route
//! figure, the profile, and the address, exit route and rules rows.

use std::{
    cell::{Cell, RefCell},
    f64::consts::TAU,
    rc::Rc,
};

use adw::prelude::*;
use groupn_linux_core::{
    names,
    network::AdapterNames,
    status::{HeroAction, HeroState, RouteLine, RoutePattern, StatusModel, Switch},
    strings,
    tokens::{Palette, Rgb},
};
use gtk::cairo;
use shared::Profile;

use crate::{
    admin_view::{banner, name_from_values, reveal},
    intent::{self, Intent, Sink},
    style,
};

const MARGIN: i32 = 16;
const ROUTE_WIDTH: i32 = 56;
const ROUTE_HEIGHT: i32 = 16;
const ROUTE_STROKE: f64 = 3.0;
const ROUTE_NODE: f64 = 5.0;
/// How wide "Copy My Name (laptop-07)" may get before it wraps; a full name can be long.
const OWN_NAME_CHARS: i32 = 40;

/// The Status view's widgets. The app wires the hero and the copy button; the pickers and the
/// row buttons send their intents.
pub struct StatusView {
    pub root: gtk::Box,
    pub hero: gtk::Button,
    pub copy_button: gtk::Button,
    exit_button: gtk::Button,
    change_address: gtk::Button,
    copy_name: gtk::Button,
    own_name: Rc<RefCell<String>>,
    updating: Rc<Cell<bool>>,
    shown_selection: Cell<Option<(Option<Profile>, u64)>>,
    down_banner: adw::Banner,
    crash_banner: adw::Banner,
    error_banner: adw::Banner,
    hero_glyph: gtk::Image,
    hero_label: gtk::Label,
    title: gtk::Label,
    subtitle: gtk::Label,
    routes: gtk::Box,
    connect_with: gtk::Label,
    profiles: adw::ToggleGroup,
    hint: gtk::Label,
    info: gtk::ListBox,
    hubs_row: gtk::ListBoxRow,
    hubs_value: gtk::Label,
    hubs_problem: gtk::Label,
    hubs_problem_line: gtk::Box,
    address_row: gtk::ListBoxRow,
    address_caption: gtk::Label,
    address_value: gtk::Label,
    address_note: gtk::Label,
    exit_row: gtk::ListBoxRow,
    exit_value: gtk::Label,
    rules_row: gtk::ListBoxRow,
    rules_value: gtk::Label,
    kept_row: gtk::ListBoxRow,
    kept_value: gtk::Label,
    network_row: gtk::ListBoxRow,
    network_name: gtk::Label,
    network_detail: gtk::Label,
    network_warning: gtk::Label,
    network_enforcement: gtk::Label,
    network_apps: gtk::Label,
    shown_routes: RefCell<Vec<RouteLine>>,
}

impl StatusView {
    pub fn new(sink: &Sink) -> Self {
        let down_banner = banner(&strings::keeps_trying());
        let crash_banner = banner(&strings::crash_loop());
        crash_banner.set_button_label(Some(strings::OPEN_DIAGNOSTICS));
        let open_diagnostics = sink.clone();
        crash_banner.connect_button_clicked(move |_| {
            intent::send(&open_diagnostics, Intent::ShowDiagnostics);
        });
        let error_banner = banner("");

        let hero_glyph = gtk::Image::builder()
            .icon_name("system-shutdown-symbolic")
            .css_classes(["groupn-hero-glyph"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let hero_label = gtk::Label::builder()
            .css_classes(["groupn-hero-label"])
            .build();
        let hero_face = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .valign(gtk::Align::Center)
            .build();
        hero_face.append(&hero_glyph);
        hero_face.append(&hero_label);
        let hero = gtk::Button::builder()
            .child(&hero_face)
            .halign(gtk::Align::Center)
            .css_classes(["groupn-hero", "off"])
            .build();

        let title = gtk::Label::builder()
            .css_classes(["title-1"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let subtitle = gtk::Label::builder()
            .css_classes(["dim-label"])
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let routes = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .halign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Group)
            .build();

        let hero_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(8)
            .margin_bottom(8)
            .build();
        hero_box.append(&hero);
        hero_box.append(&title);
        hero_box.append(&subtitle);
        hero_box.append(&routes);

        let connect_with = gtk::Label::builder()
            .label(strings::CONNECT_WITH)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["heading"])
            .build();
        let profiles = adw::ToggleGroup::builder()
            .homogeneous(true)
            .sensitive(false)
            .build();
        for profile in names::PROFILES {
            profiles.add(
                adw::Toggle::builder()
                    .name(profile_key(profile))
                    .label(names::profile(profile))
                    .build(),
            );
        }
        let updating = Rc::new(Cell::new(false));
        let picked = sink.clone();
        let guard = Rc::clone(&updating);
        profiles.connect_active_name_notify(move |group| {
            if guard.get() {
                return;
            }
            if let Some(profile) = group
                .active_name()
                .and_then(|name| profile_from_key(name.as_str()))
            {
                intent::send(&picked, Intent::Switch(Switch::Profile(profile)));
            }
        });
        let hint = gtk::Label::builder()
            .label(strings::PROFILE_HINT)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();

        let copy_button = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text(strings::COPY_ADDRESS)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        copy_button.update_property(&[gtk::accessible::Property::Label(strings::COPY_ADDRESS)]);
        let change_address = gtk::Button::builder()
            .child(
                &gtk::Label::builder()
                    .label(strings::CHANGE_MY_ADDRESS)
                    .xalign(0.0)
                    .build(),
            )
            .css_classes(["flat"])
            .build();
        let copy_name = gtk::Button::builder()
            .child(
                &gtk::Label::builder()
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .max_width_chars(OWN_NAME_CHARS)
                    .build(),
            )
            .css_classes(["flat"])
            .build();
        let address_items = gtk::Box::new(gtk::Orientation::Vertical, 0);
        address_items.append(&copy_name);
        address_items.append(&change_address);
        let address_popover = gtk::Popover::builder()
            .child(&address_items)
            .css_classes(["menu"])
            .build();
        let own_name = Rc::new(RefCell::new(String::new()));
        let copied = Rc::clone(&own_name);
        let copied_popover = address_popover.clone();
        let name_sink = sink.clone();
        copy_name.connect_clicked(move |_| {
            copied_popover.popdown();
            intent::send(&name_sink, Intent::CopyName(copied.borrow().clone()));
        });
        let shown_popover = address_popover.clone();
        let address_sink = sink.clone();
        change_address.connect_clicked(move |_| {
            shown_popover.popdown();
            intent::send(&address_sink, Intent::ShowAddressDialog);
        });
        let address_menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(strings::ADDRESS_OPTIONS)
            .valign(gtk::Align::Center)
            .popover(&address_popover)
            .css_classes(["flat"])
            .build();
        address_menu.update_property(&[gtk::accessible::Property::Label(strings::ADDRESS_OPTIONS)]);
        let address_actions = gtk::Box::builder()
            .spacing(4)
            .valign(gtk::Align::Center)
            .build();
        address_actions.append(&copy_button);
        address_actions.append(&address_menu);
        let address_value = value_label(&["monospace", "numeric"]);
        address_value.set_selectable(true);
        let address_note = value_label(&["dim-label", "caption"]);
        let address_caption = value_label(&["dim-label", "caption"]);
        address_caption.set_label(strings::MY_ADDRESS);
        let address_row = captioned_row(
            &address_caption,
            &[address_value.upcast_ref(), address_note.upcast_ref()],
            &address_actions,
        );
        name_from_values(
            &address_row,
            "",
            &[&address_caption, &address_value, &address_note],
        );
        let hubs_value = value_label(&[]);
        let hubs_problem = value_label(&["caption"]);
        let hubs_problem_line = gtk::Box::builder()
            .spacing(4)
            .css_classes(["groupn-error"])
            .build();
        hubs_problem_line.append(
            &gtk::Image::builder()
                .icon_name("dialog-warning-symbolic")
                .pixel_size(12)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        hubs_problem_line.append(&hubs_problem);
        let hubs_button = gtk::Button::builder()
            .label(strings::MANAGE_HUBS)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        hubs_button.connect_clicked(intent::on(sink, Intent::ShowHubs));
        let hubs_caption = value_label(&["dim-label", "caption"]);
        hubs_caption.set_label(strings::HUBS_TITLE);
        let hubs_row = captioned_row(
            &hubs_caption,
            &[hubs_value.upcast_ref(), hubs_problem_line.upcast_ref()],
            &hubs_button,
        );
        name_from_values(
            &hubs_row,
            strings::HUBS_TITLE,
            &[&hubs_value, &hubs_problem],
        );
        let exit_value = value_label(&[]);
        let exit_button = gtk::Button::builder()
            .label(strings::CHANGE_EXIT_ROUTE)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        exit_button.connect_clicked(intent::on(sink, Intent::ShowExitDialog));
        let exit_row = info_row(strings::EXIT_ROUTE, &[&exit_value], &exit_button);
        let rules_value = value_label(&[]);
        let rules_button = gtk::Button::builder()
            .label(strings::EDIT_RULES)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        rules_button.connect_clicked(intent::on(sink, Intent::EditRules));
        let rules_row = info_row(strings::RULES_TITLE, &[&rules_value], &rules_button);
        let kept_value = value_label(&[]);
        let kept_button = gtk::Button::builder()
            .label(strings::SERVICES_LINK)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        kept_button.connect_clicked(intent::on(sink, Intent::ShowServicesView));
        let kept_row = info_row(strings::KEPT_SERVICES_TITLE, &[&kept_value], &kept_button);
        let network_name = value_label(&[]);
        let network_detail = value_label(&["dim-label", "caption"]);
        let network_warning = value_label(&["caption", "groupn-bypassed-text"]);
        let network_enforcement = value_label(&["dim-label", "caption"]);
        let network_apps = value_label(&["caption-heading"]);
        let adapters_button = gtk::Button::builder()
            .label(strings::ADAPTERS_BUTTON)
            .valign(gtk::Align::Center)
            .tooltip_text(strings::ADAPTERS_TITLE)
            .css_classes(["flat"])
            .build();
        // Its visible label alone would name it; dropping that relation lets the fuller name hold.
        adapters_button.reset_relation(gtk::AccessibleRelation::LabelledBy);
        adapters_button
            .update_property(&[gtk::accessible::Property::Label(strings::ADAPTERS_TITLE)]);
        adapters_button.connect_clicked(intent::on(sink, Intent::ShowAdapters));
        let network_row = info_row(
            strings::NETWORK_LABEL,
            &[
                &network_name,
                &network_detail,
                &network_warning,
                &network_enforcement,
                &network_apps,
            ],
            &adapters_button,
        );
        let info = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        info.append(&hubs_row);
        info.append(&address_row);
        info.append(&exit_row);
        info.append(&network_row);
        info.append(&rules_row);
        info.append(&kept_row);

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(MARGIN)
            .margin_top(MARGIN)
            .margin_bottom(MARGIN)
            .margin_start(MARGIN)
            .margin_end(MARGIN)
            .build();
        content.append(&hero_box);
        content.append(&connect_with);
        content.append(&profiles);
        content.append(&hint);
        content.append(&info);
        let clamp = adw::Clamp::builder()
            .maximum_size(560)
            .child(&content)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&down_banner);
        root.append(&crash_banner);
        root.append(&error_banner);
        root.append(&scrolled);

        Self {
            root,
            hero,
            copy_button,
            exit_button,
            change_address,
            copy_name,
            own_name,
            updating,
            shown_selection: Cell::new(None),
            down_banner,
            crash_banner,
            error_banner,
            hero_glyph,
            hero_label,
            title,
            subtitle,
            routes,
            connect_with,
            profiles,
            hint,
            info,
            hubs_row,
            hubs_value,
            hubs_problem,
            hubs_problem_line,
            address_row,
            address_caption,
            address_value,
            address_note,
            exit_row,
            exit_value,
            rules_row,
            rules_value,
            kept_row,
            kept_value,
            network_row,
            network_name,
            network_detail,
            network_warning,
            network_enforcement,
            network_apps,
            shown_routes: RefCell::new(Vec::new()),
        }
    }

    /// Stacks the profile picker and puts each info row's action under its value, for large
    /// text in a narrow window.
    pub fn set_stacked(&self, stacked: bool) {
        let orientation = stacked_orientation(stacked);
        self.profiles.set_orientation(orientation);
        for row in [
            &self.hubs_row,
            &self.address_row,
            &self.exit_row,
            &self.rules_row,
            &self.kept_row,
            &self.network_row,
        ] {
            if let Some(line) = row.child().and_downcast::<gtk::Box>() {
                line.set_orientation(orientation);
            }
        }
    }

    /// `own_name` is what others reach this device by, while a name of it answers.
    pub fn render(&self, status: &StatusModel, names: &AdapterNames, own_name: Option<&str>) {
        self.copy_name.set_visible(own_name.is_some());
        if let Some(name) = own_name {
            if let Some(label) = self.copy_name.child().and_downcast::<gtk::Label>() {
                label.set_label(&strings::copy_my_name(name));
            }
            name.clone_into(&mut self.own_name.borrow_mut());
        }
        reveal(&self.down_banner, status.is_down_banner_visible());
        reveal(&self.crash_banner, status.is_crash_banner_visible());
        match status.action_error() {
            Some(error) => {
                self.error_banner.set_title(error);
                reveal(&self.error_banner, true);
            }
            None => reveal(&self.error_banner, false),
        }

        let (glyph, state_class) = hero_look(status.hero_state(), status.hero_action());
        self.hero.set_css_classes(&["groupn-hero", state_class]);
        self.hero_glyph.set_icon_name(Some(glyph));
        self.hero_label.set_label(status.action_label());
        self.hero.set_sensitive(status.can_act());
        self.hero
            .update_property(&[gtk::accessible::Property::Label(status.action_label())]);
        self.title.set_label(&status.title());
        self.subtitle.set_label(&status.subtitle());
        self.render_routes(status);

        self.connect_with
            .set_visible(status.is_connect_with_visible());
        self.connect_with.set_label(&status.connect_with_label());
        // A picker the user moved keeps showing the pick until the agent answers it.
        let selection = Some((status.profile(), status.selection_shown()));
        if self.shown_selection.replace(selection) != selection {
            self.updating.set(true);
            self.profiles
                .set_active_name(status.profile().map(profile_key));
            self.updating.set(false);
        }
        self.profiles.set_sensitive(status.can_switch());
        self.profiles
            .update_property(&[gtk::accessible::Property::Label(
                status.profile_picker_name(),
            )]);
        self.exit_button.set_sensitive(status.can_switch());
        if let Some(label) = self.change_address.child().and_downcast::<gtk::Label>() {
            label.set_label(status.change_address_label());
        }
        self.change_address
            .set_sensitive(status.can_change_address());
        self.hint.set_visible(status.is_profile_hint_visible());

        self.info.set_visible(status.is_info_card_visible());
        let hubs = status.hubs_summary();
        self.hubs_row.set_visible(hubs.is_some());
        if let Some(hubs) = hubs {
            self.hubs_value.set_label(&hubs.count);
            self.hubs_problem_line.set_visible(hubs.problem.is_some());
            self.hubs_problem
                .set_label(hubs.problem.as_deref().unwrap_or_default());
        }
        self.address_caption.set_label(&status.address_label());
        self.address_row
            .set_visible(status.is_address_row_visible());
        if let Some(address) = status.address() {
            self.address_value.set_label(&address.to_string());
        }
        self.address_note
            .set_label(status.address_note().unwrap_or_default());
        self.address_note
            .set_visible(status.address_note().is_some());
        self.exit_row.set_visible(status.is_exit_row_visible());
        self.exit_value.set_label(status.exit_name());
        self.rules_row.set_visible(status.is_rules_row_visible());
        self.rules_value.set_label(&status.rules_summary());
        self.kept_row.set_visible(status.is_kept_row_visible());
        self.kept_value.set_label(&status.kept_summary());

        let network = status.network(names);
        self.network_row.set_visible(network.is_some());
        if let Some(network) = network {
            self.network_name.set_label(&network.name);
            for (label, text) in [
                (&self.network_detail, Some(network.detail.as_str())),
                (&self.network_warning, network.warning.as_deref()),
                (&self.network_enforcement, network.enforcement),
                (&self.network_apps, network.apps.as_deref()),
            ] {
                let text = text.filter(|text| !text.is_empty());
                label.set_visible(text.is_some());
                label.set_label(text.unwrap_or_default());
            }
            if network.is_down {
                self.network_name.add_css_class("groupn-error");
            } else {
                self.network_name.remove_css_class("groupn-error");
            }
        }
    }

    /// Draws the route lines again, as after a theme change.
    pub fn redraw(&self) {
        let mut child = self.routes.first_child();
        while let Some(line) = child {
            if let Some(area) = line.first_child() {
                area.queue_draw();
            }
            child = line.next_sibling();
        }
    }

    fn render_routes(&self, status: &StatusModel) {
        let lines = status.routes();
        self.routes
            .update_property(&[gtk::accessible::Property::Label(&status.routes_name())]);
        if *self.shown_routes.borrow() == lines {
            return;
        }
        while let Some(child) = self.routes.first_child() {
            self.routes.remove(&child);
        }
        for line in &lines {
            self.routes.append(&route_row(line));
        }
        *self.shown_routes.borrow_mut() = lines;
    }
}

/// The hero's glyph and style class for its state.
fn hero_look(state: HeroState, action: HeroAction) -> (&'static str, &'static str) {
    let glyph = match action {
        HeroAction::Cancel => "process-stop-symbolic",
        HeroAction::Connect | HeroAction::Disconnect => "system-shutdown-symbolic",
    };
    let class = match state {
        HeroState::Connected | HeroState::Reconnecting => "connected",
        HeroState::Connecting => "connecting",
        HeroState::Down => "down",
        HeroState::Off | HeroState::OffRules => "off",
    };
    (glyph, class)
}

/// The toggle name of a profile in the pickers.
pub fn profile_key(profile: shared::Profile) -> &'static str {
    match profile {
        shared::Profile::Lan => "lan",
        shared::Profile::Internet => "internet",
        shared::Profile::Full => "full",
    }
}

/// The profile a picker's toggle name stands for.
pub fn profile_from_key(key: &str) -> Option<shared::Profile> {
    names::PROFILES
        .into_iter()
        .find(|&profile| profile_key(profile) == key)
}

fn value_label(classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(classes.to_vec())
        .build()
}

/// Vertical when large text stacks a view's side-by-side pieces, horizontal otherwise.
pub(crate) fn stacked_orientation(stacked: bool) -> gtk::Orientation {
    if stacked {
        gtk::Orientation::Vertical
    } else {
        gtk::Orientation::Horizontal
    }
}

/// One row of the info list: a caption, its values, and an action at the end.
fn info_row(
    title: &str,
    values: &[&gtk::Label],
    action: &impl IsA<gtk::Widget>,
) -> gtk::ListBoxRow {
    let caption = value_label(&["dim-label", "caption"]);
    caption.set_label(title);
    let widgets: Vec<&gtk::Widget> = values.iter().map(|value| value.upcast_ref()).collect();
    let row = captioned_row(&caption, &widgets, action);
    name_from_values(&row, title, values);
    row
}

/// [`info_row`] without its name, for a row whose caption changes or whose values are more than
/// labels.
fn captioned_row(
    caption: &gtk::Label,
    values: &[&gtk::Widget],
    action: &impl IsA<gtk::Widget>,
) -> gtk::ListBoxRow {
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    text.append(caption);
    for value in values {
        text.append(*value);
    }
    let line = gtk::Box::builder()
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(8)
        .height_request(40)
        .build();
    line.append(&text);
    action.set_halign(gtk::Align::Start);
    line.append(action);
    gtk::ListBoxRow::builder()
        .child(&line)
        .activatable(false)
        .build()
}

fn route_row(line: &RouteLine) -> gtk::Box {
    let pattern = line.pattern;
    let area = gtk::DrawingArea::builder()
        .content_width(ROUTE_WIDTH)
        .content_height(ROUTE_HEIGHT)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    area.set_draw_func(move |_, context, width, height| {
        let palette = Palette::for_theme(style::theme());
        // A failed draw leaves the line blank; the label beside it still says the route.
        let _ = draw_route(
            context,
            f64::from(width),
            f64::from(height),
            pattern,
            &palette,
        );
    });
    let label = gtk::Label::builder()
        .label(&line.label)
        .xalign(0.0)
        .wrap(true)
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&area);
    row.append(&label);
    row
}

/// One route line: solid through the VPN, dashed direct, dotted waiting or unreachable, amber
/// dashed with a square end for bypassed.
fn draw_route(
    context: &cairo::Context,
    width: f64,
    height: f64,
    pattern: RoutePattern,
    palette: &Palette,
) -> Result<(), cairo::Error> {
    const DASHED: &[f64] = &[6.0, 4.0];
    const DOTTED: &[f64] = &[0.1, 6.0];
    let (color, dash): (Rgb, &[f64]) = match pattern {
        RoutePattern::Through => (palette.tunnel_fg, &[]),
        RoutePattern::Direct => (palette.route_direct, DASHED),
        RoutePattern::Waiting => (palette.route_direct, DOTTED),
        RoutePattern::Unreachable => (palette.status_down_fg, DOTTED),
        RoutePattern::Bypassed => (palette.status_bypassed_fg, DASHED),
    };
    let (red, green, blue) = color.fractions();
    context.set_source_rgb(red, green, blue);
    let middle = height / 2.0;
    let start = ROUTE_NODE;
    let end = width - ROUTE_NODE;

    context.set_line_width(ROUTE_STROKE);
    context.set_line_cap(cairo::LineCap::Round);
    context.set_dash(dash, 0.0);
    context.move_to(start, middle);
    context.line_to(end, middle);
    context.stroke()?;
    context.set_dash(&[], 0.0);

    context.arc(start, middle, ROUTE_NODE - 1.0, 0.0, TAU);
    context.fill()?;
    match pattern {
        RoutePattern::Bypassed => {
            let side = (ROUTE_NODE - 1.0) * 2.0;
            context.rectangle(end - side / 2.0, middle - side / 2.0, side, side);
            context.fill()
        }
        RoutePattern::Through => {
            context.arc(end, middle, ROUTE_NODE - 1.0, 0.0, TAU);
            context.fill()
        }
        RoutePattern::Direct | RoutePattern::Waiting | RoutePattern::Unreachable => {
            context.set_line_width(2.0);
            context.new_sub_path();
            context.arc(end, middle, ROUTE_NODE - 2.0, 0.0, TAU);
            context.stroke()
        }
    }
}
