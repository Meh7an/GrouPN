import GrouPNCore
import SwiftUI

/// The status hero (design/screens/StatusHero.dc.html): the round control with a glyph above
/// its label, the state title, the subtitle and the route figure. `compact` is the popover's
/// size.
struct StatusHero: View {
    let status: StatusModel
    var compact = false

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.controlActiveState) private var activeState

    var body: some View {
        VStack(spacing: 12) {
            HeroButton(status: status, compact: compact)
            VStack(spacing: 2) {
                HStack(spacing: 8) {
                    switch status.heroState {
                    case .connecting, .reconnecting:
                        ProgressView()
                            .controlSize(.small)
                            .tint(Tokens.tunnelForeground)
                    case .down:
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(Tokens.statusDownForeground)
                            .accessibilityHidden(true)
                    default:
                        EmptyView()
                    }
                    Text(status.title)
                        .font(compact ? .title3.weight(.semibold) : .title.weight(.semibold))
                        .multilineTextAlignment(.center)
                }
                Text(status.subtitle)
                    .font(compact ? .callout : .body)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            RouteFigure(lines: status.routes, name: status.routesName)
        }
        .frame(maxWidth: .infinity)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.15), value: status.heroState)
        .onChange(of: status.title) { _, title in
            // The state title is announced when it changes (design, Accessibility), from the
            // hero that has the user's attention.
            guard activeState == .key else { return }
            AccessibilityNotification.Announcement(title).post()
        }
    }
}

/// The round hero control: power to connect or disconnect, xmark to cancel.
private struct HeroButton: View {
    let status: StatusModel
    let compact: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var pulse = false

    private var size: CGFloat { compact ? 96 : 160 }

    var body: some View {
        Button {
            Task { await status.performHeroAction() }
        } label: {
            VStack(spacing: compact ? 6 : 10) {
                Image(systemName: status.heroAction == .cancel ? "xmark" : "power")
                    .font(.system(size: compact ? 24 : 38, weight: .medium))
                Text(status.actionLabel)
                    .font(.system(size: compact ? 12 : 17, weight: .semibold))
            }
            .foregroundStyle(look.foreground)
            .frame(width: size, height: size)
            .background {
                if status.heroState == .connected {
                    HeroWaves(size: size)
                }
            }
            .background(Circle().fill(look.fill))
            .overlay {
                if let border = look.border {
                    Circle().strokeBorder(border, lineWidth: 2)
                }
            }
            .overlay {
                if isConnecting {
                    // The connecting ring, which pulses unless Reduce Motion is on.
                    Circle()
                        .strokeBorder(Tokens.tunnelForeground, lineWidth: 3)
                        .opacity(pulse && !reduceMotion ? 0.35 : 1)
                }
            }
            .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .padding(compact ? 16 : 26)
        .disabled(!status.isReachable || status.isActing)
        .opacity(status.isReachable ? 1 : 0.5)
        // The name is the action (design, Accessibility); the title beside it holds the state.
        .accessibilityLabel(status.actionLabel)
        .onChange(of: isConnecting, initial: true) { _, connecting in
            pulse = false
            guard connecting, !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 0.8).repeatForever(autoreverses: true)) {
                pulse = true
            }
        }
    }

    private var isConnecting: Bool {
        status.heroState == .connecting || status.heroState == .reconnecting
    }

    private var look: (fill: Color, foreground: Color, border: Color?) {
        switch status.heroState {
        case .connected:
            (Tokens.tunnelFill, Tokens.onTunnel, nil)
        case .connecting, .reconnecting:
            (Tokens.card, Tokens.tunnelForeground, nil)
        case .down:
            (Tokens.statusDownBackground, Tokens.statusDownForeground, Tokens.statusDownForeground)
        case .off, .offRules:
            (Tokens.inkFill, Tokens.onInk, nil)
        }
    }
}

/// Tunnel-colored rings that spread from the connected hero and fade, one after another.
/// With Reduce Motion one still halo stands in for them.
private struct HeroWaves: View {
    let size: CGFloat

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var spreading = false

    private static let rings = 3
    private static let period = 3.0

    var body: some View {
        ZStack {
            if reduceMotion {
                Circle()
                    .fill(Tokens.tunnelFill.opacity(0.16))
                    .frame(width: size + 16, height: size + 16)
            } else {
                ForEach(0..<Self.rings, id: \.self) { ring in
                    Circle()
                        .fill(Tokens.tunnelFill.opacity(0.28))
                        .frame(width: size, height: size)
                        .scaleEffect(spreading ? 1.3 : 1)
                        .opacity(spreading ? 0 : 1)
                        .animation(
                            .easeOut(duration: Self.period)
                                .repeatForever(autoreverses: false)
                                .delay(Self.period / Double(Self.rings) * Double(ring)),
                            value: spreading
                        )
                }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onAppear { spreading = true }
    }
}

/// The route figure: one line per kind of traffic, a short segment and an end node beside its
/// label. Patterns carry the meaning as well as color: solid through the VPN, dashed direct,
/// dotted waiting or unreachable, amber dashed with a square end for bypassed. The figure has
/// one accessible name; its lines are not read one by one.
struct RouteFigure: View {
    let lines: [RouteLine]
    let name: String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(lines, id: \.self) { line in
                HStack(spacing: 10) {
                    RouteGlyph(pattern: line.pattern)
                    Text(line.label)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name)
    }
}

/// One route line's segment and end node, 70 by 20 points: stroke 3, segment 56, node 10.
struct RouteGlyph: View {
    let pattern: RoutePattern

    private static let stroke: CGFloat = 3
    private static let node: CGFloat = 10

    var body: some View {
        Canvas { context, _ in
            var segment = Path()
            segment.move(to: CGPoint(x: 2, y: 10))
            segment.addLine(to: CGPoint(x: 58, y: 10))
            context.stroke(segment, with: .color(color), style: style)

            let end = CGRect(x: 58, y: 5, width: Self.node, height: Self.node)
            switch pattern {
            case .through:
                context.fill(Path(ellipseIn: end), with: .color(color))
            case .bypassed:
                context.fill(Path(roundedRect: end, cornerRadius: 2), with: .color(color))
            case .direct, .waiting, .unreachable:
                context.stroke(
                    Path(ellipseIn: end.insetBy(dx: 1, dy: 1)),
                    with: .color(color),
                    lineWidth: 2
                )
            }
        }
        .frame(width: 70, height: 20)
        .accessibilityHidden(true)
    }

    private var color: Color {
        switch pattern {
        case .through: Tokens.tunnelForeground
        case .direct, .waiting: Tokens.routeDirect
        case .unreachable: Tokens.statusDownForeground
        case .bypassed: Tokens.statusBypassedForeground
        }
    }

    /// Dashes are 6 on 4.5; dots are round caps every 6 points.
    private var style: StrokeStyle {
        switch pattern {
        case .through:
            StrokeStyle(lineWidth: Self.stroke)
        case .direct, .bypassed:
            StrokeStyle(lineWidth: Self.stroke, dash: [6, 4.5])
        case .waiting, .unreachable:
            StrokeStyle(lineWidth: Self.stroke, lineCap: .round, dash: [0, 6])
        }
    }
}
