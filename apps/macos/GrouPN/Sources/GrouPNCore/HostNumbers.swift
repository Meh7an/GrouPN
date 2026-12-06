import Foundation

/// Host numbers on the overlay (10.66.0.2 to 10.66.0.254) as the address fields take them.
public enum HostNumbers {
    /// How many free numbers a field suggests at once.
    public static let maxSuggestions = 8

    public static let min: UInt32 = 2
    public static let max: UInt32 = 254

    /// Reads a typed number: digits only, `min` to `max`.
    public static func parse(_ text: String) -> UInt32? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.allSatisfy(\.isASCIIDigit),
            let host = UInt32(trimmed), (min...max).contains(host)
        else {
            return nil
        }
        return host
    }

    /// Free numbers that start with what is typed, in the order given.
    public static func suggest(_ free: [UInt32], _ text: String) -> [String] {
        let typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return Array(
            free.lazy
                .map(String.init)
                .filter { $0.hasPrefix(typed) && $0 != typed }
                .prefix(maxSuggestions)
        )
    }
}

extension Character {
    var isASCIIDigit: Bool {
        ("0"..."9").contains(self)
    }
}
