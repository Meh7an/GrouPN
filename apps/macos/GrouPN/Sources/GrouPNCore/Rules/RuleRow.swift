import AgentContract
import Foundation

/// One rule on the Rules view, in the order the router decides.
public struct RuleRow: Sendable, Equatable, Identifiable {
    public var rule: RoutingRule
    public var list: RuleList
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
    /// "And subdomains · overrides example.com".
    public var detail: String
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

    /// An address or range, which the row sets in a monospaced face.
    public var isAddress: Bool {
        !RuleText.isDomain(rule) && !isApp
    }

    public var isApp: Bool {
        RuleText.isApp(rule)
    }

    /// The row for `rule`; `overrides` is the rule of the other list it wins over, if any. An
    /// app rule shows its app's name, found by `apps`, and where the app is.
    @MainActor
    init(
        _ rule: RoutingRule,
        list: RuleList,
        overrides: RoutingRule?,
        apps: any AppCatalog = NoAppCatalog(),
        notEnforceable: Set<String> = []
    ) {
        let value = RuleText.value(of: rule)
        var title = value
        let detail: String
        if case .app(let app)? = rule.rule {
            let found = apps.find(app.id)
            let blocked = notEnforceable.contains(app.id)
            title = found?.name ?? Self.fallbackName(app.id)
            appPath = found?.path
            isNotEnforceable = blocked
            let line = Strings.appRuleLine(found?.path ?? found?.id ?? Strings.appNotFound)
            detail =
                blocked
                ? [line, Strings.appNotEnforceable].joined(separator: Strings.lineSeparator)
                : line
        } else if let overrides {
            detail = [RuleText.kind(of: rule), Strings.ruleOverrides(RuleText.value(of: overrides))]
                .joined(separator: Strings.lineSeparator)
        } else {
            detail = RuleText.kind(of: rule)
        }
        self.rule = rule
        self.list = list
        self.value = value
        self.title = title
        tag = list == .never ? Strings.ruleTagNever : Strings.ruleTagAlways
        self.detail = detail
        accessibleName = [RuleText.listName(list), title, detail]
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
