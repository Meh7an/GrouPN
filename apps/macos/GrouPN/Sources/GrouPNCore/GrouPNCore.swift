import Foundation

/// The product name, in the one place the macOS app keeps it ("GrouPN" may change). Strings
/// that show it take it from here.
public enum ProductInfo {
    public static let name = "GrouPN"

    /// The app's bundle identifier, also its notification and defaults domain.
    public static let bundleIdentifier = "groupn.app"

    /// The app's version from its bundle; "dev" for a build run outside `GrouPN.app`.
    public static var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "dev"
    }

    /// The app as the diagnostics report's header names it: "GrouPN for macOS 0.1.0".
    public static var client: String {
        "\(name) for macOS \(version)"
    }
}

/// Waits for a duration, as `Task.sleep(for:)` does, and throws `CancellationError` when the
/// task is cancelled. Tests pass their own, so retries and notices need no real time.
public typealias Delay = @Sendable (Duration) async throws -> Void

public let realDelay: Delay = { duration in
    try await Task.sleep(for: duration)
}

/// The system pasteboard.
@MainActor
public protocol Clipboard {
    func setText(_ text: String)
}

/// Asks the user for a file to read, such as a rules file.
@MainActor
public protocol FilePicker {
    /// Returns the file, or nil when the user cancelled.
    func pick() async -> PickedFile?
}

/// How saving an exported file ended.
public enum SaveResult: Sendable {
    case saved
    case cancelled
    /// A file of that name is in the folder already; nothing was written.
    case exists
    case failed
}

/// Saves files the agent exported where the user picks: one file (a node's bundle, the rules
/// file) through a save panel that asks before replacing a file, or a phone's several profiles
/// into a folder.
@MainActor
public protocol FileSaver {
    /// Writes the file; the panel suggests its name.
    func save(_ file: ExportedFile) async -> SaveResult

    /// Writes each file under its own name, with any folder part dropped, into a folder the
    /// user picks. Nothing is written when any file would replace one.
    func saveIntoFolder(_ files: [ExportedFile]) async -> SaveResult
}

/// A file the user picked or dropped.
public struct PickedFile: Sendable, Equatable {
    /// The file name, without its folder.
    public var name: String
    /// The bytes read, at most the reader's limit plus one (`FirstRunModel.maxBundleBytes`,
    /// `RulesModel.maxFileBytes`) so a larger file shows as too large; nil when the file could
    /// not be read.
    public var content: Data?

    public init(name: String, content: Data?) {
        self.name = name
        self.content = content
    }

    /// Reads at most `limit` bytes of a file, so a huge file is never read whole.
    public static func read(_ url: URL, limit: Int) -> PickedFile {
        let name = url.lastPathComponent
        guard let handle = try? FileHandle(forReadingFrom: url) else {
            return PickedFile(name: name, content: nil)
        }
        defer { try? handle.close() }
        do {
            // nil means the file is empty.
            let content = try handle.read(upToCount: limit) ?? Data()
            return PickedFile(name: name, content: content)
        } catch {
            return PickedFile(name: name, content: nil)
        }
    }
}
