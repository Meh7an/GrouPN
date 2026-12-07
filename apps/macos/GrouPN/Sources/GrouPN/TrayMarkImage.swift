import AppKit
import GrouPNCore

/// Draws the menu-bar mark (design/brand/masters/tray) as a template image: the GrouPN G, a ring
/// that loops round to a node at the center. The menu bar tints template images itself, so the
/// state is carried by shape alone: a solid, dotted or dashed ring, a filled or hollow node, the
/// power sign when off, and a badge when down. The geometry is the Windows tray mark's, on the
/// same 16-point grid.
enum TrayMarkImage {
    private static let size = NSSize(width: 16, height: 16)
    private static let stroke: CGFloat = 1.5
    private static let ringRadius: CGFloat = 4.67
    private static let nodeRadius: CGFloat = 1.6
    private static let hollowRadius: CGFloat = 1.75
    private static let hollowStroke: CGFloat = 1
    private static let badgeGap: CGFloat = 4.25

    // Points on the design's grid, whose y runs down; the drawing flips it.
    private static let center = CGPoint(x: 8, y: 8)
    private static let badgeCenter = CGPoint(x: 12, y: 12)

    private enum Dash {
        case solid
        case dotted
        case dashed
    }

    private static let images: [TrayMark: NSImage] = Dictionary(
        uniqueKeysWithValues: TrayMark.allCases.map { ($0, draw($0)) }
    )

    static func image(for mark: TrayMark) -> NSImage {
        images[mark] ?? draw(mark)
    }

    private static func draw(_ mark: TrayMark) -> NSImage {
        let image = NSImage(size: size, flipped: true) { _ in
            guard let context = NSGraphicsContext.current?.cgContext else { return false }
            context.setFillColor(NSColor.black.cgColor)
            context.setStrokeColor(NSColor.black.cgColor)
            switch mark {
            case .connected:
                g(context, .solid)
                node(context)
            case .connecting:
                g(context, .dotted)
                node(context)
            case .offRules:
                power(context, ring: .dashed, barEnd: 6.4)
                node(context)
            case .down:
                context.saveGState()
                context.addRect(CGRect(origin: .zero, size: size))
                context.addEllipse(in: circle(badgeCenter, badgeGap))
                context.clip(using: .evenOdd)
                g(context, .dotted)
                hollow(context)
                context.restoreGState()
                badge(context)
            case .off:
                power(context, ring: .solid, barEnd: 5.5)
                hollow(context)
            }
            return true
        }
        image.isTemplate = true
        return image
    }

    /// The G: the ring from 1:30 counterclockwise round to 3 o'clock, then the bar in.
    private static func g(_ context: CGContext, _ dash: Dash) {
        context.saveGState()
        style(context, dash)
        context.addArc(center: center, radius: ringRadius, startAngle: -.pi / 4, endAngle: 0, clockwise: true)
        context.addLine(to: CGPoint(x: 10, y: center.y))
        context.strokePath()
        context.restoreGState()
    }

    /// The power sign: the ring open at the top, and the bar from above it to the node.
    private static func power(_ context: CGContext, ring: Dash, barEnd: CGFloat) {
        context.saveGState()
        style(context, ring)
        context.addArc(
            center: center, radius: ringRadius, startAngle: -.pi / 4, endAngle: -3 * .pi / 4, clockwise: false)
        context.strokePath()
        context.restoreGState()
        context.saveGState()
        style(context, .solid)
        context.move(to: CGPoint(x: center.x, y: 2))
        context.addLine(to: CGPoint(x: center.x, y: barEnd))
        context.strokePath()
        context.restoreGState()
    }

    private static func style(_ context: CGContext, _ dash: Dash) {
        context.setLineWidth(stroke)
        context.setLineCap(.round)
        context.setLineJoin(.round)
        // The SVG dash arrays: "0.1 2.6" dotted, "0.75 3" dashed.
        switch dash {
        case .dotted: context.setLineDash(phase: 0, lengths: [0.1, 2.6])
        case .dashed: context.setLineDash(phase: 0, lengths: [0.75, 3])
        case .solid: break
        }
    }

    private static func node(_ context: CGContext) {
        context.fillEllipse(in: circle(center, nodeRadius))
    }

    private static func hollow(_ context: CGContext) {
        context.setLineWidth(hollowStroke)
        context.strokeEllipse(in: circle(center, hollowRadius))
    }

    /// The down badge: a filled circle with the exclamation mark cut out of it.
    private static func badge(_ context: CGContext) {
        context.fillEllipse(in: circle(badgeCenter, 3.5))
        context.saveGState()
        context.setBlendMode(.clear)
        context.setLineWidth(1.4)
        context.setLineCap(.round)
        context.move(to: CGPoint(x: 12, y: 10.3))
        context.addLine(to: CGPoint(x: 12, y: 12.2))
        context.move(to: CGPoint(x: 12, y: 13.6))
        context.addLine(to: CGPoint(x: 12, y: 13.7))
        context.strokePath()
        context.restoreGState()
    }

    private static func circle(_ center: CGPoint, _ radius: CGFloat) -> CGRect {
        CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)
    }
}
