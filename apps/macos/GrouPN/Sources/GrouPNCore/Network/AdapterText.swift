import AgentContract
import Foundation

/// Status's Network row, read from the agent's adapters.
public struct NetworkSummary: Sendable, Equatable {
    /// The adapter that carries the tunnel, else the one for direct traffic.
    public var name: String
    /// "Carries the tunnel and direct traffic".
    public var detail: String
    /// "Ethernet is preferred, but the server did not answer through it".
    public var warning: String?
    /// No adapter can carry anything: the row reads as an error.
    public var isDown: Bool
    /// How far the rules apply here; nil where they apply exactly.
    public var enforcement: String?
    /// "2 apps have their own adapters", in every state.
    public var apps: String?

    /// The row's value as VoiceOver says it, after the row's "Network" caption.
    public var accessibleName: String {
        ([name, detail] + [warning, enforcement, apps].compactMap { $0 })
            .filter { !$0.isEmpty }
            .joined(separator: Strings.nameSeparator)
    }

    /// What VoiceOver says as the row turns down or warns; empty while it does neither.
    public var alert: String {
        isDown ? name : warning ?? ""
    }
}

/// The names macOS shows for its network interfaces in System Settings, by BSD name: "en0" is
/// "Wi-Fi". The agent names adapters by BSD name; the app looks the friendly name up itself.
@MainActor
public final class AdapterNames {
    public typealias Load = @MainActor () -> [String: String]

    /// A name not found is looked up again at most this often: an adapter plugged in later.
    static let reloadAfter: TimeInterval = 10

    private let load: Load
    private let now: () -> Date
    private var names: [String: String]
    private var loadedAt: Date

    public init(load: @escaping Load = { [:] }, now: @escaping () -> Date = Date.init) {
        self.load = load
        self.now = now
        names = load()
        loadedAt = now()
    }

    /// The name macOS shows for `bsdName`; nil for one it gives no name, such as a tunnel.
    public func displayName(_ bsdName: String) -> String? {
        if let name = names[bsdName] {
            return name
        }
        guard now().timeIntervalSince(loadedAt) >= Self.reloadAfter else { return nil }
        names = load()
        loadedAt = now()
        return names[bsdName]
    }
}

/// The wording of adapters, their rules and why one is skipped, as the Windows app's
/// `AdapterText`, plus macOS's friendly names.
@MainActor
public enum AdapterText {
    /// The Network row without its line on apps; nil while the agent lists no adapter, which hides
    /// it.
    public static func summarize(
        _ adapters: [AdapterStatus],
        _ enforcement: AdapterEnforcement,
        names: AdapterNames
    ) -> NetworkSummary? {
        guard !adapters.isEmpty else { return nil }
        let tunnel = adapters.first(where: \.carriesTunnel)
        let direct = adapters.first(where: \.carriesDirect)
        let line = statusEnforcement(enforcement)
        guard let carrier = tunnel ?? direct else {
            if let ready = adapters.first(where: { $0.present && $0.usable && !$0.hasSkipped }) {
                return NetworkSummary(
                    name: title(of: ready, names),
                    detail: Strings.networkReady,
                    warning: nil,
                    isDown: false,
                    enforcement: line
                )
            }
            return NetworkSummary(
                name: Strings.networkNone,
                detail: "",
                warning: nil,
                isDown: true,
                enforcement: line
            )
        }
        let detail: String =
            switch (tunnel, direct) {
            case let (tunnel?, direct?) where tunnel.id == direct.id: Strings.networkCarriesBoth
            case let (tunnel?, direct?):
                Strings.networkSplit(title(of: tunnel, names), title(of: direct, names))
            case (.some, nil): Strings.networkCarriesTunnel
            default: Strings.networkCarriesDirect
            }
        return NetworkSummary(
            name: title(of: carrier, names),
            detail: detail,
            warning: warning(adapters, names),
            isDown: false,
            enforcement: line
        )
    }

    /// The first preferred adapter when it is skipped and does not carry the tunnel, with why;
    /// nil when the adapter GrouPN prefers is the one in use.
    public static func warning(_ adapters: [AdapterStatus], _ names: AdapterNames) -> String? {
        guard
            let preferred = adapters.first(where: { $0.present && $0.rule.kind == .prefer }),
            !preferred.carriesTunnel, preferred.hasSkipped
        else { return nil }
        let why =
            switch preferred.skipped {
            case .failing: Strings.preferredFailing
            case .linkDown: Strings.preferredLinkDown
            case .noAddress: Strings.preferredNoAddress
            case .noDefaultRoute: Strings.preferredNoRoute
            default: Strings.preferredUnusable
            }
        return Strings.networkPreferredSkipped(title(of: preferred, names), why)
    }

    /// The Network row's last line; nil where the rules apply exactly.
    public static func statusEnforcement(_ enforcement: AdapterEnforcement) -> String? {
        switch enforcement {
        case .exact: nil
        case .bestEffort: Strings.adapterRulesBestEffortShort
        default: Strings.adapterRulesNotYetShort
        }
    }

    /// The adapters page's note on how far the rules apply here.
    public static func pageEnforcement(_ enforcement: AdapterEnforcement) -> String {
        switch enforcement {
        case .exact: Strings.adapterRulesExact
        case .bestEffort: Strings.adapterRulesBestEffort
        default: Strings.adapterRulesNotYet
        }
    }

    /// The name to show: macOS's own ("Wi-Fi"), else the agent's ("utun5"); one a rule names
    /// that is not here has only its id.
    public static func title(of adapter: AdapterStatus, _ names: AdapterNames) -> String {
        if adapter.name.isEmpty {
            return adapter.id
        }
        return names.displayName(adapter.name) ?? adapter.name
    }

    /// The BSD name under a friendly one ("en0"); nil when the title is the BSD name already.
    public static func systemName(of adapter: AdapterStatus, _ names: AdapterNames) -> String? {
        guard !adapter.name.isEmpty, title(of: adapter, names) != adapter.name else { return nil }
        return adapter.name
    }

    public static func kindOf(_ adapter: AdapterStatus) -> AdapterRuleKind {
        switch adapter.rule.kind {
        case .prefer, .never: adapter.rule.kind
        default: .automatic
        }
    }

    /// "Preferred, 1st", "Automatic" or "Never"; the place counts from 1.
    public static func ruleLine(_ kind: AdapterRuleKind, place: Int) -> String {
        switch kind {
        case .prefer: Strings.adapterPreferredPlace(ordinal(place))
        case .never: Strings.adapterNever
        default: Strings.adapterAutomatic
        }
    }

    /// "In use: tunnel and direct traffic", "Ready", "Skipped: …", "Not connected now".
    public static func stateLine(_ adapter: AdapterStatus) -> String {
        if !adapter.present {
            return Strings.adapterAbsent
        }
        if adapter.carriesTunnel && adapter.carriesDirect {
            return Strings.adapterInUseBoth
        }
        if adapter.carriesTunnel {
            return Strings.adapterInUseTunnel
        }
        if adapter.carriesDirect {
            return Strings.adapterInUseDirect
        }
        return adapter.hasSkipped ? skipLine(adapter.skipped) : Strings.adapterReady
    }

    public static func skipLine(_ skip: AdapterSkip) -> String {
        switch skip {
        case .linkDown: Strings.skippedLinkDown
        case .noAddress: Strings.skippedNoAddress
        case .noDefaultRoute: Strings.skippedNoRoute
        case .loopback: Strings.skippedLoopback
        case .groupnTunnel: Strings.skippedOwnTunnel
        case .tailscale: Strings.skippedTailscale
        case .vpn: Strings.skippedVpn
        case .virtual: Strings.skippedVirtual
        case .never: Strings.skippedNever
        case .failing: Strings.skippedFailing
        default: Strings.skippedOther
        }
    }

    /// "1st", "2nd", "3rd", "4th", "11th", "21st".
    public static func ordinal(_ place: Int) -> String {
        let teen = (11...13).contains(place % 100)
        let suffix =
            switch place % 10 {
            case 1 where !teen: "st"
            case 2 where !teen: "nd"
            case 3 where !teen: "rd"
            default: "th"
            }
        return "\(place)\(suffix)"
    }
}
