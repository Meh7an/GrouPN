import AgentContract
import Foundation
import Observation

/// The Add Rule and Edit sheets (design/screens/ScreenRules.dc.html): the value, how a domain
/// matches, and the list. The value is checked as the agent checks it, and a rule that either
/// list holds already is refused with where it is. The value says what is wrong only once it
/// was typed in.
@MainActor
@Observable
public final class RuleEditor {
    /// The Match choices, in order.
    public static let matches: [DomainMatch] = [.withSubdomains, .exact]
    /// The Add to choices, in order.
    public static let lists: [RuleList] = [.always, .never]

    @ObservationIgnored private let others: [ListedRule]
    @ObservationIgnored private var typed = false

    /// The row this sheet edits; nil for a new rule.
    public let editing: RuleRow?

    /// A text field writes its text back as it takes focus; only a change counts as typing.
    public var value = "" {
        didSet {
            guard value != oldValue else { return }
            typed = true
            check()
        }
    }

    public var match = DomainMatch.withSubdomains {
        didSet { check() }
    }

    public var list = RuleList.always {
        didSet { check() }
    }

    /// The Through field: the hub an always rule goes through. Nil for a never rule, which goes
    /// direct, and where there is nothing to pick.
    public var through: Through? {
        get { list == .never ? nil : hub }
        set { hub = newValue ?? hub }
    }

    private var hub: Through?

    /// The Match choice shows only for a domain; addresses and ports ignore it.
    public private(set) var isMatchShown = true
    /// The value is written as ports: the sheet says what port rules cover.
    public private(set) var isPortsNoteShown = false
    public private(set) var valueError: String?
    /// Why the agent refused the last save; nil before one.
    public internal(set) var saveError: String?
    public internal(set) var isSaving = false
    public private(set) var isValid = false

    init(editing: RuleRow?, startList: RuleList, others: [ListedRule], through: Through?) {
        self.editing = editing
        self.others = others
        hub = through
        if let editing {
            value = editing.value
            match = RuleText.match(of: editing.rule)
            list = editing.list
            typed = true
        } else {
            list = startList
        }
        check()
    }

    public var isNew: Bool {
        editing == nil
    }

    public var title: String {
        editing.map { Strings.editRuleTitle($0.value) } ?? Strings.addRule
    }

    public var saveLabel: String {
        isNew ? Strings.addRule : Strings.save
    }

    public var canSave: Bool {
        isValid && !isSaving
    }

    public static func name(of match: DomainMatch) -> String {
        match == .exact ? Strings.ruleMatchExact : Strings.ruleMatchSubdomains
    }

    /// The Add to choice's words: "Always via VPN, even while GrouPN is off".
    public static func choiceName(of list: RuleList) -> String {
        list == .never ? Strings.ruleAddToNever : Strings.ruleAddToAlways
    }

    /// The value to send, trimmed; nil while the form is not valid.
    func build() -> String? {
        isValid ? value.trimmingCharacters(in: .whitespacesAndNewlines) : nil
    }

    private func check() {
        isMatchShown = !RuleText.looksLikeAddress(value)
        isPortsNoteShown = RuleText.looksLikePorts(value)
        let parsed = RuleText.parse(value, match)
        let error =
            if let rule = parsed.rule {
                conflict(rule)
            } else {
                parsed.error
            }
        valueError = typed ? error : nil
        isValid = error == nil
    }

    private func conflict(_ rule: RoutingRule) -> String? {
        guard let other = others.first(where: { $0.rule == rule }) else { return nil }
        let value = RuleText.value(of: rule)
        let name = RuleText.listName(other.list)
        return other.list == list
            ? Strings.ruleAlreadyInSame(value, name)
            : Strings.ruleAlreadyInOther(value, name)
    }
}
