import AgentContract
import Observation

/// What the Admin page shows.
public enum AdminSection: Sendable, Equatable {
    /// Admin needs the VPN up in LAN or Full.
    case unavailable
    /// Pick a key from the SSH agent and unlock.
    case unlock
    /// Unlocked: the list of admin areas.
    case hub
    case peers
    case bundles
    case auditLog
    /// Every peer with its service count.
    case services
    /// One peer's services, opened from the Services list.
    case peerServices
    case settings
}

/// A key on the unlock page.
public struct AdminKeyRow: Sendable, Hashable, Identifiable {
    public let key: SshKey

    public init(_ key: SshKey) {
        self.key = key
    }

    public var id: String {
        key.fingerprint
    }

    /// "you@laptop-07 · ed25519", or "Security key · sk-ed25519".
    public var title: String {
        let name = !key.comment.isEmpty
            ? key.comment
            : key.isSecurityKey ? Strings.adminSecurityKey : Strings.adminSshKey
        return Strings.adminKeyTitle(
            name,
            key.isSecurityKey ? Strings.adminKindSk : Strings.adminKindEd25519
        )
    }

    public var detail: String {
        key.isSecurityKey ? Strings.adminKeyTouch(key.fingerprint) : key.fingerprint
    }
}

/// The Admin page (More, then Admin; design/screens/ScreenAdmin.dc.html): unlock with a key
/// from the SSH agent, then Peers, Bundles, Services, Server settings and the audit log. Admin
/// works only while the VPN is up in LAN or Full, since the server answers only over the
/// overlay; leaving that state locks it.
@MainActor
@Observable
public final class AdminModel {
    @ObservationIgnored private var reachable = false
    @ObservationIgnored private var isOpen = false
    /// The id of the selected hub, which every action goes to.
    @ObservationIgnored private var hub: String?

    public let session: AdminSession
    public let peers: AdminPeersModel
    public let audit: AuditLogModel
    public let services: AdminServicesModel
    public let settings: AdminSettingsModel

    public private(set) var section = AdminSection.unavailable
    public private(set) var unavailableBody = ""
    public private(set) var keys: [AdminKeyRow] = []
    public var selectedKey: AdminKeyRow?
    public private(set) var isLoadingKeys = false
    /// Why no keys show: no agent, an empty agent, or one with no key the server accepts.
    public private(set) var noKeysText = Strings.adminNoKeys
    public private(set) var unlockError: String?
    public private(set) var isUnlocking = false
    /// The selected hub's name, which the page shows beside a way to change it; nil with one
    /// hub.
    public private(set) var hubName: String?

    public init(
        gateway: any AgentGateway,
        agent: any SshAgent,
        saver: any FileSaver,
        clipboard: any Clipboard,
        clock: StatusClock = .system
    ) {
        session = AdminSession(gateway: gateway, agent: agent, clock: clock)
        peers = AdminPeersModel(gateway: gateway, session: session, saver: saver)
        audit = AuditLogModel(session: session, clock: clock)
        services = AdminServicesModel(gateway: gateway, session: session)
        settings = AdminSettingsModel(session: session, clipboard: clipboard)
        session.onKeyChanged = { [weak self] in
            self?.keyChanged()
        }
    }

    /// The page's heading for its section.
    public var title: String {
        switch section {
        case .peers: Strings.adminPeersTitle
        case .bundles: Strings.adminBundlesTitle
        case .auditLog: Strings.adminAuditTitle
        case .services, .peerServices: services.title
        case .settings: Strings.adminSettingsTitle
        case .hub: hubName.map(Strings.adminTitleFor) ?? Strings.adminTitle
        case .unavailable, .unlock: Strings.adminUnlockTitle
        }
    }

    /// Back leads from an admin area to the hub, and from the hub off the page.
    public var canGoBack: Bool {
        ![.unavailable, .unlock, .hub].contains(section)
    }

    /// The agent answered with no usable key, or no agent answered.
    public var hasNoKeys: Bool {
        !isLoadingKeys && keys.isEmpty
    }

    public var canPickKey: Bool {
        !isUnlocking
    }

    public var canUnlock: Bool {
        selectedKey != nil && !isUnlocking
    }

    /// "Touch the key when it blinks" while a security key signs.
    public var signingHint: String? {
        isUnlocking && selectedKey?.key.isSecurityKey == true ? Strings.adminTouchKey : nil
    }

    /// "Unlocked as you@laptop-07. Each change asks your key to sign."
    public var unlockedAs: String {
        guard let key = session.key else { return "" }
        return Strings.adminUnlockedAs(key.comment.isEmpty ? key.fingerprint : key.comment)
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        peers.setAddress(status.hasAddress ? status.address : "")
        peers.setHub(status.selectedHub?.name)
        followHub(status)
        let selection = status.activeSelection ?? (status.hasSelection ? status.selection : nil)
        let internet = selection?.profile == .internet
        let connected: Bool
        if case .connected? = status.connection.state {
            connected = true
        } else {
            connected = false
        }
        setReachable(
            connected && !internet,
            internet ? Strings.adminNeedsLan : Strings.adminNeedsConnection
        )
    }

    /// Another selected hub has its own admins, peers and settings: admin locks at once and
    /// forgets what it read from the one before.
    private func followHub(_ status: AgentStatus) {
        hubName = status.namedHub
        let selected = status.selectedHub?.id
        guard selected != hub else { return }
        let isFirst = hub == nil
        hub = selected
        if isFirst {
            return
        }
        peers.forget()
        audit.forget()
        services.forget()
        settings.forget()
        session.leaveHub()
    }

    /// The agent stopped answering.
    public func setUnreachable() {
        setReachable(false, Strings.errorUnavailable)
    }

    /// The shell opened the page: the hub when unlocked, else the unlock page.
    public func open() async {
        isOpen = true
        guard reachable else {
            section = .unavailable
            return
        }
        if session.checkExpiry() {
            section = .hub
            await peers.load()
        } else {
            showUnlock()
            await loadKeys()
        }
    }

    /// The shell left the page; admin stays unlocked until it locks.
    public func close() {
        isOpen = false
    }

    /// Command-R: reads the section's list again.
    public func refresh() async {
        switch section {
        case .unlock: await loadKeys()
        case .hub, .peers, .bundles: await peers.load()
        case .auditLog: await audit.load()
        case .services, .peerServices: await services.load()
        case .settings: await settings.load()
        case .unavailable: break
        }
    }

    /// Goes from one peer's services to the Services list, and from an admin area to the hub;
    /// false when there is no area open.
    public func back() -> Bool {
        guard canGoBack else { return false }
        if !session.checkExpiry() {
            section = .unlock
        } else if section == .peerServices && services.close() {
            section = .services
        } else {
            section = .hub
        }
        return true
    }

    public func openSection(_ section: AdminSection) async {
        guard session.checkExpiry() else { return }
        if section == .services {
            _ = services.close()
        }
        if section == .settings {
            // The root-step bar belongs to the visit that made the change.
            settings.dismissRootStep()
        }
        self.section = section
        switch section {
        case .peers, .bundles: await peers.load()
        case .auditLog: await audit.load()
        case .services: await services.load()
        case .settings: await settings.load()
        case .unavailable, .unlock, .hub, .peerServices: break
        }
    }

    /// Opens one peer's services from the Services list.
    public func openPeerServices(_ row: AdminServicesPeerRow) {
        guard session.checkExpiry() else { return }
        services.open(row)
        section = .peerServices
    }

    public func loadKeys() async {
        isLoadingKeys = true
        do {
            let found = try await session.agent.listKeys()
            keys = found.usable.map(AdminKeyRow.init)
            noKeysText = found.others > 0
                ? Strings.adminNoUsableKeys(found.others)
                : Strings.adminNoKeys
        } catch {
            keys = []
            noKeysText = error.unavailable ? Strings.adminNoAgent : Strings.adminNoKeys
        }
        isLoadingKeys = false
        if let selectedKey, keys.contains(selectedKey) {
            return
        }
        selectedKey = keys.first
    }

    public func unlock() async {
        guard canUnlock, let row = selectedKey else { return }
        isUnlocking = true
        unlockError = nil
        defer { isUnlocking = false }
        let result = await session.unlock(with: row.key)
        if !result.succeeded {
            unlockError = result.error
        }
    }

    public func lock() {
        session.lock()
    }

    private func keyChanged() {
        if session.isUnlocked {
            if section == .unlock {
                section = .hub
                Task { await peers.load() }
            }
        } else if section != .unavailable {
            showUnlock()
            // The agent's keys are read only while the page is open.
            if isOpen {
                Task { await loadKeys() }
            }
        }
    }

    private func showUnlock() {
        section = .unlock
        unlockError = session.lockReason
    }

    private func setReachable(_ reachable: Bool, _ reason: String) {
        unavailableBody = reason
        guard reachable != self.reachable else { return }
        self.reachable = reachable
        guard reachable else {
            session.suspend()
            section = .unavailable
            return
        }
        session.resume()
        if isOpen {
            Task { await open() }
        }
    }
}
