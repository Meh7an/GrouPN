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
    /// More, then Import Bundle: first run's page as a secondary page with Back.
    case importBundle
    /// A peer picked on the Peers view, as a secondary page with Back.
    case peerDetail
    /// This device's services, opened from the Services view, with Back.
    case localServices
    /// More, then Admin, with Back.
    case admin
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

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let delay: Delay
    @ObservationIgnored private var retryWait: Task<Void, Never>?

    public let status: StatusModel
    public let firstRun: FirstRunModel
    public let lan: LanModel
    public let local: LocalServicesModel
    public let rules: RulesModel
    public let admin: AdminModel

    public private(set) var page = ShellPage.starting {
        didSet { pageChanged(from: oldValue) }
    }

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
        delay: @escaping Delay = realDelay
    ) {
        self.gateway = gateway
        self.delay = delay
        self.status = status
        self.firstRun = firstRun
        self.lan = lan
        self.rules = rules
        self.admin = admin
        local = LocalServicesModel(gateway: gateway)
        firstRun.onImported = { [weak self] in
            guard let self, page == .importBundle else { return }
            page = .main
        }
    }

    /// The view switcher and More show on the views only, never on a secondary page.
    public var isSwitcherVisible: Bool {
        page == .main
    }

    public var isBackVisible: Bool {
        [.importBundle, .peerDetail, .localServices, .admin].contains(page)
    }

    /// The Services view shows, so its message page keeps the way to this device's services,
    /// which the agent keeps in any state.
    public var isServicesViewShown: Bool {
        page == .main && view == .services
    }

    /// The bundle page's heading: first run or Import Bundle.
    public var heading: String {
        page == .importBundle ? Strings.importBundleTitle : Strings.firstRunTitle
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

    /// Follows the agent's status until the task is cancelled. While the agent is away it shows
    /// the unreachable page and asks again every `retryInterval`, or at once on Try Again.
    public func run() async {
        while !Task.isCancelled {
            do {
                try await gateway.watchStatus { status in
                    await self.onStatus(status)
                }
            } catch {
                // Handled below, the same way as a stream the agent ended.
            }
            if Task.isCancelled {
                return
            }
            page = .unreachable
            status.setUnreachable()
            lan.setUnreachable()
            admin.setUnreachable()
            await waitToRetry()
        }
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

    public func showImport() {
        guard canShowImport else { return }
        firstRun.reset()
        page = .importBundle
    }

    /// Opens a peer's page from the Peers view.
    public func openPeer(_ name: String) {
        guard page == .main else { return }
        lan.openDetail(name)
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
        page == .peerDetail || page == .localServices || page == .admin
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

    /// Back: an admin area goes to the hub; any other secondary page goes to the views.
    public func back() {
        guard isBackVisible else { return }
        if page == .admin && admin.back() {
            return
        }
        page = .main
    }

    private func onStatus(_ status: AgentStatus) {
        self.status.apply(status)
        lan.apply(status)
        rules.apply(status)
        admin.apply(status)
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
        updateLanActive()
        if page == .localServices {
            Task { await local.load() }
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
