//! The StatusNotifierItem (ksni): the mark, the tooltip, and a DBusMenu with the Windows tray's
//! items. ksni runs it on the Tokio runtime and calls it there, so every user intent goes to the
//! GTK main loop as an [`Event`].
//!
//! The mark is the GrouPN G and carries the state by shape (design/brand/masters/tray, the five
//! states). When the marks are installed as symbolic icons the host draws them by name in its
//! panel's text color; the pixmaps, in one light tone with a dark edge, are the fallback.

use std::collections::HashMap;

use groupn_linux_core::{
    hubs::HubCall,
    lan::{TrayName, TrayPeers},
    names,
    status::{Switch, TrayMark, TrayView},
    strings,
};
use gtk::cairo;
use ksni::{
    Icon, MenuItem, OfflineReason, ToolTip,
    menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu},
};
use shared::{PRODUCT_NAME, ProfileId};
use tokio::sync::mpsc::UnboundedSender;

use crate::app::{self, Event, TrayAction};

const ICON_SIZES: [i32; 3] = [22, 32, 48];
const MARKS: [TrayMark; 5] = [
    TrayMark::Off,
    TrayMark::OffRules,
    TrayMark::Connecting,
    TrayMark::Connected,
    TrayMark::Down,
];

/// The tray as ksni runs it: what to show, and where to send what the user does.
#[derive(Debug)]
pub struct Tray {
    pub view: TrayView,
    pub icons: Vec<Icon>,
    /// The marks are installed as symbolic icons, which the tray host recolors to its panel.
    pub named: bool,
    pub events: UnboundedSender<Event>,
}

impl Tray {
    fn send(&self, action: TrayAction) {
        // The receiver lives as long as the app; once it is gone nothing is left to tell.
        let _ = self.events.send(Event::Tray(action));
    }

    fn open(&self) {
        self.send(TrayAction::Open(self.activation_token()));
    }

    /// The click's activation token, which lets the window come to the front.
    fn activation_token(&self) -> Option<String> {
        // KDE may deliver the activation token just after the click (ksni's guidance, M0.5).
        ksni::current_xdg_activation_token().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            ksni::current_xdg_activation_token()
        })
    }
}

/// The Hubs submenu: a radio group that selects, a check per hub that connects, so a dot and a
/// check each keep one meaning, and Manage Hubs.
fn hub_items(view: &TrayView) -> Vec<MenuItem<Tray>> {
    let heading = |label: &str| -> MenuItem<Tray> {
        StandardItem {
            label: label.to_owned(),
            enabled: false,
            ..Default::default()
        }
        .into()
    };
    let ids: Vec<ProfileId> = view.hubs.iter().map(|hub| hub.id).collect();
    let mut items = vec![
        heading(strings::MENU_SELECTED_HUB),
        RadioGroup {
            selected: view
                .hubs
                .iter()
                .position(|hub| hub.is_selected)
                .unwrap_or_default(),
            select: Box::new(move |tray: &mut Tray, index| {
                if let Some(&id) = ids.get(index) {
                    tray.send(TrayAction::Hub(HubCall::Select(id)));
                }
            }),
            options: view
                .hubs
                .iter()
                .map(|hub| RadioItem {
                    label: hub.name.clone(),
                    enabled: view.can_change_hubs,
                    ..Default::default()
                })
                .collect(),
        }
        .into(),
        MenuItem::Separator,
        heading(strings::MENU_CONNECTED_HUBS),
    ];
    items.extend(view.hubs.iter().map(|hub| {
        let call = if hub.is_on {
            HubCall::Disconnect(hub.id)
        } else {
            HubCall::Connect(hub.id)
        };
        CheckmarkItem {
            label: hub.name.clone(),
            enabled: view.can_change_hubs,
            checked: hub.is_on,
            activate: Box::new(move |tray: &mut Tray| {
                tray.send(TrayAction::Hub(call.clone()));
            }),
            ..Default::default()
        }
        .into()
    }));
    items.push(MenuItem::Separator);
    items.push(
        StandardItem {
            label: strings::MENU_MANAGE_HUBS.to_owned(),
            activate: Box::new(|tray: &mut Tray| {
                let token = tray.activation_token();
                tray.send(TrayAction::ShowHubs(token));
            }),
            ..Default::default()
        }
        .into(),
    );
    items
}

/// One item per listed peer; each copies its address.
fn peer_items(peers: &TrayPeers) -> Vec<MenuItem<Tray>> {
    peers
        .items
        .iter()
        .map(|peer| {
            let address = peer.address.clone();
            StandardItem {
                label: peer.label.clone(),
                activate: Box::new(move |tray: &mut Tray| {
                    tray.send(TrayAction::CopyPeerAddress(address.clone()));
                }),
                ..Default::default()
            }
            .into()
        })
        .collect()
}

/// One item per listed peer that has a name; each copies it.
fn name_items(names: &[TrayName]) -> Vec<MenuItem<Tray>> {
    names
        .iter()
        .map(|peer| {
            let name = peer.name.clone();
            StandardItem {
                label: peer.label.clone(),
                activate: Box::new(move |tray: &mut Tray| {
                    tray.send(TrayAction::CopyPeerName(name.clone()));
                }),
                ..Default::default()
            }
            .into()
        })
        .collect()
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "groupn".to_owned()
    }

    fn title(&self) -> String {
        PRODUCT_NAME.to_owned()
    }

    fn icon_name(&self) -> String {
        if self.named {
            icon_name(self.view.mark)
        } else {
            String::new()
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: PRODUCT_NAME.to_owned(),
            description: self.view.tooltip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.open();
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        if self.view.hero_enabled {
            self.send(TrayAction::Hero);
        }
    }

    fn watcher_online(&self) {
        let _ = self.events.send(Event::TrayOnline(true));
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        app::log(format_args!("tray: no tray host ({reason:?})"));
        let _ = self.events.send(Event::TrayOnline(false));
        // Keep the service, so the icon comes back if a tray host appears later.
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let view = &self.view;
        let profile_options = names::PROFILES
            .iter()
            .map(|&profile| RadioItem {
                label: names::profile(profile).to_owned(),
                ..Default::default()
            })
            .collect();
        let exit_options = names::EXITS
            .iter()
            .map(|&exit| RadioItem {
                label: names::exit(exit).to_owned(),
                enabled: view.exits.contains(&exit),
                ..Default::default()
            })
            .collect();
        let selected_profile = view
            .profile
            .and_then(|profile| names::PROFILES.iter().position(|&p| p == profile))
            .unwrap_or_default();
        let selected_exit = view
            .exit
            .and_then(|exit| names::EXITS.iter().position(|&e| e == exit))
            .unwrap_or_default();
        vec![
            StandardItem {
                label: view.state_line.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: view.hero_label.clone(),
                enabled: view.hero_enabled,
                icon_name: "network-vpn-symbolic".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayAction::Hero)),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: groupn_linux_core::strings::MENU_PROFILE.to_owned(),
                enabled: view.can_switch,
                visible: view.profile.is_some(),
                submenu: vec![
                    RadioGroup {
                        selected: selected_profile,
                        select: Box::new(|tray: &mut Self, index| {
                            if let Some(&profile) = names::PROFILES.get(index) {
                                tray.send(TrayAction::Switch(Switch::Profile(profile)));
                            }
                        }),
                        options: profile_options,
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: groupn_linux_core::strings::MENU_EXIT_ROUTE.to_owned(),
                enabled: view.can_switch,
                visible: view.exit.is_some(),
                submenu: vec![
                    RadioGroup {
                        selected: selected_exit,
                        select: Box::new(|tray: &mut Self, index| {
                            if let Some(&exit) = names::EXITS.get(index) {
                                tray.send(TrayAction::Switch(Switch::Exit(exit)));
                            }
                        }),
                        options: exit_options,
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: strings::HUBS_TITLE.to_owned(),
                visible: !view.hubs.is_empty(),
                submenu: hub_items(view),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: view.copy_label.clone(),
                enabled: view.copy_enabled,
                icon_name: "edit-copy-symbolic".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayAction::CopyAddress)),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: groupn_linux_core::strings::MENU_COPY_PEER_ADDRESS.to_owned(),
                enabled: !view.peers.items.is_empty(),
                submenu: peer_items(&view.peers),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: strings::MENU_COPY_PEER_NAME.to_owned(),
                visible: view.peers.names.is_some(),
                enabled: view
                    .peers
                    .names
                    .as_ref()
                    .is_some_and(|names| !names.is_empty()),
                submenu: name_items(view.peers.names.as_deref().unwrap_or_default()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: view.peers.more.clone().unwrap_or_default(),
                visible: view.peers.more.is_some(),
                activate: Box::new(|tray: &mut Self| {
                    let token = tray.activation_token();
                    tray.send(TrayAction::ShowPeers(token));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: groupn_linux_core::strings::open(),
                icon_name: "window-new-symbolic".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.open()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: view.quit_label.clone(),
                icon_name: "application-exit-symbolic".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// The mark's symbolic icon (`app/data/icons`, made by design/brand/tools/tray-symbolic.swift).
pub fn icon_name(mark: TrayMark) -> String {
    let state = match mark {
        TrayMark::Connected => "connected",
        TrayMark::Connecting => "connecting",
        TrayMark::Off => "off",
        TrayMark::OffRules => "off-rules",
        TrayMark::Down => "down",
    };
    format!("{}-tray-{state}-symbolic", app::APP_ID)
}

/// Whether every mark is installed as a symbolic icon; without them the tray sends pixmaps only.
pub fn named_icons_installed() -> bool {
    gtk::gdk::Display::default().is_some_and(|display| {
        let theme = gtk::IconTheme::for_display(&display);
        MARKS.iter().all(|&mark| theme.has_icon(&icon_name(mark)))
    })
}

/// Every mark at every icon size, drawn once at start.
pub fn draw_marks() -> HashMap<TrayMark, Vec<Icon>> {
    MARKS
        .into_iter()
        .map(|mark| {
            let icons = ICON_SIZES
                .iter()
                .filter_map(|&size| draw_mark(mark, size).ok())
                .collect();
            (mark, icons)
        })
        .collect()
}

// The mark is drawn on a 16-unit grid, as the Windows renderer draws it.
const GRID: f64 = 16.0;
const STROKE: f64 = 1.5;
const EDGE: f64 = 1.2;
const CENTER: (f64, f64) = (8.0, 8.0);
const RING_RADIUS: f64 = 4.67;
const G_BAR_END: f64 = 10.0;
const NODE_RADIUS: f64 = 1.6;
const HOLLOW_RADIUS: f64 = 1.75;
const HOLLOW_STROKE: f64 = 1.0;
const BADGE: (f64, f64) = (12.0, 12.0);
const BADGE_GAP: f64 = 4.25;
const LIGHT: (f64, f64, f64) = (0.910, 0.925, 0.937);
const DARK: (f64, f64, f64) = (0.078, 0.094, 0.110);

#[derive(Debug, Clone, Copy)]
enum Dash {
    Solid,
    Dotted,
    Dashed,
}

#[derive(Debug, Clone, Copy)]
enum Shape {
    /// The G: the ring from 1:30 counterclockwise round to 3 o'clock, then the bar in.
    G {
        dash: Dash,
        badge_gap: bool,
    },
    /// The power sign: the ring open at the top, and the bar from above it to the node.
    Power {
        ring: Dash,
        bar_end: f64,
    },
    Node,
    Hollow {
        badge_gap: bool,
    },
    Badge,
}

fn shapes(mark: TrayMark) -> Vec<Shape> {
    use Shape::{Badge, G, Hollow, Node, Power};
    match mark {
        TrayMark::Connected => vec![
            G {
                dash: Dash::Solid,
                badge_gap: false,
            },
            Node,
        ],
        TrayMark::Connecting => vec![
            G {
                dash: Dash::Dotted,
                badge_gap: false,
            },
            Node,
        ],
        TrayMark::OffRules => vec![
            Power {
                ring: Dash::Dashed,
                bar_end: 6.4,
            },
            Node,
        ],
        TrayMark::Down => vec![
            G {
                dash: Dash::Dotted,
                badge_gap: true,
            },
            Hollow { badge_gap: true },
            Badge,
        ],
        TrayMark::Off => vec![
            Power {
                ring: Dash::Solid,
                bar_end: 5.5,
            },
            Hollow { badge_gap: false },
        ],
    }
}

/// Draws one mark at `size` pixels as an SNI pixmap: ARGB32 in network byte order, not
/// premultiplied.
fn draw_mark(mark: TrayMark, size: i32) -> Result<Icon, cairo::Error> {
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, size, size)?;
    {
        let context = cairo::Context::new(&surface)?;
        context.scale(f64::from(size) / GRID, f64::from(size) / GRID);
        let shapes = shapes(mark);
        // The dark edge first, a little wider, then the light mark over it.
        for (color, widen) in [(DARK, EDGE), (LIGHT, 0.0)] {
            for shape in &shapes {
                draw_shape(&context, *shape, color, widen)?;
            }
        }
    }
    surface.flush();
    let stride = usize::try_from(surface.stride()).unwrap_or_default();
    let side = usize::try_from(size).unwrap_or_default();
    let data = surface.data().map_err(|_| cairo::Error::SurfaceFinished)?;
    let mut pixels = Vec::with_capacity(side * side * 4);
    for row in data.chunks(stride).take(side) {
        for pixel in row[..side * 4].as_chunks::<4>().0 {
            // cairo stores native-endian premultiplied ARGB; SNI wants big-endian straight.
            let [blue, green, red, alpha] = u32::from_ne_bytes(*pixel).to_le_bytes();
            let straight = |channel: u8| {
                if alpha == 0 {
                    0
                } else {
                    u8::try_from(u16::from(channel) * 255 / u16::from(alpha)).unwrap_or(u8::MAX)
                }
            };
            pixels.extend_from_slice(&[alpha, straight(red), straight(green), straight(blue)]);
        }
    }
    Ok(Icon {
        width: size,
        height: size,
        data: pixels,
    })
}

fn draw_shape(
    context: &cairo::Context,
    shape: Shape,
    (red, green, blue): (f64, f64, f64),
    widen: f64,
) -> Result<(), cairo::Error> {
    use std::f64::consts::{FRAC_PI_4, TAU};

    let (x, y) = CENTER;
    context.set_source_rgb(red, green, blue);
    context.set_line_cap(cairo::LineCap::Round);
    context.set_line_join(cairo::LineJoin::Round);
    context.set_dash(&[], 0.0);
    context.set_line_width(STROKE + widen);
    context.new_path();
    match shape {
        Shape::G { dash, badge_gap } => {
            context.save()?;
            if badge_gap {
                clip_badge(context);
            }
            set_dash(context, dash);
            context.arc_negative(x, y, RING_RADIUS, -FRAC_PI_4, 0.0);
            context.line_to(G_BAR_END, y);
            context.stroke()?;
            context.restore()
        }
        Shape::Power { ring, bar_end } => {
            set_dash(context, ring);
            context.arc(x, y, RING_RADIUS, -FRAC_PI_4, -3.0 * FRAC_PI_4);
            context.stroke()?;
            context.set_dash(&[], 0.0);
            context.move_to(x, 2.0);
            context.line_to(x, bar_end);
            context.stroke()
        }
        Shape::Node => {
            context.arc(x, y, NODE_RADIUS + widen / 2.0, 0.0, TAU);
            context.fill()
        }
        Shape::Hollow { badge_gap } => {
            context.save()?;
            if badge_gap {
                clip_badge(context);
            }
            context.set_line_width(HOLLOW_STROKE + widen);
            context.arc(x, y, HOLLOW_RADIUS, 0.0, TAU);
            context.stroke()?;
            context.restore()
        }
        Shape::Badge => {
            let (badge_x, badge_y) = BADGE;
            context.arc(badge_x, badge_y, 3.5 + widen / 2.0, 0.0, TAU);
            context.fill()?;
            if widen > 0.0 {
                return Ok(());
            }
            let (dark_red, dark_green, dark_blue) = DARK;
            context.set_source_rgb(dark_red, dark_green, dark_blue);
            context.set_line_width(1.4);
            context.move_to(12.0, 10.3);
            context.line_to(12.0, 12.2);
            context.move_to(12.0, 13.6);
            context.line_to(12.0, 13.7);
            context.stroke()
        }
    }
}

/// The SVG dash arrays: "0.1 2.6" dotted, "0.75 3" dashed.
fn set_dash(context: &cairo::Context, dash: Dash) {
    match dash {
        Dash::Solid => context.set_dash(&[], 0.0),
        Dash::Dotted => context.set_dash(&[0.1, 2.6], 0.0),
        Dash::Dashed => context.set_dash(&[0.75, 3.0], 0.0),
    }
}

/// Keeps the ring and the node clear of the down badge.
fn clip_badge(context: &cairo::Context) {
    let (x, y) = BADGE;
    context.set_fill_rule(cairo::FillRule::EvenOdd);
    context.rectangle(0.0, 0.0, GRID, GRID);
    context.new_sub_path();
    context.arc(x, y, BADGE_GAP, 0.0, std::f64::consts::TAU);
    context.clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(icon: &Icon, x: i32, y: i32) -> u8 {
        icon.data[usize::try_from((y * icon.width + x) * 4).unwrap()]
    }

    #[test]
    fn test_marks_hold_every_state_at_every_size() {
        let marks = draw_marks();

        assert_eq!(marks.len(), MARKS.len());
        for icons in marks.values() {
            let sizes: Vec<i32> = icons.iter().map(|icon| icon.width).collect();
            assert_eq!(sizes, ICON_SIZES);
            for icon in icons {
                assert_eq!(
                    icon.data.len(),
                    usize::try_from(icon.width * icon.width * 4).unwrap()
                );
            }
        }
    }

    #[test]
    fn test_connected_node_is_opaque_and_corner_transparent() {
        let icon = draw_mark(TrayMark::Connected, 32).unwrap();

        assert_eq!(alpha_at(&icon, 16, 16), 255);
        assert_eq!(alpha_at(&icon, 0, 0), 0);
        assert_eq!(alpha_at(&icon, 31, 31), 0);
    }

    #[test]
    fn test_every_mark_has_its_own_symbolic_icon_name() {
        let names: std::collections::HashSet<String> = MARKS.into_iter().map(icon_name).collect();

        assert_eq!(names.len(), MARKS.len());
        assert!(
            names
                .iter()
                .all(|name| name.starts_with("groupn.app-tray-"))
        );
        assert!(names.iter().all(|name| name.ends_with("-symbolic")));
    }

    #[test]
    fn test_marks_differ_by_shape() {
        let connected = draw_mark(TrayMark::Connected, 22).unwrap();
        let off = draw_mark(TrayMark::Off, 22).unwrap();

        assert_ne!(connected.data, off.data);
    }
}
