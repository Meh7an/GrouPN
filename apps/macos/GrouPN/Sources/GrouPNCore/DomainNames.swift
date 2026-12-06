import Foundation

/// Domain names as the server and agent keep them: lowercase ASCII labels of 1 to 63 letters,
/// digits or hyphens, no hyphen at either end, at most 253 characters, and a last label that is
/// not all digits. A trailing dot is dropped.
public enum DomainNames {
    static let maxLength = 253
    static let maxLabelLength = 63

    /// The name as the server keeps it; nil when it is not a domain name.
    public static func normalize(_ input: String) -> String? {
        var text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.hasSuffix(".") {
            text.removeLast()
        }
        text = text.lowercased()
        guard text.allSatisfy(\.isASCII), (1...maxLength).contains(text.utf8.count) else {
            return nil
        }
        let labels = text.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.allSatisfy(isLabel), let last = labels.last,
            !last.allSatisfy(\.isASCIIDigit)
        else {
            return nil
        }
        return text
    }

    /// An IPv4 address or a domain name, as a CDN edge; nil when it is neither. A host made
    /// only of digits and dots is an address, written in its plain dotted form.
    public static func normalizeHost(_ input: String) -> String? {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, text.allSatisfy({ $0.isASCIIDigit || $0 == "." }) else {
            return normalize(text)
        }
        return RuleText.address(text) != nil ? text : nil
    }

    private static func isLabel(_ label: Substring) -> Bool {
        (1...maxLabelLength).contains(label.utf8.count)
            && label.allSatisfy { $0.isASCIIDigit || $0 == "-" || ("a"..."z").contains($0) }
            && label.first != "-" && label.last != "-"
    }
}
