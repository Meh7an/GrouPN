import AppKit
import GrouPNCore

/// Draws the menu-bar mark (design/screens/ScreenTray.dc.html) as a template image: three route
/// nodes joined by two lines. The menu bar tints template images itself, so the state is
/// carried by shape alone: filled or hollow nodes, solid, dashed or dotted lines, and a badge
/// when down. The geometry is the Windows tray mark's, on the same 16-point grid.
enum TrayMarkImage {
    private static let size = NSSize(width: 16, height: 16)
    private static let stroke: CGFloat = 1.5
    private static let filledRadius: CGFloat = 2
    private static let hollowRadius: CGFloat = 1.6

    // Points on the design's grid, whose y runs down; the drawing flips it.
    private static let hub = CGPoint(x: 5, y: 8)
    private static let upper = CGPoint(x: 11, y: 4.5)
    private static let lower = CGPoint(x: 11, y: 11.5)
    private static let source = CGPoint(x: 3, y: 8)
    private static let upperNode = CGPoint(x: 13, y: 4)
    private static let lowerNode = CGPoint(x: 13, y: 12)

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
                lines(context, .solid)
                filled(context, source, upperNode, lowerNode)
            case .connecting:
                lines(context, .dotted)
                filled(context, source)
                hollow(context, upperNode, lowerNode)
            case .offRules:
                line(context, .solid, hub, upper)
                line(context, .dashed, hub, lower)
                hollow(context, source, lowerNode)
                filled(context, upperNode)
            case .down:
                lines(context, .dotted)
                hollow(context, source, upperNode)
                badge(context)
            case .off:
                lines(context, .dashed)
                hollow(context, source, upperNode, lowerNode)
            }
            return true
        }
        image.isTemplate = true
        return image
    }

    private static func lines(_ context: CGContext, _ dash: Dash) {
        line(context, dash, hub, upper)
        line(context, dash, hub, lower)
    }

    private static func line(_ context: CGContext, _ dash: Dash, _ from: CGPoint, _ to: CGPoint) {
        context.saveGState()
        context.setLineWidth(stroke)
        context.setLineCap(.round)
        // The SVG dash arrays: "0.1 2" dotted, "1.5 1.5" dashed.
        switch dash {
        case .dotted: context.setLineDash(phase: 0, lengths: [0.1, 2])
        case .dashed: context.setLineDash(phase: 0, lengths: [1.5, 1.5])
        case .solid: break
        }
        context.move(to: from)
        context.addLine(to: to)
        context.strokePath()
        context.restoreGState()
    }

    private static func filled(_ context: CGContext, _ centers: CGPoint...) {
        for center in centers {
            context.fillEllipse(in: circle(center, filledRadius))
        }
    }

    private static func hollow(_ context: CGContext, _ centers: CGPoint...) {
        context.setLineWidth(stroke)
        for center in centers {
            context.strokeEllipse(in: circle(center, hollowRadius))
        }
    }

    /// The down badge: a filled circle with the exclamation mark cut out of it.
    private static func badge(_ context: CGContext) {
        context.fillEllipse(in: circle(CGPoint(x: 12, y: 12), 3.5))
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
