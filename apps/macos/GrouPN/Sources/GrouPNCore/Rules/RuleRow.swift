import AgentContract

/// One rule on the Rules view, in the order the router decides.
public struct RuleRow: Sendable, Equatable, Identifiable {
    public var rule: RoutingRule
    public var list: RuleList
    public var value: String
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
        !RuleText.isDomain(rule)
    }

    /// The row for `rule`; `overrides` is the rule of the other list it wins over, if any.
    init(_ rule: RoutingRule, list: RuleList, overrides: RoutingRule?) {
        let value = RuleText.value(of: rule)
        let kind = RuleText.kind(of: rule)
        let detail =
            if let overrides {
                [kind, Strings.ruleOverrides(RuleText.value(of: overrides))]
                    .joined(separator: Strings.lineSeparator)
            } else {
                kind
            }
        self.rule = rule
        self.list = list
        self.value = value
        tag = list == .never ? Strings.ruleTagNever : Strings.ruleTagAlways
        self.detail = detail
        accessibleName = [RuleText.listName(list), value, detail]
            .joined(separator: Strings.nameSeparator)
        optionsName = Strings.ruleOptions(value)
        moveLabel = Strings.ruleMoveTo(RuleText.listName(RuleText.other(list)))
        removeLabel = Strings.ruleRemove(value)
    }
}
