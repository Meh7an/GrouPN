import AgentContract
import Observation

/// A peer on admin's Services page, with how many services it announces.
public struct AdminServicesPeerRow: Sendable, Hashable, Identifiable {
    public var name: String
    public var kind: DeviceKind
    public var address: String
    public var count: Int

    public var id: String {
        name
    }

    public var kindLabel: String {
        kind == .app ? Strings.kindPhone : Strings.kindNode
    }

    /// " · Node", after the name on the row's first line.
    public var kindSuffix: String {
        " · \(kindLabel)"
    }

    /// "10.66.0.24 · 3 services", the row's second line.
    public var detail: String {
        [address, LanText.count(count, Strings.servicesOne, Strings.servicesMany)]
            .joined(separator: Strings.lineSeparator)
    }

    public var accessibleName: String {
        Strings.adminPeerRowName(name, kindLabel, detail)
    }
}

/// One service of the peer admin is editing.
public struct AdminServiceRow: Sendable, Hashable, Identifiable {
    /// Its place in the peer's list, which every change sends whole.
    public var index: Int
    public var spec: ServiceSpec

    public var id: Int {
        index
    }

    public var name: String {
        spec.name
    }

    /// "TCP 445".
    public var endpoint: String {
        LanText.port(spec.transport, spec.port)
    }

    public var accessibleName: String {
        [name, endpoint].joined(separator: Strings.nameSeparator)
    }

    public var optionsName: String {
        Strings.serviceOptions(name)
    }
}

/// Admin's Services area: every peer with its services, then one peer's list with add, edit
/// and remove. Each change sends the peer's whole list as one signed SetPeerServices, one at a
/// time, and the lists are read again after it. A node that runs the app announces its own list
/// again within a minute, so its page says so.
@MainActor
@Observable
public final class AdminServicesModel {
    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let session: AdminSession
    @ObservationIgnored private var services: [ServiceEntry] = []

    public private(set) var rows: [AdminServicesPeerRow] = []
    /// The peer whose services are open; nil on the list of peers.
    public private(set) var openPeer: AdminServicesPeerRow?
    public private(set) var serviceRows: [AdminServiceRow] = []
    public private(set) var isBusy = false
    public private(set) var error: String?
    /// What the last change did: "Changed the services of nas-04".
    public private(set) var notice: String?

    public init(gateway: any AgentGateway, session: AdminSession) {
        self.gateway = gateway
        self.session = session
    }

    /// "Admin · Services of nas-04" while a peer is open.
    public var title: String {
        openPeer.map { Strings.adminPeerServicesTitle($0.name) } ?? Strings.adminServicesTitle
    }

    /// Why a change to a node's list may not last; nil for a phone or the list of peers.
    public var nodeNote: String? {
        guard let peer = openPeer, peer.kind == .node else { return nil }
        return Strings.adminServicesNodeNote(peer.name)
    }

    public var isEmpty: Bool {
        openPeer != nil && serviceRows.isEmpty
    }

    public var emptyText: String {
        openPeer.map { Strings.noServicesAnnounced($0.name) } ?? ""
    }

    public var canChange: Bool {
        !isBusy
    }

    public var canAdd: Bool {
        canChange && openPeer != nil && !isFull
    }

    /// Says why Add is off when the peer's list is full.
    public var isFull: Bool {
        openPeer != nil && serviceRows.count >= LocalServicesModel.maxServices
    }

    public var fullNote: String {
        Strings.servicesFull(LocalServicesModel.maxServices)
    }

    /// Forgets what was read from the hub before.
    func forget() {
        services = []
        rows = []
        openPeer = nil
        error = nil
        notice = nil
        render()
    }

    /// Reads the peers and every announced service.
    public func load() async {
        let visit = session.hubVisit
        do {
            let peers: [Groupn_Agent_V1_Peer]
            let listed = try await gateway.listPeers().result
            guard visit == session.hubVisit else { return }
            switch listed {
            case .peers(let list):
                peers = list.peers.map(\.peer)
            case .error(let refusal):
                error = Names.describe(refusal)
                return
            case nil:
                error = Strings.errorRefused
                return
            }
            let announced = try await gateway.listServices().result
            guard visit == session.hubVisit else { return }
            switch announced {
            case .services(let list):
                services = list.services
            case .error(let refusal):
                error = Names.describe(refusal)
                return
            case nil:
                error = Strings.errorRefused
                return
            }
            rows = peers
                .sorted { $0.host.number < $1.host.number }
                .map { peer in
                    AdminServicesPeerRow(
                        name: peer.name,
                        kind: peer.kind,
                        address: peer.hasHost ? Names.name(of: peer.host) : "",
                        count: services.count(where: { $0.peer == peer.name })
                    )
                }
            error = nil
            render()
        } catch {
            self.error = Strings.errorUnavailable
        }
    }

    /// Opens one peer's services.
    public func open(_ row: AdminServicesPeerRow) {
        openPeer = row
        notice = nil
        error = nil
        render()
    }

    /// Goes back to the list of peers; false when no peer was open.
    public func close() -> Bool {
        guard openPeer != nil else { return false }
        openPeer = nil
        notice = nil
        render()
        return true
    }

    /// The Add a Service sheet, or the Edit sheet for `row`.
    public func makeEditor(_ row: AdminServiceRow?) -> LocalServiceEditor {
        LocalServiceEditor(
            spec: row?.spec,
            others: serviceRows.filter { $0.index != row?.index }.map(\.spec)
        )
    }

    /// Signs the sheet's service, added or in place of `row`. Returns true once the server took
    /// it; otherwise the sheet shows why and stays open.
    public func saveEditor(_ editor: LocalServiceEditor, _ row: AdminServiceRow?) async -> Bool {
        guard let spec = editor.buildSpec() else { return false }
        var list = serviceRows.map(\.spec)
        if let row, row.index < list.count {
            list[row.index] = spec
        } else {
            list.append(spec)
        }
        editor.isSaving = true
        editor.saveError = nil
        let saved = await set(list)
        editor.isSaving = false
        editor.saveError = saved ? nil : error
        return saved
    }

    public func remove(_ row: AdminServiceRow) async {
        _ = await set(serviceRows.filter { $0.index != row.index }.map(\.spec))
    }

    private func set(_ list: [ServiceSpec]) async -> Bool {
        guard let peer = openPeer, !isBusy else { return false }
        isBusy = true
        error = nil
        notice = nil
        defer { isBusy = false }
        let result = await session.run(.with {
            $0.setPeerServices.name = peer.name
            $0.setPeerServices.services = list
        })
        guard result.succeeded else {
            error = result.error
            return false
        }
        notice = Strings.auditServicesChanged(peer.name)
        await load()
        return true
    }

    /// The open peer's row and services, as last read.
    private func render() {
        if let open = openPeer {
            openPeer = rows.first { $0.name == open.name } ?? open
        }
        guard let peer = openPeer else {
            serviceRows = []
            return
        }
        serviceRows = services
            .filter { $0.peer == peer.name && $0.hasService }
            .enumerated()
            .map { AdminServiceRow(index: $0.offset, spec: $0.element.service) }
    }
}
