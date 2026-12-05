import Observation

/// What the main window shows.
public enum ShellPage: Sendable, Equatable {
    /// Before the agent's first answer.
    case starting
    /// The agent does not answer: "Can't reach the GrouPN service".
    case unreachable
    /// No profile imported yet.
    case firstRun
    /// The views: Status now, Peers, Services and Rules in M5.x.
    case main
    /// More, then Import Bundle: first run's page as a secondary page with Back.
    case importBundle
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
    public private(set) var page = ShellPage.starting

    public init(
        gateway: any AgentGateway,
        status: StatusModel,
        firstRun: FirstRunModel,
        delay: @escaping Delay = realDelay
    ) {
        self.gateway = gateway
        self.delay = delay
        self.status = status
        self.firstRun = firstRun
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
        page == .importBundle
    }

    /// The bundle page's heading: first run or Import Bundle.
    public var heading: String {
        page == .importBundle ? Strings.importBundleTitle : Strings.firstRunTitle
    }

    public var canShowImport: Bool {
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
            await waitToRetry()
        }
    }

    /// Asks the agent again now instead of at the end of the wait.
    public func retry() {
        retryWait?.cancel()
    }

    public func showImport() {
        guard canShowImport else { return }
        firstRun.reset()
        page = .importBundle
    }

    public func back() {
        if page == .importBundle {
            page = .main
        }
    }

    private func onStatus(_ status: AgentStatus) {
        self.status.apply(status)
        if !status.hasSelection {
            if page != .firstRun {
                firstRun.reset()
                page = .firstRun
            }
        } else if page != .importBundle {
            page = .main
        }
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
