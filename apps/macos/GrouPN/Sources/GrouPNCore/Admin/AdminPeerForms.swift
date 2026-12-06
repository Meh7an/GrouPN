import AgentContract
import Observation

/// A host number field with the server's free numbers as suggestions. A number another peer
/// holds is not refused here: the server names that peer when it refuses it.
@MainActor
@Observable
public final class HostField {
    @ObservationIgnored private let current: UInt32?
    @ObservationIgnored private var free: [UInt32] = []

    /// "10.66.0.", shown before the field.
    public let prefix: String

    public var input = "" {
        didSet {
            suggestions = HostNumbers.suggest(free, input)
            validate()
        }
    }

    /// The number to use; nil while the field is empty or not valid.
    public private(set) var host: UInt32?
    /// Why the number cannot be used; nil while it can or the field is empty.
    public internal(set) var error: String?
    public private(set) var suggestions: [String] = []

    public init(prefix: String, current: UInt32? = nil) {
        self.prefix = prefix
        self.current = current
    }

    public var isValid: Bool {
        host != nil && error == nil
    }

    /// Takes the server's free numbers; with `fillLowest`, an empty field gets the lowest one.
    public func setFree(_ free: [UInt32], fillLowest: Bool) {
        self.free = free
        if fillLowest, input.isEmpty, let lowest = free.min() {
            input = String(lowest)
        }
        suggestions = HostNumbers.suggest(free, input)
    }

    private func validate() {
        if input.trimmingCharacters(in: .whitespaces).isEmpty {
            host = nil
            error = nil
        } else if let parsed = HostNumbers.parse(input) {
            host = parsed
            error = parsed == current ? Strings.adminMoveSameAddress : nil
        } else {
            host = nil
            error = Strings.addressNotANumber
        }
    }
}

/// The Add a Peer sheet: a name, a kind, an address from the free ones and, for a node, the
/// real subnets it routes. Everything the agent would refuse as malformed is checked here
/// first.
@MainActor
@Observable
public final class AddPeerForm {
    public nonisolated static let kinds: [DeviceKind] = [.node, .app]

    private typealias Network = (address: UInt32, prefix: Int)

    private nonisolated static let maxNameLength = 63
    private nonisolated static let overlay = (address: UInt32(10 << 24 | 66 << 16), prefix: 24)

    public let host: HostField

    public var name = "" {
        didSet { nameError = Self.checkName(name) }
    }

    public internal(set) var nameError: String?

    public var kind = DeviceKind.node {
        didSet { checkSubnets() }
    }

    /// A node's subnets, separated by commas or spaces: "192.168.50.0/24".
    public var subnets = "" {
        didSet { checkSubnets() }
    }

    public private(set) var subnetsError: String?
    /// The server's refusal or a failed read of the free addresses.
    public internal(set) var error: String?
    public internal(set) var isBusy = false

    public init(prefix: String) {
        host = HostField(prefix: prefix)
    }

    public var isNode: Bool {
        kind != .app
    }

    public var canEdit: Bool {
        !isBusy
    }

    public var canAdd: Bool {
        !isBusy && !name.isEmpty && nameError == nil && host.isValid && subnetsError == nil
    }

    /// The peer to add; nil while a field is not valid.
    public func toPeer() -> Groupn_Agent_V1_Peer? {
        guard canAdd, let number = host.host else { return nil }
        return .with {
            $0.name = name
            $0.kind = isNode ? .node : .app
            $0.host.number = number
            if isNode {
                $0.subnets = Self.splitSubnets(subnets)
            }
        }
    }

    /// One DNS label: lowercase letters, digits and inner hyphens.
    public nonisolated static func checkName(_ name: String) -> String? {
        if name.isEmpty {
            return nil
        }
        let valid = name.count <= maxNameLength
            && name.allSatisfy { ("a"..."z").contains($0) || $0.isASCIIDigit || $0 == "-" }
            && !name.hasPrefix("-") && !name.hasSuffix("-")
        return valid ? nil : Strings.adminNameInvalid
    }

    /// Each subnet is a network address with its prefix, outside the overlay, listed once.
    public nonisolated static func checkSubnets(_ subnets: [String]) -> String? {
        var seen: [Network] = []
        for text in subnets {
            guard let network = parseNetwork(text) else {
                return Strings.adminSubnetInvalid(text)
            }
            if overlaps(network, overlay) {
                return Strings.adminSubnetInOverlay(text)
            }
            if seen.contains(where: { $0 == network }) {
                return Strings.adminSubnetTwice(text)
            }
            seen.append(network)
        }
        return nil
    }

    public nonisolated static func splitSubnets(_ text: String) -> [String] {
        text.split(whereSeparator: { [",", " ", ";"].contains($0) }).map(String.init)
    }

    private func checkSubnets() {
        subnetsError = isNode ? Self.checkSubnets(Self.splitSubnets(subnets)) : nil
    }

    /// A network address in plain form and a decimal prefix with no leading zero, with no host
    /// bits set, as the server reads it.
    private nonisolated static func parseNetwork(_ text: String) -> Network? {
        guard let slash = text.firstIndex(of: "/"),
            let address = RuleText.address(String(text[..<slash]))
        else {
            return nil
        }
        let prefixText = text[text.index(after: slash)...]
        guard (1...2).contains(prefixText.count), prefixText.allSatisfy(\.isASCIIDigit),
            prefixText.count == 1 || prefixText.first != "0",
            let prefix = Int(prefixText), prefix <= RuleText.addressBits,
            address & RuleText.mask(prefix) == address
        else {
            return nil
        }
        return (address, prefix)
    }

    private nonisolated static func overlaps(_ a: Network, _ b: Network) -> Bool {
        contains(a, b.address) || contains(b, a.address)
    }

    private nonisolated static func contains(_ network: Network, _ address: UInt32) -> Bool {
        address & RuleText.mask(network.prefix) == network.address
    }
}
