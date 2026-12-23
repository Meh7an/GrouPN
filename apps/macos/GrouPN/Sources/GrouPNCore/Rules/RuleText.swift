import AgentContract
import Foundation

/// A rule read from the add form, or why the text is not one.
public struct ParsedRule: Sendable, Equatable {
    /// The rule as the agent stores it; nil when the text is not valid.
    public var rule: RoutingRule?
    /// Why the text is not valid; nil when it is.
    public var error: String?

    static func valid(_ rule: RoutingRule) -> ParsedRule {
        ParsedRule(rule: rule, error: nil)
    }

    static func invalid(_ error: String) -> ParsedRule {
        ParsedRule(rule: nil, error: error)
    }
}

/// A rule with the list it is in.
public struct ListedRule: Sendable, Equatable {
    /// The rule without its hub: the target alone says which rule it is, and a request that
    /// names a rule leaves the hub out.
    public var rule: RoutingRule
    public var list: RuleList
    /// The id of the hub an always rule goes through; nil for the selected one.
    public var via: String?

    init(_ rule: RoutingRule, _ list: RuleList) {
        self.rule = rule
        self.rule.clearProfile()
        self.list = list
        via = rule.hasProfile ? rule.profile : nil
    }
}

/// Reads rules the way the agent does (shared's `RoutingRule::parse`), so a form can say what is
/// wrong before anything is sent, and orders them the way the router decides (overlay-core's
/// `most_specific_first`): domains before addresses, a longer domain before its parents, an
/// exact domain before a suffix of the same name, a longer prefix first, ports last.
public enum RuleText {
    static let addressBits = 32

    /// Parses a domain, an IPv4 address, an IPv4 range or ports. `match` applies to domains
    /// only. A /32 range is the address itself, as the agent stores it.
    public static func parse(_ text: String, _ match: DomainMatch) -> ParsedRule {
        let input = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if input.isEmpty {
            return .invalid(Strings.ruleValueEmpty)
        }
        if looksLikePorts(input) {
            guard let ports = Ports(input) else {
                return .invalid(Strings.rulePortsInvalid(input))
            }
            return .valid(.with { $0.port = ports.text })
        }
        if input.contains("/") {
            return parseRange(input)
        }
        if looksLikeAddress(input) {
            guard let address = address(input) else {
                return .invalid(Strings.ruleAddressInvalid(input))
            }
            return .valid(.with { $0.ip = format(address) })
        }
        return parseDomain(input, match)
    }

    /// Whether the text is an address, a range or ports rather than a domain. No domain has a
    /// slash.
    public static func looksLikeAddress(_ text: String) -> Bool {
        let input = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return input.contains("/")
            || (!input.isEmpty && input.allSatisfy { $0.isASCIIDigit || $0 == "." })
    }

    /// Whether the text is written as ports, so that the form says what port rules cover.
    public static func looksLikePorts(_ text: String) -> Bool {
        let input = text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return Ports.protocols.contains { input.hasPrefix($0 + "/") }
    }

    /// The rule's value as the lists show it: a name, an address, a range or ports.
    public static func value(of rule: RoutingRule) -> String {
        switch rule.rule {
        case .domain(let value), .domainSuffix(let value), .ip(let value), .cidr(let value),
            .port(let value):
            value
        case .app(let app):
            "app:" + app.id
        case nil:
            ""
        }
    }

    /// How the rule matches, as a row's line says it: "And subdomains".
    static func kind(of rule: RoutingRule) -> String {
        switch rule.rule {
        case .domain: Strings.ruleKindDomain
        case .domainSuffix: Strings.ruleKindSuffix
        case .ip: Strings.ruleKindAddress
        case .app: Strings.ruleKindApp
        case .port: Strings.ruleKindPorts
        case .cidr, nil: Strings.ruleKindRange
        }
    }

    /// The form's Match choice for a rule: exact for a domain-only rule.
    public static func match(of rule: RoutingRule) -> DomainMatch {
        if case .domain = rule.rule {
            return .exact
        }
        return .withSubdomains
    }

    public static func isDomain(_ rule: RoutingRule) -> Bool {
        switch rule.rule {
        case .domain, .domainSuffix: true
        case .ip, .cidr, .app, .port, nil: false
        }
    }

    public static func isApp(_ rule: RoutingRule) -> Bool {
        if case .app = rule.rule {
            return true
        }
        return false
    }

    /// The list's name: "Always via VPN".
    public static func listName(_ list: RuleList) -> String {
        list == .never ? Strings.listNever : Strings.listAlways
    }

    public static func other(_ list: RuleList) -> RuleList {
        list == .never ? .always : .never
    }

    /// Both lists, most specific first; rules of equal rank keep the lists' order, always first,
    /// as the router walks them.
    public static func mostSpecificFirst(_ lists: RuleLists) -> [ListedRule] {
        let listed =
            lists.always.map { ListedRule($0, .always) }
            + lists.never.map { ListedRule($0, .never) }
        // Swift's sort is stable, so equal ranks keep the order above.
        return listed.sorted { first, second in
            // Applications decide before every domain and address rule.
            let firstApp = isApp(first.rule)
            if firstApp != isApp(second.rule) {
                return firstApp
            }
            let firstDomain = isDomain(first.rule)
            if firstDomain != isDomain(second.rule) {
                return firstDomain
            }
            return specificity(first.rule) > specificity(second.rule)
        }
    }

    /// Whether `rule` wins over `broader` where they overlap: it matches only inside what
    /// `broader` matches, and is more specific.
    public static func overrides(_ rule: RoutingRule, _ broader: RoutingRule) -> Bool {
        guard isDomain(rule) == isDomain(broader), specificity(rule) > specificity(broader) else {
            return false
        }
        if isDomain(rule) {
            // An exact rule matches one name, so nothing narrower sits inside it.
            guard case .domainSuffix(let parent) = broader.rule else { return false }
            let name = value(of: rule)
            return name == parent || name.hasSuffix("." + parent)
        }
        if case .port(let inner)? = rule.rule {
            guard case .port(let outer)? = broader.rule, let inner = Ports(inner),
                let outer = Ports(outer)
            else {
                return false
            }
            return inner.proto == outer.proto && outer.first <= inner.first
                && inner.last <= outer.last
        }
        guard let inner = network(of: rule), let outer = network(of: broader) else {
            return false
        }
        return inner.address & mask(outer.prefix) == outer.address
    }

    private static func specificity(_ rule: RoutingRule) -> Int {
        switch rule.rule {
        case .domain(let name): labels(name) * 2 + 1
        case .domainSuffix(let name): labels(name) * 2
        case .cidr: network(of: rule)?.prefix ?? 0
        case .app: 0
        // Ports decide after every address, the narrower range first.
        case .port(let text): Ports(text).map { Int($0.first) - Int($0.last) - 1 } ?? -1
        case .ip, nil: addressBits
        }
    }

    /// A port rule's value: "tcp/443" or "udp/50000-65535".
    private struct Ports {
        static let protocols = ["tcp", "udp"]

        let proto: String
        let first: UInt16
        let last: UInt16

        init?(_ text: String) {
            let parts = text.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: false)
            guard parts.count == 2, Self.protocols.contains(parts[0].lowercased()) else {
                return nil
            }
            let ends = parts[1]
                .split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
                .map(Self.port)
            guard let first = ends[0], let last = ends[ends.count - 1], first <= last else {
                return nil
            }
            proto = parts[0].lowercased()
            self.first = first
            self.last = last
        }

        /// As the agent stores it: one port stands alone.
        var text: String {
            first == last ? "\(proto)/\(first)" : "\(proto)/\(first)-\(last)"
        }

        private static func port(_ text: Substring) -> UInt16? {
            guard !text.isEmpty, text.allSatisfy(\.isASCIIDigit), let port = UInt16(text) else {
                return nil
            }
            return port == 0 ? nil : port
        }
    }

    private static func labels(_ name: String) -> Int {
        name.split(separator: ".", omittingEmptySubsequences: false).count
    }

    private static func network(of rule: RoutingRule) -> (address: UInt32, prefix: Int)? {
        switch rule.rule {
        case .ip(let text):
            return address(text).map { ($0, addressBits) }
        case .cidr(let text):
            let parts = text.split(separator: "/", omittingEmptySubsequences: false)
            guard parts.count == 2, let address = address(String(parts[0])),
                let prefix = decimal(parts[1])
            else {
                return nil
            }
            return (address, Int(prefix))
        case .domain, .domainSuffix, .app, .port, nil:
            return nil
        }
    }

    private static func parseRange(_ input: String) -> ParsedRule {
        let parts = input.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: false)
        let prefixText = parts[1]
        let plainDecimal =
            (1...2).contains(prefixText.count) && prefixText.allSatisfy(\.isASCIIDigit)
            && (prefixText == "0" || prefixText.first != "0")
        guard let address = address(String(parts[0])), plainDecimal,
            let prefix = decimal(prefixText).map(Int.init), prefix <= addressBits
        else {
            return .invalid(Strings.ruleRangeInvalid(input))
        }
        if prefix == 0 {
            return .invalid(Strings.ruleZeroPrefix)
        }
        let network = address & mask(prefix)
        if network != address {
            return .invalid(Strings.ruleHostBits(input, format(network, prefix)))
        }
        return prefix == addressBits
            ? .valid(.with { $0.ip = format(address) })
            : .valid(.with { $0.cidr = format(network, prefix) })
    }

    private static func parseDomain(_ input: String, _ match: DomainMatch) -> ParsedRule {
        guard let name = DomainNames.normalize(input) else {
            return .invalid(domainProblem(input))
        }
        return .valid(.with {
            if match == .exact {
                $0.domain = name
            } else {
                $0.domainSuffix = name
            }
        })
    }

    /// Why `DomainNames.normalize` refused a name, in the form's words.
    private static func domainProblem(_ input: String) -> String {
        var name = Substring(input)
        while name.hasSuffix(".") {
            name.removeLast()
        }
        if !name.allSatisfy(\.isASCII) {
            return Strings.ruleDomainNotAscii(input)
        }
        if name.utf8.count > DomainNames.maxLength {
            return Strings.ruleDomainTooLong(input, DomainNames.maxLength)
        }
        let last = name.split(separator: ".", omittingEmptySubsequences: false).last ?? ""
        return !name.isEmpty && last.allSatisfy(\.isASCIIDigit)
            ? Strings.ruleDomainNumeric(input)
            : Strings.ruleDomainInvalid(input)
    }

    /// Reads four decimal numbers from 0 to 255 with no leading zeros, as Rust's `Ipv4Addr`
    /// does; Foundation's parsers take forms the agent refuses, such as "1".
    static func address(_ text: String) -> UInt32? {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4 else { return nil }
        var address: UInt32 = 0
        for part in parts {
            guard (1...3).contains(part.count), part.allSatisfy(\.isASCIIDigit),
                part == "0" || part.first != "0", let octet = decimal(part), octet <= 255
            else {
                return nil
            }
            address = address << 8 | octet
        }
        return address
    }

    private static func decimal(_ text: Substring) -> UInt32? {
        text.allSatisfy(\.isASCIIDigit) ? UInt32(text) : nil
    }

    static func mask(_ prefix: Int) -> UInt32 {
        prefix == 0 ? 0 : UInt32.max << (addressBits - prefix)
    }

    private static func format(_ address: UInt32) -> String {
        [24, 16, 8, 0].map { String(address >> $0 & 0xFF) }.joined(separator: ".")
    }

    private static func format(_ network: UInt32, _ prefix: Int) -> String {
        "\(format(network))/\(prefix)"
    }
}
