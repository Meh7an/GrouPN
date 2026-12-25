import AgentContract
import Foundation
import Observation

/// What the Peers and Services views show instead of, or with, their lists.
public enum LanState: Sendable, Equatable {
    /// Off, connecting, reconnecting or down: the lists need the tunnel up.
    case notConnected
    /// The Internet profile has no LAN: "LAN features are off".
    case internetProfile
    /// The first read since connecting is in flight.
    case loading
    /// The lists from the last read that worked.
    case ready
    /// No read worked since connecting; the error says why.
    case failed
}

/// Opens a link in the browser.
@MainActor
public protocol Launcher {
    /// Returns false when nothing opened it.
    func open(_ url: URL) -> Bool
}

/// The peers and services lists the Peers view, the Services view and a peer's page share. It
/// reads them only while connected in LAN or Full, and again every `refreshInterval` while one
/// of those pages shows, or all the time while the menu-bar menu lists the peers
/// (`setBackground`).
@MainActor
@Observable
public final class LanModel {
    /// How often a shown list is read again: the server's presence window is 3 minutes and its
    /// service checks run every minute (Mehran, M5.2).
    public static let refreshInterval = Duration.seconds(30)
    static let noticeTime = Duration.seconds(2)

    private enum Phase {
        case none, off, connecting, connected, reconnecting, down
    }

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let clipboard: any Clipboard
    @ObservationIgnored private let launcher: any Launcher
    @ObservationIgnored private let delay: Delay
    @ObservationIgnored private var ownAddress: String?
    @ObservationIgnored private var active = false
    @ObservationIgnored private var background = false
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var fetching: Int?
    @ObservationIgnored private var notices = 0
    @ObservationIgnored private var loop: Task<Void, Never>?
    @ObservationIgnored private var knownPeers = Groupn_Agent_V1_PeerList()
    /// The generation of the saved list's read in flight; nil without one.
    @ObservationIgnored private var readingSaved: Int?
    @ObservationIgnored private var savedMode = false
    /// The id of the selected hub, whose lists these are.
    @ObservationIgnored private var hub: String?

    private var phase = Phase.none
    private var internet = false
    private var connected = false

    public let text: LanText
    public let peers = PeersModel()
    public let services = ServicesModel()

    /// The last read that worked since connecting; nil before one.
    public private(set) var snapshot: LanSnapshot?
    /// Why the last read failed; nil after one that worked.
    public private(set) var error: String?
    public private(set) var isRefreshing = false
    /// "Address copied", "Copied 10.66.0.24:445" for a moment after an action.
    public private(set) var notice: String?
    /// The page of the peer the user picked; nil before one is picked.
    public private(set) var detail: PeerDetailModel?
    /// The services list the agent saved at its last sync, read while off or in the Internet
    /// profile; nil in any other state and before a read. The peers in it are the ones last
    /// read live, for their addresses only.
    public private(set) var savedSnapshot: LanSnapshot?
    /// Whether `savedSnapshot` is for the off state, else the Internet profile.
    public private(set) var isSavedOff = false
    /// The line above the saved list: what is reachable now, and when it was saved.
    public private(set) var savedNote = ""
    /// A level change is on its way: the level menus are off.
    public private(set) var isChangingLevel = false
    /// Why the last level change failed; nil after one that worked.
    public private(set) var levelError: String?
    /// The selected hub's name, which the pages show beside a way to change it; nil with one
    /// hub.
    public private(set) var hubName: String?
    /// Its name for a peer's path, with one hub too.
    private var pathHub: String?
    /// The peers it reaches over the local network now, by overlay address. The status says it
    /// as it changes, and the lists are up to `refreshInterval` old.
    private var local: Set<String> = []

    public init(
        gateway: any AgentGateway,
        clipboard: any Clipboard,
        launcher: any Launcher,
        clock: StatusClock = .system,
        delay: @escaping Delay = realDelay
    ) {
        self.gateway = gateway
        self.clipboard = clipboard
        self.launcher = launcher
        self.delay = delay
        text = LanText(clock: clock)
        peers.lan = self
        services.lan = self
    }

    public var state: LanState {
        if internet {
            .internetProfile
        } else if !connected {
            .notConnected
        } else if snapshot != nil {
            .ready
        } else if error != nil {
            .failed
        } else {
            .loading
        }
    }

    /// Whether a page shows a message instead of the lists.
    public var isMessageVisible: Bool {
        state != .ready
    }

    /// A failed read while the lists from an earlier one still show.
    public var hasStaleError: Bool {
        state == .ready && error != nil
    }

    /// The message page offers Connect: GrouPN is off.
    public var isConnectVisible: Bool {
        state == .notConnected && phase == .off
    }

    /// The message page offers Switch to LAN: the Internet profile is in use.
    public var isSwitchToLanVisible: Bool {
        state == .internetProfile
    }

    /// The message page offers Try Again: the first read failed.
    public var isTryAgainVisible: Bool {
        state == .failed
    }

    public var isLoading: Bool {
        state == .loading
    }

    /// The message page's title for the current state.
    public var messageTitle: String {
        switch state {
        case .internetProfile: Strings.lanInternetTitle
        case .notConnected: Strings.lanOffTitle
        case .failed: Strings.lanFailedTitle
        case .loading, .ready: ""
        }
    }

    /// The message page's text for the current state.
    public var messageBody: String {
        switch state {
        case .internetProfile: Strings.lanInternetBody
        case .notConnected:
            switch phase {
            case .connecting, .reconnecting: Strings.lanWaitingBody
            case .down: Strings.lanDownBody
            default: Strings.lanOffBody
            }
        case .failed: error ?? ""
        case .loading: Strings.lanLoading
        case .ready: ""
        }
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        let selection = status.activeSelection ?? (status.hasSelection ? status.selection : nil)
        ownAddress = status.hasAddress ? status.address : nil
        phase =
            switch status.connection.state {
            case .connecting: .connecting
            case .connected: .connected
            case .reconnecting: .reconnecting
            case .down: .down
            case .off, nil: .off
            }
        internet = selection?.profile == .internet
        setConnected(phase == .connected && !internet)
        setSavedMode(phase == .off || (phase == .connected && internet))
        hubName = status.namedHub
        pathHub = status.selectedHub?.name
        local = Set(status.selectedHub?.lanDirect.peers ?? [])
        let selected = status.selectedHub?.id
        if selected != hub {
            let isFirst = hub == nil
            hub = selected
            if !isFirst {
                startOver()
            }
        }
    }

    /// Another hub was selected: its lists take the place of the ones before, read at once where
    /// they show.
    private func startOver() {
        generation += 1
        error = nil
        snapshot = nil
        knownPeers = Groupn_Agent_V1_PeerList()
        savedSnapshot = nil
        savedNote = ""
        loop?.cancel()
        loop = nil
        updateLoop()
        if savedMode && active {
            Task { await fetchSaved() }
        }
    }

    /// The agent stopped answering: the shell shows its own page; stop reading.
    public func setUnreachable() {
        phase = .none
        internet = false
        setConnected(false)
        setSavedMode(false)
    }

    /// Tells whether the Peers view, the Services view or a peer's page shows. While one does
    /// and the LAN can be read, the lists are read now and every `refreshInterval`; in the
    /// saved-list states the saved list is read once as a page shows.
    public func setActive(_ active: Bool) {
        let shown = active && !self.active
        self.active = active
        let started = updateLoop()
        if shown && savedMode {
            Task { await fetchSaved() }
        } else if shown && !started && connected {
            // The menu's reads already run the loop; a page that opens still reads now.
            Task { await refresh() }
        }
    }

    /// Tells whether the menu-bar menu lists the peers. While it does and the LAN can be read,
    /// the lists are read every `refreshInterval` with no page shown (Mehran, 2026-12-20).
    public func setBackground(_ background: Bool) {
        self.background = background
        updateLoop()
    }

    /// Whether a peer that the lists have as online is reached over the local network now.
    fileprivate func isLocal(_ status: PeerStatus) -> Bool {
        LanText.isOnline(status.presence) && local.contains(LanSnapshot.addressOf(status))
    }

    /// How the traffic to a peer goes: "Local network, encrypted" or "Through home"; nil from an
    /// agent that names no hub.
    fileprivate func path(_ status: PeerStatus) -> String? {
        isLocal(status) ? Strings.peerPathLocal : pathHub.map(Strings.peerPathHub)
    }

    /// The menu-bar menu's peers: the first `TrayPeers.limit` in the Peers view's order (online
    /// first, then by name), and "All 14 Peers…" when there are more.
    public var trayPeers: TrayPeers {
        guard let snapshot else { return TrayPeers() }
        let items = snapshot.peers.prefix(TrayPeers.limit).map { status in
            let address = LanSnapshot.addressOf(status)
            let parts = [
                status.peer.name, text.presenceLine(status.presence),
                isLocal(status) ? Strings.peerLocal : "", address,
            ]
            return TrayPeer(
                name: status.peer.name,
                address: address,
                label: parts.filter { !$0.isEmpty }.joined(separator: Strings.lineSeparator)
            )
        }
        let count = snapshot.peers.count
        return TrayPeers(
            items: Array(items),
            moreLabel: count > TrayPeers.limit ? Strings.menuAllPeers(count) : nil
        )
    }

    /// One step of a level change: the level, or nil to clear it, for the hub `profile` or, with
    /// nil, for every hub.
    private typealias LevelChange = (level: AccessLevel?, profile: String?)

    /// Sets this device's own access level for a row's service from its menu, for the hub alone
    /// where the row's level is; the default choice clears it. The list is read again after, so
    /// the row shows what the agent keeps. Returns what VoiceOver says once the agent took it:
    /// the service and its new level.
    @discardableResult
    public func setLevel(_ row: ServiceRow, _ choice: LevelChoice) async -> String? {
        guard row.levelChoice != choice, !isChangingLevel else { return nil }
        let changes: [LevelChange] =
            if row.isForHub, let hub {
                // Clearing only the hub's level would bring back one set for every hub.
                choice == .byDefault ? [(nil, hub), (nil, nil)] : [(choice.level, hub)]
            } else {
                [(choice.level, nil)]
            }
        guard await send(changes, row) else { return nil }
        return Self.levelChanged(row, choice)
    }

    /// Makes this device's own level for a row's service count only while the selected hub is
    /// selected, or for every hub again: the new one is set before the old one is cleared, so
    /// the service keeps its level throughout. Does nothing for a row that follows its peer's
    /// choice.
    @discardableResult
    public func setHubOnly(_ row: ServiceRow, _ hubOnly: Bool) async -> String? {
        guard !isChangingLevel, row.isForHub != hubOnly, let level = row.levelChoice.level,
            let hub, let hubName
        else { return nil }
        let changes: [LevelChange] =
            hubOnly ? [(level, hub), (nil, nil)] : [(level, nil), (nil, hub)]
        guard await send(changes, row) else { return nil }
        let changed = Self.levelChanged(row, row.levelChoice)
        return hubOnly ? Strings.accessOnlyWhileSelected(changed, hubName) : changed
    }

    private static func levelChanged(_ row: ServiceRow, _ choice: LevelChoice) -> String {
        [row.name, row.label(choice)].joined(separator: Strings.nameSeparator)
    }

    /// Sends the changes in order, up to one that fails, and reads the list again either way:
    /// the first of two may have gone through. Returns whether all did.
    private func send(_ changes: [LevelChange], _ row: ServiceRow) async -> Bool {
        isChangingLevel = true
        levelError = nil
        for change in changes {
            levelError = await send(change, row)
            if levelError != nil {
                break
            }
        }
        isChangingLevel = false
        await refresh()
        return levelError == nil
    }

    private func send(_ change: LevelChange, _ row: ServiceRow) async -> String? {
        do {
            let response = try await gateway.setServiceLevel(
                peer: row.peer,
                transport: row.transport,
                port: row.portNumber,
                level: change.level,
                profile: change.profile
            )
            if case .error(let refusal)? = response.result {
                return Names.describe(refusal)
            }
            return nil
        } catch {
            return Names.describe(error)
        }
    }

    /// Opens the page of the peer named `name`.
    @discardableResult
    public func openDetail(_ name: String) -> PeerDetailModel {
        let page = PeerDetailModel(lan: self, name: name)
        detail = page
        return page
    }

    /// Reads both lists now, or the saved list in its states; one read at a time per generation.
    public func refresh() async {
        if savedMode {
            await fetchSaved()
            return
        }
        let generation = self.generation
        guard connected, fetching != generation else { return }
        fetching = generation
        isRefreshing = true
        defer {
            if fetching == generation {
                fetching = nil
            }
            isRefreshing = fetching != nil
        }
        do {
            let peers = try await gateway.listPeers()
            let services: Groupn_Agent_V1_ListServicesResponse? =
                if case .peers? = peers.result { try await gateway.listServices() } else { nil }
            guard generation == self.generation else { return }
            switch (peers.result, services?.result) {
            case (.peers(let peers)?, .services(let services)?):
                error = nil
                knownPeers = peers
                snapshot = LanSnapshot(peers: peers, services: services, ownAddress: ownAddress)
            case (.error(let refusal)?, _), (_, .error(let refusal)?):
                error = Names.describe(refusal)
            default:
                error = Strings.errorRefused
            }
        } catch {
            if generation == self.generation {
                self.error = Strings.errorUnavailable
            }
        }
    }

    public func copyAddress(_ address: String) async {
        clipboard.setText(address)
        await showNotice(Strings.addressCopied)
    }

    public func copyService(_ row: ServiceRow) async {
        clipboard.setText(row.endpoint)
        await showNotice(Strings.copiedEndpoint(row.endpoint))
    }

    public func openService(_ row: ServiceRow) async {
        guard let link = row.link, !launcher.open(link) else { return }
        await showNotice(Strings.openFailed(link.absoluteString))
    }

    /// A service row's button: copy, open, or check again.
    public func performAction(_ row: ServiceRow) async {
        switch row.action {
        case .open: await openService(row)
        case .checkAgain: await refresh()
        case .copy: await copyService(row)
        case .none: break
        }
    }

    /// Entering the off state or the Internet profile, or switching between them, drops the
    /// saved list shown and reads it again while a page shows it.
    private func setSavedMode(_ saved: Bool) {
        let off = phase == .off
        guard saved != savedMode || off != isSavedOff else { return }
        savedMode = saved
        isSavedOff = off
        savedSnapshot = nil
        savedNote = ""
        if saved && active {
            Task { await fetchSaved() }
        }
    }

    /// Reads the services list the agent saved, which it answers without the server while off
    /// or in the Internet profile; one read at a time per generation.
    private func fetchSaved() async {
        let generation = self.generation
        guard savedMode, readingSaved != generation else { return }
        readingSaved = generation
        isRefreshing = true
        defer {
            if readingSaved == generation {
                readingSaved = nil
            }
            isRefreshing = fetching != nil || readingSaved != nil
        }
        guard
            let response = try? await gateway.listServices(),
            savedMode, generation == self.generation,
            case .services(let services)? = response.result
        else { return }
        savedSnapshot = LanSnapshot(peers: knownPeers, services: services, ownAddress: ownAddress)
        let note = isSavedOff ? Strings.savedListOff : Strings.savedListInternet
        savedNote = services.hasAsOf ? Strings.savedListAsOf(note, text.when(services.asOf)) : note
    }

    /// Leaving or reaching a readable LAN starts a new generation: older lists are dropped, so
    /// presence is never shown from before a disconnect, and late answers are ignored.
    private func setConnected(_ connected: Bool) {
        guard connected != self.connected else { return }
        self.connected = connected
        generation += 1
        error = nil
        snapshot = nil
        updateLoop()
    }

    /// Starts or stops the reading loop; true when it just started.
    @discardableResult
    private func updateLoop() -> Bool {
        let run = (active || background) && connected
        guard run != (loop != nil) else { return false }
        if run {
            loop = Task { [weak self] in await self?.runLoop() }
            return true
        }
        loop?.cancel()
        loop = nil
        return false
    }

    private func runLoop() async {
        while !Task.isCancelled {
            await refresh()
            do {
                try await delay(Self.refreshInterval)
            } catch {
                return
            }
        }
    }

    /// "5 peers on home" where there are several hubs, else the count alone.
    fileprivate func onHub(_ count: String) -> String {
        hubName.map { Strings.onHub(count, $0) } ?? count
    }

    private func showNotice(_ text: String) async {
        notice = text
        notices += 1
        let shown = notices
        try? await delay(Self.noticeTime)
        // A newer notice keeps its own full time.
        if shown == notices {
            notice = nil
        }
    }
}

/// The Peers view: search, "5 peers · 4 online", and one row per peer.
@MainActor
@Observable
public final class PeersModel {
    @ObservationIgnored weak var lan: LanModel?

    /// The search text: a peer matches by name, ignoring case, or by address.
    public var query = ""

    private var snapshot: LanSnapshot? {
        lan?.snapshot
    }

    /// "5 peers · 4 online", or "5 peers on home · 4 online" where there are several hubs.
    public var countLine: String {
        let peers = snapshot?.peers ?? []
        let online = peers.filter { LanText.isOnline($0.presence) }.count
        let count = LanText.count(peers.count, Strings.peersOne, Strings.peersMany)
        return Strings.peersCount(lan?.onHub(count) ?? count, Strings.onlineCount(online))
    }

    public var rows: [PeerRow] {
        guard let snapshot, let lan else { return [] }
        let query = trimmedQuery
        return snapshot.peers
            .map { snapshot.row($0, lan.text, isLocal: lan.isLocal($0)) }
            .filter { Self.matches($0, query) }
    }

    /// The LAN holds no other peer yet.
    public var isEmpty: Bool {
        snapshot?.peers.isEmpty == true
    }

    /// Peers exist, but none matches the search.
    public var isNoMatch: Bool {
        snapshot?.peers.isEmpty == false && rows.isEmpty
    }

    public var noMatchText: String {
        Strings.peersNoMatch(trimmedQuery)
    }

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func matches(_ row: PeerRow, _ query: String) -> Bool {
        query.isEmpty
            || row.name.range(of: query, options: .caseInsensitive) != nil
            || row.address.contains(query)
    }
}

/// The Services view: the peers' services grouped by peer, with an All or Reachable filter.
@MainActor
@Observable
public final class ServicesModel {
    public enum Filter: Sendable, Hashable {
        case all
        case reachable
    }

    @ObservationIgnored weak var lan: LanModel?

    public var filter = Filter.all

    /// The list shown is the agent's saved one, under its note.
    public var isSavedList: Bool {
        guard let lan else { return false }
        return lan.state != .ready && lan.savedSnapshot != nil
    }

    /// The view shows the LAN message page instead of a list.
    public var isMessageVisible: Bool {
        (lan?.isMessageVisible ?? true) && !isSavedList
    }

    /// The snapshot the rows come from: the live one, else the saved one.
    private var shown: LanSnapshot? {
        guard let lan else { return nil }
        return lan.state == .ready ? lan.snapshot : lan.savedSnapshot
    }

    private var allRows: [ServiceRow] {
        guard let lan else { return [] }
        if lan.state == .ready, let snapshot = lan.snapshot {
            return snapshot.services.map { snapshot.row($0, lan.text, hub: lan.hubName) }
        }
        guard let saved = lan.savedSnapshot else { return [] }
        return saved.services.map {
            saved.savedRow($0, off: lan.isSavedOff, hub: lan.hubName)
        }
    }

    /// "3 services on home", over the list; nil with one hub.
    public var countLine: String? {
        guard let lan, lan.hubName != nil else { return nil }
        return lan.onHub(
            LanText.count(allRows.count, Strings.servicesOne, Strings.servicesMany)
        )
    }

    /// "All · 5".
    public var allLabel: String {
        Strings.filterAll(allRows.count)
    }

    /// "Reachable · 3".
    public var reachableLabel: String {
        Strings.filterReachable(allRows.filter { $0.reach == .reachable }.count)
    }

    public var groups: [ServiceGroup] {
        guard let snapshot = shown else { return [] }
        let shown = filter == .reachable ? allRows.filter { $0.reach == .reachable } : allRows
        let byPeer = Dictionary(grouping: shown, by: \.peer)
        return byPeer.keys
            .sorted { $0.unicodeScalars.lexicographicallyPrecedes($1.unicodeScalars) }
            .map { peer in
                let heading =
                    snapshot.find(peer).map {
                        Strings.serviceGroupHeading(peer, LanSnapshot.addressOf($0))
                    } ?? peer
                return ServiceGroup(peer: peer, heading: heading, rows: byPeer[peer] ?? [])
            }
    }

    /// No peer announces a service: "No services yet".
    public var isEmpty: Bool {
        shown != nil && allRows.isEmpty
    }

    /// Services exist, but none answered the last check.
    public var isNoneReachable: Bool {
        !allRows.isEmpty && groups.isEmpty
    }
}

/// A peer's page: its presence, address, published subnets and services, from the latest read
/// of the lists.
@MainActor
@Observable
public final class PeerDetailModel {
    public unowned let lan: LanModel
    public let name: String

    init(lan: LanModel, name: String) {
        self.lan = lan
        self.name = name
    }

    private var status: PeerStatus? {
        lan.snapshot?.find(name)
    }

    /// "Node · Online · seen 48 s ago".
    public var subtitle: String {
        guard let status else { return "" }
        return [LanText.kindName(status.peer.kind), lan.text.detailPresenceLine(status.presence)]
            .joined(separator: Strings.lineSeparator)
    }

    public var address: String {
        status.map(LanSnapshot.addressOf) ?? ""
    }

    /// "Local network, encrypted" or "Through home".
    public var path: String? {
        status.flatMap(lan.path)
    }

    public var isPhone: Bool {
        status?.peer.kind == .app
    }

    public var subnets: [String] {
        status?.peer.subnets ?? []
    }

    public var hasSubnets: Bool {
        !subnets.isEmpty
    }

    /// "Published subnet" or "Published subnets".
    public var subnetsLabel: String {
        subnets.count == 1 ? Strings.publishedSubnetOne : Strings.publishedSubnetMany
    }

    /// "Devices on nas-04's network, reached through nas-04".
    public var subnetHint: String {
        Strings.subnetHint(name)
    }

    public var services: [ServiceRow] {
        guard let snapshot = lan.snapshot else { return [] }
        return snapshot.servicesOf(name).map { snapshot.row($0, lan.text, hub: lan.hubName) }
    }

    /// A node's services section shows; a phone gets the phone note instead.
    public var isServicesVisible: Bool {
        status != nil && !isPhone
    }

    public var isNoServicesVisible: Bool {
        isServicesVisible && services.isEmpty
    }

    public var noServicesText: String {
        Strings.noServicesAnnounced(name)
    }

    /// The latest read no longer lists the peer: re-addressed or revoked. Without a read (not
    /// connected), the page shows the LAN's own message instead.
    public var isGone: Bool {
        lan.snapshot != nil && status == nil
    }

    public var goneText: String {
        Strings.peerGone(name)
    }
}
