import AgentContract
import Observation

/// A peer on the admin lists, this device included.
public struct AdminPeerRow: Sendable, Hashable, Identifiable {
    public var name: String
    public var kind: DeviceKind
    public var address: String
    public var subnets: String
    /// The names an admin gave it besides its own, in their order.
    public var names: [String] = []
    /// A phone that runs GrouPN's Android app: its bundle is also shown as a code to scan.
    public var groupnApp = false

    public var id: String {
        name
    }

    public var kindLabel: String {
        if groupnApp {
            return Strings.kindAndroidPhone
        }
        return kind == .app ? Strings.kindPhone : Strings.kindNode
    }

    /// " · Node", after the name on the row's first line.
    public var kindSuffix: String {
        " · \(kindLabel)"
    }

    public var optionsName: String {
        Strings.adminPeerOptions(name)
    }

    /// "10.66.0.24 · 192.168.50.0/24", the row's second line.
    public var detail: String {
        subnets.isEmpty ? address : "\(address) · \(subnets)"
    }

    public var revokeTitle: String {
        Strings.adminRevokeTitle(name)
    }

    /// "Also bank, files", the row's last line; nil for a peer with its own name only.
    public var also: String? {
        PeerNames.alsoLine(names)
    }

    /// Whether the peer has `name`, as its own or by hand.
    func has(_ name: String) -> Bool {
        self.name == name || names.contains(name)
    }

    /// The confirmation's text, with what happens to the names the peer was given.
    public var revokeBody: String {
        let body = Strings.adminRevokeBody(name)
        return names.isEmpty ? body : "\(body) \(Strings.adminRevokeNames(names))"
    }

    public var revokeButton: String {
        Strings.adminRevokeButton(name)
    }

    public var moveTitle: String {
        Strings.adminMoveTitle(name)
    }

    public var moveIntro: String {
        Strings.adminMoveIntro(name, address)
    }

    public var accessibleName: String {
        Strings.adminPeerRowName(name, also: also, kindLabel, detail)
    }
}

/// Admin's Peers and Bundles pages (design/screens/ScreenAdmin.dc.html): every peer with add,
/// move to another address, revoke and save its bundle. Each change is signed and audited, one
/// at a time, and the list is read again after it.
@MainActor
@Observable
public final class AdminPeersModel {
    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let session: AdminSession
    @ObservationIgnored private let saver: any FileSaver
    /// What the selected hub's addresses start with: "10.66.0.". A hub's network is a /24.
    @ObservationIgnored private var overlayPrefix = ""

    /// The selected hub's name.
    private var hub: String?
    /// Whether the hub takes names set by hand; an older one does not. Nil before its peers were
    /// read.
    private var takesNames: Bool?

    public private(set) var rows: [AdminPeerRow] = []
    public private(set) var isBusy = false
    public private(set) var error: String?
    /// What the last change did, such as "Revoked laptop-02".
    public private(set) var notice: String?
    /// The peer just added, whose bundle the page offers; nil otherwise.
    public private(set) var added: String?
    /// A GrouPN phone's bundle code while it is shown; it holds the phone's keys.
    public private(set) var code: BundleCode?

    public init(gateway: any AgentGateway, session: AdminSession, saver: any FileSaver) {
        self.gateway = gateway
        self.session = session
        self.saver = saver
    }

    /// "Add, re-address or revoke · 6 peers", the admin hub's Peers row.
    public var hubDetail: String {
        Strings.adminHubPeersDetail(Strings.adminPeerCount(rows.count))
    }

    public var canChange: Bool {
        !isBusy
    }

    public var addedNotice: String {
        added.map(Strings.adminAddedSaveBundle) ?? ""
    }

    /// Takes this device's address, which is in the selected hub's network.
    func setAddress(_ address: String) {
        overlayPrefix = address.lastIndex(of: ".").map { String(address[...$0]) } ?? ""
    }

    func setHub(_ name: String?) {
        if hub != name {
            hub = name
        }
    }

    /// Forgets what was read from the hub before.
    func forget() {
        takesNames = nil
        rows = []
        error = nil
        notice = nil
        added = nil
        code = nil
    }

    /// Reads the peers from the server.
    public func load() async {
        let visit = session.hubVisit
        do {
            let answer = try await gateway.listPeers().result
            guard visit == session.hubVisit else { return }
            switch answer {
            case .peers(let list):
                rows = list.peers
                    .sorted { $0.peer.host.number < $1.peer.host.number }
                    .map(Self.row)
                takesNames = list.takesManualNames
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

    public func newAddForm() -> AddPeerForm {
        AddPeerForm(prefix: overlayPrefix)
    }

    /// Fills the Add a Peer form's address with the lowest free number; a failed read shows
    /// above the form.
    public func prepare(_ form: AddPeerForm) async {
        form.error = await loadFree(into: form.host, fillLowest: true)
    }

    public func newMoveField(_ row: AdminPeerRow) -> HostField {
        let number = row.address.hasPrefix(overlayPrefix)
            ? String(row.address.dropFirst(overlayPrefix.count))
            : row.address
        return HostField(prefix: overlayPrefix, current: HostNumbers.parse(number))
    }

    /// Fills a host field's suggestions from the server's free numbers; returns why it could
    /// not, or nil.
    public func loadFree(into field: HostField, fillLowest: Bool) async -> String? {
        do {
            switch try await gateway.listFreeAddresses().result {
            case .free(let list):
                let free = list.hosts.map(\.number)
                field.setFree(free, fillLowest: fillLowest)
                return free.isEmpty ? Strings.errorPoolFull : nil
            case .error(let refusal):
                return Names.describe(refusal)
            case nil:
                return Strings.errorRefused
            }
        } catch {
            return Strings.errorUnavailable
        }
    }

    /// Adds the form's peer. Returns true once added; otherwise the reason shows on the form's
    /// field or above it.
    public func add(_ form: AddPeerForm) async -> Bool {
        guard let peer = form.toPeer(), !isBusy else { return false }
        form.isBusy = true
        form.error = nil
        let result = await run(.with { $0.addPeer.peer = peer })
        form.isBusy = false
        guard let outcome = result.outcome else {
            show(result, on: form)
            return false
        }
        if case .peerAdded(let added)? = outcome.outcome, added.hasPeer {
            self.added = added.peer.name
        } else {
            self.added = peer.name
        }
        notice = nil
        return true
    }

    /// Moves a peer to the field's number; false with the reason on the field.
    public func move(_ row: AdminPeerRow, to field: HostField) async -> Bool {
        guard field.isValid, let host = field.host, !isBusy else { return false }
        let result = await run(.with {
            $0.readdressPeer.name = row.name
            $0.readdressPeer.host.number = host
        })
        guard result.succeeded else {
            field.error = result.error
            return false
        }
        notice = Strings.adminMoved(row.name, overlayPrefix + String(host))
        return true
    }

    /// Whether a peer's menu has Names….
    public var canNamePeers: Bool {
        takesNames == true
    }

    /// The line under the peers for a hub from before names set by hand; nil for one that takes
    /// them, and with an agent that does not know names itself (`knowsNames`).
    public func oldNamesHub(knowsNames: Bool) -> String? {
        guard knowsNames, takesNames == false, let hub else { return nil }
        return Strings.adminNamesOldHub(hub)
    }

    /// The Names sheet of a peer; nil where the hub takes none.
    public func newNamesForm(_ row: AdminPeerRow) -> PeerNamesForm? {
        guard canNamePeers, let hub else { return nil }
        return PeerNamesForm(row, hub: hub, peers: rows)
    }

    /// Reads the hub's list again for the sheet, so it starts from what the hub has now.
    public func prepare(_ form: PeerNamesForm) async {
        await load()
        form.finishRead(rows, failure: error)
    }

    /// Signs the peer's whole list of names once, a typed one included. Returns true once saved. A
    /// name another peer took meanwhile is marked in the list; any other refusal shows above it.
    public func saveNames(_ form: PeerNamesForm) async -> Bool {
        guard !isBusy, let action = form.beginSave() else { return false }
        let result = await run(action)
        if result.succeeded {
            notice = Strings.auditNamesChanged(form.peer)
            return true
        }
        if case .nameTaken(let taken)? = result.refusal?.code, form.refuse(taken: taken.name) {
            await load()
            form.finishRead(rows, failure: error)
        } else {
            form.fail(result.error)
        }
        return false
    }

    /// Revokes a peer, once the user confirmed it.
    public func revoke(_ row: AdminPeerRow) async {
        guard !isBusy else { return }
        let result = await run(.with { $0.revokePeer.name = row.name })
        if result.succeeded {
            notice = Strings.adminRevoked(row.name)
            if added == row.name {
                added = nil
            }
        } else {
            error = result.error
        }
    }

    /// Exports a peer's bundle and saves it where the user picks: a node's one file through a
    /// save panel, a phone's profiles into a folder.
    public func saveBundle(_ name: String) async {
        guard !isBusy else { return }
        let result = await run(.with { $0.exportBundle.name = name }, reload: false)
        guard let outcome = result.outcome else {
            error = result.error
            return
        }
        guard case .bundleExported(let bundle)? = outcome.outcome else {
            error = Strings.errorRefused
            return
        }
        let files = bundle.files.isEmpty ? [bundle.file] : bundle.files
        let saved = files.count == 1
            ? await saver.save(files[0])
            : await saver.saveIntoFolder(files)
        switch saved {
        case .saved: notice = Strings.adminBundleSaved(name)
        case .exists: notice = Strings.adminBundleExists
        case .failed: notice = Strings.adminBundleFailed
        case .cancelled: notice = nil
        }
        if saved == .saved && added == name {
            added = nil
        }
    }

    /// Exports a GrouPN phone's bundle and shows it as a code for two minutes, never saving it.
    public func showCode(_ name: String) async {
        guard !isBusy else { return }
        let result = await run(.with { $0.exportBundle.name = name }, reload: false)
        guard let outcome = result.outcome else {
            error = result.error
            return
        }
        guard case .bundleExported(let bundle)? = outcome.outcome,
            bundle.hasQr,
            let shown = BundleCode(name: name, qr: bundle.qr)
        else {
            error = Strings.errorRefused
            return
        }
        code = shown
        if added == name {
            added = nil
        }
        try? await Task.sleep(for: BundleCode.shownFor)
        if code?.id == shown.id {
            code = nil
        }
    }

    public func hideCode() {
        code = nil
    }

    public func dismissAdded() {
        added = nil
    }

    private func run(_ action: AdminAction, reload: Bool = true) async -> AdminResult {
        isBusy = true
        error = nil
        defer { isBusy = false }
        let result = await session.run(action)
        if result.succeeded && reload {
            await load()
        }
        return result
    }

    private func show(_ result: AdminResult, on form: AddPeerForm) {
        switch result.refusal?.code {
        case .addressTaken: form.host.error = result.error
        case .nameTaken(let taken):
            let owner = rows.first { $0.has(taken.name) }?.name
            form.nameError =
                owner.map { Strings.errorNameUsed(taken.name, $0) } ?? result.error
        default: form.error = result.error
        }
    }

    private static func row(_ status: Groupn_Agent_V1_PeerStatus) -> AdminPeerRow {
        let peer = status.peer
        return AdminPeerRow(
            name: peer.name,
            kind: peer.kind,
            address: peer.hasHost ? Names.name(of: peer.host) : "",
            subnets: peer.subnets.joined(separator: ", "),
            names: status.manualNames,
            groupnApp: peer.groupnApp
        )
    }
}
