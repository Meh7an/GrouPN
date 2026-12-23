import AgentContract
import Foundation
import Observation

/// A change to the hubs. Each names the hub by its id, which a rename keeps.
public enum HubCall: Sendable, Equatable {
    case select(String)
    case connect(String)
    /// Also stops a connect in progress.
    case disconnect(String)
    case rename(String, name: String)
    case remove(String)

    var hub: String {
        switch self {
        case .select(let id), .connect(let id), .disconnect(let id), .rename(let id, _),
            .remove(let id):
            id
        }
    }
}

/// What a row's button does.
public enum HubAction: Sendable, Equatable {
    case connect
    case disconnect
    case cancel

    public var label: String {
        switch self {
        case .connect: Strings.actionConnect
        case .disconnect: Strings.actionDisconnect
        case .cancel: Strings.actionCancel
        }
    }

    /// The button's accessible name: "Disconnect office".
    func name(_ hub: String) -> String {
        switch self {
        case .connect: Strings.connectHub(hub)
        case .disconnect: Strings.disconnectHub(hub)
        case .cancel: Strings.cancelHub(hub)
        }
    }

    public func call(_ id: String) -> HubCall {
        self == .connect ? .connect(id) : .disconnect(id)
    }
}

/// The line under a hub that needs a word more.
public struct HubNote: Sendable, Equatable {
    public var text: String
    public var isError: Bool
}

/// A hub's row on the Hubs page.
public struct HubRow: Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var isSelected: Bool
    public var state: HubState
    /// "Connected · LAN only".
    public var stateLine: String
    public var note: HubNote?
    public var action: HubAction?
    /// The button's accessible name; empty without a button.
    public var actionName: String
    public var optionsName: String
    /// The address Copy My Address copies.
    public var address: String
}

/// The Rename Hub sheet.
@MainActor
@Observable
public final class RenameHub: Identifiable {
    public nonisolated let id: String
    /// The name the hub has now.
    public let name: String

    /// A text field writes its text back as it takes focus; only a change drops the refusal.
    public var input: String {
        didSet {
            if input != oldValue {
                refusal = nil
            }
        }
    }

    public fileprivate(set) var isSaving = false
    fileprivate var refusal: String?

    init(_ hub: HubStatus) {
        id = hub.id
        name = hub.name
        input = hub.name
    }

    public var title: String {
        Strings.renameHubTitle(name)
    }

    public var note: String {
        Strings.renameHubNote(name)
    }

    /// What is wrong with the name typed, or why the agent refused it.
    public var error: String? {
        HubNames.problem(input) ?? refusal
    }

    public var canSave: Bool {
        !isSaving && HubNames.problem(input) == nil && newName.lowercased() != name.lowercased()
    }

    fileprivate var newName: String {
        input.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

/// The Remove question.
public struct RemoveHub: Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var body: String

    public var title: String {
        Strings.removeHubTitle(name)
    }

    public var confirmLabel: String {
        Strings.removeHub(name)
    }
}

/// What VoiceOver says about the hubs that changed; the number tells two of the same apart.
public struct HubAnnouncement: Sendable, Equatable {
    public var number: Int
    public var text: String
}

/// The hubs this device has joined (design/screens/ScreenHubs.dc.html): the Hubs page, its rename
/// sheet and remove question, and the changes the menu-bar menu makes. The page and the menu
/// list hubs by slot, so a row keeps its place when another hub is selected.
@MainActor
@Observable
public final class HubsModel {
    /// Why the last change failed.
    private enum Failure {
        /// The hub's network overlaps the one of a hub that is on.
        case conflict
        case other(String)
    }

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private var isKnown = false

    /// By slot.
    public private(set) var all: [HubStatus] = []
    /// How many hubs the device can hold; 0 when the agent does not say.
    public private(set) var max: UInt32 = 0
    private var isReachable = false
    private var isBusy = false
    private var failure: (hub: String, why: Failure)?

    /// The hub the rename sheet is for; nil while it is closed.
    public var renaming: RenameHub?
    /// The hub the remove question is about; nil while it is closed.
    public var removing: RemoveHub?
    /// Counts the picks answered or dropped. A radio button the user moved keeps showing its own
    /// choice until it is drawn again, so the page redraws the rows when this changes.
    public private(set) var selectionShown = 0
    /// The last news of a hub that is not selected; Status's title speaks for the selected one.
    public private(set) var announcement: HubAnnouncement?

    public init(gateway: any AgentGateway) {
        self.gateway = gateway
    }

    /// Takes the hubs of a status. A hub that is gone takes its dialog and error with it.
    public func apply(_ status: AgentStatus) {
        let hubs = status.hubs
        if isKnown {
            announce(hubs)
        }
        isKnown = true
        isReachable = true
        all = hubs
        max = status.maxProfiles
        if let renaming, find(renaming.id) == nil {
            self.renaming = nil
        }
        if let removing, find(removing.id) == nil {
            self.removing = nil
        }
        if let failure, find(failure.hub) == nil {
            self.failure = nil
        }
    }

    /// The agent does not answer now: the hubs stay on screen with every action off.
    public func setLost() {
        isReachable = false
    }

    /// The agent is away: the dialogs close, and the next status is news to nobody.
    public func setUnreachable() {
        isReachable = false
        isKnown = false
        failure = nil
        closeDialogs()
    }

    public func closeDialogs() {
        renaming = nil
        removing = nil
    }

    private func announce(_ hubs: [HubStatus]) {
        let news = hubs.filter { !$0.selected }.compactMap { hub -> String? in
            guard let before = find(hub.id).map(HubState.init) else { return nil }
            let now = HubState(hub)
            return before == now ? nil : now.announcement(hub.name)
        }
        guard !news.isEmpty else { return }
        announcement = HubAnnouncement(
            number: (announcement?.number ?? 0) + 1,
            text: news.joined(separator: ". ")
        )
    }

    // MARK: What the page shows

    func find(_ id: String) -> HubStatus? {
        all.first { $0.id == id }
    }

    public var selected: HubStatus? {
        all.first(where: \.selected)
    }

    /// Whether the device holds as many hubs as it can; an agent before contract revision 25
    /// does not say, and refuses the import instead.
    public var isFull: Bool {
        max > 0 && all.count >= Int(max)
    }

    /// Why Add Hub is off; nil while there is room.
    public var limitNote: String? {
        isFull ? Strings.hubLimit(max) : nil
    }

    public var canAdd: Bool {
        isReachable && !isFull
    }

    /// Whether a row's button or menu can act now.
    public var canAct: Bool {
        isReachable && !isBusy
    }

    /// "2 of 3 connected", with how many can't be reached.
    public var summary: String {
        let connected = Strings.hubsConnected(all.connectedCount, all.count)
        let unreachable = all.filter { HubState($0) == .unreachable }.count
        return unreachable == 0
            ? connected
            : [connected, Strings.hubsUnreachable(unreachable)]
                .joined(separator: Strings.lineSeparator)
    }

    public func rows(_ rules: RuleLists) -> [HubRow] {
        all.map { row($0, rules) }
    }

    private func row(_ hub: HubStatus, _ rules: RuleLists) -> HubRow {
        let state = HubState(hub)
        let used = rules.count(through: hub.id)
        let after: String? =
            switch state {
            case _ where hub.selected: Strings.hubSelected
            case .connected: Strings.hubLanOnly
            case .off where hub.hasExitUp && !hub.exitUp: nil
            case .off where used == 1: Strings.hubUsedByOne
            case .off where used > 1: Strings.hubUsedByMany(used)
            default: nil
            }
        let action: HubAction? =
            switch state {
            case .off: .connect
            case _ where hub.selected: nil
            case .connecting: .cancel
            case .connected, .reconnecting, .unreachable: .disconnect
            }
        return HubRow(
            id: hub.id,
            name: hub.name,
            isSelected: hub.selected,
            state: state,
            stateLine: [state.text, after].compactMap { $0 }
                .joined(separator: Strings.lineSeparator),
            note: note(hub, state, used),
            action: action,
            actionName: action?.name(hub.name) ?? "",
            optionsName: Strings.hubOptions(hub.name),
            address: hub.address
        )
    }

    private func note(_ hub: HubStatus, _ state: HubState, _ used: Int) -> HubNote? {
        if let text = error(hub) {
            return HubNote(text: text, isError: true)
        }
        // An off hub that a rule names has its exit tried all the same.
        let isSkipping =
            state == .off && !hub.selected && used > 0 && hub.hasExitUp && !hub.exitUp
        guard state == .unreachable || isSkipping else { return nil }
        return HubNote(
            text: used == 0 || hub.selected
                ? Strings.keepsTrying : Strings.hubKeepsTryingRules(hub.name, used),
            isError: false
        )
    }

    /// What is wrong with the first hub something is wrong with, as its row says it, for a
    /// change made away from the page.
    public var errorText: String? {
        all.lazy.compactMap(error).first
    }

    /// Why the last change to `hub` failed, or why the agent keeps it off. Two hubs on one
    /// network read the same either way, and only while the other one is still in the way.
    private func error(_ hub: HubStatus) -> String? {
        let why = failure.flatMap { $0.hub == hub.id ? $0.why : nil }
        let isConflict = if case .conflict? = why { true } else { false }
        if HubState(hub) == .off, isConflict || hub.hasRefused, let other = inTheWay(of: hub) {
            return Strings.hubOverlap(hub.name, other.name, hub.overlay)
        }
        switch why {
        case .conflict?: return nil
        case .other(let text)?: return text
        case nil: return hub.hasRefused ? hub.refused : nil
        }
    }

    /// A hub that is on, on the network `hub` needs.
    private func inTheWay(of hub: HubStatus) -> HubStatus? {
        guard let network = Ipv4Network(hub.overlay) else { return nil }
        return all.first { other in
            other.id != hub.id && HubState(other) != .off
                && Ipv4Network(other.overlay)?.overlaps(network) == true
        }
    }

    // MARK: Changes

    /// Makes one change. Nothing moves ahead of the agent: the status stream brings what
    /// changed. Nothing is sent while another change is on its way, the agent is away, the hub
    /// is gone, or it would change nothing.
    public func change(_ call: HubCall) async {
        guard canAct, isChange(call) else {
            selectionShown += 1
            return
        }
        failure = await send(call).map { (call.hub, $0) }
    }

    /// Connects a hub just added, which a status may not list yet.
    func connectAdded(_ id: String) async {
        guard canAct else { return }
        failure = await send(.connect(id)).map { (id, $0) }
    }

    private func isChange(_ call: HubCall) -> Bool {
        guard let hub = find(call.hub) else { return false }
        return switch call {
        case .select, .remove: !hub.selected
        case .connect: HubState(hub) == .off
        case .disconnect: HubState(hub) != .off
        case .rename: true
        }
    }

    private func send(_ call: HubCall) async -> Failure? {
        isBusy = true
        failure = nil
        defer {
            isBusy = false
            selectionShown += 1
        }
        do {
            guard let refusal = try await request(call) else { return nil }
            if case .agent(let agent)? = refusal.kind, case .profileConflict? = agent.kind {
                return .conflict
            }
            return .other(Names.describe(refusal))
        } catch {
            return .other(Names.describe(error))
        }
    }

    private func request(_ call: HubCall) async throws(AgentCallError) -> ResponseError? {
        switch call {
        case .select(let id): try await gateway.selectProfile(id).responseError
        case .connect(let id): try await gateway.connectProfile(id).responseError
        case .disconnect(let id): try await gateway.disconnectProfile(id).responseError
        case .rename(let id, let name):
            try await gateway.renameProfile(id, name: name).responseError
        case .remove(let id): try await gateway.removeProfile(id).responseError
        }
    }

    public func openRename(_ id: String) {
        renaming = find(id).map(RenameHub.init)
    }

    /// Sends the name the sheet holds, and closes the sheet once the agent took it; a refused
    /// one stays, with why.
    public func saveRename(_ dialog: RenameHub) async {
        guard dialog.canSave, canAct, find(dialog.id) != nil else { return }
        dialog.isSaving = true
        let why = await send(.rename(dialog.id, name: dialog.newName))
        dialog.isSaving = false
        switch why {
        case nil:
            if renaming === dialog {
                renaming = nil
            }
        case .conflict?: dialog.refusal = Strings.errorRefused
        case .other(let text)?: dialog.refusal = text
        }
    }

    /// Asks before `id` is removed. The selected hub cannot be: another one is selected first.
    public func openRemove(_ id: String, _ rules: RuleLists) {
        guard let hub = find(id), !hub.selected else { return }
        let used = rules.count(through: id)
        let texts = [
            Strings.removeHubBody(hub.name),
            used > 0 ? Strings.removeHubRules(hub.name, used) : nil,
        ]
        removing = RemoveHub(
            id: id,
            name: hub.name,
            body: texts.compactMap { $0 }.joined(separator: "\n\n")
        )
    }
}

extension RuleLists {
    /// How many rules name the hub `id`.
    fileprivate func count(through id: String) -> Int {
        (always + never).filter { $0.hasProfile && $0.profile == id }.count
    }
}

extension Groupn_Agent_V1_ConnectProfileResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_DisconnectProfileResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_SelectProfileResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_RenameProfileResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}

extension Groupn_Agent_V1_RemoveProfileResponse {
    var responseError: ResponseError? {
        if case .error(let error)? = result { error } else { nil }
    }
}
