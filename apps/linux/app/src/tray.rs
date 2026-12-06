//! The StatusNotifierItem (ksni): the mark, the tooltip, and a DBusMenu with the Windows tray's
//! items. ksni runs it on the Tokio runtime and calls it there, so every user intent goes to the
//! GTK main loop as an [`Event`].
//!
//! The mark carries the state by shape (design/screens/ScreenTray.dc.html, the five states), in
//! one light tone with a dark edge, so it reads on dark and light panels alike.

use std::collections::HashMap;

use groupn_linux_core::{
    names,
    status::{Switch, TrayMark, TrayView},
};
use gtk::cairo;
use ksni::{
    Icon, MenuItem, OfflineReason, ToolTip,
    menu::{RadioGroup, RadioItem, StandardItem, SubMenu},
};
use shared::PRODUCT_NAME;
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
    pub events: UnboundedSender<Event>,
}

impl Tray {
    fn send(&self, action: TrayAction) {
        // The receiver lives as long as the app; once it is gone nothing is left to tell.
        let _ = self.events.send(Event::Tray(action));
    }

    fn open(&self) {
        // KDE may deliver the activation token just after the click (ksni's guidance, M0.5).
        let token = ksni::current_xdg_activation_token().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            ksni::current_xdg_activation_token()
        });
        self.send(TrayAction::Open(token));
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "groupn".to_owned()
    }

    fn title(&self) -> String {
        PRODUCT_NAME.to_owned()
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
                label: view.hero_label.to_owned(),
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
            MenuItem::Separator,
            StandardItem {
                label: view.copy_label.clone(),
                enabled: view.copy_enabled,
                icon_name: "edit-copy-symbolic".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayAction::CopyAddress)),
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
const FILLED_RADIUS: f64 = 2.0;
const HOLLOW_RADIUS: f64 = 1.6;
const HUB: (f64, f64) = (5.0, 8.0);
const UPPER: (f64, f64) = (11.0, 4.5);
const LOWER: (f64, f64) = (11.0, 11.5);
const SOURCE: (f64, f64) = (3.0, 8.0);
const UPPER_NODE: (f64, f64) = (13.0, 4.0);
const LOWER_NODE: (f64, f64) = (13.0, 12.0);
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
    Line(Dash, (f64, f64), (f64, f64)),
    Filled((f64, f64)),
    Hollow((f64, f64)),
    Badge,
}

fn shapes(mark: TrayMark) -> Vec<Shape> {
    use Shape::{Badge, Filled, Hollow, Line};
    let lines = |dash| [Line(dash, HUB, UPPER), Line(dash, HUB, LOWER)];
    match mark {
        TrayMark::Connected => [
            lines(Dash::Solid).as_slice(),
            &[Filled(SOURCE), Filled(UPPER_NODE), Filled(LOWER_NODE)],
        ]
        .concat(),
        TrayMark::Connecting => [
            lines(Dash::Dotted).as_slice(),
            &[Filled(SOURCE), Hollow(UPPER_NODE), Hollow(LOWER_NODE)],
        ]
        .concat(),
        TrayMark::OffRules => vec![
            Line(Dash::Solid, HUB, UPPER),
            Line(Dash::Dashed, HUB, LOWER),
            Hollow(SOURCE),
            Hollow(LOWER_NODE),
            Filled(UPPER_NODE),
        ],
        TrayMark::Down => [
            lines(Dash::Dotted).as_slice(),
            &[Hollow(SOURCE), Hollow(UPPER_NODE), Badge],
        ]
        .concat(),
        TrayMark::Off => [
            lines(Dash::Dashed).as_slice(),
            &[Hollow(SOURCE), Hollow(UPPER_NODE), Hollow(LOWER_NODE)],
        ]
        .concat(),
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
    context.set_source_rgb(red, green, blue);
    context.set_line_cap(cairo::LineCap::Round);
    context.set_dash(&[], 0.0);
    match shape {
        Shape::Line(dash, (x1, y1), (x2, y2)) => {
            context.set_line_width(STROKE + widen);
            match dash {
                Dash::Solid => {}
                Dash::Dotted => context.set_dash(&[0.1, 2.0], 0.0),
                Dash::Dashed => context.set_dash(&[1.5, 1.5], 0.0),
            }
            context.move_to(x1, y1);
            context.line_to(x2, y2);
            context.stroke()
        }
        Shape::Filled((x, y)) => {
            context.arc(
                x,
                y,
                FILLED_RADIUS + widen / 2.0,
                0.0,
                std::f64::consts::TAU,
            );
            context.fill()
        }
        Shape::Hollow((x, y)) => {
            context.set_line_width(STROKE + widen);
            context.new_sub_path();
            context.arc(x, y, HOLLOW_RADIUS, 0.0, std::f64::consts::TAU);
            context.stroke()
        }
        Shape::Badge => {
            context.arc(12.0, 12.0, 3.5 + widen / 2.0, 0.0, std::f64::consts::TAU);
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

        assert_eq!(alpha_at(&icon, 6, 16), 255);
        assert_eq!(alpha_at(&icon, 0, 0), 0);
        assert_eq!(alpha_at(&icon, 31, 31), 0);
    }

    #[test]
    fn test_marks_differ_by_shape() {
        let connected = draw_mark(TrayMark::Connected, 22).unwrap();
        let off = draw_mark(TrayMark::Off, 22).unwrap();

        assert_ne!(connected.data, off.data);
    }
}
