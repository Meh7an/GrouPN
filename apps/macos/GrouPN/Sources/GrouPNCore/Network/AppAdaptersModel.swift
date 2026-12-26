import AgentContract
import Foundation
import Observation

/// One app that prefers adapters of its own, on the Network Adapters page.
public struct AppAdaptersRow: Sendable, Equatable, Identifiable {
    /// The app as a rule names it: its bundle id or path.
    public var id: String
    public var name: String
    /// Where the app is, for its icon; nil when it is not on this Mac.
    public var path: String?
    /// "Prefers Wi-Fi, then USB LAN".
    public var prefers: String
    /// "Uses Wi-Fi now"; nil for an app the agent can't hold to its adapters.
    public var uses: String?
    /// Why it does not simply use its first adapter.
    public var note: RuleProblem?

    /// The row as VoiceOver says it.
    public var accessibleName: String {
        [name, prefers, uses, note?.text]
            .compactMap { $0 }
            .joined(separator: Strings.nameSeparator)
    }

    /// The row's menu button: "More for Firefox".
    public var menuName: String { Strings.appAdaptersMore(name) }

    public var removeLabel: String { Strings.appAdaptersRemove(name) }
}

/// A warning with a title, as before the first app gets adapters of its own.
public struct TrafficWarning: Sendable, Equatable {
    public var title: String
    public var text: String
}

/// Adapters for apps, the second part of the Network Adapters page (v0.3 M4.2,
/// design/screens/ScreenAppAdaptersMacLinux.dc.html): the apps that prefer adapters of their own,
/// the adapter each uses now and why it isn't the first one. The contract calls these adapter
/// exceptions. An agent before contract revision 28 has none, and then nothing here shows.
@MainActor
@Observable
public final class AppAdaptersModel {
    /// The most adapters an app can prefer, as the agent takes.
    public static let limit = 4

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let names: AdapterNames
    @ObservationIgnored private let catalog: any AppCatalog
    /// Whether this stream's agent was asked if it knows adapters for apps.
    @ObservationIgnored private var isAsked = false

    private var apps: [AppAdaptersStatus] = []
    private var hubs: [HubStatus] = []
    fileprivate private(set) var adapters: [AdapterStatus] = []

    /// Whether the agent knows adapters for apps: nothing on them shows until it says so.
    public private(set) var isKnown = false
    /// A change is on its way.
    public private(set) var isBusy = false
    /// Why the last removal failed; the sheet shows its own errors.
    public private(set) var error: String?
    /// The last change the agent kept, for focus and VoiceOver.
    public private(set) var changed: AdapterChange?

    public init(gateway: any AgentGateway, names: AdapterNames, catalog: any AppCatalog) {
        self.gateway = gateway
        self.names = names
        self.catalog = catalog
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        apps = status.adapterExceptions
        adapters = status.adapters
        hubs = status.hubs
        if !apps.isEmpty {
            isKnown = true
        }
    }

    /// Asks the agent once per stream whether it knows adapters for apps. A call that failed is
    /// made again with the next status.
    public func check() async {
        guard !isAsked else { return }
        isAsked = true
        do {
            _ = try await gateway.listAppAdapters()
            isKnown = true
        } catch .unimplemented {
            isKnown = false
        } catch {
            isAsked = false
        }
    }

    /// The stream ended: another agent may answer next.
    public func setLost() {
        isAsked = false
    }

    public var isEmpty: Bool {
        apps.isEmpty
    }

    /// What having any app here does to the rest of the Mac; nil while none is.
    public var standingNote: String? {
        isEmpty ? nil : Strings.appAdaptersStanding
    }

    public var rows: [AppAdaptersRow] {
        apps.map { entry in
            let found = catalog.find(entry.app)
            let (uses, note): (String?, RuleProblem?) =
                if entry.notEnforceable {
                    (nil, RuleProblem(text: Strings.appAdaptersNotEnforceable, isWarning: true))
                } else {
                    (
                        entry.hasInUse
                            ? Strings.appUses(name(of: entry.inUse)) : Strings.appUsesDeviceOrder,
                        why(entry).map { RuleProblem(text: $0, isWarning: false) }
                    )
                }
            return AppAdaptersRow(
                id: entry.app,
                name: found?.name ?? RuleRow.fallbackName(entry.app),
                path: found?.path,
                prefers: prefersLine(entry),
                uses: uses,
                note: note
            )
        }
    }

    /// "Prefers Wi-Fi", as an app's rule says it too; nil for an app that follows the device's
    /// order.
    public func prefers(_ app: String) -> String? {
        apps.first { $0.app == app }.map(prefersLine)
    }

    private func prefersLine(_ entry: AppAdaptersStatus) -> String {
        Strings.appPrefers(entry.adapters.map { name(of: $0.id) })
    }

    /// The adapter's name, else its id: one that isn't here has no name.
    fileprivate func name(of id: String) -> String {
        adapters.first { $0.id == id }.map { AdapterText.title(of: $0, names) } ?? id
    }

    /// Why an adapter before the one in use is not used, or which hubs the one in use does not
    /// reach.
    private func why(_ entry: AppAdaptersStatus) -> String? {
        let before = entry.adapters.prefix { !entry.hasInUse || $0.id != entry.inUse }
        for adapter in before {
            if let reason = AdapterText.reason(adapter, name(of: adapter.id)) {
                return reason
            }
        }
        guard entry.hasInUse, let used = entry.adapters.first(where: { $0.id == entry.inUse })
        else { return nil }
        let silent = hubs.filter { used.failingHubs.contains($0.id) }.map(\.name)
        return silent.isEmpty ? nil : Strings.appHubsBlocked(silent, name(of: used.id))
    }

    /// Whether an app's rule leads to its adapters: the agent knows them, and can tell the app
    /// apart or has adapters for it already, which can then be removed.
    public func canEdit(_ app: String) -> Bool {
        isKnown && (!AppInfo.sharedNetwork.contains(app) || prefers(app) != nil)
    }

    /// The first step of Add App…: the apps, without the ones that have adapters already.
    public func makePicker() -> AppPickerModel {
        AppPickerModel(catalog: catalog, withAdapters: Set(apps.map(\.app)))
    }

    /// The sheet's second step for `app`, from the first one, its row or its rule.
    public func makeEditor(app: String, name: String) -> AppAdaptersEditor {
        let entry = apps.first { $0.app == app }
        return AppAdaptersEditor(
            app: app,
            name: name,
            chosen: entry?.adapters.map(\.id) ?? [],
            isNew: entry == nil,
            warning: isEmpty
                ? TrafficWarning(
                    title: Strings.appAdaptersWarningTitle(name),
                    text: Strings.appAdaptersWarning
                ) : nil,
            page: self
        )
    }

    /// Sends the sheet's adapters. Returns true once the agent kept them; otherwise the sheet
    /// shows why and stays open.
    public func save(_ editor: AppAdaptersEditor) async -> Bool {
        guard editor.canSave, !isBusy else { return false }
        let wanted = AppAdapters.with {
            $0.app = editor.app
            $0.adapters = editor.chosen
        }
        editor.isSaving = true
        editor.saveError = nil
        let gateway = gateway
        let refusal = await change { () throws(AgentCallError) in
            let result = try await gateway.setAppAdapters(wanted).result
            return if case .error(let error)? = result { error } else { nil }
        }
        editor.isSaving = false
        editor.saveError = refusal
        guard refusal == nil else { return false }
        let prefers = Strings.appPrefers(editor.chosen.map(name(of:)))
        say(editor.app, Strings.appAdaptersKept(editor.name, prefers))
        return true
    }

    /// Has an app follow the device's order again; it asks nothing, as removing a rule doesn't.
    public func remove(_ row: AppAdaptersRow) async {
        guard !isBusy else { return }
        let gateway = gateway
        error = await change { () throws(AgentCallError) in
            let result = try await gateway.clearAppAdapters(app: row.id).result
            return if case .error(let error)? = result { error } else { nil }
        }
        if error == nil {
            say(row.id, Strings.appAdaptersCleared(row.name))
        }
    }

    private func say(_ id: String, _ text: String) {
        changed = AdapterChange(id: id, text: text, serial: (changed?.serial ?? 0) + 1)
    }

    /// Runs one change. Returns why it failed, worded, or nil once the agent kept it; the rows
    /// follow the agent's next status.
    private func change(
        _ body: () async throws(AgentCallError) -> ResponseError?
    ) async -> String? {
        isBusy = true
        error = nil
        defer { isBusy = false }
        do {
            return try await body().map(Names.describe)
        } catch {
            return Names.describe(error)
        }
    }
}

/// One chosen adapter in the sheet.
public struct ChosenAdapter: Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    /// Its place, from 1.
    public var place: Int
    public var count: Int
    /// "Ready", "Not connected now".
    public var state: String

    public var canMoveUp: Bool { place > 1 }
    public var canMoveDown: Bool { place < count }

    public var moveUpName: String { Strings.appAdapterMoveUp(name) }
    public var moveDownName: String { Strings.appAdapterMoveDown(name) }
    public var removeName: String { Strings.appAdapterRemove(name) }

    /// "Wi-Fi, 1 of 2, Ready".
    public var accessibleName: String {
        [name, Strings.appAdapterPlace(place, count), state].joined(separator: Strings.nameSeparator)
    }
}

/// An adapter the sheet's Add Adapter menu offers.
public struct AdapterOption: Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var state: String

    /// "Ethernet · In use: tunnel and direct traffic".
    public var label: String { [name, state].joined(separator: Strings.lineSeparator) }
}

/// The sheet's second step: one app's adapters, in order.
@MainActor
@Observable
public final class AppAdaptersEditor: Identifiable {
    public let app: String
    public let name: String
    /// What adding the first app does to the rest of the Mac; nil once there is one.
    public let warning: TrafficWarning?

    @ObservationIgnored private let isNew: Bool
    @ObservationIgnored private let page: AppAdaptersModel

    /// The chosen adapters' ids, first one first.
    public private(set) var chosen: [String]
    /// The last move, addition or removal: the adapter that keeps the focus, and what VoiceOver
    /// says.
    public private(set) var changed: AdapterChange?
    public internal(set) var isSaving = false
    /// Why the agent refused the last save; nil before one.
    public internal(set) var saveError: String?

    init(
        app: String,
        name: String,
        chosen: [String],
        isNew: Bool,
        warning: TrafficWarning?,
        page: AppAdaptersModel
    ) {
        self.app = app
        self.name = name
        self.chosen = chosen
        self.isNew = isNew
        self.warning = warning
        self.page = page
    }

    /// "Adapters for Firefox".
    public var title: String { Strings.appAdaptersFor(name) }

    public var intro: String { Strings.appAdaptersOrder(name) }

    public var listName: String { Strings.appAdaptersList(name) }

    /// "Add Firefox", or "Save Changes" for an app that has adapters already.
    public var saveLabel: String {
        isNew ? Strings.addApp(name) : Strings.appAdaptersSave
    }

    public var isFull: Bool {
        chosen.count >= AppAdaptersModel.limit
    }

    /// The line under the list: the limit, or that an adapter must be chosen.
    public var hint: String? {
        if isFull {
            return Strings.appAdaptersLimit(AppAdaptersModel.limit)
        }
        return chosen.isEmpty ? Strings.appAdaptersNone : nil
    }

    public var canSave: Bool {
        !chosen.isEmpty && !isSaving
    }

    public var canAdd: Bool {
        !isFull && !isSaving && !options.isEmpty
    }

    public var rows: [ChosenAdapter] {
        chosen.enumerated().map { index, id in
            ChosenAdapter(
                id: id,
                name: page.name(of: id),
                place: index + 1,
                count: chosen.count,
                state: page.adapters.first { $0.id == id }.map(AdapterText.choiceState)
                    ?? Strings.adapterAbsent
            )
        }
    }

    /// The adapters that can be added: every one but GrouPN's own tunnel, the loopback and the
    /// chosen ones.
    public var options: [AdapterOption] {
        page.adapters
            .filter { adapter in
                let isOwn =
                    adapter.hasSkipped && [.groupnTunnel, .loopback].contains(adapter.skipped)
                return !isOwn && !chosen.contains(adapter.id)
            }
            .map {
                AdapterOption(
                    id: $0.id,
                    name: page.name(of: $0.id),
                    state: AdapterText.choiceState($0)
                )
            }
    }

    public func add(_ id: String) {
        guard !isFull, !isSaving, !chosen.contains(id) else { return }
        chosen.append(id)
        sayPlace(id)
    }

    /// Removes an adapter; the focus goes to the one that takes its place.
    public func remove(_ id: String) {
        guard !isSaving, let at = chosen.firstIndex(of: id) else { return }
        chosen.remove(at: at)
        let next = chosen.indices.contains(at) ? chosen[at] : chosen.last ?? ""
        say(next, Strings.appAdapterRemoved(page.name(of: id)))
    }

    public func moveUp(_ id: String) {
        move(id, by: -1)
    }

    public func moveDown(_ id: String) {
        move(id, by: 1)
    }

    private func move(_ id: String, by step: Int) {
        guard !isSaving, let at = chosen.firstIndex(of: id), chosen.indices.contains(at + step)
        else { return }
        chosen.swapAt(at, at + step)
        sayPlace(id)
    }

    private func sayPlace(_ id: String) {
        guard let at = chosen.firstIndex(of: id) else { return }
        let place = AdapterText.ordinal(at + 1)
        say(id, Strings.appAdapterMoved(page.name(of: id), place, chosen.count))
    }

    private func say(_ id: String, _ text: String) {
        changed = AdapterChange(id: id, text: text, serial: (changed?.serial ?? 0) + 1)
    }
}

extension AdapterText {
    /// Why an app's new connections do not leave by `adapter`; nil while they may.
    static func reason(_ adapter: PreferredAdapter, _ name: String) -> String? {
        guard adapter.present else { return Strings.appAdapterIsAbsent(name) }
        guard adapter.hasSkipped else { return nil }
        return switch adapter.skipped {
        case .linkDown: Strings.appAdapterIsDown(name)
        case .noAddress: Strings.appAdapterHasNoAddress(name)
        case .noDefaultRoute: Strings.appAdapterHasNoRoute(name)
        case .failing: Strings.appAdapterIsFailing(name)
        default: Strings.appAdapterIsUnusable(name)
        }
    }

    /// What an adapter does now, as the sheet says it. A rule that keeps everything else off it
    /// does not keep an app off it.
    static func choiceState(_ adapter: AdapterStatus) -> String {
        guard adapter.present else { return Strings.adapterAbsent }
        if adapter.usable && kindOf(adapter) == .never {
            return Strings.appAdapterNever
        }
        guard adapter.hasSkipped else { return stateLine(adapter) }
        return switch adapter.skipped {
        case .linkDown: Strings.appAdapterLinkDown
        case .noAddress: Strings.appAdapterNoAddress
        case .noDefaultRoute: Strings.appAdapterNoRoute
        case .tailscale, .vpn: Strings.appAdapterVpn
        case .virtual: Strings.appAdapterVirtual
        case .failing: Strings.skippedFailing
        default: Strings.appAdapterUnusable
        }
    }
}

extension AgentStatus {
    /// How many apps the agent holds to adapters of their own: none without a profile, which
    /// every rule needs, and none where it does not enforce them.
    var activeAppAdapters: UInt32 {
        let findsApps = [.exact, .bestEffort].contains(appRules.enforcement)
        let bindsAdapters = [.exact, .bestEffort].contains(adapterEnforcement)
        guard hasSelection, findsApps, bindsAdapters else { return 0 }
        return UInt32(adapterExceptions.filter { !$0.notEnforceable }.count)
    }
}
