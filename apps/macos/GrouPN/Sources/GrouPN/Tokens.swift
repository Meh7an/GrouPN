import AppKit
import SwiftUI

/// The design tokens GrouPN owns (design/tokens), named after their token paths. Each color
/// picks its value per appearance: light, dark, and each with Increase Contrast
/// (`tokens.hc.json`, `tokens.hc.dark.json`). Where a color has none for that, it keeps its
/// light or dark value. Neutral roles use the system's own colors instead.
enum Tokens {
    /// `color.tunnel.fill`: the connected hero, and nothing else.
    static let tunnelFill = color("GrouPN/TunnelFill", light: 0x00646E, dark: 0x7BCDD9, contrast: 0x004C54)
    /// `color.fg.on-tunnel`: text and glyph on the tunnel fill.
    static let onTunnel = color("GrouPN/OnTunnel", light: 0xFFFFFF, dark: 0x001F23)
    /// `color.tunnel.fg`: solid route lines, the connecting ring, reachable marks.
    static let tunnelForeground = color(
        "GrouPN/TunnelForeground",
        light: 0x00646E,
        dark: 0x7BCDD9,
        contrast: 0x004C54,
        darkContrast: 0xA9E6EF
    )
    /// The off hero's fill (`color.fg.default` as a fill) and its text.
    static let inkFill = color("GrouPN/InkFill", light: 0x15191C, dark: 0xE8ECEF)
    static let onInk = color("GrouPN/OnInk", light: 0xFFFFFF, dark: 0x1D2226)
    /// `color.surface.card`: the connecting hero's face.
    static let card = color("GrouPN/Card", light: 0xFFFFFF, dark: 0x1D2226)
    /// `color.route.direct`: dashed and dotted route lines, Never tags.
    static let routeDirect = color(
        "GrouPN/RouteDirect",
        light: 0x6B7379,
        dark: 0x8B949B,
        contrast: 0x3C434A,
        darkContrast: 0xC5CBD0
    )
    /// `color.status.down.*`: down, unreachable, errors.
    static let statusDownForeground = color(
        "GrouPN/StatusDownForeground",
        light: 0xB3261E,
        dark: 0xFF8F85,
        darkContrast: 0xFFD2CC
    )
    static let statusDownBackground = color("GrouPN/StatusDownBackground", light: 0xFBECEB, dark: 0x3A1D1B)
    /// `color.status.bypassed.*`: always rules going direct while down.
    static let statusBypassedForeground = color(
        "GrouPN/StatusBypassedForeground",
        light: 0x8A5300,
        dark: 0xF0B45A,
        darkContrast: 0xFFD694
    )
    static let statusBypassedBackground = color(
        "GrouPN/StatusBypassedBackground",
        light: 0xFBF1E3,
        dark: 0x33270F
    )
    /// `color.border.control`: edges of custom controls.
    static let borderControl = color("GrouPN/BorderControl", light: 0x6B7379, dark: 0x6B7379, contrast: 0x15191C)

    /// A color that resolves per appearance, so a theme or contrast change restyles at once.
    static func color(
        _ name: String,
        light: UInt32,
        dark: UInt32,
        contrast: UInt32? = nil,
        darkContrast: UInt32? = nil
    ) -> Color {
        Color(nsColor: NSColor(name: NSColor.Name(name)) { appearance in
            let match = appearance.bestMatch(from: [
                .aqua,
                .darkAqua,
                .accessibilityHighContrastAqua,
                .accessibilityHighContrastDarkAqua,
            ])
            return switch match {
            case .darkAqua?: rgb(dark)
            case .accessibilityHighContrastDarkAqua?: rgb(darkContrast ?? dark)
            case .accessibilityHighContrastAqua?: rgb(contrast ?? light)
            default: rgb(light)
            }
        })
    }

    private static func rgb(_ hex: UInt32) -> NSColor {
        NSColor(
            srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
            green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255,
            alpha: 1
        )
    }
}
