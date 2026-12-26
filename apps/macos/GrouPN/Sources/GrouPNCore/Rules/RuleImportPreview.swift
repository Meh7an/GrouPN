import AgentContract

/// The import preview (design/screens/ScreenRules.dc.html): what a rules file would add, from
/// the agent's dry run, and each line it would skip with the reason.
public final class RuleImportPreview: Sendable, Identifiable {
    /// The file as read, sent again for the import itself.
    let content: [UInt8]
    /// Whether the file changes anything here.
    public let canImport: Bool
    /// "Import rules from rules.txt?"
    public let title: String
    /// "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."
    public let summary: String
    /// "The adapters of 2 apps will be set. …"; nil when the file sets none.
    public let adapters: String?
    /// What the first apps with adapters of their own do to the rest of the Mac; nil unless the
    /// file brings them.
    public let warning: TrafficWarning?
    /// "3 lines are skipped."; nil when none is.
    public let skippedSummary: String?
    /// "Line 7: 300.1.1.1, not a valid address", one per skipped line.
    public let skippedLines: [String]
    /// "Import 9 Rules", or "Import Adapters" for a file that holds only those.
    public let importLabel: String

    /// `hasAppAdapters` says that some app here has adapters of its own already.
    init(
        fileName: String,
        content: [UInt8],
        report: Groupn_Agent_V1_RuleImport,
        hasAppAdapters: Bool
    ) {
        let added = report.added.always + report.added.never
        let adapters = Self.adaptersText(report)
        self.content = content
        canImport = added > 0 || adapters != nil
        title = Strings.importRulesTitle(fileName)
        summary =
            Self.addedText(report.added)
            ?? (adapters == nil ? Strings.importNothingNew : Strings.importNoNewRules)
        self.adapters = adapters.map {
            "\(Strings.importAdaptersSet($0)) \(Strings.importAdapterWaits)"
        }
        warning =
            report.exceptionsApplied > 0 && !hasAppAdapters
            ? TrafficWarning(
                title: Strings.appAdaptersWarningTitleImport,
                text: Strings.appAdaptersWarning
            ) : nil
        skippedSummary =
            switch report.skipped.count {
            case 0: nil
            case 1: Strings.importSkippedOne
            case let count: Strings.importSkippedMany(count)
            }
        skippedLines = report.skipped.map(Self.line)
        importLabel =
            switch added {
            case 0 where adapters != nil: Strings.importAdapters
            case 1: Strings.importRulesOne
            default: Strings.importRulesMany(added)
            }
    }

    public var hasSkipped: Bool {
        skippedSummary != nil
    }

    /// The line the view shows after the import: "Added 3 rules. Set the adapters of 2 apps."
    static func notice(_ report: Groupn_Agent_V1_RuleImport) -> String {
        let added = report.added.always + report.added.never
        let adapters = adaptersText(report)
        let rules: String? =
            switch added {
            case 0 where adapters != nil: nil
            case 1: Strings.rulesImportedOne
            default: Strings.rulesImportedMany(added)
            }
        return [rules, adapters.map(Strings.importedAdapters)]
            .compactMap { $0 }
            .joined(separator: " ")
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

    /// "rules for 2 adapters and the adapters of 1 app"; nil when the file sets neither.
    private static func adaptersText(_ report: Groupn_Agent_V1_RuleImport) -> String? {
        guard report.adaptersApplied > 0 || report.exceptionsApplied > 0 else { return nil }
        return Strings.importAdaptersWhat(report.adaptersApplied, report.exceptionsApplied)
    }

    /// What the file adds to the lists; nil when it adds nothing.
    private static func addedText(_ added: Groupn_Agent_V1_RuleCounts) -> String? {
        let total = added.always + added.never
        if total == 0 {
            return nil
        }
        let subject = total == 1 ? Strings.importNewOne : Strings.importNewMany(total)
        if added.always > 0 && added.never > 0 {
            return Strings.importAddedBoth(subject, added.always, added.never)
        }
        let list: RuleList = added.never > 0 ? .never : .always
        return Strings.importAddedOne(subject, RuleText.listName(list))
    }
}
