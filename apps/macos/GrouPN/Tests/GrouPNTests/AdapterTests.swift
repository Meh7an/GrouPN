import AgentContract
import Foundation
import GrouPNCore
import Synchronization
import Testing

/// A Mac's adapters as the agent lists them, in try order: the USB Ethernet and Wi-Fi
/// preferred, Tailscale and a VM bridge skipped, and a dock a rule names that is not here.
enum SampleAdapters {
    static func adapter(
        _ id: String,
        _ name: String,
        _ kind: AdapterKind?,
        rule: AdapterRule = .with { $0.kind = .automatic },
        skipped: AdapterSkip? = nil,
        tunnel: Bool = false,
        direct: Bool = false
    ) -> AdapterStatus {
        .with {
            $0.id = id
            $0.name = name
            if let kind {
                $0.kind = kind
            }
            $0.present = kind != nil
            $0.usable = kind != nil && skipped != .linkDown
            $0.rule = rule
            if let skipped {
                $0.skipped = skipped
            }
            $0.carriesTunnel = tunnel
            $0.carriesDirect = direct
        }
    }

    static func prefer(_ priority: UInt32) -> AdapterRule {
        .with {
            $0.kind = .prefer
            $0.priority = priority
        }
    }

    static func mac() -> [AdapterStatus] {
        [
            adapter("a0:ce:c8:01:02:03", "en11", .wired, rule: prefer(1), tunnel: true, direct: true),
            adapter("3c:22:fb:04:05:06", "en0", .wireless, rule: prefer(5)),
            adapter("utun5", "utun5", .tunnel, skipped: .tailscale),
            adapter("bridge100", "bridge100", .virtual, skipped: .virtual),
            adapter("dock-eth", "", nil, rule: .with { $0.kind = .never }),
        ]
    }

    static func names() -> [String: String] {
        ["en11": "USB 10/100/1000 LAN", "en0": "Wi-Fi", "bridge100": "Bridge"]
    }

    static func status(
        _ adapters: [AdapterStatus] = mac(),
        _ enforcement: AdapterEnforcement = .bestEffort
    ) -> AgentStatus {
        var status = Statuses.connected()
        status.adapters = adapters
        status.adapterEnforcement = enforcement
        return status
    }
}

@MainActor
struct AdapterTests {
    let gateway = FakeGateway()
    let names = AdapterNames(load: { SampleAdapters.names() })

    func page(_ status: AgentStatus = SampleAdapters.status()) -> AdaptersModel {
        let model = AdaptersModel(gateway: gateway, names: names)
        model.apply(status)
        return model
    }

    func status(_ status: AgentStatus) -> StatusModel {
        let model = StatusModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            clock: FixedTime.clock,
            adapterNames: names
        )
        model.apply(status)
        return model
    }

    @Test func thePageListsAdaptersInTryOrderWithMacNamesRuleAndState() {
        let rows = page().rows

        #expect(rows.map(\.name) == ["USB 10/100/1000 LAN", "Wi-Fi", "utun5", "Bridge", "dock-eth"])
        #expect(
            rows.map(\.ruleLine)
                == [
                    "en11 · Preferred, 1st", "en0 · Preferred, 2nd", "Automatic",
                    "bridge100 · Automatic", "Never",
                ]
        )
        #expect(
            rows.map(\.stateLine)
                == [
                    "In use: tunnel and direct traffic", "Ready",
                    "Skipped: Tailscale. Choose Preferred to use it.",
                    "Skipped: virtual adapter. Choose Preferred to use it.", "Not connected now",
                ]
        )
        #expect(rows.map(\.choice) == [.preferred, .preferred, .automatic, .automatic, .never])
        #expect(rows[0].isInUse && !rows[1].isInUse)
        #expect(!rows[0].canMoveUp && rows[0].canMoveDown)
        #expect(rows[1].canMoveUp && !rows[1].canMoveDown)
        #expect(!rows[2].canMoveUp && !rows[2].canMoveDown)
        #expect(rows[4].kind == nil && !rows[4].isPresent)
        #expect(rows[1].symbol == "wifi")
        #expect(rows[1].menuName == "Rule for Wi-Fi")
        #expect(rows[1].accessibleName == "Wi-Fi, en0 · Preferred, 2nd, Ready")
    }

    @Test func theEnforcementNoteSaysHowFarRulesApplyHere() {
        let bestEffort = page()
        #expect(bestEffort.enforcementNote.hasPrefix("GrouPN keeps its own connections"))
        #expect(!bestEffort.isNotApplied)

        let notYet = page(SampleAdapters.status([], .unspecified))
        #expect(notYet.enforcementNote.hasPrefix("Rules are saved, but this device"))
        #expect(notYet.isNotApplied)
        #expect(notYet.isEmpty)
        #expect(notYet.emptyTitle == "No adapters found")
    }

    @Test func theRuleMenuSetsNeverClearsToAutomaticAndPrefersLast() async throws {
        let model = page()
        let rows = model.rows

        await model.setRule(rows[3], .never)
        await model.setRule(rows[1], .automatic)
        await model.setRule(rows[2], .preferred)
        await model.setRule(rows[0], .preferred)

        #expect(gateway.adapterChanges == ["never bridge100", "auto 3c:22:fb:04:05:06", "prefer utun5 15"])
        #expect(model.error == nil)
        #expect(!model.isBusy)
    }

    @Test func movingRenumbersInStepsOfTenAndSaysTheNewPlace() async {
        let model = page()

        await model.moveUp(model.rows[1])

        #expect(gateway.adapterChanges == ["prefer 3c:22:fb:04:05:06 10", "prefer a0:ce:c8:01:02:03 20"])
        #expect(model.changed?.id == "3c:22:fb:04:05:06")
        #expect(model.changed?.text == "Wi-Fi: Preferred, 1st")
    }

    @Test func eachRuleChangeHandsTheFocusBackAndSaysTheNewPlace() async {
        let model = page()
        let rows = model.rows

        await model.setRule(rows[2], .preferred)
        #expect(model.changed?.id == "utun5")
        #expect(model.changed?.text == "utun5: Preferred, 3rd")

        await model.setRule(rows[1], .never)
        #expect(model.changed?.id == "3c:22:fb:04:05:06")
        #expect(model.changed?.text == "Wi-Fi: Never")

        await model.setRule(rows[0], .automatic)
        #expect(model.changed?.text == "USB 10/100/1000 LAN: Automatic")
        #expect(model.changed?.serial == 3)
    }

    @Test func aMissingAdapterSetToAutomaticLeavesTheListAndTheFocusMovesOn() async {
        var adapters = SampleAdapters.mac()
        adapters.append(SampleAdapters.adapter("old-wifi", "", nil, rule: SampleAdapters.prefer(30)))
        let model = page(SampleAdapters.status(adapters))

        await model.setRule(model.rows[4], .automatic)
        #expect(model.changed?.id == "old-wifi")
        #expect(model.changed?.text == "dock-eth: rule cleared, no longer listed")

        await model.setRule(model.rows[5], .automatic)
        #expect(model.changed?.id == "dock-eth")
    }

    @Test func aMoveWritesOnlyThePrioritiesThatChange() async {
        var adapters = SampleAdapters.mac()
        adapters[0].rule = SampleAdapters.prefer(10)
        adapters[1].rule = SampleAdapters.prefer(20)
        let model = page(SampleAdapters.status(adapters))

        await model.moveDown(model.rows[0])

        #expect(gateway.adapterChanges == ["prefer 3c:22:fb:04:05:06 10", "prefer a0:ce:c8:01:02:03 20"])

        await model.moveUp(model.rows[0])
        #expect(gateway.adapterChanges.count == 2)
    }

    @Test func aRefusedChangeStopsAndSaysWhy() async {
        gateway.set { $0.adapterRefusal = Bundles.agentError(.busy(.init())) }
        let model = page()

        await model.moveUp(model.rows[1])

        #expect(gateway.adapterChanges == ["prefer 3c:22:fb:04:05:06 10"])
        #expect(model.error == "GrouPN is busy with another change. Try again in a moment.")
        #expect(model.changed?.id == "3c:22:fb:04:05:06")
        #expect(model.changed?.text == "")
    }

    @Test func anOlderAgentWithoutAdapterCallsSaysTheServiceFailed() async {
        gateway.set { $0.adapterFault = .unimplemented("ListAdapterRules") }
        let model = page()

        await model.setRule(model.rows[2], .never)

        #expect(model.error == "The GrouPN service ran into a problem. Try again.")
        #expect(!model.isBusy)
    }

    @Test func ordinalsReadAsEnglishPlaces() {
        #expect([1, 2, 3, 4, 11, 12, 13, 21, 22, 101, 111].map(AdapterText.ordinal)
            == ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st", "111th"])
    }

    @Test func statusNamesTheCarrierAndWhatItCarries() throws {
        let network = try #require(status(SampleAdapters.status()).network)

        #expect(network.name == "USB 10/100/1000 LAN")
        #expect(network.detail == "Carries the tunnel and direct traffic")
        #expect(network.warning == nil)
        #expect(network.enforcement == "Adapter rules are best-effort on this Mac")
        #expect(!network.isDown)

        var split = SampleAdapters.mac()
        split[0].carriesDirect = false
        split[1].carriesDirect = true
        let both = try #require(status(SampleAdapters.status(split)).network)
        #expect(both.detail == "Tunnel on USB 10/100/1000 LAN, direct traffic on Wi-Fi")
    }

    @Test func statusSaysWhenThePreferredAdapterIsPassedOver() throws {
        var adapters = SampleAdapters.mac()
        adapters[0].carriesTunnel = false
        adapters[0].carriesDirect = false
        adapters[0].skipped = .failing
        adapters[1].carriesTunnel = true
        adapters[1].carriesDirect = true

        let network = try #require(status(SampleAdapters.status(adapters)).network)

        #expect(network.name == "Wi-Fi")
        #expect(
            network.warning
                == "USB 10/100/1000 LAN is preferred, but the server did not answer through it"
        )
        #expect(network.alert == network.warning)
    }

    @Test func statusHidesTheRowWithoutAdaptersAndFlagsNoneUsable() throws {
        #expect(status(SampleAdapters.status([])).network == nil)
        #expect(status(Statuses.firstRun()).network == nil)

        let down = [SampleAdapters.adapter("en0", "en0", .wireless, skipped: .linkDown)]
        let none = try #require(status(SampleAdapters.status(down)).network)
        #expect(none.isDown)
        #expect(none.name == "No adapter can reach the network")
        #expect(none.alert == "No adapter can reach the network")

        var off = SampleAdapters.status()
        off.connection.off = Groupn_Agent_V1_ConnectionState.Off()
        for index in off.adapters.indices {
            off.adapters[index].carriesTunnel = false
            off.adapters[index].carriesDirect = false
        }
        let ready = try #require(status(off).network)
        #expect(ready.name == "USB 10/100/1000 LAN")
        #expect(ready.detail == "Ready for when you connect")
        #expect(ready.alert.isEmpty)
    }

    @Test func aNameNotFoundIsLookedUpAgainAfterAWhile() {
        let clock = Mutex(Date(timeIntervalSince1970: 0))
        let loads = Mutex(0)
        let names = AdapterNames(
            load: {
                loads.withLock { $0 += 1 }
                return loads.withLock { $0 } > 1 ? ["en7": "Thunderbolt Ethernet"] : [:]
            },
            now: { clock.withLock { $0 } }
        )

        #expect(names.displayName("en7") == nil)
        clock.withLock { $0 += 5 }
        #expect(names.displayName("en7") == nil)
        clock.withLock { $0 += 6 }
        #expect(names.displayName("en7") == "Thunderbolt Ethernet")
        #expect(loads.withLock { $0 } == 2)
    }
}
