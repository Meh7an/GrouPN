import AgentContract
import Foundation
import Observation

/// The three rules the row's menu offers.
public enum AdapterChoice: Sendable, CaseIterable, Identifiable {
    case automatic
    case preferred
    case never

    public var id: Self { self }

    public var label: String {
        switch self {
        case .automatic: Strings.adapterAutomatic
        case .preferred: Strings.adapterPreferred
        case .never: Strings.adapterNever
        }
    }
}

/// A rule change or a move that finished: the row whose menu gets the focus back, and what
/// VoiceOver says, "Wi-Fi: Preferred, 1st"; empty after a failure, whose error says why.
public struct AdapterChange: Sendable, Equatable {
    public var id: String
    public var text: String
    /// Counts the changes, so the same change twice is two.
    public var serial: Int
}

/// One adapter on the Network Adapters page.
public struct AdapterRow: Sendable, Equatable, Identifiable {
    public var id: String
    /// "Wi-Fi", or the agent's name for an adapter macOS gives none.
    public var name: String
    /// "en0 · Preferred, 1st": the BSD name under a friendly one, then the rule.
    public var ruleLine: String
    /// "In use: tunnel and direct traffic", "Skipped: Tailscale…".
    public var stateLine: String
    public var kind: AdapterKind?
    public var isPresent: Bool
    public var isInUse: Bool
    public var choice: AdapterChoice
    public var canMoveUp: Bool
    public var canMoveDown: Bool
    /// The row as VoiceOver says it.
    public var accessibleName: String

    public var isPreferred: Bool { choice == .preferred }

    /// The row's menu: "Rule for Wi-Fi".
    public var menuName: String { Strings.adapterRuleFor(name) }

    /// The SF Symbol for the adapter's kind.
    public var symbol: String {
        switch kind {
        case .wired?: "cable.connector"
        case .wireless?: "wifi"
        case .tunnel?: "lock.shield"
        case .virtual?: "square.stack.3d.up"
        case .loopback?: "arrow.triangle.2.circlepath"
        default: "network"
        }
    }
}

/// The Network Adapters page: the adapters in the order the agent tries them, each with its
/// rule, what it carries or why it is skipped, and the ones a rule names that are not here. A
/// rule changes from the row's menu; preferred adapters move up and down, written as priorities
/// 10, 20, 30. The page shows the agent's status as it comes, never a change ahead of it.
@MainActor
@Observable
public final class AdaptersModel {
    /// The step between preferred adapters' priorities.
    public static let priorityStep: UInt32 = 10

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let names: AdapterNames

    private var adapters: [AdapterStatus] = []
    private var enforcement = AdapterEnforcement.unspecified

    /// A change is on its way: the menus are off.
    public private(set) var isBusy = false
    /// Why the last change failed; nil after one that worked.
    public private(set) var error: String?
    /// The last change that finished, for focus and VoiceOver.
    public private(set) var changed: AdapterChange?

    public init(gateway: any AgentGateway, names: AdapterNames) {
        self.gateway = gateway
        self.names = names
    }

    public var intro: String { Strings.adaptersIntro }

    public var emptyTitle: String { Strings.adaptersEmptyTitle }

    public var emptyBody: String { Strings.adaptersEmptyBody }

    /// How far the rules apply on this device.
    public var enforcementNote: String {
        AdapterText.pageEnforcement(enforcement)
    }

    /// The rules are saved only: the note shows as a warning.
    public var isNotApplied: Bool {
        enforcement != .exact && enforcement != .bestEffort
    }

    public var rows: [AdapterRow] {
        let preferred = preferredIds()
        return adapters.map { adapter in
            let kind = AdapterText.kindOf(adapter)
            let place = preferred.firstIndex(of: adapter.id)
            let name = AdapterText.title(of: adapter, names)
            let rule = AdapterText.ruleLine(kind, place: (place ?? 0) + 1)
            let ruleLine = [AdapterText.systemName(of: adapter, names), rule]
                .compactMap { $0 }
                .joined(separator: Strings.lineSeparator)
            let state = AdapterText.stateLine(adapter)
            return AdapterRow(
                id: adapter.id,
                name: name,
                ruleLine: ruleLine,
                stateLine: state,
                kind: adapter.hasKind ? adapter.kind : nil,
                isPresent: adapter.present,
                isInUse: adapter.carriesTunnel || adapter.carriesDirect,
                choice: kind == .prefer ? .preferred : kind == .never ? .never : .automatic,
                canMoveUp: (place ?? 0) > 0,
                canMoveDown: place.map { $0 < preferred.count - 1 } ?? false,
                accessibleName: [name, ruleLine, state].joined(separator: Strings.nameSeparator)
            )
        }
    }

    /// The agent lists no adapter: "No Adapters Found".
    public var isEmpty: Bool {
        adapters.isEmpty
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        adapters = status.adapters
        enforcement = status.adapterEnforcement
    }

    /// The row's menu picked a rule; picking the one it has changes nothing. A new preferred
    /// adapter goes last among them; a missing adapter set to automatic leaves the list, so
    /// the focus goes to the row after it.
    public func setRule(_ row: AdapterRow, _ choice: AdapterChoice) async {
        guard row.choice != choice, !isBusy else { return }
        let place = preferredIds().count + 1
        let ids = adapters.map(\.id)
        let (rule, kind): (AdapterRule?, AdapterRuleKind) =
            switch choice {
            case .automatic: (nil, .automatic)
            case .never: (Self.never(), .never)
            case .preferred: (Self.prefer(nextPriority()), .prefer)
            }
        guard await change([(row.id, rule)]) else {
            finish(row.id, "")
            return
        }
        if choice == .automatic && !row.isPresent, let at = ids.firstIndex(of: row.id) {
            let next = ids.indices.contains(at + 1) ? ids[at + 1] : ids[max(at - 1, 0)]
            finish(next, Strings.adapterGone(row.name))
        } else {
            finish(row.id, Strings.adapterMoved(row.name, AdapterText.ruleLine(kind, place: place)))
        }
    }

    public func moveUp(_ row: AdapterRow) async {
        await move(row, by: -1)
    }

    public func moveDown(_ row: AdapterRow) async {
        await move(row, by: 1)
    }

    /// Swaps a preferred adapter with its preferred neighbour, then writes 10, 20, 30 for every
    /// preferred adapter whose priority changes: one or two calls once they are numbered so.
    private func move(_ row: AdapterRow, by step: Int) async {
        guard !isBusy else { return }
        var order = preferredIds()
        guard let at = order.firstIndex(of: row.id) else { return }
        let to = at + step
        guard order.indices.contains(to) else { return }
        order.swapAt(at, to)
        let current = Dictionary(
            adapters.filter { AdapterText.kindOf($0) == .prefer }.map { ($0.id, $0.rule.priority) },
            uniquingKeysWith: { first, _ in first }
        )
        let writes: [(String, AdapterRule?)] = order.enumerated().compactMap { index, id in
            let priority = UInt32(index + 1) * Self.priorityStep
            return current[id] == priority ? nil : (id, Self.prefer(priority))
        }
        let worked = await change(writes)
        finish(
            row.id,
            worked ? Strings.adapterMoved(row.name, AdapterText.ruleLine(.prefer, place: to + 1)) : ""
        )
    }

    /// Hands the focus back to a row's menu, which was off while the change was on its way.
    private func finish(_ id: String, _ text: String) {
        changed = AdapterChange(id: id, text: text, serial: (changed?.serial ?? 0) + 1)
    }

    /// Sends the changes in order, stopping at the first refusal; nil clears a rule. The rows
    /// follow the agent's next status, so a change that stopped halfway shows as it stands.
    private func change(_ changes: [(id: String, rule: AdapterRule?)]) async -> Bool {
        isBusy = true
        error = nil
        defer { isBusy = false }
        do {
            for (id, rule) in changes {
                let refusal: ResponseError?
                if let rule {
                    let response = try await gateway.setAdapterRule(id: id, rule: rule)
                    refusal = if case .error(let error)? = response.result { error } else { nil }
                } else {
                    let response = try await gateway.clearAdapterRule(id: id)
                    refusal = if case .error(let error)? = response.result { error } else { nil }
                }
                if let refusal {
                    error = Names.describe(refusal)
                    return false
                }
            }
            return true
        } catch {
            self.error = Names.describe(error)
            return false
        }
    }

    /// A priority after every preferred adapter's, so a new one goes last.
    private func nextPriority() -> UInt32 {
        let highest = adapters.filter { AdapterText.kindOf($0) == .prefer }
            .map(\.rule.priority)
            .max() ?? 0
        return min(highest + Self.priorityStep, UInt32(UInt16.max))
    }

    private func preferredIds() -> [String] {
        adapters.filter { AdapterText.kindOf($0) == .prefer }.map(\.id)
    }

    private static func prefer(_ priority: UInt32) -> AdapterRule {
        .with {
            $0.kind = .prefer
            $0.priority = priority
        }
    }

    private static func never() -> AdapterRule {
        .with { $0.kind = .never }
    }
}
