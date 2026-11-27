//! The StatusNotifierItem. ksni calls it on its own thread, so every user intent is handed to
//! the GTK main loop with [`app::dispatch`].

use std::{thread, time::Duration};

use ksni::{
    Icon, MenuItem, OfflineReason, ToolTip,
    menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu},
};

use crate::{
    app::{self, Action},
    status::{PRODUCT_NAME, PROFILES, Status},
};

// KDE may deliver the activation token just after the click event, so one short retry is
// enough to catch it (ksni's own guidance).
const TOKEN_RETRY_DELAY: Duration = Duration::from_millis(1);
const ICON_SIZES: [i32; 3] = [22, 32, 48];
const CONNECTED_RGB: [u8; 3] = [0x26, 0xA2, 0x69];
const DISCONNECTED_RGB: [u8; 3] = [0x77, 0x76, 0x7B];

#[derive(Debug)]
pub struct SpikeTray {
    pub status: Status,
}

impl SpikeTray {
    fn open_window() {
        let token = ksni::current_xdg_activation_token().or_else(|| {
            thread::sleep(TOKEN_RETRY_DELAY);
            ksni::current_xdg_activation_token()
        });
        app::dispatch(Action::ShowWindow(token));
    }
}

impl ksni::Tray for SpikeTray {
    fn id(&self) -> String {
        "groupn-tray-spike".to_owned()
    }

    fn title(&self) -> String {
        PRODUCT_NAME.to_owned()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let rgb = if self.status.connected {
            CONNECTED_RGB
        } else {
            DISCONNECTED_RGB
        };
        ICON_SIZES
            .iter()
            .map(|&size| disc_icon(size, rgb))
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: PRODUCT_NAME.to_owned(),
            description: self.status.summary(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        Self::open_window();
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        app::dispatch(Action::ToggleConnected);
    }

    fn watcher_online(&self) {
        app::dispatch(Action::TrayOnline(true));
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        eprintln!("tray: watcher offline: {reason:?}");
        app::dispatch(Action::TrayOnline(false));
        // Keep the service alive, so the icon comes back if a tray host appears later.
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let connect_label = if self.status.connected {
            "Disconnect"
        } else {
            "Connect"
        };
        let profiles = PROFILES
            .iter()
            .map(|profile| RadioItem {
                label: (*profile).to_owned(),
                ..Default::default()
            })
            .collect();
        vec![
            StandardItem {
                label: self.status.summary(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: connect_label.to_owned(),
                activate: Box::new(|_| app::dispatch(Action::ToggleConnected)),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Profile".to_owned(),
                submenu: vec![
                    RadioGroup {
                        selected: self.status.profile,
                        select: Box::new(|_, index| app::dispatch(Action::SetProfile(index))),
                        options: profiles,
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Simulate state changes".to_owned(),
                checked: self.status.auto_flip,
                activate: Box::new(|_| app::dispatch(Action::ToggleAutoFlip)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: format!("Open {PRODUCT_NAME}"),
                icon_name: "window-new".to_owned(),
                activate: Box::new(|_| Self::open_window()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".to_owned(),
                icon_name: "application-exit".to_owned(),
                activate: Box::new(|_| app::dispatch(Action::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// A filled disc with a one-pixel soft edge, in the ARGB32 (network byte order) layout that
/// StatusNotifierItem pixmaps use. A pixmap, unlike an icon name, needs no icon theme on the
/// host.
fn disc_icon(size: i32, [red, green, blue]: [u8; 3]) -> Icon {
    let center = (size as f32 - 1.0) / 2.0;
    let radius = size as f32 * 0.42;
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let distance = (x as f32 - center).hypot(y as f32 - center);
            let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
            data.extend_from_slice(&[(coverage * 255.0).round() as u8, red, green, blue]);
        }
    }
    Icon {
        width: size,
        height: size,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(icon: &Icon, x: i32, y: i32) -> u8 {
        icon.data[((y * icon.width + x) * 4) as usize]
    }

    #[test]
    fn test_disc_icon_size_has_four_bytes_per_pixel() {
        let icon = disc_icon(22, CONNECTED_RGB);
        assert_eq!(icon.data.len(), 22 * 22 * 4);
    }

    #[test]
    fn test_disc_icon_center_opaque_corner_transparent() {
        let icon = disc_icon(32, CONNECTED_RGB);
        assert_eq!(alpha_at(&icon, 16, 16), 255);
        assert_eq!(alpha_at(&icon, 0, 0), 0);
        assert_eq!(&icon.data[1..4], &CONNECTED_RGB);
    }
}
