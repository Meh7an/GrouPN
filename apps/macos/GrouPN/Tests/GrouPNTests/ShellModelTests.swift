import AgentContract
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

    /// The shell on `status`, on the Hubs page.
    func startOnHubs(_ status: AgentStatus) async -> (ShellModel, Task<Void, Never>) {
        let (shell, running) = start()
        gateway.push(status)
        await waitUntil { shell.page == .main }
        shell.showHubs()
        return (shell, running)
    }

    func review(_ shell: ShellModel, _ bundle: Groupn_Agent_V1_BundleSummary) async {
        gateway.set {
            $0.previewReply = { () throws(AgentCallError) in .with { $0.summary = bundle } }
        }
        await shell.firstRun.load(FirstRunModelTests.nodeFile)
    }

    @Test func hubsOpenFromAnyPageAndAddHubLeadsBackThere() async {
        let (shell, running) = await startOnHubs(SampleHubs.status(SampleHubs.three()))
        defer { running.cancel() }
        #expect(shell.page == .hubs)
        #expect(shell.isBackVisible)
        #expect(!shell.isSwitcherVisible)

        shell.showAddHub()
        #expect(shell.page == .importBundle)
        #expect(shell.heading == "Add Hub")
        shell.back()
        #expect(shell.page == .hubs)
        shell.back()
        #expect(shell.page == .main)

        shell.showDiagnostics()
        shell.showHubs()
        #expect(shell.page == .hubs)
    }

    @Test func leavingTheHubsPageClosesItsDialogs() async {
        let (shell, running) = await startOnHubs(SampleHubs.status(SampleHubs.three()))
        defer { running.cancel() }
        shell.hubs.openRename("hub-1")
        shell.openRemoveHub("hub-1")

        shell.back()

        #expect(shell.hubs.renaming == nil)
        #expect(shell.hubs.removing == nil)
    }

    @Test func anotherHubIsAddedUnderItsNameThenConnected() async {
        let two = Array(SampleHubs.three().prefix(2))
        let (shell, running) = await startOnHubs(SampleHubs.status(two))
        defer { running.cancel() }
        shell.showAddHub()
        await review(shell, Bundles.ofHub(2, "hub-68"))

        let page = shell.firstRun
        #expect(shell.heading == "Add Hub")
        #expect(page.importKind == .add("hub-2"))
        #expect(page.name == "hub-68")
        #expect(page.hubNote?.hasPrefix("home stays your selected hub. hub-68 carries") == true)
        page.name = "my lab"
        #expect(page.nameError == "A name can't contain spaces. Try my-lab.")
        #expect(page.hubNote?.contains("The new hub carries") == true)
        #expect(!page.canImport)

        page.name = " lab "
        await page.importAndConnect()

        #expect(gateway.lastImport?.name == "lab")
        #expect(gateway.lastImport?.connect == false, "the connect is a call of its own")
        #expect(shell.page == .hubs)
        await waitUntil { gateway.hubCalls == ["connect hub-2"] }
    }

    @Test func addOnlyFromMoreLeavesTheHubOffAndShowsIt() async {
        let one = Array(SampleHubs.three().prefix(1))
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(SampleHubs.status(one))
        await waitUntil { shell.page == .main }
        shell.showImport()
        await review(shell, Bundles.ofHub(1, "office"))

        await shell.firstRun.importOnly()

        #expect(shell.page == .hubs)
        #expect(gateway.hubCalls.isEmpty)
    }

    @Test func replacingAHubNamesItAndLeavesItAsItWas() async {
        let (shell, running) = await startOnHubs(SampleHubs.status(SampleHubs.three()))
        defer { running.cancel() }
        shell.showAddHub()
        await review(shell, Bundles.ofHub(1, "hub-67"))

        #expect(shell.heading == "Replace office")
        #expect(
            shell.firstRun.importKind
                == .replace(id: "hub-1", name: "office", addressNow: "10.67.0.21")
        )
        #expect(shell.firstRun.hubNote?.hasPrefix("This device already has office.") == true)

        await shell.firstRun.importAndConnect()

        #expect(gateway.lastImport?.connect == false)
        #expect(gateway.lastImport?.name == nil)
        #expect(gateway.hubCalls.isEmpty)
        #expect(shell.page == .hubs)
    }

    @Test func replacingTheSelectedHubKeepsItsProfileAndConnection() async {
        let lan = Statuses.selecting(Statuses.connected(), .lan, .reality)
        let (shell, running) = await startOnHubs(SampleHubs.status(SampleHubs.three(), on: lan))
        defer { running.cancel() }
        shell.showAddHub()
        await review(shell, Bundles.ofHub(0, "hub-66"))

        await shell.firstRun.importAndConnect()

        #expect(gateway.lastImport?.profile == .lan)
        #expect(gateway.lastImport?.connect == true)
    }

    @Test func aFullDeviceReplacesButDoesNotAdd() async {
        let (shell, running) = start()
        defer { running.cancel() }
        gateway.push(SampleHubs.status(SampleHubs.three(), max: 3))
        await waitUntil { shell.page == .main }
        shell.showImport()

        await review(shell, Bundles.ofHub(3, "hub-69"))
        #expect(
            shell.firstRun.limitNote
                == "This device holds 3 hubs at most. Remove one to add another."
        )
        #expect(!shell.firstRun.canImport)

        await review(shell, Bundles.ofHub(1, "hub-67"))
        #expect(shell.firstRun.limitNote == nil)
        #expect(shell.firstRun.canImport)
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

        shell.openPeer(DeviceKey(hub: "", name: "nas-04"))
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
