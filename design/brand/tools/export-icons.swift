import AppKit
import Foundation

enum ExportError: Error {
    case unreadable(String)
    case context(String)
    case iconutil(Int32)
}

let brand = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? "design/brand", isDirectory: true)
let masters = brand.appendingPathComponent("masters", isDirectory: true)
let scales = [100, 125, 150, 200, 400]
let trayStates = [("connected", "Connected"), ("connecting", "Connecting"), ("off", "Off"), ("off-rules", "OffRules"), ("down", "Down")]

func master(_ name: String) throws -> NSImage {
    guard let image = NSImage(contentsOf: masters.appendingPathComponent(name)) else {
        throw ExportError.unreadable(name)
    }
    return image
}

func png(_ name: String, width: Int, height: Int? = nil, fraction: Double = 1, opaque: Bool = false) throws -> Data {
    let height = height ?? width
    let alpha = opaque ? CGImageAlphaInfo.noneSkipLast : CGImageAlphaInfo.premultipliedLast
    guard
        let space = CGColorSpace(name: CGColorSpace.sRGB),
        let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: space, bitmapInfo: alpha.rawValue)
    else {
        throw ExportError.context(name)
    }
    let side = Double(min(width, height)) * fraction
    let rect = NSRect(x: (Double(width) - side) / 2, y: (Double(height) - side) / 2, width: side, height: side)
    let image = try master(name)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    NSGraphicsContext.current?.imageInterpolation = .high
    image.draw(in: rect)
    NSGraphicsContext.restoreGraphicsState()
    guard let cgImage = context.makeImage(),
        let data = NSBitmapImageRep(cgImage: cgImage).representation(using: .png, properties: [:])
    else {
        throw ExportError.context(name)
    }
    return data
}

func write(_ data: Data, _ path: String, under root: URL = brand) throws {
    let url = root.appendingPathComponent(path)
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: url)
}

func copy(_ name: String, to path: String) throws {
    try write(Data(contentsOf: masters.appendingPathComponent(name)), path)
}

func json(_ object: Any) throws -> Data {
    try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys])
}

func scaled(_ base: Int, _ scale: Int) -> Int {
    Int((Double(base * scale) / 100).rounded())
}

func tile(drawnAt size: Double) -> String {
    size <= 24 ? "app-icon-tile-small.svg" : "app-icon-tile.svg"
}

func ico(_ entries: [(size: Int, data: Data)]) -> Data {
    var data = Data()
    func append16(_ value: Int) { withUnsafeBytes(of: UInt16(value).littleEndian) { data.append(contentsOf: $0) } }
    func append32(_ value: Int) { withUnsafeBytes(of: UInt32(value).littleEndian) { data.append(contentsOf: $0) } }
    append16(0)
    append16(1)
    append16(entries.count)
    var offset = 6 + 16 * entries.count
    for entry in entries {
        let side = UInt8(entry.size >= 256 ? 0 : entry.size)
        data.append(contentsOf: [side, side, 0, 0])
        append16(1)
        append16(32)
        append32(entry.data.count)
        append32(offset)
        offset += entry.data.count
    }
    for entry in entries {
        data.append(entry.data)
    }
    return data
}

func exportWindows() throws {
    let icoSizes = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 128, 256]
    let entries = try icoSizes.map { (size: $0, data: try png(tile(drawnAt: Double($0)), width: $0)) }
    try write(ico(entries), "windows/GrouPN.ico")

    for size in [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256] {
        let data = try png(tile(drawnAt: Double(size)), width: size)
        for suffix in ["", "_altform-unplated", "_altform-lightunplated"] {
            try write(data, "windows/Assets/Square44x44Logo.targetsize-\(size)\(suffix).png")
        }
    }

    let squares: [(name: String, base: Int, fraction: Double, master: String?)] = [
        ("Square44x44Logo", 44, 1, nil),
        ("Square71x71Logo", 71, 0.6, nil),
        ("Square150x150Logo", 150, 0.5, nil),
        ("Square310x310Logo", 310, 0.45, nil),
        ("StoreLogo", 50, 1, nil),
        ("LockScreenLogo", 24, 1, "mark-reversed.svg"),
    ]
    let wides: [(name: String, width: Int, height: Int)] = [("Wide310x150Logo", 310, 150), ("SplashScreen", 620, 300)]
    for scale in scales {
        for square in squares {
            let size = scaled(square.base, scale)
            let name = square.master ?? tile(drawnAt: Double(size) * square.fraction)
            try write(try png(name, width: size, fraction: square.fraction), "windows/Assets/\(square.name).scale-\(scale).png")
        }
        for wide in wides {
            let height = scaled(wide.height, scale)
            let data = try png(tile(drawnAt: Double(height) / 2), width: scaled(wide.width, scale), height: height, fraction: 0.5)
            try write(data, "windows/Assets/\(wide.name).scale-\(scale).png")
        }
    }
}

func exportMacOS() throws {
    let iconset: [(name: String, size: String, scale: Int, pixels: Int)] = [
        ("icon_16x16", "16x16", 1, 16), ("icon_16x16@2x", "16x16", 2, 32),
        ("icon_32x32", "32x32", 1, 32), ("icon_32x32@2x", "32x32", 2, 64),
        ("icon_128x128", "128x128", 1, 128), ("icon_128x128@2x", "128x128", 2, 256),
        ("icon_256x256", "256x256", 1, 256), ("icon_256x256@2x", "256x256", 2, 512),
        ("icon_512x512", "512x512", 1, 512), ("icon_512x512@2x", "512x512", 2, 1024),
    ]
    let temporary = FileManager.default.temporaryDirectory
        .appendingPathComponent("groupn-\(UUID().uuidString)", isDirectory: true)
    let iconsetFolder = temporary.appendingPathComponent("AppIcon.iconset", isDirectory: true)
    defer { try? FileManager.default.removeItem(at: temporary) }

    for icon in iconset {
        let name = icon.pixels <= 16 ? "app-icon-macos-small.svg" : "app-icon-macos.svg"
        let data = try png(name, width: icon.pixels)
        try write(data, "macos/AppIcon.appiconset/\(icon.name).png")
        try write(data, "\(icon.name).png", under: iconsetFolder)
    }
    let images = iconset.map {
        ["filename": "\($0.name).png", "idiom": "mac", "scale": "\($0.scale)x", "size": $0.size]
    }
    try write(try json(["images": images, "info": ["author": "xcode", "version": 1]]), "macos/AppIcon.appiconset/Contents.json")

    let iconutil = Process()
    iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
    iconutil.arguments = ["-c", "icns", iconsetFolder.path, "-o", brand.appendingPathComponent("macos/AppIcon.icns").path]
    try iconutil.run()
    iconutil.waitUntilExit()
    guard iconutil.terminationStatus == 0 else {
        throw ExportError.iconutil(iconutil.terminationStatus)
    }

    try copy("app-icon-foreground.svg", to: "macos/icon-composer/foreground.svg")
    for (file, name) in trayStates {
        try write(try png("tray/\(file).svg", width: 16), "macos/menu-bar/Tray\(name)Template.png")
        try write(try png("tray/\(file).svg", width: 32), "macos/menu-bar/Tray\(name)Template@2x.png")
    }
}

func exportLinux() throws {
    for size in [16, 22, 24, 32, 48, 64, 128, 256, 512] {
        try write(try png(tile(drawnAt: Double(size)), width: size), "linux/hicolor/\(size)x\(size)/apps/groupn.app.png")
    }
    try copy("app-icon-tile.svg", to: "linux/hicolor/scalable/apps/groupn.app.svg")
    try copy("symbolic.svg", to: "linux/hicolor/symbolic/apps/groupn.app-symbolic.svg")
    for (file, _) in trayStates {
        try copy("tray/\(file).svg", to: "linux/tray/groupn-\(file).svg")
    }
}

func exportIOS() throws {
    let icons: [(file: String, master: String, appearance: String?, opaque: Bool)] = [
        ("AppIcon-1024.png", "app-icon.svg", nil, true),
        ("AppIcon-1024-dark.png", "app-icon-dark.svg", "dark", false),
        ("AppIcon-1024-tinted.png", "app-icon-tinted.svg", "tinted", true),
    ]
    var images: [[String: Any]] = []
    for icon in icons {
        try write(try png(icon.master, width: 1024, opaque: icon.opaque), "ios/AppIcon.appiconset/\(icon.file)")
        var image: [String: Any] = ["filename": icon.file, "idiom": "universal", "platform": "ios", "size": "1024x1024"]
        if let appearance = icon.appearance {
            image["appearances"] = [["appearance": "luminosity", "value": appearance]]
        }
        images.append(image)
    }
    try write(try json(["images": images, "info": ["author": "xcode", "version": 1]]), "ios/AppIcon.appiconset/Contents.json")
}

func exportAndroid() throws {
    let densities = [("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)]
    for (density, size) in densities {
        try write(try png(tile(drawnAt: Double(size)), width: size), "android/res/mipmap-\(density)/ic_launcher.png")
    }
    try write(try png("app-icon.svg", width: 512, opaque: true), "android/play-store-512.png")
}

do {
    try exportWindows()
    try exportMacOS()
    try exportLinux()
    try exportIOS()
    try exportAndroid()
    print("Exported icons to \(brand.path)")
} catch {
    FileHandle.standardError.write(Data("export-icons: \(error)\n".utf8))
    exit(1)
}
