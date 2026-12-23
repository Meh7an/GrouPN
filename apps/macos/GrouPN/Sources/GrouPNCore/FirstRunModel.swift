import AgentContract
import Foundation
import Observation

/// The page a bundle file is chosen on.
public enum FirstRunStep: Sendable, Equatable {
    /// No file yet: drop or choose one.
    case choose
    /// The agent described the file; review it, then import.
    case review
    /// The file was refused, with the reason beside it.
    case fileError
}

/// What importing the reviewed bundle does.
public enum ImportKind: Sendable, Equatable {
    /// The device's first hub, or an agent before contract revision 25, which does not say.
    case first
    /// Another hub beside the ones here, by its id.
    case add(String)
    /// New keys and a new address for the hub `name`, which is here already.
    case replace(id: String, name: String, addressNow: String)
}

/// The hubs already here and the selected one's profile, which an import follows.
struct HubsNow: Sendable {
    var hubs: [HubStatus] = []
    /// How many hubs the device can hold; 0 when the agent does not say.
    var max: UInt32 = 0
    /// The profile in use, or the one the next connect uses.
    var profile: Profile?
}

/// First run's single page (design S5): choose or drop the bundle, review what the agent read
/// from it, then import. The same page serves More, then Import Bundle, and the Hubs page's Add
/// Hub, where the review says whether the bundle adds a hub or replaces one.
@MainActor
@Observable
public final class FirstRunModel {
    /// The largest file taken as a bundle; real bundles are a few kilobytes.
    public static let maxBundleBytes = 1024 * 1024

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private var bundle: [UInt8]?
    private var selectedHub = ""

    public private(set) var step = FirstRunStep.choose
    public private(set) var isWorking = false
    public private(set) var fileName = ""
    public private(set) var device = ""
    public private(set) var kind = ""
    public private(set) var address = ""
    /// The profile to start with; Full by default.
    public var startProfile = Profile.full
    /// What importing the reviewed bundle does; `first` without one.
    public private(set) var importKind = ImportKind.first
    /// The name the added hub gets, as typed.
    public var name = ""
    /// Why the bundle's hub cannot be added; nil while there is room for it.
    public private(set) var limitNote: String?
    /// Why the file was refused, shown at the file.
    public private(set) var fileError: String?
    /// Why an import of a reviewed file failed.
    public private(set) var importError: String?

    /// Called once a bundle is imported, with what that did and whether an added hub should
    /// connect now. That is a call of its own, so that a hub that cannot connect is still added,
    /// and its row on the Hubs page says why it is off.
    @ObservationIgnored public var onImported: ((ImportKind, _ connect: Bool) -> Void)?

    /// Reads the hubs already here.
    @ObservationIgnored var hubsNow: () -> HubsNow = { HubsNow() }

    public init(gateway: any AgentGateway) {
        self.gateway = gateway
    }

    public var canChoose: Bool {
        !isWorking
    }

    public var canImport: Bool {
        step == .review && !isWorking && bundle != nil && limitNote == nil && nameError == nil
    }

    /// The page's title once a bundle is reviewed; nil while the title is the one of what
    /// opened the page.
    public var title: String? {
        switch importKind {
        case .first: nil
        case .add: Strings.addHubTitle
        case .replace(_, let name, _): Strings.replaceHub(name)
        }
    }

    /// What is wrong with the added hub's name.
    public var nameError: String? {
        if case .add = importKind { HubNames.problem(name) } else { nil }
    }

    /// What the import changes, beside the bundle's facts; nil for a first hub.
    public var hubNote: String? {
        switch importKind {
        case .first: nil
        case .add:
            Strings.addHubNote(
                selectedHub,
                nameError == nil ? trimmedName : Strings.addHubThis
            )
        case .replace(_, let name, _): Strings.replaceHubNote(name)
        }
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Goes back to the empty page.
    public func reset() {
        bundle = nil
        step = .choose
        fileName = ""
        fileError = nil
        importError = nil
        startProfile = .full
        importKind = .first
        limitNote = nil
    }

    /// Reads a file the user picked or dropped, and asks the agent what it holds.
    public func load(_ file: PickedFile) async {
        bundle = nil
        fileName = file.name
        importError = nil
        guard let content = file.content else {
            refuse(Strings.errorFileUnreadable)
            return
        }
        guard !content.isEmpty, content.count <= Self.maxBundleBytes else {
            refuse(Strings.errorNotABundle)
            return
        }

        isWorking = true
        defer { isWorking = false }
        let bytes = [UInt8](content)
        do {
            let response = try await gateway.previewBundle(bytes)
            switch response.result {
            case .summary(let summary)?:
                show(summary)
                bundle = bytes
            case .error(let error)?:
                refuse(Names.describe(error))
            case nil:
                refuse(Strings.errorRefused)
            }
        } catch .unavailable {
            refuse(Strings.errorServiceNotRunning)
        } catch {
            refuse(Strings.errorAgentFailure)
        }
    }

    public func importAndConnect() async {
        await importBundle(connect: true)
    }

    public func importOnly() async {
        await importBundle(connect: false)
    }

    /// `connect` is the button's choice for a new hub. A replaced one is left as it is, which
    /// for the selected hub takes its profile and a connect, since the agent leaves it off.
    private func importBundle(connect: Bool) async {
        guard canImport, let bundle else { return }
        let chosen = Names.profiles.contains(startProfile) ? startProfile : .full
        let kind = importKind
        let now = hubsNow()
        let (profile, connectNow, name): (Profile, Bool, String?) =
            switch kind {
            case .first: (chosen, connect, nil)
            case .add: (chosen, false, trimmedName)
            case .replace(let id, _, _):
                (
                    now.profile ?? chosen,
                    now.hubs.contains { $0.id == id && $0.selected && HubState($0) != .off },
                    nil
                )
            }
        importError = nil
        isWorking = true
        defer { isWorking = false }
        do {
            let response = try await gateway.importBundle(
                bundle,
                startProfile: profile,
                connect: connectNow,
                name: name
            )
            switch response.result {
            case .summary?:
                onImported?(kind, connect)
            case .error(let error)?:
                let text = Names.describe(error)
                if Self.isAboutTheFile(error) {
                    refuse(text)
                } else {
                    importError = text
                }
            case nil:
                importError = Strings.errorRefused
            }
        } catch .unavailable {
            importError = Strings.errorServiceNotRunning
        } catch {
            importError = Strings.errorAgentFailure
        }
    }

    private static func isAboutTheFile(_ error: ResponseError) -> Bool {
        guard case .agent(let agent)? = error.kind else { return false }
        switch agent.kind {
        case .bundleForPhone, .bundleNotRecognized: return true
        default: return false
        }
    }

    private func show(_ summary: Groupn_Agent_V1_BundleSummary) {
        device = summary.peer.name
        kind = Strings.kindNodeThisComputer
        address = summary.peer.host.address
        fileError = nil
        takeHub(summary.hasHub ? summary.hub : nil)
        step = .review
    }

    private func takeHub(_ hub: Groupn_Agent_V1_BundleHub?) {
        importKind = .first
        limitNote = nil
        let now = hubsNow()
        guard let hub, let selected = now.hubs.first(where: \.selected) else { return }
        selectedHub = selected.name
        if let here = now.hubs.first(where: { $0.id == hub.id }) {
            importKind = .replace(id: here.id, name: here.name, addressNow: here.address)
            return
        }
        importKind = .add(hub.id)
        name = hub.name
        if now.max > 0 && now.hubs.count >= Int(now.max) {
            limitNote = Strings.hubLimit(now.max)
        }
    }

    private func refuse(_ reason: String) {
        bundle = nil
        importKind = .first
        limitNote = nil
        fileError = reason
        step = .fileError
    }
}
