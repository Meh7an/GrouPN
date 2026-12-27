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

/// What a LAN page shows while it has no lists: a title and a text, with the one action that helps.
public struct MessagePage: Sendable, Equatable {
    public var title: String
    public var body: String
    public var isConnectVisible = false
    public var isSwitchToLanVisible = false
    public var isTryAgainVisible = false
    public var isLoading = false
}

/// The peers and services lists the Peers view, the Services view and a peer's page share. It
/// reads them again every `refreshInterval` while one of those pages shows, or all the time while
/// the menu-bar menu lists the peers (`setBackground`).
///
/// The services are the selected hub's, read only while it is connected in LAN or Full. The peers
/// are every connected hub's. While the selected hub alone is connected, or with an agent that
/// lists one hub, they come from that hub's own list, with its errors and its message pages.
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
    /// The id of the selected hub, whose services these are.
    @ObservationIgnored private var hub: String?
    /// Counts the changes of which hubs there are to list, so that an answer from before one is
    /// dropped.
    @ObservationIgnored private var devicesGeneration = 0
    @ObservationIgnored private var fetchingDevices: Int?
    /// Counts the reads of the names, so that the answer to an older one is dropped.
    @ObservationIgnored private var namesGeneration = 0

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
    /// The hubs as the last status has them.
    private var hubs: [HubStatus] = []
    /// The peers of every connected hub; nil before a read, and while the selected hub's own list
    /// is the one to show.
    private var devices: DeviceList?
    private var devicesError: String?
    /// The last answer came from an agent that lists the selected hub only.
    private var isOlderAgent = false
    /// The names of this device and of every hub's peers; nil before a read, and from an agent
    /// before there were any.
    private var names: PeerNameList?
    /// What VoiceOver says about hubs that stopped answering.
    public private(set) var announcement: HubAnnouncement?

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

    /// The message the Services view shows for its state.
    public var servicesMessage: MessagePage {
        MessagePage(
            title: messageTitle,
            body: messageBody,
            isConnectVisible: isConnectVisible,
            isSwitchToLanVisible: isSwitchToLanVisible,
            isTryAgainVisible: isTryAgainVisible,
            isLoading: isLoading
        )
    }

    // The peers of every hub

    /// Whether a hub other than the selected one is connected, or on its way.
    private static func isBeyondSelected(_ hubs: [HubStatus]) -> Bool {
        hubs.contains { !$0.selected && HubState($0) != .off }
    }

    /// The peers come from every connected hub: more than the selected one is connected, and the
    /// agent lists them.
    private var listsEveryHub: Bool {
        Self.isBeyondSelected(hubs) && !isOlderAgent
    }

    private var canRead: Bool {
        connected || Self.isBeyondSelected(hubs)
    }

    /// What the Peers view and a peer's page show. With one hub it is `state`. With several, the
    /// page lists what there is, whichever of them answers.
    public var peersState: LanState {
        guard listsEveryHub else { return state }
        if let devices {
            // One this device is still connecting to has nothing to show yet.
            return devices.hubs.contains { $0.listing != .connecting } ? .ready : .loading
        }
        return state == .ready ? .ready : devicesError == nil ? .loading : .failed
    }

    /// The message the Peers view and a peer's page show for their state.
    public var peersMessage: MessagePage {
        guard listsEveryHub else { return servicesMessage }
        guard peersState == .failed, let devicesError else {
            return MessagePage(title: "", body: Strings.lanLoading, isLoading: true)
        }
        return MessagePage(
            title: Strings.lanFailedTitle, body: devicesError, isTryAgainVisible: true
        )
    }

    /// Why the last read of the peers failed, while the ones from an earlier read still show.
    public var stalePeersError: String? {
        peersState == .ready ? (listsEveryHub ? devicesError : error) : nil
    }

    /// The link beside the peers' count, to the Hubs page; nil with one hub.
    public var hubsLink: String? {
        guard hubName != nil else { return nil }
        let on = hubs.filter { HubState($0) != .off }.count
        return on > 1 && !isOlderAgent ? Strings.manageHubs : Strings.changeHub
    }

    /// The list the Peers view shows, every hub's or else the selected one's; nil while it shows a
    /// message.
    var devicesShown: Devices? {
        guard peersState == .ready else { return nil }
        let list: DeviceList
        if listsEveryHub, let devices {
            list = devices
        } else if let snapshot {
            list = Devices.selectedOnly(snapshot, hubs.first(where: \.selected))
        } else {
            return nil
        }
        return Devices(
            list: list, hubs: hubs, snapshot: snapshot, names: PeerNames(names), text: text
        )
    }

    // The peers' names

    /// Whether the agent knows names of peers, so a hub that takes none by hand is an older one.
    public var knowsNames: Bool {
        names != nil
    }

    /// The name others reach this device by on the selected hub, in the form that works; nil while
    /// none answers.
    public var ownName: String? {
        guard let selected = hubs.first(where: \.selected) else { return nil }
        return PeerNames(names)?.own(hub: selected.id, address: selected.address)
    }

    /// Asks for the names as soon as a hub is added, renamed or selected, or its connection
    /// changes; every read of the lists asks for them too.
    private func followNames(from before: [HubStatus]) {
        func named(_ hubs: [HubStatus]) -> [[String]] {
            hubs.map { hub in
                let isInternet = hub.connection.connected.selection.profile == .internet
                return [hub.id, hub.name, hub.address, "\(HubState(hub))", "\(isInternet)"]
            }
        }
        if named(before) != named(hubs) {
            Task { await readNames() }
        }
    }

    /// Reads the names; they stay as they were after a read that failed.
    private func readNames() async {
        namesGeneration += 1
        let generation = namesGeneration
        let answer: PeerNameList?
        do {
            guard case .names(let list)? = try await gateway.listPeerNames().result else { return }
            answer = list
        } catch AgentCallError.unimplemented {
            answer = nil
        } catch {
            return
        }
        if generation == namesGeneration {
            names = answer
        }
    }

    /// Reads the peers of every hub again as soon as one of them connects, leaves or stops
    /// answering. The list before stays until then.
    private func followHubs(from before: [HubStatus]) {
        let isSeveral = Self.isBeyondSelected(hubs)
        if !isSeveral {
            devices = nil
            devicesError = nil
        }
        func standing(_ hubs: [HubStatus]) -> [[String]] {
            hubs.map { hub in
                let isInternet = hub.connection.connected.selection.profile == .internet
                return [hub.id, "\(HubState(hub))", "\(hub.selected)", "\(isInternet)"]
            }
        }
        guard isSeveral || Self.isBeyondSelected(before), standing(before) != standing(hubs) else {
            return
        }
        devicesGeneration += 1
        if !updateLoop() && loop != nil {
            Task { await readDevices() }
        }
    }

    /// Takes a status from the agent's stream.
    public func apply(_ status: AgentStatus) {
        let hubsBefore = hubs
        hubs = status.profiles
        defer {
            followHubs(from: hubsBefore)
            followNames(from: hubsBefore)
        }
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
        let hubsBefore = hubs
        hubs = []
        setConnected(false)
        setSavedMode(false)
        followHubs(from: hubsBefore)
        isOlderAgent = false
        names = nil
        namesGeneration += 1
    }

    /// Tells whether the Peers view, the Services view or a peer's page shows. While one does
    /// and a hub can list its peers, the lists are read now and every `refreshInterval`; in the
    /// saved-list states the saved list is read once as a page shows.
    public func setActive(_ active: Bool) {
        let shown = active && !self.active
        self.active = active
        let started = updateLoop()
        if shown && savedMode {
            Task { await fetchSaved() }
        }
        if shown && !started && canRead {
            // The menu's reads already run the loop; a page that opens still reads now.
            Task { await readLists() }
        }
    }

    /// Tells whether the menu-bar menu lists the peers. While it does and the LAN can be read,
    /// the lists are read every `refreshInterval` with no page shown (Mehran, 2026-12-20).
    public func setBackground(_ background: Bool) {
        self.background = background
        updateLoop()
    }

    /// The menu-bar menu's peers: the first `TrayPeers.limit` in the Peers view's order, and "All
    /// 14 Peers…" when there are more.
    public var trayPeers: TrayPeers {
        let areNamed = PeerNames(names) != nil
        guard let shown = devicesShown else { return TrayPeers(names: areNamed ? [] : nil) }
        let all = shown.list.devices
        let first = all.prefix(TrayPeers.limit)
        return TrayPeers(
            items: first.compactMap(shown.trayPeer),
            names: areNamed ? first.compactMap(shown.trayName) : nil,
            moreLabel: all.count > TrayPeers.limit ? Strings.menuAllPeers(all.count) : nil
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

    /// Opens the page of the device a row is about.
    @discardableResult
    public func openDetail(_ key: DeviceKey) -> PeerDetailModel {
        let page = PeerDetailModel(lan: self, key: key)
        page.follow()
        detail = page
        return page
    }

    /// Reads the lists now, the saved one in its states.
    public func refresh() async {
        if savedMode {
            await fetchSaved()
        }
        await readLists()
    }

    /// Reads the peers of every hub, the selected hub's lists and the names, all at once: the agent
    /// may wait seconds for a slow hub.
    private func readLists() async {
        async let everyHub: Void = readDevices()
        async let named: Void = readNames()
        await readSelected()
        await everyHub
        await named
    }

    private func updateRefreshing() {
        isRefreshing = fetching != nil || fetchingDevices != nil || readingSaved != nil
    }

    /// Reads the devices on every connected hub; one read at a time per generation.
    private func readDevices() async {
        let generation = devicesGeneration
        guard Self.isBeyondSelected(hubs), fetchingDevices != generation else { return }
        fetchingDevices = generation
        updateRefreshing()
        defer {
            if fetchingDevices == generation {
                fetchingDevices = nil
            }
            updateRefreshing()
        }
        let answer: Result<Groupn_Agent_V1_ListDevicesResponse, AgentCallError>
        do {
            answer = .success(try await gateway.listDevices())
        } catch {
            answer = .failure(error)
        }
        guard generation == devicesGeneration, !Task.isCancelled else { return }
        switch answer {
        case .success(let response):
            isOlderAgent = false
            switch response.result {
            case .devices(let list)?:
                announceSilent(list)
                devicesError = nil
                devices = list
            case .error(let refusal)?: devicesError = Names.describe(refusal)
            case nil: devicesError = Strings.errorRefused
            }
        case .failure(.unimplemented):
            isOlderAgent = true
            devices = nil
            devicesError = nil
        case .failure: devicesError = Strings.errorUnavailable
        }
        detail?.follow()
    }

    /// Says once that a hub stopped answering. One the status has as down is announced with the
    /// status.
    private func announceSilent(_ list: DeviceList) {
        guard active, let before = devices else { return }
        let silent = list.hubs.filter { hub in
            hub.listing == .lastKnown
                && before.hubs.contains { $0.id == hub.id && $0.listing == .current }
                && !hubs.contains { $0.id == hub.id && HubState($0) == .unreachable }
        }
        guard !silent.isEmpty else { return }
        announcement = HubAnnouncement(
            number: (announcement?.number ?? 0) + 1,
            text: silent.map { Strings.hubUnreachable($0.name) }.joined(separator: ". ")
        )
    }

    /// Reads the selected hub's own lists; one read at a time per generation.
    private func readSelected() async {
        let generation = self.generation
        guard connected, fetching != generation else { return }
        fetching = generation
        updateRefreshing()
        defer {
            if fetching == generation {
                fetching = nil
            }
            updateRefreshing()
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
                detail?.follow()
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

    /// Copies a peer's name, in either form.
    public func copyName(_ name: String) async {
        clipboard.setText(name)
        await showNotice(Strings.nameCopied)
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
        updateRefreshing()
        defer {
            if readingSaved == generation {
                readingSaved = nil
            }
            updateRefreshing()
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
        if !updateLoop() && loop != nil {
            // Another hub kept the loop running; the selected one's lists are read now.
            Task { await readSelected() }
        }
    }

    /// Starts or stops the reading loop; true when it just started.
    @discardableResult
    private func updateLoop() -> Bool {
        let run = (active || background) && canRead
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
            await readLists()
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

/// The Peers view: search, "7 peers on 2 hubs · 6 online", and one row per device.
@MainActor
@Observable
public final class PeersModel {
    @ObservationIgnored weak var lan: LanModel?

    /// The search text: a device matches by any of its names, ignoring case, by any address, or by
    /// a hub.
    public var query = ""

    private var shown: Devices? {
        lan?.devicesShown
    }

    /// "5 peers · 4 online", "5 peers on home · 4 online" where there are several hubs, or
    /// "7 peers on 2 hubs · 6 online" once two of them list peers.
    public var countLine: String {
        shown?.countLine ?? ""
    }

    /// What the view says about the hubs whose peers are not listed as they are now.
    public var notices: [HubNotice] {
        shown?.notices ?? []
    }

    public var rows: [PeerRow] {
        shown?.rows(trimmedQuery) ?? []
    }

    /// No hub has another peer yet, and none has anything to say about that.
    public var isEmpty: Bool {
        shown.map { $0.list.devices.isEmpty && $0.notices.isEmpty } ?? false
    }

    /// Peers exist, but none matches the search.
    public var isNoMatch: Bool {
        shown?.list.devices.isEmpty == false && rows.isEmpty
    }

    public var noMatchText: String {
        Strings.peersNoMatch(trimmedQuery)
    }

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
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
    public private(set) var name: String
    /// Where each hub lists the device. Its first address can change, so it is known by all.
    private var keys: [DeviceKey]

    init(lan: LanModel, key: DeviceKey) {
        self.lan = lan
        name = key.name
        keys = [key]
    }

    /// Learns the device's name and places from the lists just read, so the page stays on it when
    /// its first address changes.
    func follow() {
        guard let device = lan.devicesShown?.find(keys) else { return }
        let now = Devices.keys(device)
        name = device.name
        // A hub that lists it no more keeps its place, since that hub may only be off for now.
        keys = now + keys.filter { key in !now.contains { $0.hub == key.hub } }
    }

    private var page: PeerPage? {
        guard let shown = lan.devicesShown else { return nil }
        return shown.find(keys).map(shown.page)
    }

    /// "Node · Online · seen 48 s ago"; without the time where each address has its own state.
    public var subtitle: String {
        page?.subtitle ?? ""
    }

    public var address: String {
        page?.address ?? ""
    }

    /// "Local network, encrypted" or "Through home"; nil for a peer whose hub does not answer.
    public var path: String? {
        page?.path
    }

    /// An entry per address where several hubs list peers, in place of `address` and `path`.
    public var entries: [AddressEntry] {
        page?.entries ?? []
    }

    /// Nil while no name leads to the device.
    public var names: PeerNamesPart? {
        page?.names
    }

    public var subnets: [SubnetGroup] {
        page?.subnets ?? []
    }

    /// "Services", or "Services on home" where several hubs list peers.
    public var servicesTitle: String {
        page?.servicesTitle ?? ""
    }

    public var services: [ServiceRow] {
        page?.services ?? []
    }

    /// The services section shows; for a phone, only with GrouPN's app and a service announced.
    public var isServicesVisible: Bool {
        page?.isServicesVisible ?? false
    }

    public var isNoServicesVisible: Bool {
        isServicesVisible && services.isEmpty
    }

    public var noServicesText: String {
        page?.noServicesText ?? ""
    }

    /// "Services show for the selected hub, home.", for a device that is not on it.
    public var servicesNote: String? {
        page?.servicesNote
    }

    /// A phone with the sing-box app gets a note about it.
    public var isPhoneNoteVisible: Bool {
        page?.isPhoneNoteVisible ?? false
    }

    /// The latest read no longer lists the peer. Without a read (not connected), the page shows
    /// the LAN's own message instead.
    public var isGone: Bool {
        lan.devicesShown != nil && page == nil
    }

    public var goneText: String {
        lan.hubName == nil ? Strings.peerGone(name) : Strings.peerGoneOrHub(name)
    }
}
