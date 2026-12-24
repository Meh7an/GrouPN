import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Testing

/// The agent's update state with the design's versions: 0.2.0 installed, 0.2.1 out.
enum SampleUpdates {
    static func outcome(
        _ result: Groupn_Agent_V1_UpdateResult,
        at: Google_Protobuf_Timestamp = SampleLan.at(9, 18),
        version: String? = "0.2.1"
    ) -> UpdateOutcome {
        .with {
            $0.at = at
            $0.result = result
            if let version {
                $0.version = version
            }
            $0.detail = "the agent's own sentence"
        }
    }

    static func state(
        check: UpdateOutcome? = nil,
        install: UpdateOutcome? = nil,
        enabled: Bool = false
    ) -> Updates {
        .with {
            $0.enabled = enabled
            $0.installedVersion = "0.2.0"
            if let check {
                $0.lastCheck = check
                $0.latestVersion = "0.2.1"
            }
            if let install {
                $0.lastInstall = install
            }
        }
    }

    static func upToDate() -> Updates {
        state(check: outcome(.upToDate, version: "0.2.0"))
    }
}

@MainActor
struct UpdatesModelTests {
    let gateway = FakeGateway()

    func model(_ updates: Updates? = nil, appVersion: String = "0.2.0") async -> UpdatesModel {
        if let updates {
            gateway.set { $0.updates = updates }
        }
        let model = UpdatesModel(
            gateway: gateway,
            clock: FixedTime.clock,
            delay: { _ in },
            appVersion: appVersion
        )
        await model.refresh()
        return model
    }

    @Test(arguments: [
        ("0.2.1", "The GrouPN service is still 0.2.0. This app is 0.2.1."),
        ("0.2.10", "The GrouPN service is still 0.2.0. This app is 0.2.10."),
        ("0.2.0", nil),
        ("0.1.9", nil),
        ("dev", nil),
    ])
    func anOlderServiceIsNamedOnlyWhileItIsOlder(app: String, note: String?) async {
        let updates = await model(appVersion: app)

        #expect(updates.olderService == note)
    }

    @Test func theTabShowsTheInstalledVersionAndTheLastCheck() async {
        let updates = await model()

        #expect(updates.isLoaded)
        #expect(!updates.isEnabled)
        #expect(updates.installed == "GrouPN 0.2.0")
        #expect(updates.lastChecked == "12 min ago")
        #expect(updates.result == UpdateResultLine(.done, "You have the newest release."))
        #expect(updates.aboutVersions == "Versions: app 0.2.0 · service 0.2.0")
        #expect(updates.canCheck)
        #expect(updates.canToggle)
        #expect(updates.error == nil)
    }

    @Test func beforeAFirstCheckThereIsNoResult() async {
        let updates = await model(SampleUpdates.state())

        #expect(updates.lastChecked == "Never")
        #expect(updates.result == nil)
    }

    @Test func eachResultHasItsOwnSentence() async {
        let cases: [(Groupn_Agent_V1_UpdateResult, UpdateResultKind, String)] = [
            (.upToDate, .done, "You have the newest release."),
            (.available, .info, "GrouPN 0.2.1 is out. Turn on automatic updates to install it."),
            (.installing, .installing, "Installing GrouPN 0.2.1. Your connection stays up."),
            (.installed, .done, "GrouPN 0.2.1 was installed 12 min ago."),
            (
                .rolledBack, .rolledBack,
                "GrouPN 0.2.1 couldn't reach your hub, so 0.2.0 came back. This device skips 0.2.1."
            ),
            (.failed, .info, "Couldn't check or install the update. GrouPN tries again later."),
            (.refused, .refused, "The newest release isn't signed by GrouPN, so nothing was installed."),
            (
                .noBuild, .info,
                "This copy of GrouPN wasn't installed from a release package, so it doesn't update itself."
            ),
        ]
        let updates = await model()
        for (result, kind, text) in cases {
            gateway.set { $0.updates = SampleUpdates.state(check: SampleUpdates.outcome(result)) }
            await updates.refresh()
            #expect(updates.result == UpdateResultLine(kind, text), "\(result)")
        }
    }

    @Test func anInstallAfterTheCheckIsTheResult() async {
        let updates = await model(
            SampleUpdates.state(
                check: SampleUpdates.outcome(.installing, at: SampleLan.at(9, 10)),
                install: SampleUpdates.outcome(.rolledBack, at: SampleLan.at(9, 18))
            )
        )

        #expect(updates.result?.kind == .rolledBack)
        #expect(updates.lastChecked == "20 min ago")
    }

    @Test func aCheckAfterTheInstallIsTheResult() async {
        let updates = await model(
            SampleUpdates.state(
                check: SampleUpdates.outcome(.upToDate, at: SampleLan.at(9, 18)),
                install: SampleUpdates.outcome(.installed, at: SampleLan.at(9, 0))
            )
        )

        #expect(updates.result == UpdateResultLine(.done, "You have the newest release."))
    }

    @Test func theSwitchTurnsAutomaticUpdatesOnAndReadsAgain() async {
        let updates = await model()
        let reads = gateway.updatesReads

        await updates.setAutomatic(true)

        #expect(gateway.autoUpdatesSet == [true])
        #expect(gateway.updatesReads == reads + 1)
        #expect(updates.isEnabled)
        #expect(updates.canToggle)

        await updates.setAutomatic(false)

        #expect(gateway.autoUpdatesSet == [true, false])
        #expect(!updates.isEnabled)
    }

    @Test func checkNowAsksTheAgentAndReadsUntilTheResultChanges() async {
        let updates = await model()
        let found = SampleUpdates.state(check: SampleUpdates.outcome(.available, at: SampleLan.at(9, 30)))
        gateway.set { $0.checkFinds = (2, found) }
        let reads = gateway.updatesReads

        await updates.checkNow()

        #expect(gateway.updateChecks == 1)
        #expect(gateway.updatesReads == reads + 3, "two reads with the old result, then the new one")
        #expect(updates.result?.kind == .info)
        #expect(updates.lastChecked == "0 s ago")
        #expect(!updates.isChecking)
    }

    @Test func checkNowStopsReadingAfterAboutHalfAMinute() async {
        let updates = await model()
        let reads = gateway.updatesReads

        await updates.checkNow()

        #expect(gateway.updateChecks == 1)
        #expect(gateway.updatesReads == reads + 10)
        #expect(updates.result?.kind == .done)
    }

    @Test func checkNowWaitsWhileAnInstallRuns() async {
        let updates = await model(
            SampleUpdates.state(check: SampleUpdates.outcome(.installing), enabled: true)
        )

        #expect(!updates.canCheck)
        await updates.checkNow()

        #expect(gateway.updateChecks == 0)
    }

    @Test func anOlderAgentNeedsANewerServiceWithoutAnError() async {
        gateway.set { $0.updatesFault = .unimplemented("unknown method GetUpdates") }

        let updates = await model()

        #expect(updates.isNewerServiceNeeded)
        #expect(updates.newerServiceNote == "Updates need a newer GrouPN service.")
        #expect(updates.error == nil)
        #expect(!updates.isLoaded)
        #expect(!updates.canCheck)
        #expect(!updates.canToggle)
        #expect(updates.aboutVersions == "Versions: app 0.2.0 · service 0.1.0")
    }

    @Test func anAgentThatDoesNotAnswerShowsWhy() async {
        gateway.set { $0.updatesFault = .unavailable("no agent") }

        let updates = await model()

        #expect(!updates.isNewerServiceNeeded)
        #expect(updates.error == "Can't reach the GrouPN service.")
        #expect(updates.aboutVersions == "Version: app 0.2.0")
    }

    @Test func theShownTabIsReadEveryHalfMinute() async {
        let delay = ManualDelay()
        let updates = UpdatesModel(
            gateway: gateway,
            clock: FixedTime.clock,
            delay: delay.delay,
            appVersion: "0.2.0"
        )

        updates.setActive(true)
        await waitUntil { gateway.updatesReads == 1 && delay.pending == 1 }
        delay.releaseAll()
        await waitUntil { gateway.updatesReads == 2 && delay.pending == 1 }
        updates.setActive(false)

        await waitUntil { delay.pending == 0 }
        #expect(gateway.updatesReads == 2)
    }
}
