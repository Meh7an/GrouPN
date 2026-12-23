import AgentContract
import Foundation
import GrouPNCore
import Testing

/// desk-01's services with levels: Remote desktop set to full here, SSH at its default, and
/// nas-04's file share announced at internet.
enum SampleLevels {
    static func entry(
        _ peer: String,
        _ name: String,
        _ port: UInt32,
        announced: AccessLevel,
        local: AccessLevel? = nil
    ) -> ServiceEntry {
        var entry = SampleLan.service(peer, name, .tcp, port, SampleLan.reachable())
        entry.announcedLevel = announced
        entry.service.level = announced
        if let local {
            entry.localLevel = local
        }
        entry.effectiveLevel = local ?? announced
        return entry
    }

    static func services(asOf: Bool = false) -> Groupn_Agent_V1_ServiceList {
        .with {
            $0.services = [
                entry("desk-01", "Remote desktop", 3389, announced: .lan, local: .full),
                entry("desk-01", "SSH", 22, announced: .lan),
                entry("nas-04", "File share", 445, announced: .internet),
            ]
            if asOf {
                $0.asOf = Statuses.at0914
            }
        }
    }

    static func off(always: UInt32 = 0, kept: UInt32) -> AgentStatus {
        var status = Statuses.off(always: always)
        status.servicesKept = kept
        return status
    }

    static func internet(kept: UInt32) -> AgentStatus {
        var status = Statuses.selecting(Statuses.connected(), .internet, .reality)
        status.servicesKept = kept
        return status
    }
}

@MainActor
struct ServiceLevelTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()

    init() {
        gateway.set { $0.servicesReply = { .with { $0.services = SampleLevels.services(asOf: true) } } }
    }

    func lan(_ status: AgentStatus) async -> LanModel {
        let model = LanModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            launcher: FakeLauncher(),
            clock: FixedTime.clock,
            delay: delay.delay
        )
        model.apply(status)
        model.setActive(true)
        await waitUntil { !model.isRefreshing && (model.snapshot != nil || model.savedSnapshot != nil) }
        return model
    }

    func rows(_ model: LanModel) -> [ServiceRow] {
        model.services.groups.flatMap(\.rows)
    }

    func hero(_ status: AgentStatus) -> StatusModel {
        let model = StatusModel(gateway: gateway, clipboard: FakeClipboard(), clock: FixedTime.clock)
        model.apply(status)
        return model
    }

    @Test func eachRowSaysItsLevelAndWhoSetIt() async throws {
        let model = await lan(Statuses.connected())
        let all = rows(model)

        let desktop = try #require(all.first { $0.name == "Remote desktop" })
        #expect(desktop.accessLine == "Access: always, even while GrouPN is off · set by you")
        #expect(desktop.levelChoice == .level(.full))
        #expect(desktop.defaultChoice == "desk-01's Choice: Follows the Profile")
        #expect(desktop.label(.byDefault) == "desk-01's Choice: Follows the Profile")
        #expect(desktop.label(.level(.internet)) == "Also in the Internet Profile")
        #expect(desktop.moreName == "More for Remote desktop")

        let ssh = try #require(all.first { $0.name == "SSH" })
        #expect(ssh.accessLine == "Access: follows the profile")
        #expect(ssh.levelChoice == .byDefault)

        let share = try #require(all.first { $0.name == "File share" })
        #expect(share.accessLine == "Access: also in the Internet profile")
    }

    @Test func aMenuChoiceSetsOrClearsThisDevicesLevelThenReadsAgain() async throws {
        let model = await lan(Statuses.connected())
        let reads = gateway.serviceReads
        let desktop = try #require(rows(model).first { $0.name == "Remote desktop" })
        let ssh = try #require(rows(model).first { $0.name == "SSH" })

        #expect(await model.setLevel(desktop, .byDefault) == "Remote desktop, desk-01's Choice: Follows the Profile")
        #expect(await model.setLevel(ssh, .level(.internet)) == "SSH, Also in the Internet Profile")
        #expect(await model.setLevel(ssh, .byDefault) == nil)

        #expect(gateway.levelChanges == ["desk-01 tcp/3389 default", "desk-01 tcp/22 internet"])
        #expect(gateway.serviceReads == reads + 2)
        #expect(model.levelError == nil)
        #expect(!model.isChangingLevel)
    }

    @Test func aRefusedLevelSaysWhyAndReadsTheListAgain() async throws {
        gateway.set {
            $0.levelReply = { .with { $0.error = Bundles.agentError(.serviceNotFound(.init())) } }
        }
        let model = await lan(Statuses.connected())
        let reads = gateway.serviceReads
        let ssh = try #require(rows(model).first { $0.name == "SSH" })

        #expect(await model.setLevel(ssh, .level(.full)) == nil)

        #expect(model.levelError == "That service is no longer announced.")
        #expect(gateway.serviceReads == reads + 1)
    }

    @Test func theInternetProfileShowsTheSavedListWithWhatStaysReachable() async throws {
        let model = await lan(SampleLevels.internet(kept: 2))
        let at0914 = FixedTime.clock.describe(Statuses.at0914.date)

        #expect(model.state == .internetProfile)
        #expect(model.services.isSavedList)
        #expect(!model.services.isMessageVisible)
        #expect(
            model.savedNote
                == """
                Internet profile. Only services set to also in the Internet profile, or always, \
                are reachable now. List as of \(at0914).
                """
        )
        let all = rows(model)
        #expect(all.map(\.detail) == ["TCP 3389 · Kept reachable", "TCP 22 · Not in this profile", "TCP 445 · Kept reachable"])
        #expect(all.map(\.isKept) == [true, false, true])
        // No live read gave the peers' addresses, so nothing can be copied.
        #expect(all.allSatisfy { !$0.hasAction })
    }

    @Test func offKeepsOnlyFullServicesAndCopiesWithAKnownAddress() async throws {
        let model = await lan(Statuses.connected())
        model.apply(SampleLevels.off(kept: 1))
        await waitUntil { model.savedSnapshot != nil }

        #expect(model.savedNote.hasPrefix("Off. Only services set to always, even while GrouPN is off"))
        let all = rows(model)
        #expect(all.map(\.detail) == ["TCP 3389 · Kept reachable", "TCP 22 · Not while GrouPN is off", "TCP 445 · Not while GrouPN is off"])
        #expect(all.map(\.hasAction) == [true, false, false])
        #expect(all[0].endpoint == "10.66.0.22:3389")
    }

    @Test func statusOffWithKeptServicesSaysSo() {
        let model = hero(SampleLevels.off(kept: 1))

        #expect(model.heroState == .offRules)
        #expect(model.title == "Off · 1 service kept")
        #expect(model.subtitle == "Kept services still use the VPN")
        #expect(model.routes.map(\.label) == ["1 kept service · through the VPN", "Everything else · direct"])
        #expect(model.isKeptRowVisible)
        #expect(model.keptSummary == "1 service kept while off")

        let none = hero(SampleLevels.off(kept: 0))
        #expect(none.title == "Off")
        #expect(!none.isKeptRowVisible)
    }

    @Test func statusOffWithRulesAndKeptServicesNamesBoth() {
        let model = hero(SampleLevels.off(always: 3, kept: 2))

        #expect(model.title == "Off · 3 rules active")
        #expect(model.subtitle == "Always rules and 2 kept services still use the VPN")
        #expect(model.keptSummary == "2 services kept while off")
    }

    @Test func statusInTheInternetProfileCountsKeptServices() {
        let model = hero(SampleLevels.internet(kept: 2))

        #expect(model.isKeptRowVisible)
        #expect(model.keptSummary == "2 services kept in the Internet profile")
        #expect(model.routes.map(\.label).contains("2 kept services · through the VPN"))
    }

    @Test func thisDevicesServiceSheetKeepsAndSetsItsLevel() async {
        gateway.set {
            $0.localReply = {
                .with {
                    $0.services = Device.sample()
                    $0.services.services[0].service.level = .full
                }
            }
        }
        let model = LocalServicesModel(gateway: gateway)
        await model.load()

        let edit = model.makeEditor(model.rows[0])
        #expect(edit.level == .full)
        #expect(await model.saveEditor(edit, model.rows[0]))
        #expect(gateway.localSaves[0][0].service.level == .full)

        let add = model.makeEditor(nil)
        #expect(add.level == .lan)
        add.name = "Web"
        add.port = "8080"
        add.level = .internet
        #expect(await model.saveEditor(add, nil))
        #expect(gateway.localSaves[1].last?.service.level == .internet)
        #expect(LocalServiceEditor.levels.map(LocalServiceEditor.levelName) == [
            "Follows their profile", "Also in their Internet profile",
            "Always, even while their GrouPN is off",
        ])
    }
}
