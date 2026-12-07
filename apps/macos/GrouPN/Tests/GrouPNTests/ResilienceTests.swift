import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Testing

/// Health checks as the agent sends them, at FixedTime's 09:30.
enum Health {
    static func at(_ hour: Int, _ minute: Int, _ second: Int = 0) -> Google_Protobuf_Timestamp {
        Google_Protobuf_Timestamp(
            date: FixedTime.utc(2026, 11, 28, hour, minute).addingTimeInterval(TimeInterval(second))
        )
    }

    /// Everything fine: the tunnel flowing, the port listening, two parts running.
    static func ok() -> HealthCheck {
        .with {
            $0.checkedAt = at(9, 30)
            $0.tunnel.up = true
            $0.tunnel.mtu = 1420
            $0.tunnel.latestHandshake = at(9, 29, 48)
            $0.tunnel.receivedBytes = 1_200_000_000
            $0.tunnel.sentBytes = 384_000_000
            $0.tunnel.stream.flowing = Groupn_Agent_V1_StreamHealth.Flowing()
            $0.framePort.listening = Groupn_Agent_V1_PortHealth.Listening()
            $0.exit.exit = .reality
            $0.exit.lastSuccess = Statuses.at0914
            $0.routerTunUp = true
            $0.processes = [
                process("transport", .running(.with { $0.restarts24H = 0 })),
                process("wgframe", .running(.with { $0.restarts24H = 1 })),
            ]
        }
    }

    /// wgframe keeps stopping (fake-agent's crash-loop scenario).
    static func crashLoop() -> HealthCheck {
        var health = ok()
        health.processes[1] = process("wgframe", .crashLoop(.with { $0.restarts24H = 7 }))
        return health
    }

    /// The stream sends with nothing back since `since`.
    static func sendOnly(since: Google_Protobuf_Timestamp) -> HealthCheck {
        var health = ok()
        health.tunnel.stream.sendOnly = .with { $0.since = since }
        return health
    }

    static func process(_ name: String, _ state: Groupn_Agent_V1_ProcessHealth.OneOf_State)
        -> Groupn_Agent_V1_ProcessEntry
    {
        .with {
            $0.name = name
            $0.health.state = state
        }
    }

    static func with(_ status: AgentStatus, _ health: HealthCheck) -> AgentStatus {
        var status = status
        status.health = health
        return status
    }

    static func reconnecting(cause: Groupn_Agent_V1_ReconnectCause) -> AgentStatus {
        var status = Statuses.reconnecting()
        status.connection.reconnecting.cause = cause
        return status
    }
}

@MainActor
struct CrashLoopAndStaleStreamTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()

    func model(_ status: AgentStatus, clock: StatusClock = FixedTime.clock) -> StatusModel {
        let model = StatusModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            delay: delay.delay,
            clock: clock
        )
        model.apply(status)
        return model
    }

    @Test func aCrashLoopShowsTheBannerAndAddsTheSentenceToTheTooltip() {
        let model = model(Health.with(Statuses.connected(always: 0, never: 0), Health.crashLoop()))

        #expect(model.isCrashLoopBannerVisible)
        #expect(model.heroState == .connected)
        #expect(
            model.summary == """
                GrouPN: connected in Full since \(FixedTime.at0914). Part of GrouPN keeps \
                stopping. It tries again every minute.
                """
        )
    }

    @Test func runningPartsShowNoBanner() {
        let model = model(Health.with(Statuses.connected(always: 0, never: 0), Health.ok()))

        #expect(!model.isCrashLoopBannerVisible)
        #expect(model.summary == "GrouPN: connected in Full since \(FixedTime.at0914).")
    }

    @Test func anUnreachableAgentHidesTheCrashLoopBanner() {
        let model = model(Health.with(Statuses.connected(), Health.crashLoop()))
        model.setUnreachable()

        #expect(!model.isCrashLoopBannerVisible)
        #expect(model.summary == "GrouPN: can't reach the GrouPN service.")
    }

    @Test func reconnectingForTheStreamSaysWhenTheServerLastReplied() {
        let model = model(Health.reconnecting(cause: .stream))

        #expect(model.isStreamStale)
        #expect(model.heroState == .reconnecting)
        #expect(model.title == "Reconnecting…")
        #expect(model.subtitle == "No reply from the server since \(FixedTime.at0914)")
        #expect(!model.isCrashLoopBannerVisible)
    }

    @Test func aSendOnlyStreamGivesTheTimeOfTheLastReply() {
        let since = Health.at(9, 12)
        let model = model(
            Health.with(Health.reconnecting(cause: .stream), Health.sendOnly(since: since))
        )

        #expect(model.subtitle == "No reply from the server since \(FixedTime.clock.describe(since.date))")
    }

    @Test(arguments: [Groupn_Agent_V1_ReconnectCause.exit, .tunnel, .network])
    func otherCausesKeepTheUsualSubtitle(cause: Groupn_Agent_V1_ReconnectCause) {
        let model = model(Health.reconnecting(cause: cause))

        #expect(!model.isStreamStale)
        #expect(model.subtitle == "Full profile · dropped at \(FixedTime.at0914)")
    }

    @Test func connectedAndSendOnlyForOver15SecondsShowsReconnecting() {
        let model = model(
            Health.with(
                Statuses.connected(always: 0, never: 0),
                Health.sendOnly(since: Health.at(9, 29, 40))
            )
        )

        #expect(model.isStreamStale)
        #expect(model.heroState == .reconnecting)
        #expect(model.trayMark == .connecting)
        #expect(model.subtitle == "No reply from the server since \(FixedTime.clock.describe(Health.at(9, 29, 40).date))")
        #expect(model.summary == "GrouPN: reconnecting in Full.")
        #expect(delay.pending == 0, "no check is needed once the 15 s have passed")
    }

    @Test func aSendOnlyStreamTurnsStaleWhenThe15SecondsPassWithoutANewStatus() async {
        let time = MovableTime()
        let model = model(
            Health.with(Statuses.connected(), Health.sendOnly(since: Health.at(9, 29, 50))),
            clock: time.clock
        )
        #expect(!model.isStreamStale)
        #expect(model.heroState == .connected)
        await waitUntil { delay.pending == 1 }

        time.now = time.now.addingTimeInterval(6)
        delay.releaseAll()

        await waitUntil { model.heroState == .reconnecting }
        #expect(model.isStreamStale)
    }

    @Test func aFlowingStreamCancelsThePendingCheck() async {
        let model = model(
            Health.with(Statuses.connected(), Health.sendOnly(since: Health.at(9, 29, 50)))
        )
        await waitUntil { delay.pending == 1 }

        model.apply(Health.with(Statuses.connected(), Health.ok()))

        await waitUntil { delay.pending == 0 }
        #expect(!model.isStreamStale)
    }

    @Test func aDownTunnelIsNotStale() {
        let model = model(Health.with(Statuses.down(), Health.sendOnly(since: Health.at(9, 0))))

        #expect(!model.isStreamStale)
        #expect(model.heroState == .down)
    }
}

@MainActor
struct DiagnosticsModelTests {
    let gateway = FakeGateway()
    let saver = FakeSaver()

    func model(_ status: AgentStatus?) -> DiagnosticsModel {
        let model = DiagnosticsModel(
            gateway: gateway,
            saver: saver,
            clock: FixedTime.clock,
            client: "GrouPN for macOS 0.1.0"
        )
        if let status {
            model.apply(status)
        }
        return model
    }

    func values(_ model: DiagnosticsModel) -> [String: String] {
        Dictionary(uniqueKeysWithValues: model.rows.map { ($0.label, $0.value) })
    }

    func bytes(_ count: Int64) -> String {
        count.formatted(.byteCount(style: .file).locale(Locale(identifier: "en_GB")))
    }

    @Test func aHealthyTunnelListsEveryRowInTheDesignsOrder() {
        let model = model(Health.with(Statuses.connected(), Health.ok()))

        var checked = Date.FormatStyle(date: .omitted, time: .standard)
        checked.timeZone = TimeZone(identifier: "UTC")!
        #expect(
            model.rows == [
                DiagnosticsRow("Connection", "Connected since \(FixedTime.at0914)"),
                DiagnosticsRow("Profile and exit route", "Full · REALITY"),
                DiagnosticsRow("WireGuard interface", "Up, MTU 1420"),
                DiagnosticsRow("Latest handshake", "12 s ago"),
                DiagnosticsRow("Stream", "Sending and receiving"),
                DiagnosticsRow("wgframe port", "127.0.0.1:51821 listening"),
                DiagnosticsRow("Exit route", "REALITY · last success \(FixedTime.at0914)"),
                DiagnosticsRow("Router TUN", "Up"),
                DiagnosticsRow("transport", "Running · 0 restarts in 24 h"),
                DiagnosticsRow("wgframe", "Running · 1 restart in 24 h"),
                DiagnosticsRow(
                    "Transfer",
                    "\(bytes(1_200_000_000)) received, \(bytes(384_000_000)) sent"
                ),
                DiagnosticsRow(
                    "Health checked at",
                    Health.at(9, 30).date.formatted(checked.locale(Locale(identifier: "en_GB")))
                ),
            ]
        )
        #expect(model.legacyWarning == nil)
    }

    @Test func aCrashLoopIsAWarningRow() {
        let model = model(Health.with(Statuses.connected(), Health.crashLoop()))

        #expect(
            model.rows.first { $0.label == "wgframe" }
                == DiagnosticsRow("wgframe", "Crash loop · 7 restarts in 24 h", isWarning: true)
        )
    }

    @Test func aStaleStreamAndItsCauseAreNamed() {
        let since = Health.at(9, 12)
        let model = model(
            Health.with(Health.reconnecting(cause: .stream), Health.sendOnly(since: since))
        )

        let values = values(model)
        #expect(
            values["Connection"]
                == "Reconnecting since \(FixedTime.at0914) · the stream got no reply"
        )
        #expect(values["Stream"] == "Sending, nothing back since \(FixedTime.clock.describe(since.date))")
    }

    @Test func anUnsetCauseFromAnOlderAgentIsLeftOut() {
        let model = model(Statuses.reconnecting())

        #expect(values(model)["Connection"] == "Reconnecting since \(FixedTime.at0914)")
    }

    @Test func failuresAndOtherStatesAreWorded() {
        var health = Health.ok()
        health.tunnel.up = false
        health.tunnel.clearMtu()
        health.tunnel.clearLatestHandshake()
        health.tunnel.stream.closed = Groupn_Agent_V1_StreamHealth.Closed()
        health.framePort.inUse = .with { $0.by = "sing-box" }
        health.exit.clearLastSuccess()
        health.exit.failures = 3
        health.exit.lastFailure = .timeout
        health.routerTunUp = false
        health.processes = [Health.process("transport", .stopped(.init()))]
        health.legacyServices = ["StealthSingBox", "wgframe"]
        let model = model(Health.with(Statuses.down(), health))

        let values = values(model)
        #expect(values["Connection"] == "Down since \(FixedTime.at0914)")
        #expect(values["WireGuard interface"] == "Down")
        #expect(values["Latest handshake"] == "None yet")
        #expect(values["Stream"] == "Closed")
        #expect(values["wgframe port"] == "127.0.0.1:51821 in use by sing-box")
        #expect(values["Exit route"] == "REALITY · no success yet · 3 failures in a row, latest: timed out")
        #expect(values["Router TUN"] == "Down")
        #expect(values["transport"] == "Stopped")
        #expect(
            model.legacyWarning == """
                Old stealth-lan services found: StealthSingBox and wgframe. They can hold port \
                51821. Stop them before connecting.
                """
        )
    }

    @Test func noHealthYetSaysSo() {
        let model = model(Statuses.off())

        #expect(
            model.rows == [
                DiagnosticsRow("Connection", "Off"),
                DiagnosticsRow("Profile and exit route", "Full · REALITY"),
                DiagnosticsRow("Health", "Not checked yet"),
            ]
        )
    }

    @Test func exportSavesTheReportAsItCameAndAnnouncesIt() async {
        let model = model(Statuses.connected())

        await model.export()

        #expect(gateway.diagnosticsClients == ["GrouPN for macOS 0.1.0"])
        #expect(saver.saves.map(\.name) == ["GrouPN-diagnostics-20261128-0930.txt"])
        #expect(saver.saves.map(\.content) == [Data("GrouPN diagnostics\n".utf8)])
        #expect(model.notice == "Diagnostics saved")
        #expect(model.error == nil)
        #expect(!model.isExporting)
    }

    @Test func aCancelledSaveSaysNothing() async {
        saver.result = .cancelled
        let model = model(Statuses.connected())

        await model.export()

        #expect(model.notice == nil)
        #expect(model.error == nil)
    }

    @Test func aFailedSaveGoesToTheErrorLine() async {
        saver.result = .failed
        let model = model(Statuses.connected())

        await model.export()

        #expect(model.error == "The diagnostics file couldn't be saved. Pick another place.")
        #expect(model.notice == nil)
    }

    @Test func aRefusalGoesToTheErrorLineAndNothingIsSaved() async {
        gateway.set {
            $0.diagnosticsReply = { .with { $0.error = Bundles.agentError(.busy(.init())) } }
        }
        let model = model(Statuses.connected())

        await model.export()

        #expect(model.error == "GrouPN is busy with another change. Try again in a moment.")
        #expect(saver.saves.isEmpty)
    }

    @Test func anAgentThatIsAwayGoesToTheErrorLine() async {
        gateway.set {
            $0.diagnosticsReply = { () throws(AgentCallError) in throw .unavailable("gone") }
        }
        let model = model(Statuses.connected())

        await model.export()

        #expect(model.error == "Can't reach the GrouPN service.")
        #expect(saver.saves.isEmpty)
    }

    @Test func exportWaitsForTheAgentAndOpeningClearsTheMessages() async {
        let model = model(nil)
        #expect(!model.canExport)
        await model.export()
        #expect(gateway.diagnosticsClients.isEmpty)

        model.apply(Statuses.connected())
        await model.export()
        #expect(model.notice != nil)
        model.open()
        #expect(model.notice == nil)

        model.setUnreachable()
        #expect(!model.canExport)
    }
}
