import AgentContract

/// The import preview (design/screens/ScreenRules.dc.html): what a rules file would add, from
/// the agent's dry run, and each line it would skip with the reason.
public final class RuleImportPreview: Sendable, Identifiable {
    /// The file as read, sent again for the import itself.
    let content: [UInt8]
    /// How many rules the import adds; nothing to import when 0.
    public let added: UInt32
    /// "Import rules from rules.txt?"
    public let title: String
    /// "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."
    public let summary: String
    /// "3 lines are skipped."; nil when none is.
    public let skippedSummary: String?
    /// "Line 7: 300.1.1.1, not a valid address", one per skipped line.
    public let skippedLines: [String]
    /// "Import 9 Rules".
    public let importLabel: String

    init(fileName: String, content: [UInt8], report: Groupn_Agent_V1_RuleImport) {
        let counts = report.added
        self.content = content
        added = counts.always + counts.never
        title = Strings.importRulesTitle(fileName)
        summary = Self.addedText(counts)
        skippedSummary =
            switch report.skipped.count {
            case 0: nil
            case 1: Strings.importSkippedOne
            case let count: Strings.importSkippedMany(count)
            }
        skippedLines = report.skipped.map(Self.line)
        importLabel = added == 1 ? Strings.importRulesOne : Strings.importRulesMany(added)
    }

    public var canImport: Bool {
        added > 0
    }

    public var hasSkipped: Bool {
        skippedSummary != nil
    }

    /// The short reason a rules-file line is skipped, as the preview lists it.
    public static func reason(_ skipped: Groupn_Agent_V1_SkippedLine) -> String {
        if case .alreadyIn(let list) = skipped.reason {
            return Strings.skipAlreadyIn(RuleText.listName(list))
        }
        return Names.problem(with: skipped.invalid)
    }

    private static func line(_ skipped: Groupn_Agent_V1_SkippedLine) -> String {
        Strings.importSkippedLine(skipped.line, skipped.text, reason(skipped))
    }

    private static func addedText(_ added: Groupn_Agent_V1_RuleCounts) -> String {
        let total = added.always + added.never
        if total == 0 {
            return Strings.importNothingNew
        }
        let subject = total == 1 ? Strings.importNewOne : Strings.importNewMany(total)
        if added.always > 0 && added.never > 0 {
            return Strings.importAddedBoth(subject, added.always, added.never)
        }
        let list: RuleList = added.never > 0 ? .never : .always
        return Strings.importAddedOne(subject, RuleText.listName(list))
    }
}
