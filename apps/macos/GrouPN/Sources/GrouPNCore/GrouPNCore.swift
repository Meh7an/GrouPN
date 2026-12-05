import Foundation

/// The product name, in the one place the macOS app keeps it ("GrouPN" may change). Strings
/// that show it take it from here.
public enum ProductInfo {
    public static let name = "GrouPN"

    /// The app's bundle identifier, also its notification and defaults domain.
    public static let bundleIdentifier = "groupn.app"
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

/// A file the user picked or dropped.
public struct PickedFile: Sendable, Equatable {
    /// The file name, without its folder.
    public var name: String
    /// The bytes read, at most `FirstRunModel.maxBundleBytes` plus one so a larger file shows as
    /// too large; nil when the file could not be read.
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
