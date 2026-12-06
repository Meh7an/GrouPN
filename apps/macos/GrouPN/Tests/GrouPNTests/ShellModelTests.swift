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

    @Test func aStreamTheAgentEndsCountsAsUnreachable() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }

        gateway.endStream()

        await waitUntil { shell.page == .unreachable }
        #expect(!shell.status.isReachable)
    }

    @Test func aStreamThatFailsCountsAsUnreachable() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(Statuses.off())
        await waitUntil { shell.page == .main }

        gateway.endStream(AgentCallError.unavailable("reset"))

        await waitUntil { shell.page == .unreachable }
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
