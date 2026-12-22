import Foundation

// Writes the five tray marks as fill-only symbolic icons (groupn.app-tray-<state>-symbolic.svg),
// so GTK and KDE can recolor them to the panel's text color. Geometry: masters/tray/*.svg.
// Usage: swift tray-symbolic.swift OUTPUT_FOLDER

struct Point {
    let x: Double
    let y: Double
}

let center = Point(x: 8, y: 8)
let ring = 4.67
let stroke = 1.5
let half = stroke / 2
let badgeCenter = Point(x: 12, y: 12)

func number(_ value: Double) -> String {
    var text = String(format: "%.3f", value)
    while text.hasSuffix("0") { text.removeLast() }
    if text.hasSuffix(".") { text.removeLast() }
    return text == "-0" ? "0" : text
}

func onRing(_ degrees: Double, _ radius: Double = ring) -> Point {
    let radians = degrees * .pi / 180
    return Point(x: center.x + radius * cos(radians), y: center.y + radius * sin(radians))
}

func circle(_ c: Point, _ r: Double) -> String {
    let (y, radius) = (number(c.y), number(r))
    return "M\(number(c.x + r)) \(y)A\(radius) \(radius) 0 1 1 \(number(c.x - r)) \(y)"
        + "A\(radius) \(radius) 0 1 1 \(number(c.x + r)) \(y)Z"
}

func path(_ d: String, evenOdd: Bool = false) -> String {
    let rule = evenOdd ? " fill-rule=\"evenodd\"" : ""
    return "<path class=\"ColorScheme-Text\" fill=\"currentColor\"\(rule) d=\"\(d)\"/>"
}

/// A stroke from `a` to `b` with round caps: the rectangle and the two cap circles.
func capsule(_ a: Point, _ b: Point) -> [String] {
    let length = hypot(b.x - a.x, b.y - a.y)
    let n = Point(x: -(b.y - a.y) / length * half, y: (b.x - a.x) / length * half)
    let rectangle = "M\(number(a.x + n.x)) \(number(a.y + n.y))L\(number(b.x + n.x)) \(number(b.y + n.y))"
        + "L\(number(b.x - n.x)) \(number(b.y - n.y))L\(number(a.x - n.x)) \(number(a.y - n.y))Z"
    return [path(rectangle), path(circle(a, half)), path(circle(b, half))]
}

/// A round-capped stroke along the ring, clockwise from `from` to `to` degrees.
func arc(_ from: Double, _ to: Double) -> [String] {
    let large = to - from > 180 ? 1 : 0
    let (outer, inner) = (ring + half, ring - half)
    let (o0, o1, i1, i0) = (onRing(from, outer), onRing(to, outer), onRing(to, inner), onRing(from, inner))
    let band = "M\(number(o0.x)) \(number(o0.y))A\(number(outer)) \(number(outer)) 0 \(large) 1 \(number(o1.x)) \(number(o1.y))"
        + "L\(number(i1.x)) \(number(i1.y))A\(number(inner)) \(number(inner)) 0 \(large) 0 \(number(i0.x)) \(number(i0.y))Z"
    return [path(band), path(circle(onRing(from), half)), path(circle(onRing(to), half))]
}

let barStart = Point(x: center.x + ring, y: center.y)
let barEnd = Point(x: 10, y: center.y)
let gArcLength = ring * 315 * .pi / 180

/// The point `s` along the G: the ring from 1:30 counterclockwise to 3 o'clock, then the bar.
func alongG(_ s: Double) -> Point {
    if s <= gArcLength { return onRing(-45 - s / ring * 180 / .pi) }
    return Point(x: barStart.x - (s - gArcLength), y: center.y)
}

func solidG() -> [String] {
    arc(0, 315) + capsule(barStart, barEnd)
}

/// SVG "0.1 2.6" with round caps: a dot every 2.7 along the G.
func dottedG() -> [String] {
    let total = gArcLength + (barStart.x - barEnd.x)
    return stride(from: 0.05, through: total, by: 2.7).map { path(circle(alongG($0), 0.8)) }
}

/// SVG "0.75 3" with round caps along the power ring, clockwise from 1:30 to 10:30.
func dashedPowerRing() -> [String] {
    let length = ring * 270 * .pi / 180
    let degrees = { (s: Double) in -45 + s / ring * 180 / .pi }
    return stride(from: 0, through: length - 0.75, by: 3.75).flatMap {
        capsule(onRing(degrees($0)), onRing(degrees($0 + 0.75)))
    }
}

func bar(to end: Double) -> [String] {
    capsule(Point(x: center.x, y: 2), Point(x: center.x, y: end))
}

let node = [path(circle(center, 1.6))]
let hollowNode = [path(circle(center, 2.25) + circle(center, 1.25), evenOdd: true)]
let badge = [path(
    circle(badgeCenter, 3.5)
        + "M11.3 10.3A0.7 0.7 0 0 1 12.7 10.3V12.2A0.7 0.7 0 0 1 11.3 12.2Z"
        + circle(Point(x: 12, y: 13.65), 0.7),
    evenOdd: true)]
let badgeGap = "<clipPath id=\"badge-gap\"><path clip-rule=\"evenodd\" d=\"M0 0H16V16H0Z"
    + circle(badgeCenter, 4.25) + "\"/></clipPath>"

let marks: [(String, [String])] = [
    ("connected", solidG() + node),
    ("connecting", dottedG() + node),
    ("off", arc(-45, 225) + bar(to: 5.5) + hollowNode),
    ("off-rules", dashedPowerRing() + bar(to: 6.4) + node),
    ("down", ["<g clip-path=\"url(#badge-gap)\">"] + dottedG() + hollowNode + ["</g>"] + badge),
]

let folder = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? ".", isDirectory: true)
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
for (state, elements) in marks {
    let defs = state == "down" ? "<defs>\(badgeGap)</defs>" : ""
    let svg = """
        <svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">\
        <style id="current-color-scheme" type="text/css">.ColorScheme-Text { color:#232629; }</style>\
        \(defs)\(elements.joined())</svg>

        """
    let url = folder.appendingPathComponent("groupn.app-tray-\(state)-symbolic.svg")
    try Data(svg.utf8).write(to: url)
    print(url.lastPathComponent)
}
