import Observation

/// What the main window shows.
public enum ShellPage: Sendable, Equatable {
    /// Before the agent's first answer.
    case starting
    /// The agent does not answer: "Can't reach the GrouPN service".
    case unreachable
    /// No profile imported yet.
    case firstRun
    /// The views the switcher picks (`ShellView`).
    case main
    /// More, then Import Bundle, or the Hubs page's Add Hub: first run's page as a secondary
    /// page with Back.
    case importBundle
    /// More, then Hubs, or a Manage Hubs or Change Hub button, with Back.
    case hubs
    /// A peer picked on the Peers view, as a secondary page with Back.
    case peerDetail
    /// This device's services, opened from the Services view, with Back.
    case localServices
    /// More, then Admin, with Back.
    case admin
    /// More, then Diagnostics (or a banner's Open Diagnostics), with Back.
    case diagnostics
    /// More, then Network Adapters, or Adapters on Status's Network row, with Back.
    case adapters
}

/// The view the switcher shows on the main page.
public enum ShellView: Int, Sendable, CaseIterable, Identifiable {
    case status
    case peers
    case services
    case rules

    public var id: Int { rawValue }
}

/// The app's root: it holds the agent's status stream, retries while the agent is away, and
/// picks the page.
@MainActor
@Observable
public final class ShellModel {
    /// How long the app waits before asking a missing agent again.
    public static let retryInterval = Duration.seconds(5)
    /// The reconnect grace: after a stream that was up ends, the app asks again after each of
    /// these waits (0.5, 1 and 2 s, then the rest of 5 s) before it shows the unreachable page,
    /// so an agent restart never flashes it.
    public static let graceWaits: [Duration] = [
        .milliseconds(500), .seconds(1), .seconds(2), .milliseconds(1500),
    ]

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let delay: Delay
    @ObservationIgnored private var retryWait: Task<Void, Never>?
    @ObservationIgnored private var statusesSeen = 0
    /// The Hubs page opened the import page, so Back leads there.
    private var addsFromHubs = false

    public let hubs: HubsModel
    public let status: StatusModel
    public let firstRun: FirstRunModel
    public let lan: LanModel
    public let local: LocalServicesModel
    public let rules: RulesModel
    public let admin: AdminModel
    public let diagnostics: DiagnosticsModel
    public let adapters: AdaptersModel
    /// The adapters page's second part, which app rules lead to as well.
    public let appAdapters: AppAdaptersModel
    public let localNetwork: LocalNetworkModel

    public private(set) var page = ShellPage.starting {
        didSet { pageChanged(from: oldValue) }
    }

    /// True during the reconnect grace: the last status stays on screen with its controls off
    /// and the "Reconnecting to the GrouPN service…" note.
    public private(set) var isReconnectingToService = false

    /// The view the switcher shows while `page` is the main page.
    public private(set) var view = ShellView.status {
        didSet { viewChanged() }
    }

    public init(
        gateway: any AgentGateway,
        status: StatusModel,
        firstRun: FirstRunModel,
        lan: LanModel,
        rules: RulesModel,
        admin: AdminModel,
        diagnostics: DiagnosticsModel,
        delay: @escaping Delay = realDelay
    ) {
        self.gateway = gateway
        self.delay = delay
        self.status = status
        self.firstRun = firstRun
        self.lan = lan
        self.rules = rules
        self.admin = admin
        self.diagnostics = diagnostics
        local = LocalServicesModel(gateway: gateway)
        adapters = AdaptersModel(gateway: gateway, names: status.adapterNames)
        appAdapters = AppAdaptersModel(
            gateway: gateway,
            names: status.adapterNames,
            catalog: rules.apps
        )
        hubs = HubsModel(gateway: gateway)
        localNetwork = LocalNetworkModel(gateway: gateway)
        firstRun.hubsNow = { [weak self] in
            guard let self else { return HubsNow() }
            return HubsNow(hubs: hubs.all, max: hubs.max, profile: self.status.profile)
        }
        firstRun.onImported = { [weak self] kind, connect in
            self?.imported(kind, connect: connect)
        }
    }

    /// Closes the import page. An added hub shows on the Hubs page, whichever page the import
    /// started from.
    private func imported(_ kind: ImportKind, connect: Bool) {
        if page == .importBundle {
            back()
        }
        guard case .add(let id) = kind else { return }
        if page == .main {
            page = .hubs
        }
        if connect {
            Task { await hubs.connectAdded(id) }
        }
    }

    /// The view switcher and More show on the views only, never on a secondary page.
    public var isSwitcherVisible: Bool {
        page == .main
    }

    public var isBackVisible: Bool {
        [.importBundle, .hubs, .peerDetail, .localServices, .admin, .diagnostics, .adapters]
            .contains(page)
    }

    /// The Services view shows, so its message page keeps the way to this device's services,
    /// which the agent keeps in any state.
    public var isServicesViewShown: Bool {
        page == .main && view == .services
    }

    /// The bundle page's heading: first run, what the reviewed bundle does, or what opened the
    /// page.
    public var heading: String {
        guard page == .importBundle else { return Strings.firstRunTitle }
        return firstRun.title
            ?? (addsFromHubs ? Strings.addHubTitle : Strings.importBundleTitle)
    }

    /// Whether More's Hubs opens: from the views, on an agent that lists its hubs.
    public var canShowHubs: Bool {
        page == .main && !hubs.all.isEmpty
    }

    /// Opens the Hubs page from More, a Manage Hubs or Change Hub button, or the menu-bar menu,
    /// which may find any page on screen. Before a hub is imported there is none.
    public func showHubs() {
        guard status.hasProfile, !hubs.all.isEmpty, page == .main || isBackVisible else { return }
        page = .hubs
    }

    /// Opens Add Hub from the Hubs page: the import page, with Back to Hubs.
    public func showAddHub() {
        guard page == .hubs, hubs.canAdd, !isReconnectingToService else { return }
        openImport(fromHubs: true)
    }

    /// Asks before the hub `id` is removed, saying how many rules use it.
    public func openRemoveHub(_ id: String) {
        hubs.openRemove(id, rules.lists)
    }

    public var canShowImport: Bool {
        page == .main
    }

    public var canShowLocalServices: Bool {
        page == .main
    }

    public var canShowAdmin: Bool {
        page == .main
    }

    /// Follows the agent's status until the task is cancelled. When a stream that was up ends,
    /// the reconnect grace keeps the last status and asks again after each of `graceWaits`;
    /// while the agent stays away it shows the unreachable page and asks again every
    /// `retryInterval`, or at once on Try Again.
    public func run() async {
        // The grace waits still to try; empty outside the grace.
        var graceLeft: [Duration] = []
        while !Task.isCancelled {
            let wasUp = await watch()
            if Task.isCancelled {
                return
            }
            appAdapters.setLost()
            if wasUp {
                graceLeft = Self.graceWaits
            }
            if !graceLeft.isEmpty {
                isReconnectingToService = true
                hubs.setLost()
                let wait = graceLeft.removeFirst()
                try? await delay(wait)
                continue
            }
            isReconnectingToService = false
            page = .unreachable
            hubs.setUnreachable()
            status.setUnreachable()
            lan.setUnreachable()
            admin.setUnreachable()
            diagnostics.setUnreachable()
            await waitToRetry()
        }
    }

    /// Follows one status stream to its end. Returns whether it carried a status, which makes
    /// its end a drop to ride out rather than an agent still away.
    private func watch() async -> Bool {
        let before = statusesSeen
        do {
            try await gateway.watchStatus { status in
                await self.onStatus(status)
            }
        } catch {
            // Handled by the caller, the same way as a stream the agent ended.
        }
        return statusesSeen != before
    }

    /// More, then Diagnostics, or a banner's Open Diagnostics.
    public func showDiagnostics() {
        guard canShowDiagnostics else { return }
        diagnostics.open()
        page = .diagnostics
    }

    public var canShowDiagnostics: Bool {
        page == .main && !isReconnectingToService
    }

    /// Asks the agent again now instead of at the end of the wait.
    public func retry() {
        retryWait?.cancel()
    }

    /// The switcher picked a view.
    public func showView(_ view: ShellView) {
        self.view = view
    }

    /// Status's Edit Rules: the Rules view.
    public func showRules() {
        guard page == .main else { return }
        view = .rules
    }

    /// The menu-bar menu's "All 14 Peers…": the Peers view.
    public func showPeers() {
        guard page == .main else { return }
        view = .peers
    }

    /// The menu-bar item's right-click menu, read as it opens.
    public var trayMenu: TrayMenu {
        TrayMenu(
            status: status,
            peers: lan.trayPeers,
            canChangeHubs: hubs.canAct,
            isReconnecting: isReconnectingToService
        )
    }

    /// Status's Services link beside the kept services: the Services view.
    public func showServices() {
        guard page == .main else { return }
        view = .services
    }

    public var canShowAdapters: Bool {
        page == .main
    }

    /// More, then Network Adapters, or Adapters on Status's Network row.
    public func showAdapters() {
        guard canShowAdapters else { return }
        page = .adapters
    }

    public func showImport() {
        guard canShowImport else { return }
        openImport(fromHubs: false)
    }

    private func openImport(fromHubs: Bool) {
        firstRun.reset()
        addsFromHubs = fromHubs
        page = .importBundle
    }

    /// Opens a peer's page from the Peers view.
    public func openPeer(_ key: DeviceKey) {
        guard page == .main else { return }
        lan.openDetail(key)
        page = .peerDetail
    }

    /// Opens this device's services from the Services view.
    public func showLocalServices() {
        guard canShowLocalServices else { return }
        page = .localServices
    }

    /// More, then Admin: the hub when unlocked, else the unlock page.
    public func showAdmin() async {
        guard canShowAdmin else { return }
        page = .admin
        await admin.open()
    }

    /// Whether the page on screen has lists to read again (Command-R).
    public var canRefresh: Bool {
        guard !isReconnectingToService else { return false }
        return page == .peerDetail || page == .localServices || page == .admin
            || (page == .main && view != .status)
    }

    /// Reads the lists on screen again.
    public func refresh() async {
        guard canRefresh else { return }
        if page == .admin {
            await admin.refresh()
        } else if page == .localServices {
            await local.load()
        } else if page == .main && view == .rules {
            await rules.load()
        } else {
            await lan.refresh()
        }
    }

    /// Back: an admin area goes to the hub, and Add Hub to the Hubs page; any other secondary
    /// page goes to the views.
    public func back() {
        guard isBackVisible else { return }
        if page == .admin && admin.back() {
            return
        }
        page = page == .importBundle && addsFromHubs ? .hubs : .main
    }

    private func onStatus(_ status: AgentStatus) {
        statusesSeen += 1
        isReconnectingToService = false
        self.status.apply(status)
        hubs.apply(status)
        lan.apply(status)
        localNetwork.apply(status)
        rules.apply(status)
        adapters.apply(status)
        appAdapters.apply(status)
        Task { await appAdapters.check() }
        admin.apply(status)
        diagnostics.apply(status)
        if !status.hasSelection {
            if page != .firstRun {
                firstRun.reset()
                page = .firstRun
            }
        } else if !isBackVisible {
            page = .main
        }
    }

    private func pageChanged(from old: ShellPage) {
        if old == .admin && page != .admin {
            admin.close()
        }
        if old == .hubs && page != .hubs {
            hubs.closeDialogs()
        }
        updateLanActive()
        switch page {
        case .localServices: Task { await local.load() }
        // The Hubs page counts the rules that use each hub.
        case .hubs: Task { await rules.load() }
        default: break
        }
    }

    private func viewChanged() {
        updateLanActive()
        // The Services view's link counts this device's announced services.
        switch view {
        case .services: Task { await local.load() }
        case .rules: Task { await rules.load() }
        case .status, .peers: break
        }
    }

    /// The LAN lists are read only while a page that shows them is on screen.
    private func updateLanActive() {
        lan.setActive(
            page == .peerDetail || (page == .main && (view == .peers || view == .services))
        )
    }

    private func waitToRetry() async {
        let delay = self.delay
        let wait = Task<Void, Never> {
            // Cancelled by Try Again, or because the app is closing; the loop checks which.
            try? await delay(Self.retryInterval)
        }
        retryWait = wait
        await withTaskCancellationHandler {
            await wait.value
        } onCancel: {
            wait.cancel()
        }
        retryWait = nil
    }
}
