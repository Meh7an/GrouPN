import AgentContract
import Foundation

/// What an always rule's row says of the hub the rule goes through.
enum RowHub: Sendable, Equatable {
    /// Nothing: a never rule, or a device with one hub.
    case unsaid
    /// The rule names no hub, on a device with several.
    case selected
    case named(RuleHub)

    /// "selected hub" or "through office".
    var through: String? {
        switch self {
        case .unsaid, .named(.removed): nil
        case .selected: Strings.ruleSelectedHub
        case .named(.through(let hub)), .named(.offButUsed(let hub)), .named(.skipped(let hub)):
            Strings.ruleThrough(hub)
        }
    }

    var problem: RuleProblem? {
        switch self {
        case .unsaid, .selected, .named(.through): nil
        case .named(.offButUsed(let hub)):
            RuleProblem(text: Strings.ruleHubOff(hub), isWarning: false)
        case .named(.skipped(let hub)):
            RuleProblem(text: Strings.ruleHubSkipped(hub), isWarning: true)
        case .named(.removed): RuleProblem(text: Strings.ruleHubRemoved, isWarning: false)
        }
    }
}

/// The line under a rule whose hub does not simply carry it.
public struct RuleProblem: Sendable, Equatable {
    public var text: String
    /// The rule is skipped now: the line shows as a warning.
    public var isWarning: Bool
}

/// One rule on the Rules view, in the order the router decides.
public struct RuleRow: Sendable, Equatable, Identifiable {
    /// The rule without its hub, as every request names it.
    public var rule: RoutingRule
    public var list: RuleList
    /// The id of the hub the rule goes through; nil for the selected one.
    public var via: String?
    /// The rule as the agent takes it back: "example.com", "app:org.mozilla.firefox".
    public var value: String
    /// What the row shows: the value, or an app's name.
    public var title: String
    /// An app rule's app, when it is on this Mac, for its icon.
    public var appPath: String?
    /// The agent says it can't apply this app rule on this Mac (Safari).
    public var isNotEnforceable = false
    /// The rule tag's word: "Always" or "Never".
    public var tag: String
    /// "And subdomains · overrides example.com", then the hub where there are several.
    public var detail: String
    /// "Skipped: office can't be reached".
    public var problem: RuleProblem?
    /// The rule's hub was removed, so the rule does nothing: its tag is drawn faint.
    public var isInactive: Bool
    /// The row as a screen reader says it, the list first.
    public var accessibleName: String
    /// The row's menu button: "More options for example.com".
    public var optionsName: String
    /// "Move to Never via VPN".
    public var moveLabel: String
    /// "Remove example.com".
    public var removeLabel: String

    /// A rule is in one list only, so the rule names its row.
    public var id: RoutingRule { rule }

    public var isAlways: Bool {
        list == .always
    }

    /// An address, a range or ports, which the row sets in a monospaced face.
    public var isAddress: Bool {
        !RuleText.isDomain(rule) && !isApp
    }

    public var isApp: Bool {
        RuleText.isApp(rule)
    }

    /// The app of an app rule, by its bundle id or path; nil for any other rule.
    public var appId: String? {
        if case .app(let app)? = rule.rule { app.id } else { nil }
    }

    /// The row as a screen reader says it, with "Prefers Wi-Fi" for an app that has adapters of
    /// its own.
    public func accessibleName(prefers: String?) -> String {
        [accessibleName, prefers].compactMap { $0 }.joined(separator: Strings.nameSeparator)
    }

    /// The row for a rule; `overrides` is the rule of the other list it wins over, if any. An
    /// app rule shows its app's name, found by `apps`, and where the app is.
    @MainActor
    init(
        _ entry: ListedRule,
        overrides: RoutingRule?,
        hub: RowHub,
        apps: any AppCatalog = NoAppCatalog(),
        notEnforceable: Set<String> = []
    ) {
        let (rule, list) = (entry.rule, entry.list)
        let value = RuleText.value(of: rule)
        var title = value
        let parts: [String?]
        if case .app(let app)? = rule.rule {
            let found = apps.find(app.id)
            let blocked = notEnforceable.contains(app.id)
            title = found?.name ?? Self.fallbackName(app.id)
            appPath = found?.path
            isNotEnforceable = blocked
            let line = Strings.appRuleLine(found?.path ?? found?.id ?? Strings.appNotFound)
            parts = [line, hub.through, blocked ? Strings.appNotEnforceable : nil]
        } else {
            let overridden = overrides.map { Strings.ruleOverrides(RuleText.value(of: $0)) }
            parts = [RuleText.kind(of: rule), overridden, hub.through]
        }
        let detail = parts.compactMap { $0 }.joined(separator: Strings.lineSeparator)
        self.rule = rule
        self.list = list
        via = entry.via
        self.value = value
        self.title = title
        tag = list == .never ? Strings.ruleTagNever : Strings.ruleTagAlways
        self.detail = detail
        problem = hub.problem
        isInactive = hub == .named(.removed)
        accessibleName = [RuleText.listName(list), title, detail, hub.problem?.text]
            .compactMap { $0 }
            .joined(separator: Strings.nameSeparator)
        optionsName = Strings.ruleOptions(title)
        moveLabel = Strings.ruleMoveTo(RuleText.listName(RuleText.other(list)))
        removeLabel = Strings.ruleRemove(title)
    }

    /// An app not on this Mac: a path's last part ("steam"), else the bundle id as it is.
    static func fallbackName(_ id: String) -> String {
        guard id.hasPrefix("/") else { return id }
        let last = (id as NSString).lastPathComponent
        return last.hasSuffix(".app") ? String(last.dropLast(4)) : last
    }
}
