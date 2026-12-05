//! The design tokens GrouPN owns (`design/tokens`), per theme: light, dark, and light with high
//! contrast (`tokens.hc.json`). Dark with high contrast keeps the dark values, which the design
//! checked at 7:1 or more. Neutral roles use libadwaita's own colors instead.
//!
//! The app loads [`css_variables`] as a GTK CSS provider; the custom drawings (route lines, the
//! tray mark) read the same [`Palette`].

use std::fmt::Write as _;

/// An sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u32);

impl Rgb {
    pub const fn red(self) -> u8 {
        (self.0 >> 16) as u8
    }

    pub const fn green(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub const fn blue(self) -> u8 {
        self.0 as u8
    }

    /// The channels from 0 to 1, as cairo takes them.
    pub fn fractions(self) -> (f64, f64, f64) {
        let fraction = |channel: u8| f64::from(channel) / 255.0;
        (
            fraction(self.red()),
            fraction(self.green()),
            fraction(self.blue()),
        )
    }

    /// `#rrggbb`.
    pub fn hex(self) -> String {
        format!("#{:06x}", self.0 & 0x00ff_ffff)
    }
}

/// Which token values apply: the system's dark style and high-contrast setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Theme {
    pub dark: bool,
    pub high_contrast: bool,
}

/// GrouPN's colors for one theme, named after their token paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// `color.tunnel.fill`: the connected hero, and nothing else.
    pub tunnel_fill: Rgb,
    /// `color.fg.on-tunnel`: text and glyph on the tunnel fill.
    pub on_tunnel: Rgb,
    /// `color.tunnel.fg`: solid route lines, the connecting ring.
    pub tunnel_fg: Rgb,
    /// The off hero's fill (`color.fg.default` as a fill), and its text.
    pub ink_fill: Rgb,
    pub on_ink: Rgb,
    /// `color.surface.card`: the connecting hero's face.
    pub card: Rgb,
    /// `color.route.direct`: dashed and dotted route lines.
    pub route_direct: Rgb,
    /// `color.status.down.*`: down, unreachable, errors.
    pub status_down_fg: Rgb,
    pub status_down_bg: Rgb,
    /// `color.status.bypassed.*`: always rules going direct while down.
    pub status_bypassed_fg: Rgb,
    pub status_bypassed_bg: Rgb,
    /// `color.border.control`: edges of custom controls.
    pub border_control: Rgb,
    /// Borders of custom controls: 2 px in high contrast.
    pub border_width_px: u8,
}

const LIGHT: Palette = Palette {
    tunnel_fill: Rgb(0x00646e),
    on_tunnel: Rgb(0xffffff),
    tunnel_fg: Rgb(0x00646e),
    ink_fill: Rgb(0x15191c),
    on_ink: Rgb(0xffffff),
    card: Rgb(0xffffff),
    route_direct: Rgb(0x6b7379),
    status_down_fg: Rgb(0xb3261e),
    status_down_bg: Rgb(0xfbeceb),
    status_bypassed_fg: Rgb(0x8a5300),
    status_bypassed_bg: Rgb(0xfbf1e3),
    border_control: Rgb(0x6b7379),
    border_width_px: 1,
};

const DARK: Palette = Palette {
    tunnel_fill: Rgb(0x7bcdd9),
    on_tunnel: Rgb(0x001f23),
    tunnel_fg: Rgb(0x7bcdd9),
    ink_fill: Rgb(0xe8ecef),
    on_ink: Rgb(0x1d2226),
    card: Rgb(0x1d2226),
    route_direct: Rgb(0x8b949b),
    status_down_fg: Rgb(0xff8f85),
    status_down_bg: Rgb(0x3a1d1b),
    status_bypassed_fg: Rgb(0xf0b45a),
    status_bypassed_bg: Rgb(0x33270f),
    border_control: Rgb(0x6b7379),
    border_width_px: 1,
};

const LIGHT_HIGH_CONTRAST: Palette = Palette {
    tunnel_fill: Rgb(0x004c54),
    tunnel_fg: Rgb(0x004c54),
    route_direct: Rgb(0x3c434a),
    border_control: Rgb(0x15191c),
    border_width_px: 2,
    ..LIGHT
};

impl Palette {
    pub fn for_theme(theme: Theme) -> Self {
        match (theme.dark, theme.high_contrast) {
            (true, _) => DARK,
            (false, true) => LIGHT_HIGH_CONTRAST,
            (false, false) => LIGHT,
        }
    }
}

/// The palette as CSS custom properties on `:root`, for a GTK CSS provider. The app's
/// stylesheet reads them as `var(--groupn-tunnel-fill)` and so on.
pub fn css_variables(theme: Theme) -> String {
    let palette = Palette::for_theme(theme);
    let colors = [
        ("tunnel-fill", palette.tunnel_fill),
        ("on-tunnel", palette.on_tunnel),
        ("tunnel-fg", palette.tunnel_fg),
        ("ink-fill", palette.ink_fill),
        ("on-ink", palette.on_ink),
        ("card", palette.card),
        ("route-direct", palette.route_direct),
        ("status-down-fg", palette.status_down_fg),
        ("status-down-bg", palette.status_down_bg),
        ("status-bypassed-fg", palette.status_bypassed_fg),
        ("status-bypassed-bg", palette.status_bypassed_bg),
        ("border-control", palette.border_control),
    ];
    let mut css = String::from(":root {\n");
    for (name, color) in colors {
        // Writing to a String cannot fail.
        let _ = writeln!(css, "  --groupn-{name}: {};", color.hex());
    }
    let _ = writeln!(
        css,
        "  --groupn-border-width: {}px;",
        palette.border_width_px
    );
    css.push_str("}\n");
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_high_contrast_changes_light_only() {
        let light_hc = Palette::for_theme(Theme {
            dark: false,
            high_contrast: true,
        });
        let dark_hc = Palette::for_theme(Theme {
            dark: true,
            high_contrast: true,
        });

        assert_eq!(light_hc.tunnel_fill, Rgb(0x004c54));
        assert_eq!(light_hc.route_direct, Rgb(0x3c434a));
        assert_eq!(light_hc.status_down_fg, LIGHT.status_down_fg);
        assert_eq!(dark_hc, DARK);
    }

    #[test]
    fn test_css_variables_hold_every_token_as_hex() {
        let css = css_variables(Theme::default());

        assert!(css.starts_with(":root {\n"));
        assert!(css.contains("  --groupn-tunnel-fill: #00646e;\n"));
        assert!(css.contains("  --groupn-on-tunnel: #ffffff;\n"));
        assert!(css.contains("  --groupn-border-width: 1px;\n"));
        assert_eq!(css.matches("--groupn-").count(), 13);
    }

    #[test]
    fn test_rgb_fractions_and_hex() {
        let teal = Rgb(0x7bcdd9);

        assert_eq!(teal.hex(), "#7bcdd9");
        let (red, green, blue) = teal.fractions();
        assert!((red - 123.0 / 255.0).abs() < 1e-9);
        assert!((green - 205.0 / 255.0).abs() < 1e-9);
        assert!((blue - 217.0 / 255.0).abs() < 1e-9);
    }
}
