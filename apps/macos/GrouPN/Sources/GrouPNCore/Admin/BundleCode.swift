import AgentContract
import Foundation

/// A GrouPN phone's bundle as a QR code, ready to draw: `size` rows of `size` modules, true for
/// dark. The agent makes it; the app only draws it, with a light margin of `quietZone` modules.
public struct BundleCode: Sendable, Identifiable {
    public static let quietZone = 4
    public static let shownFor = Duration.seconds(120)

    public let id = UUID()
    public let name: String
    public let size: Int
    public let modules: [Bool]

    /// Nil when the agent's code is not a square of 0 and 1 bytes.
    init?(name: String, qr: Groupn_Agent_V1_QrCode) {
        let size = Int(qr.size)
        guard size > 0, qr.modules.count == size * size, qr.modules.allSatisfy({ $0 <= 1 }) else {
            return nil
        }
        self.name = name
        self.size = size
        self.modules = qr.modules.map { $0 == 1 }
    }

    public func isDark(row: Int, column: Int) -> Bool {
        modules[row * size + column]
    }

    public var title: String {
        Strings.adminCodeTitle(name)
    }
}
