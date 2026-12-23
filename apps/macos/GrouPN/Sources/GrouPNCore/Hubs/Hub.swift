import AgentContract
import Foundation

/// A hub this device has joined. The agent calls it a profile; in the app a profile is LAN,
/// Internet or Full.
public typealias HubStatus = Groupn_Agent_V1_ProfileStatus

/// How far a hub is, as its row says it.
public enum HubState: Sendable, Equatable {
    case off
    case connecting
    case connected
    case reconnecting
    case unreachable

    init(_ hub: HubStatus) {
        self =
            switch hub.connection.state {
            case .off, nil: .off
            case .connecting: .connecting
            case .connected: .connected
            case .reconnecting: .reconnecting
            case .down: .unreachable
            }
    }

    var text: String {
        switch self {
        case .off: Strings.hubOff
        case .connecting: Strings.hubConnecting
        case .connected: Strings.hubConnected
        case .reconnecting: Strings.hubReconnecting
        case .unreachable: Strings.hubUnreachable
        }
    }

    /// What VoiceOver says when `hub` gets here.
    func announcement(_ hub: String) -> String {
        switch self {
        case .off: Strings.hubNowOff(hub)
        case .connecting: Strings.hubNowConnecting(hub)
        case .connected: Strings.hubNowConnected(hub)
        case .reconnecting: Strings.hubNowReconnecting(hub)
        case .unreachable: Strings.hubUnreachable(hub)
        }
    }
}

/// What the hub a rule names does for the rule now.
enum RuleHub: Sendable, Equatable {
    /// The rule goes through the hub of this name.
    case through(String)
    /// The hub is off and still carries the rule, without joining its LAN.
    case offButUsed(String)
    /// The hub can't be reached, so the rule is skipped.
    case skipped(String)
    /// The hub is no longer on this device, so the rule does nothing.
    case removed

    /// What the hub `id` does for a rule that names it, from the status's `hubs`.
    init(_ hubs: [HubStatus], _ id: String) {
        guard let hub = hubs.first(where: { $0.id == id }) else {
            self = .removed
            return
        }
        self =
            switch HubState(hub) {
            case .connecting: .through(hub.name)
            case .unreachable: .skipped(hub.name)
            case _ where hub.hasExitUp && !hub.exitUp: .skipped(hub.name)
            case .off: .offButUsed(hub.name)
            case .connected, .reconnecting: .through(hub.name)
            }
    }
}

extension AgentStatus {
    /// The hubs in the order every list of them has: by slot, which a hub keeps. The status
    /// itself lists the selected one first.
    var hubs: [HubStatus] {
        profiles.sorted { $0.slot < $1.slot }
    }

    var selectedHub: HubStatus? {
        profiles.first(where: \.selected)
    }

    /// The selected hub's name, which the views show where there are several; nil with one, so
    /// that they look as they did before there were several.
    var namedHub: String? {
        profiles.count > 1 ? selectedHub?.name : nil
    }
}

extension [HubStatus] {
    /// How many are connected.
    var connectedCount: Int {
        filter { HubState($0) == .connected }.count
    }
}

/// Hub names as the agent takes them: one DNS label, typed in either case.
public enum HubNames {
    static let maxLength = 63

    /// What is wrong with `input`, with a name that would do where one can be made from it; nil
    /// for a name the agent takes.
    public static func problem(_ input: String) -> String? {
        let name = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if name.isEmpty {
            return Strings.hubNameEmpty
        }
        if isValid(name) {
            return nil
        }
        let problem =
            if name.contains(where: \.isWhitespace) {
                Strings.hubNameSpaces
            } else if !name.unicodeScalars.allSatisfy({ isAlphanumeric($0) || $0 == "-" }) {
                Strings.hubNameLetters
            } else if name.utf8.count > maxLength {
                Strings.hubNameTooLong(maxLength)
            } else {
                Strings.hubNameHyphen
            }
        return suggestion(name).map { Strings.hubNameTry(problem, $0) } ?? problem
    }

    private static func isValid(_ name: String) -> Bool {
        (1...maxLength).contains(name.utf8.count)
            && name.unicodeScalars.allSatisfy { isAlphanumeric($0) || $0 == "-" }
            && !name.hasPrefix("-") && !name.hasSuffix("-")
    }

    /// `input` with every run of other characters as one hyphen.
    private static func suggestion(_ input: String) -> String? {
        let words = input.unicodeScalars.split { !isAlphanumeric($0) }.map(String.init)
        var name = String(words.joined(separator: "-").lowercased().prefix(maxLength))
        while name.hasSuffix("-") {
            name.removeLast()
        }
        return isValid(name) ? name : nil
    }

    private static func isAlphanumeric(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar {
        case "a"..."z", "A"..."Z", "0"..."9": true
        default: false
        }
    }
}
