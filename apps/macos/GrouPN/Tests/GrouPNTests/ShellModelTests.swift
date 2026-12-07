import Foundation
import GrouPNCore
import Testing

@MainActor
struct ShellModelTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()

    func start() -> (ShellModel, Task<Void, Never>) {
        let status = StatusModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            delay: delay.delay,
            clock: FixedTime.clock
        )
        let firstRun = FirstRunModel(gateway: gateway)
        let lan = LanModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            launcher: FakeLauncher(),
            clock: FixedTime.clock,
            delay: delay.delay
        )
        let shell = ShellModel(
            gateway: gateway,
            status: status,
            firstRun: firstRun,
            lan: lan,
            rules: RulesModel(gateway: gateway, picker: FakePicker(), saver: FakeSaver()),
            admin: AdminModel(
                gateway: gateway,
                agent: FakeSshAgent(),
                saver: FakeSaver(),
                clipboard: FakeClipboard(),
                clock: FixedTime.clock
            ),
            diagnostics: DiagnosticsModel(
                gateway: gateway,
                saver: FakeSaver(),
                clock: FixedTime.clock,
                client: "GrouPN for macOS 0.1.0"
            ),
            delay: delay.delay
        )
        return (shell, Task { await shell.run() })
    }

    @Test func startsOnTheStartingPageUntilTheFirstStatus() async {
        let (shell, running) = start()
        defer { running.cancel() }
        #expect(shell.page == .starting)
        #expect(!shell.isSwitcherVisible)

        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }
        #expect(shell.isSwitcherVisible)
    }

    @Test func aStatusWithoutAProfileShowsFirstRun() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.firstRun())
        await waitUntil { shell.page == .firstRun }
        #expect(shell.heading == "Set Up GrouPN")

        gateway.push(Statuses.connecting())
        await waitUntil { shell.page == .main }
    }

    @Test func aMissingAgentShowsTheUnreachablePageAndRetries() async {
        gateway.unavailable = true
        let (shell, running) = start()
        defer { running.cancel() }
        await waitUntil { shell.page == .unreachable }
        #expect(shell.status.summary == "GrouPN: can't reach the GrouPN service.")
        #expect(gateway.watches == 1)

        gateway.unavailable = false
        gateway.push(Statuses.connected())
        await waitUntil { delay.pending == 1 }
        delay.releaseAll()
        await waitUntil { shell.page == .main }
        #expect(gateway.watches == 2)
        #expect(shell.status.heroState == .connected)
    }

    @Test func tryAgainRetriesWithoutWaiting() async {
        gateway.unavailable = true
        let (shell, running) = start()
        defer { running.cancel() }
        await waitUntil { delay.pending == 1 }

        shell.retry()

        await waitUntil { gateway.watches == 2 }
    }

    /// Lets the reconnect grace's next wait end.
    func endGraceWait() async {
        await waitUntil { delay.pending == 1 }
        delay.releaseAll()
    }

    @Test(arguments: [nil, AgentCallError.unavailable("reset")])
    func aStreamThatEndsKeepsTheLastStatusForTheGraceThenShowsUnreachable(
        error: AgentCallError?
    ) async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main }
        #expect(!shell.isReconnectingToService)

        gateway.unavailable = true
        gateway.endStream(error)

        await waitUntil { shell.isReconnectingToService }
        #expect(shell.page == .main)
        #expect(shell.status.isReachable)
        #expect(shell.status.heroState == .connected)
        #expect(!shell.canRefresh)
        #expect(!shell.canShowDiagnostics)
        // Asked again after 0.5, 1 and 2 s, then at 5 s, and only then the error page.
        for asked in 2...4 {
            await endGraceWait()
            await waitUntil { gateway.watches == asked }
            #expect(shell.page == .main)
            #expect(shell.isReconnectingToService)
        }
        await endGraceWait()
        await waitUntil { shell.page == .unreachable }
        #expect(gateway.watches == 5)
        #expect(!shell.isReconnectingToService)
        #expect(!shell.status.isReachable)
        #expect(
            ShellModel.graceWaits == [
                .milliseconds(500), .seconds(1), .seconds(2), .milliseconds(1500),
            ]
        )
        #expect(ShellModel.graceWaits.reduce(.zero, +) == .seconds(5))

        // Then every 5 s as before, with no new grace while the agent stays away.
        await waitUntil { delay.pending == 1 }
        delay.releaseAll()
        await waitUntil { gateway.watches == 6 }
        #expect(shell.page == .unreachable)
        #expect(!shell.isReconnectingToService)
    }

    @Test func anAgentBackWithinTheGraceNeverShowsTheUnreachablePage() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main }
        shell.showView(.rules)
        await waitUntil { shell.rules.isLoaded }

        gateway.unavailable = true
        gateway.endStream()
        await endGraceWait()
        await waitUntil { gateway.watches == 2 }

        // The restarted agent answers the next ask.
        gateway.unavailable = false
        gateway.push(Statuses.off())
        await endGraceWait()

        await waitUntil { shell.status.heroState == .off }
        #expect(gateway.watches == 3)
        #expect(!shell.isReconnectingToService)
        #expect(shell.page == .main)
        #expect(shell.view == .rules)
        #expect(shell.canRefresh)
    }

    @Test func theGraceKeepsASecondaryPage() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main }
        shell.showDiagnostics()

        gateway.endStream()

        await waitUntil { shell.isReconnectingToService }
        #expect(shell.page == .diagnostics)
        #expect(shell.isBackVisible)
    }

    @Test func diagnosticsIsASecondaryPageThatFollowsTheStatus() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main }
        #expect(shell.canShowDiagnostics)

        shell.showDiagnostics()
        #expect(shell.page == .diagnostics)
        #expect(shell.isBackVisible)
        #expect(!shell.isSwitcherVisible)
        #expect(!shell.canShowDiagnostics)
        #expect(!shell.canRefresh)
        #expect(shell.diagnostics.rows.first?.value == "Connected since \(FixedTime.at0914)")

        gateway.push(Statuses.down())
        await waitUntil { shell.diagnostics.rows.first?.value == "Down since \(FixedTime.at0914)" }
        #expect(shell.page == .diagnostics)

        shell.back()
        #expect(shell.page == .main)
        #expect(shell.view == .status)
    }

    @Test func importBundleIsASecondaryPageWithBack() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }

        shell.showImport()
        #expect(shell.page == .importBundle)
        #expect(shell.isBackVisible)
        #expect(!shell.isSwitcherVisible)
        #expect(shell.heading == "Import Bundle")
        #expect(!shell.canShowImport)

        // A status while importing keeps the page.
        gateway.push(Statuses.connected())
        await waitUntil { shell.status.heroState == .connected }
        #expect(shell.page == .importBundle)

        shell.back()
        #expect(shell.page == .main)
    }

    @Test func aFinishedImportReturnsToTheViews() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }
        shell.showImport()

        await shell.firstRun.load(PickedFile(name: "laptop-07.groupn", content: Data([1, 2, 3])))
        await shell.firstRun.importOnly()

        #expect(shell.page == .main)
    }

    @Test func theLanIsReadOnlyWhilePeersOrServicesShows() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main }
        #expect(gateway.peerReads == 0)

        shell.showView(.services)
        await waitUntil { shell.lan.state == .ready }
        #expect(gateway.peerReads == 1)
        #expect(shell.canRefresh)

        shell.showView(.status)
        await waitUntil { delay.pending == 0 }
        #expect(!shell.canRefresh)
    }

    @Test func editRulesOpensTheRulesViewWhichReadsTheListsAndFollowsStatus() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.down())
        await waitUntil { shell.page == .main }
        #expect(gateway.ruleReads == 0)

        shell.showRules()

        #expect(shell.view == .rules)
        await waitUntil { shell.rules.isLoaded }
        #expect(gateway.ruleReads == 1)
        #expect(shell.rules.rows.count == 5)
        #expect(shell.rules.isBypassed)
        #expect(gateway.peerReads == 0)
        #expect(shell.canRefresh)

        await shell.refresh()
        #expect(gateway.ruleReads == 2)
    }

    @Test func editRulesDoesNothingOnASecondaryPage() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }
        shell.showImport()

        shell.showRules()

        #expect(shell.view == .status)
        #expect(shell.page == .importBundle)
    }

    @Test func aPeerOpensAsASecondaryPageWithBack() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main }
        shell.showView(.peers)
        await waitUntil { shell.lan.state == .ready }

        shell.openPeer("nas-04")
        #expect(shell.page == .peerDetail)
        #expect(shell.lan.detail?.name == "nas-04")
        #expect(shell.isBackVisible)
        #expect(!shell.isSwitcherVisible)
        #expect(shell.canRefresh)

        // A status while on the peer's page keeps it.
        gateway.push(Statuses.connected(always: 1))
        await waitUntil { shell.status.rulesSummary == "1 always via VPN, 2 never via VPN" }
        #expect(shell.page == .peerDetail)

        shell.back()
        #expect(shell.page == .main)
        #expect(shell.view == .peers)
    }

    @Test func thisDevicesServicesOpenFromServicesInAnyStateWithBack() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }
        #expect(!shell.isServicesViewShown)

        shell.showView(.services)
        #expect(shell.isServicesViewShown)
        await waitUntil { shell.local.isLoaded }
        #expect(shell.local.linkLabel == "This device's services · 1 announced")

        shell.showLocalServices()
        #expect(shell.page == .localServices)
        #expect(shell.isBackVisible)
        #expect(!shell.isServicesViewShown)
        #expect(!shell.canShowLocalServices)
        await waitUntil { gateway.localReads == 2 }

        // A status while on the page keeps it.
        gateway.push(Statuses.connected())
        await waitUntil { shell.status.heroState == .connected }
        #expect(shell.page == .localServices)

        shell.back()
        #expect(shell.page == .main)
        #expect(shell.view == .services)
    }

    @Test func stoppingEndsTheLoop() async {
        let (_, running) = start()
        running.cancel()
        await running.value
    }

    @Test func stoppingDuringTheRetryWaitEndsTheLoop() async {
        gateway.unavailable = true
        let (_, running) = start()
        await waitUntil { delay.pending == 1 }
        running.cancel()
        await running.value
        #expect(gateway.watches == 1)
    }

    @Test func adminIsASecondaryPageWhoseBackGoesToTheHubFirst() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.connected())
        await waitUntil { shell.page == .main && shell.status.heroState == .connected }

        await shell.showAdmin()
        #expect(shell.page == .admin)
        #expect(shell.isBackVisible)
        #expect(!shell.isSwitcherVisible)
        #expect(shell.admin.section == .unlock)
        #expect(shell.canRefresh)

        await shell.admin.unlock()
        await shell.admin.openSection(.auditLog)
        shell.back()
        #expect(shell.page == .admin)
        #expect(shell.admin.section == .hub)

        shell.back()
        #expect(shell.page == .main)
        #expect(shell.admin.session.isUnlocked, "leaving the page keeps admin unlocked")
    }
}
