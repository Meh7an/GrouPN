import AgentContract
import Foundation
import Observation

/// An application as the picker and the rule rows show it.
public struct AppInfo: Sendable, Hashable, Identifiable {
    /// What a rule stores: the bundle id, else the executable's path.
    public var id: String
    /// "Firefox", as Finder names the app.
    public var name: String
    /// Where the app is, for its icon and its second line; nil when it is not on this Mac.
    public var path: String?
    public var isRunning: Bool

    public init(id: String, name: String, path: String?, isRunning: Bool = false) {
        self.id = id
        self.name = name
        self.path = path
        self.isRunning = isRunning
    }

    /// Whether rules can't single the app out on macOS: Safari's traffic is made by the WebKit
    /// networking process other apps share. The agent's list (`shared::app`), kept the same.
    public var isNotEnforceable: Bool {
        Self.sharedNetwork.contains(id) || path.map(Self.sharedNetwork.contains) == true
    }

    static let sharedNetwork: Set<String> = [
        "com.apple.Safari",
        "com.apple.SafariTechnologyPreview",
        "com.apple.WebKit.Networking",
        "/Applications/Safari.app",
        "/System/Cryptexes/App/System/Applications/Safari.app",
    ]
}

/// The apps on this Mac, as the OS lists them.
@MainActor
public protocol AppCatalog {
    /// The apps in the Applications folders and the running ones, merged by id.
    func list() async -> [AppInfo]
    /// The app a rule names, found by bundle id or path; nil when it is not on this Mac.
    func find(_ id: String) -> AppInfo?
    /// Lets the user pick an app or a program file; nil when cancelled.
    func browse() async -> AppInfo?
}

/// A catalog with no apps, for models that are given none.
public struct NoAppCatalog: AppCatalog {
    public init() {}
    public func list() async -> [AppInfo] { [] }
    public func find(_ id: String) -> AppInfo? { nil }
    public func browse() async -> AppInfo? { nil }
}

/// The Add an App Rule sheet: search, the apps on this Mac with Browse…, the list to add to. The
/// sheet for an app's own adapters starts with the same apps.
@MainActor
@Observable
public final class AppPickerModel: Identifiable {
    @ObservationIgnored private let catalog: any AppCatalog
    @ObservationIgnored private let existing: [String: RuleList]
    /// Picking for adapters of an app's own: the apps that have some already. Nil for a rule.
    @ObservationIgnored private let withAdapters: Set<String>?

    public var query = ""
    public var chosen: AppInfo?
    public var list: RuleList
    public private(set) var apps: [AppInfo] = []
    public private(set) var isLoading = false
    private var isLoaded = false
    public internal(set) var isSaving = false
    /// Why the agent refused the last add; nil before one.
    public internal(set) var saveError: String?

    private var hub: Through?

    init(
        catalog: any AppCatalog,
        list: RuleList,
        existing: [String: RuleList],
        through: Through?
    ) {
        self.catalog = catalog
        self.list = list
        self.existing = existing
        withAdapters = nil
        hub = through
    }

    /// The first step of giving an app adapters of its own. An app with a rule can be chosen; one
    /// that has adapters already, or that the agent can't tell apart, can't.
    init(catalog: any AppCatalog, withAdapters: Set<String>) {
        self.catalog = catalog
        list = .always
        existing = [:]
        self.withAdapters = withAdapters
        hub = nil
    }

    /// The Through field, as in `RuleEditor`.
    public var through: Through? {
        get { list == .never ? nil : hub }
        set { hub = newValue ?? hub }
    }

    /// Reads the apps; the sheet shows "Finding apps…" until then.
    public func load() async {
        isLoading = true
        apps = await catalog.list().sorted {
            $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
        isLoading = false
        isLoaded = true
    }

    /// Reads the apps the first time the list shows; coming back to it keeps what Browse… added.
    public func loadOnce() async {
        guard !isLoaded, !isLoading else { return }
        await load()
    }

    /// Browse…: the picked app joins the list, chosen, and the search clears so it shows.
    /// Returns what VoiceOver says: the app chosen, or why it can't be added; nil when cancelled.
    @discardableResult
    public func browse() async -> String? {
        guard let app = await catalog.browse() else { return nil }
        let listed = apps.first { $0.id == app.id }
        if listed == nil {
            apps.insert(app, at: 0)
        }
        let picked = listed ?? app
        chosen = picked
        query = ""
        return hint ?? Strings.appChosen(picked.name)
    }

    /// The apps the search matches, by name or path, ignoring case.
    public var shown: [AppInfo] {
        let query = trimmedQuery
        guard !query.isEmpty else { return apps }
        return apps.filter {
            $0.name.range(of: query, options: .caseInsensitive) != nil
                || ($0.path ?? $0.id).range(of: query, options: .caseInsensitive) != nil
        }
    }

    public var isNoMatch: Bool {
        !isLoading && !apps.isEmpty && shown.isEmpty
    }

    /// The catalog found no app: the sheet says so and points to Browse….
    public var isNoneFound: Bool {
        isLoaded && !isLoading && apps.isEmpty
    }

    public var noMatchText: String {
        Strings.appNoMatch(trimmedQuery)
    }

    /// "Running · /Applications/Firefox.app", the Safari note, or "In Always via VPN".
    public func line(_ app: AppInfo) -> String {
        if let list = existing[app.id] {
            return Strings.appInList(RuleText.listName(list))
        }
        if let withAdapters {
            if withAdapters.contains(app.id) {
                return Strings.appAdaptersTakenLine
            }
            if app.isNotEnforceable {
                return Strings.appAdaptersBlocked(app.name)
            }
        } else if app.isNotEnforceable {
            return Strings.appSafariNote
        }
        let path = app.path ?? app.id
        return app.isRunning ? Strings.appRunningLine(path) : path
    }

    /// An app already in a list, or with adapters of its own, is shown but can't be added again.
    public func isTaken(_ app: AppInfo) -> Bool {
        if let withAdapters {
            return withAdapters.contains(app.id) || app.isNotEnforceable
        }
        return existing[app.id] != nil
    }

    public var addLabel: String {
        chosen.map { Strings.addApp($0.name) } ?? Strings.addRule
    }

    public var canAdd: Bool {
        chosen.map { !isTaken($0) } == true && !isSaving
    }

    /// The hint under the list: what to do while nothing is chosen, or why a browsed app already
    /// in a list can't be added.
    public var hint: String? {
        guard let chosen else { return Strings.appNoneChosen }
        if let withAdapters, isTaken(chosen) {
            return withAdapters.contains(chosen.id)
                ? Strings.appAdaptersTaken(chosen.name)
                : Strings.sentence(Strings.appAdaptersBlocked(chosen.name))
        }
        return existing[chosen.id].map { taken in
            taken == list
                ? Strings.ruleAlreadyInSame(chosen.name, RuleText.listName(taken))
                : Strings.ruleAlreadyInOther(chosen.name, RuleText.listName(taken))
        }
    }

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
