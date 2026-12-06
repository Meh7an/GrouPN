import AgentContract
import Observation

/// This device's services page (design/screens/ScreenServices.dc.html): each service with a
/// switch that announces it or hides it from peers, plus add, edit and remove. The agent keeps
/// the list in any state and announces it once it reaches the server, so the page works while
/// off too. Every change sends the whole list, one change at a time, and the page then shows
/// the list as the agent saved it.
@MainActor
@Observable
public final class LocalServicesModel {
    /// The most services one device may announce, as the agent and server allow.
    public static let maxServices = 64

    @ObservationIgnored private let gateway: any AgentGateway

    private var saved: [LocalService] = []

    /// Whether a list was read since the app started.
    public private(set) var isLoaded = false
    /// A read or a save is in flight.
    public private(set) var isBusy = false
    /// Why the last read or save failed; nil after one that worked.
    public private(set) var error: String?
    /// Counts the lists shown. A switch the user moved keeps showing its own state until it is
    /// drawn again, so rows redraw when this changes.
    public private(set) var rowsShown = 0

    public init(gateway: any AgentGateway) {
        self.gateway = gateway
    }

    public var rows: [LocalServiceRow] {
        saved.enumerated().map { LocalServiceRow($0.element, index: $0.offset) }
    }

    /// The Services view's link: "This device's services · 1 announced".
    public var linkLabel: String {
        isLoaded
            ? Strings.localServicesLink(saved.filter(\.announced).count)
            : Strings.localServicesLinkLoading
    }

    /// The first read is in flight: the page shows it is loading.
    public var isFirstLoad: Bool {
        isBusy && !isLoaded
    }

    public var canEdit: Bool {
        isLoaded && !isBusy
    }

    public var canAdd: Bool {
        canEdit && saved.count < Self.maxServices
    }

    public var isEmpty: Bool {
        isLoaded && saved.isEmpty
    }

    public var hasRows: Bool {
        !saved.isEmpty
    }

    /// No read worked yet: the page shows the error with Try Again.
    public var isLoadFailed: Bool {
        !isLoaded && error != nil
    }

    /// Says why the add button is off when the list is full.
    public var isFull: Bool {
        isLoaded && saved.count >= Self.maxServices
    }

    public var fullNote: String {
        Strings.servicesFull(Self.maxServices)
    }

    /// Reads the list again; nothing happens while a change is in flight.
    public func load() async {
        guard !isBusy else { return }
        isBusy = true
        defer {
            isBusy = false
            rowsShown += 1
        }
        do {
            switch try await gateway.listLocalServices().result {
            case .services(let list):
                saved = list.services
                isLoaded = true
                error = nil
            case .error(let refusal):
                error = Names.describe(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch {
            self.error = Strings.errorUnavailable
        }
    }

    /// A row's switch moved. A refused change puts the switch back.
    public func setAnnounced(_ row: LocalServiceRow, _ announced: Bool) async {
        guard row.announced != announced, row.index < saved.count else { return }
        var changed = saved[row.index]
        changed.announced = announced
        await save(replacing(row.index, with: changed))
    }

    public func remove(_ row: LocalServiceRow) async {
        guard row.index < saved.count else { return }
        var list = saved
        list.remove(at: row.index)
        await save(list)
    }

    /// The add sheet, or the edit sheet for `row`.
    public func makeEditor(_ row: LocalServiceRow?) -> LocalServiceEditor {
        let index = row.map(\.index).flatMap { $0 < saved.count ? $0 : nil }
        let others = saved.enumerated().filter { $0.offset != index }.map(\.element)
        return LocalServiceEditor(editing: index.map { saved[$0] }, others: others)
    }

    /// Saves the sheet's service, added or in place of `row`. Returns true once the agent saved
    /// it; otherwise the sheet shows why and stays open.
    public func saveEditor(_ editor: LocalServiceEditor, _ row: LocalServiceRow?) async -> Bool {
        guard let service = editor.build() else { return false }
        let list =
            if let row, row.index < saved.count {
                replacing(row.index, with: service)
            } else {
                saved + [service]
            }
        editor.isSaving = true
        editor.saveError = nil
        let done = await save(list)
        editor.isSaving = false
        editor.saveError = done ? nil : error
        return done
    }

    private func replacing(_ index: Int, with service: LocalService) -> [LocalService] {
        var list = saved
        list[index] = service
        return list
    }

    @discardableResult
    private func save(_ services: [LocalService]) async -> Bool {
        guard canEdit else {
            rowsShown += 1
            return false
        }
        isBusy = true
        error = nil
        defer {
            isBusy = false
            rowsShown += 1
        }
        do {
            switch try await gateway.setLocalServices(services).result {
            case .services(let list):
                saved = list.services
                return true
            case .error(let refusal):
                error = Names.describe(refusal)
            case nil:
                error = Strings.errorRefused
            }
        } catch {
            self.error = Strings.errorUnavailable
        }
        return false
    }
}
