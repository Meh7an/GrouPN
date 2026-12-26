import AgentContract
import Observation

/// Which rules the Rules view lists.
public enum RuleFilter: Sendable, CaseIterable {
    case all
    case always
    case never
    case apps
}

/// The Rules view (design/screens/ScreenRules.dc.html): both lists as one, most specific first,
/// with Always and Never tags, a filter, add, edit, move, remove, and import and export of a
/// rules file. The agent applies the rules in every state, so the view works while off and down
/// too; a line on top says what the rules do now. After each change the view reads the lists
/// again, so it always shows them as the agent keeps them.
@MainActor
@Observable
public final class RulesModel {
    /// The largest rules file the app reads, as the agent takes; real ones are a few kilobytes.
    public nonisolated static let maxFileBytes = 1024 * 1024

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let picker: any FilePicker
    @ObservationIgnored private let saver: any FileSaver
    @ObservationIgnored let apps: any AppCatalog

    private var saved = RuleLists()
    /// By slot, as every list of hubs.
    private var hubs: [HubStatus] = []
    private var appEnforcement = AppEnforcement.unspecified
    private var notEnforceable: Set<String> = []
    /// Some app has adapters of its own, which an import's warning asks.
    private var hasAppAdapters = false

    public var filter = RuleFilter.all
    /// What the rules do in the current state, as the line on top says it.
    public private(set) var stateLine = ""
    /// The VPN is down, so always rules go direct: the line shows as a warning.
    public private(set) var isBypassed = false
    /// Whether lists were read since the app started.
    public private(set) var isLoaded = false
    /// A read or a change is in flight.
    public private(set) var isBusy = false
    /// Why the last read or change failed; nil after one that worked.
    public private(set) var error: String?
    /// What the last import or export did, until the next change.
    public private(set) var notice: String?

    public init(
        gateway: any AgentGateway,
        picker: any FilePicker,
        saver: any FileSaver,
        apps: any AppCatalog = NoAppCatalog()
    ) {
        self.gateway = gateway
        self.picker = picker
        self.saver = saver
        self.apps = apps
    }

    public var rows: [RuleRow] {
        let ordered = RuleText.mostSpecificFirst(saved)
        return ordered.filter(isShown).map { entry in
            let overridden = ordered.first { other in
                other.list != entry.list && RuleText.overrides(entry.rule, other.rule)
            }
            return RuleRow(
                entry,
                overrides: overridden?.rule,
                hub: rowHub(entry),
                apps: apps,
                notEnforceable: notEnforceable
            )
        }
    }

    /// What a rule's row says of its hub: with one hub nothing, unless the rule names another
    /// that was removed.
    private func rowHub(_ entry: ListedRule) -> RowHub {
        guard !hubs.isEmpty, entry.list != .never else { return .unsaid }
        let hasSeveral = hubs.count > 1
        guard let via = entry.via else { return hasSeveral ? .selected : .unsaid }
        let hub = RuleHub(hubs, via)
        return hasSeveral || hub == .removed ? .named(hub) : .unsaid
    }

    /// Both lists as last read, for the Hubs page's counts of the rules that use a hub.
    public var lists: RuleLists {
        saved
    }

    /// The filter's labels: "All · 5", "Always · 3", "Never · 2", "Apps · 1".
    public func label(of filter: RuleFilter) -> String {
        switch filter {
        case .all: Strings.rulesFilterAll(saved.always.count + saved.never.count)
        case .always: Strings.rulesFilterAlways(saved.always.count)
        case .never: Strings.rulesFilterNever(saved.never.count)
        case .apps: Strings.rulesFilterApps(appCount)
        }
    }

    private var appCount: Int {
        (saved.always + saved.never).filter(RuleText.isApp).count
    }

    /// The note above the list while any app rule exists: best-effort on macOS, or saved but
    /// not applied by an agent that does not enforce them; nil otherwise.
    public var appNote: String? {
        guard appCount > 0 else { return nil }
        switch appEnforcement {
        case .exact: return nil
        case .bestEffort: return Strings.appsBestEffort
        default: return Strings.appsNotYet
        }
    }

    /// The app rules are saved only: the note shows as a warning.
    public var isAppNoteWarning: Bool {
        appEnforcement != .exact && appEnforcement != .bestEffort
    }

    /// The Add an App Rule sheet, starting in the list the filter shows.
    public func makeAppPicker() -> AppPickerModel {
        var existing: [String: RuleList] = [:]
        for entry in RuleText.mostSpecificFirst(saved) {
            if case .app(let app)? = entry.rule.rule {
                existing[app.id] = entry.list
            }
        }
        return AppPickerModel(
            catalog: apps,
            list: filter == .never ? .never : .always,
            existing: existing,
            through: Through(hubs, via: nil)
        )
    }

    /// Adds the picker's app to its list. Returns true once the agent kept it; otherwise the
    /// sheet shows why and stays open.
    public func addApp(_ picker: AppPickerModel) async -> Bool {
        guard let app = picker.chosen, picker.canAdd else { return false }
        let gateway = gateway
        let list = picker.list
        let through = picker.through?.value
        picker.isSaving = true
        picker.saveError = nil
        let refusal = await change { () throws(AgentCallError) in
            try await gateway.addRule(list, "app:" + app.id, .withSubdomains, through: through)
                .result?.refusal
        }
        picker.isSaving = false
        picker.saveError = refusal
        return refusal == nil
    }

    public var isFirstLoad: Bool {
        isBusy && !isLoaded
    }

    public var canEdit: Bool {
        isLoaded && !isBusy
    }

    /// Both lists are empty: the view shows its empty page.
    public var isEmpty: Bool {
        isLoaded && saved.always.isEmpty && saved.never.isEmpty
    }

    public var hasRows: Bool {
        !rows.isEmpty
    }

    /// The filter shows once lists were read and hold a rule.
    public var isFilterShown: Bool {
        isLoaded && !isEmpty
    }

    /// Rules exist, but none in the chosen list.
    public var isFilteredEmpty: Bool {
        isLoaded && !isEmpty && !hasRows
    }

    /// The line an empty filter shows: Apps is not a list of its own.
    public var filteredEmptyText: String {
        filter == .apps ? Strings.rulesAppsEmpty : Strings.rulesFilteredEmpty
    }

    /// No read worked yet: the view shows the error with Try Again.
    public var isLoadFailed: Bool {
        !isLoaded && error != nil
    }

    /// Follows the agent's status: the line on top, and a read when the agent's rule counts
    /// differ from the lists shown, such as after a change from the command line.
    public func apply(_ status: AgentStatus) {
        let connection = status.connection.state
        var down = false
        if case .down = connection {
            down = true
        }
        isBypassed = (status.routes.hasAlways && status.routes.always == .bypassed) || down
        appEnforcement = status.appRules.enforcement
        notEnforceable = Set(status.appRules.notEnforceable)
        hasAppAdapters = !status.adapterExceptions.isEmpty
        hubs = status.hubs
        stateLine =
            switch connection {
            case _ where isBypassed: Strings.rulesLineDown
            case .connected(let connected):
                Self.connectedLine(status.namedHub, Names.name(of: connected.selection.profile))
            case .connecting, .reconnecting: Strings.rulesLineConnecting
            default: Strings.rulesLineOff
            }
        if isLoaded, !isBusy, status.hasRules, !matches(status.rules) {
            Task { await load() }
        }
    }

    private static func connectedLine(_ hub: String?, _ profile: String) -> String {
        hub.map { Strings.rulesLineConnectedTo($0, profile) } ?? Strings.rulesLineConnected(profile)
    }

    /// Reads the lists again; nothing happens while a change is in flight.
    public func load() async {
        guard !isBusy else { return }
        isBusy = true
        error = nil
        defer { isBusy = false }
        await read()
    }

    /// The add sheet, or the edit sheet for `row`.
    public func makeEditor(_ row: RuleRow?) -> RuleEditor {
        let others = RuleText.mostSpecificFirst(saved).filter { $0.rule != row?.rule }
        return RuleEditor(
            editing: row,
            startList: filter == .never ? .never : .always,
            others: others,
            through: Through(hubs, via: row?.via)
        )
    }

    /// Adds the sheet's rule, or puts it in place of the one it edits. Returns true once the
    /// agent kept it; otherwise the sheet shows why and stays open.
    public func saveEditor(_ editor: RuleEditor) async -> Bool {
        guard let value = editor.build() else { return false }
        let gateway = gateway
        let list = editor.list
        let match = editor.match
        let through = editor.through?.value
        let editing = editor.editing?.rule
        editor.isSaving = true
        editor.saveError = nil
        let refusal = await change { () throws(AgentCallError) in
            if let editing {
                try await gateway.updateRule(editing, list, value, match, through: through)
                    .result?.refusal
            } else {
                try await gateway.addRule(list, value, match, through: through).result?.refusal
            }
        }
        editor.isSaving = false
        editor.saveError = refusal
        return refusal == nil
    }

    /// Moves a rule to the other list, at its end.
    public func move(_ row: RuleRow) async {
        let gateway = gateway
        await change { () throws(AgentCallError) in
            try await gateway.updateRule(
                row.rule,
                RuleText.other(row.list),
                row.value,
                RuleText.match(of: row.rule),
                through: nil
            ).result?.refusal
        }
    }

    /// Removes a rule at once; it asks nothing, as the design draws it.
    public func remove(_ row: RuleRow) async {
        let gateway = gateway
        await change { () throws(AgentCallError) in
            try await gateway.removeRule(row.rule).result?.refusal
        }
    }

    /// Asks for a rules file and the agent's dry run of it. Returns the preview to confirm, or
    /// nil when the user cancelled or the file can't be imported, which sets the error.
    public func previewImport() async -> RuleImportPreview? {
        guard canEdit, let file = await picker.pick() else { return nil }
        notice = nil
        guard let content = file.content else {
            error = Strings.errorRulesFileUnreadable
            return nil
        }
        if content.isEmpty {
            error = Strings.errorRulesFileEmpty
            return nil
        }
        if content.count > Self.maxFileBytes {
            error = Strings.errorRulesFileTooLarge
            return nil
        }
        isBusy = true
        error = nil
        defer { isBusy = false }
        let bytes = [UInt8](content)
        do {
            switch try await gateway.importRules(bytes, dryRun: true).result {
            case .report(let report):
                return RuleImportPreview(
                    fileName: file.name,
                    content: bytes,
                    report: report,
                    hasAppAdapters: hasAppAdapters
                )
            case .error(let refusal):
                error = Names.describe(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch {
            self.error = Strings.errorUnavailable
        }
        return nil
    }

    /// Imports the previewed file; returns true once the agent added its rules.
    public func importRules(_ preview: RuleImportPreview) async -> Bool {
        let gateway = gateway
        var done: String?
        let refusal = await change { () throws(AgentCallError) in
            switch try await gateway.importRules(preview.content, dryRun: false).result {
            case .report(let report):
                done = RuleImportPreview.notice(report)
                return nil
            case .error(let refusal):
                return refusal
            case nil:
                return nil
            }
        }
        guard refusal == nil, let done else { return false }
        notice = done
        return true
    }

    /// Saves both lists as a rules file where the user picks.
    public func export() async {
        guard canEdit else { return }
        isBusy = true
        error = nil
        notice = nil
        defer { isBusy = false }
        let file: ExportedFile
        do {
            switch try await gateway.exportRules().result {
            case .file(let exported):
                file = exported
            case .error(let refusal):
                error = Names.describe(refusal)
                return
            case nil:
                error = Strings.errorRefused
                return
            }
        } catch {
            self.error = Strings.errorUnavailable
            return
        }
        switch await saver.save(file) {
        case .saved: notice = Strings.rulesExported
        case .cancelled: break
        case .failed, .exists: error = Strings.errorRulesNotSaved
        }
    }

    /// Runs one change, then reads the lists again. Returns the agent's refusal worded, or nil
    /// once it kept the change.
    @discardableResult
    private func change(
        _ body: () async throws(AgentCallError) -> ResponseError?
    ) async -> String? {
        guard canEdit else { return Strings.errorBusy }
        isBusy = true
        error = nil
        notice = nil
        defer { isBusy = false }
        do {
            if let refusal = try await body() {
                let worded = Names.describe(refusal)
                error = worded
                return worded
            }
        } catch {
            self.error = Strings.errorUnavailable
            return self.error
        }
        await read()
        return nil
    }

    private func read() async {
        do {
            switch try await gateway.listRules().result {
            case .rules(let lists):
                saved = lists
                isLoaded = true
            case .error(let refusal):
                error = Names.describe(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch {
            self.error = Strings.errorUnavailable
        }
    }

    private func isShown(_ entry: ListedRule) -> Bool {
        switch filter {
        case .all: true
        case .always: entry.list == .always
        case .never: entry.list == .never
        case .apps: RuleText.isApp(entry.rule)
        }
    }

    private func matches(_ counts: Groupn_Agent_V1_RuleCounts) -> Bool {
        Int(counts.always) == saved.always.count && Int(counts.never) == saved.never.count
    }
}

/// The result of a rule change: what the agent kept, or why it refused.
protocol RuleChangeResult {
    var refusal: ResponseError? { get }
}

extension Groupn_Agent_V1_AddRuleResponse.OneOf_Result: RuleChangeResult {
    var refusal: ResponseError? {
        if case .error(let error) = self { error } else { nil }
    }
}

extension Groupn_Agent_V1_UpdateRuleResponse.OneOf_Result: RuleChangeResult {
    var refusal: ResponseError? {
        if case .error(let error) = self { error } else { nil }
    }
}

extension Groupn_Agent_V1_RemoveRuleResponse.OneOf_Result: RuleChangeResult {
    var refusal: ResponseError? {
        if case .error(let error) = self { error } else { nil }
    }
}
