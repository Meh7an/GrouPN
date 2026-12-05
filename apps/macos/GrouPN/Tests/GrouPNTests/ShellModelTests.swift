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
        let shell = ShellModel(
            gateway: gateway,
            status: status,
            firstRun: firstRun,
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
}
