import AgentContract
import Foundation
import GrouPNCore
import Testing

/// Apps that prefer adapters of their own on the Mac of `SampleAdapters`.
enum SampleAppAdapters {
    static let firefox = "org.mozilla.firefox"
    static let usb = "a0:ce:c8:01:02:03"
    static let wifi = "3c:22:fb:04:05:06"

    static func preferred(
        _ id: String,
        skipped: AdapterSkip? = nil,
        present: Bool = true,
        silentHubs: [String] = []
    ) -> PreferredAdapter {
        .with {
            $0.id = id
            $0.present = present
            if let skipped {
                $0.skipped = skipped
            }
            $0.failingHubs = silentHubs
        }
    }

    static func app(_ adapters: [PreferredAdapter], inUse: String? = nil) -> AppAdaptersStatus {
        app(firefox, adapters, inUse: inUse)
    }

    static func app(
        _ id: String,
        _ adapters: [PreferredAdapter],
        inUse: String? = nil,
        notEnforceable: Bool = false
    ) -> AppAdaptersStatus {
        .with {
            $0.app = id
            $0.adapters = adapters
            if let inUse {
                $0.inUse = inUse
            }
            $0.notEnforceable = notEnforceable
        }
    }

    static func status(
        _ apps: [AppAdaptersStatus],
        on base: AgentStatus = SampleAdapters.status()
    ) -> AgentStatus {
        var status = base
        status.adapters = SampleAdapters.mac()
        status.adapterEnforcement = .bestEffort
        status.appRules.enforcement = .bestEffort
        status.adapterExceptions = apps
        return status
    }
}

@MainActor
struct AppAdaptersTests {
    let gateway = FakeGateway()
    let catalog = FakeAppCatalog()
    let names = AdapterNames(load: { SampleAdapters.names() })
    let wifi = SampleAppAdapters.wifi
    let usb = SampleAppAdapters.usb

    func page(_ apps: [AppAdaptersStatus]) async -> AppAdaptersModel {
        let model = AppAdaptersModel(gateway: gateway, names: names, catalog: catalog)
        model.apply(SampleAppAdapters.status(apps, on: SampleHubs.status(SampleHubs.three())))
        await model.check()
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

    func off(_ count: Int) -> AgentStatus {
        let apps = (0..<count).map { index in
            SampleAppAdapters.app("app-\(index)", [SampleAppAdapters.preferred(wifi)], inUse: wifi)
        }
        return SampleAppAdapters.status(apps, on: Statuses.off())
    }

    @Test func aRowSaysWhatTheAppPrefersAndUses() async {
        let both = [SampleAppAdapters.preferred(wifi), SampleAppAdapters.preferred(usb)]
        let model = await page([SampleAppAdapters.app(both, inUse: wifi)])
        let row = model.rows[0]

        #expect(row.name == "Firefox")
        #expect(row.path == "/Applications/Firefox.app")
        #expect(row.prefers == "Prefers Wi-Fi, then USB 10/100/1000 LAN")
        #expect(row.uses == "Uses Wi-Fi now")
        #expect(row.note == nil)
        #expect(
            row.accessibleName
                == "Firefox, Prefers Wi-Fi, then USB 10/100/1000 LAN, Uses Wi-Fi now"
        )
        #expect(row.menuName == "More for Firefox")
        #expect(model.standingNote?.hasPrefix("While an app is listed here, GrouPN handles") == true)
        #expect(model.prefers(SampleAppAdapters.firefox) == row.prefers)
        #expect(model.prefers("com.hnc.Discord") == nil)
    }

    @Test(
        arguments: [
            (.linkDown, "Wi-Fi has no cable or network"),
            (.noAddress, "Wi-Fi has no address yet"),
            (.noDefaultRoute, "Wi-Fi has no internet route"),
            (.failing, "Wi-Fi is passed over for now: a connection failed through it"),
            (.virtual, "Wi-Fi can't be used now"),
        ] as [(AdapterSkip, String)]
    )
    func aRowSaysWhyTheFirstAdapterIsNotUsed(skip: AdapterSkip, why: String) async {
        let first = SampleAppAdapters.preferred(wifi, skipped: skip)
        let next = await page([
            SampleAppAdapters.app([first, SampleAppAdapters.preferred(usb)], inUse: usb)
        ])
        #expect(next.rows[0].uses == "Uses USB 10/100/1000 LAN now")
        #expect(next.rows[0].note?.text == why)

        let none = await page([SampleAppAdapters.app([first])])
        #expect(none.rows[0].uses == "Uses the device's order now")
        #expect(none.rows[0].note?.text == why)
        #expect(none.rows[0].note?.isWarning == false)
    }

    @Test func aRowNamesAMissingAdapterAndTheHubsThatDoNotAnswer() async {
        let gone = await page([
            SampleAppAdapters.app([SampleAppAdapters.preferred("en7", present: false)])
        ])
        #expect(gone.rows[0].prefers == "Prefers en7")
        #expect(gone.rows[0].note?.text == "en7 isn't connected")

        func silent(_ hubs: [String]) async -> String? {
            let adapter = SampleAppAdapters.preferred(wifi, silentHubs: hubs)
            return await page([SampleAppAdapters.app([adapter], inUse: wifi)]).rows[0].note?.text
        }
        #expect(
            await silent(["hub-0"])
                == "home doesn't answer through Wi-Fi, so connections through home use the next adapter"
        )
        #expect(
            await silent(["hub-0", "hub-1"])
                == "home and office don't answer through Wi-Fi, so connections through them use the next adapter"
        )
    }

    @Test func anAppTheMacCannotTellApartIsAWarning() async {
        let safari = SampleAppAdapters.app(
            "com.apple.Safari",
            [SampleAppAdapters.preferred(wifi)],
            notEnforceable: true
        )
        let row = await page([safari]).rows[0]

        #expect(row.uses == nil)
        #expect(row.note?.text == "This Mac can't choose an adapter for this app")
        #expect(row.note?.isWarning == true)
    }

    @Test func thePickerTakesAnAppWithARuleButNotOneWithAdaptersOrSafari() async throws {
        let model = await page([SampleAppAdapters.app([SampleAppAdapters.preferred(wifi)])])
        let picker = model.makePicker()
        await picker.loadOnce()
        let lines = picker.shown.map(picker.line)

        #expect(
            lines == [
                "/Applications/Discord.app", "Has its own adapters already",
                "This Mac can't choose an adapter for Safari",
                "/Applications/Visual Studio Code.app",
            ]
        )
        #expect(picker.shown.map(picker.isTaken) == [false, true, true, false])
        picker.chosen = picker.shown[1]
        #expect(!picker.canAdd)
        #expect(picker.hint == "Firefox has its own adapters already.")
        picker.chosen = picker.shown[2]
        #expect(picker.hint == "This Mac can't choose an adapter for Safari.")
        picker.chosen = picker.shown[0]
        #expect(picker.canAdd && picker.hint == nil)
    }

    @Test func theFirstAppIsWarnedAboutAndItsAdaptersAreSentInOrder() async {
        let model = await page([])
        let editor = model.makeEditor(app: SampleAppAdapters.firefox, name: "Firefox")

        #expect(editor.title == "Adapters for Firefox")
        #expect(editor.saveLabel == "Add Firefox")
        #expect(editor.warning?.title == "This changes more than Firefox")
        #expect(editor.hint == "Choose at least one adapter.")
        #expect(!editor.canSave)
        #expect(await !model.save(editor))

        editor.add(usb)
        editor.add(wifi)
        #expect(editor.changed?.text == "Wi-Fi: 2nd of 2")
        editor.moveUp(wifi)
        #expect(editor.changed?.text == "Wi-Fi: 1st of 2")
        let serial = editor.changed?.serial
        editor.moveUp(wifi)
        #expect(editor.changed?.serial == serial, "it is first already")
        #expect(editor.rows[0].accessibleName == "Wi-Fi, 1 of 2, Ready")
        #expect(!editor.rows[0].canMoveUp && editor.rows[0].canMoveDown)

        #expect(await model.save(editor))
        #expect(gateway.appAdapterChanges == ["org.mozilla.firefox \(wifi) \(usb)"])
        #expect(model.changed?.text == "Firefox: Prefers Wi-Fi, then USB 10/100/1000 LAN")
    }

    @Test func aChangeStartsWithTheAdaptersAndWarnsOfNothingNew() async {
        let model = await page([SampleAppAdapters.app([SampleAppAdapters.preferred(wifi)])])
        let editor = model.makeEditor(app: SampleAppAdapters.firefox, name: "Firefox")

        #expect(editor.chosen == [wifi])
        #expect(editor.saveLabel == "Save Changes")
        #expect(editor.warning == nil)

        gateway.set { $0.appAdapterRefusal = Bundles.agentError(.busy(.init())) }
        #expect(await !model.save(editor))
        #expect(editor.saveError == "GrouPN is busy with another change. Try again in a moment.")
        #expect(!editor.isSaving && !model.isBusy)
        #expect(model.error == nil)

        await model.remove(model.rows[0])
        #expect(model.error == editor.saveError)
        gateway.set { $0.appAdapterRefusal = nil }
        await model.remove(model.rows[0])
        #expect(model.error == nil)
        #expect(gateway.appAdapterChanges.last == "clear org.mozilla.firefox")
        #expect(model.changed?.text == "Firefox follows the device's order")
    }

    @Test func theMenuOffersOthersAndStopsAtFour() async {
        let editor = await page([]).makeEditor(app: "x", name: "x")

        #expect(
            editor.options.map(\.label) == [
                "USB 10/100/1000 LAN · In use: tunnel and direct traffic", "Wi-Fi · Ready",
                "utun5 · Another VPN", "Bridge · Virtual adapter", "dock-eth · Not connected now",
            ]
        )
        for option in editor.options {
            editor.add(option.id)
        }
        #expect(editor.chosen.count == AppAdaptersModel.limit)
        #expect(editor.isFull && !editor.canAdd)
        #expect(
            editor.hint == "An app can prefer 4 adapters at most. Remove one to add another."
        )
        editor.remove(usb)
        #expect(editor.changed?.id == wifi)
        #expect(editor.changed?.text == "USB 10/100/1000 LAN removed")
        #expect(editor.canAdd)
    }

    @Test func anAdapterSetToNeverIsStillOffered() async {
        let model = AppAdaptersModel(gateway: gateway, names: names, catalog: catalog)
        var status = SampleAppAdapters.status([])
        status.adapters[1].rule = .with { $0.kind = .never }
        status.adapters[1].skipped = .never
        status.adapters[2].skipped = .groupnTunnel
        model.apply(status)

        let options = model.makeEditor(app: "x", name: "x").options
        #expect(options[1].state == "Ready. Set to never for everything else")
        #expect(!options.contains { $0.id == "utun5" }, "GrouPN's own tunnel")
    }

    @Test func anOlderAgentShowsNothingAndIsAskedOncePerStream() async {
        gateway.set { $0.appAdapterFault = .unimplemented("") }
        let model = await page([])
        #expect(!model.isKnown)
        #expect(!model.canEdit(SampleAppAdapters.firefox))
        await model.check()
        #expect(gateway.appAdapterReads == 1)

        gateway.set { $0.appAdapterFault = .unavailable("") }
        model.setLost()
        await model.check()
        gateway.set { $0.appAdapterFault = nil }
        await model.check()
        #expect(model.isKnown)
        #expect(gateway.appAdapterReads == 3)
        #expect(model.canEdit(SampleAppAdapters.firefox))
        #expect(!model.canEdit("com.apple.Safari"))
    }

    @Test func offWithAppsOnTheirOwnAdaptersIsNotIdle() {
        let two = status(off(2))
        let line = TrayMenu(
            status: two,
            peers: TrayPeers(),
            canChangeHubs: false,
            isReconnecting: false
        ).stateLine

        #expect(status(off(1)).title == "Off · 1 app adapter active")
        #expect(two.title == "Off · 2 app adapters active")
        #expect(two.subtitle == "Nothing goes through the VPN")
        #expect(two.trayMark == .offRules)
        #expect(line == "GrouPN · Off · 2 app adapters active")
        #expect(two.summary == "GrouPN: off. 2 apps have their own adapters.")
        #expect(two.network?.apps == "2 apps have their own adapters")

        var ruled = off(2)
        ruled.rules.always = 3
        #expect(status(ruled).title == "Off · 3 rules active")
        #expect(status(ruled).summary == "GrouPN: off. 3 always rules still use the VPN.")
    }

    @Test func theSummaryNamesTheSelectedHubWhileEveryHubIsOff() {
        var all = off(2)
        all.profiles = SampleHubs.three().map { hub in
            var hub = hub
            hub.connection = SampleHubs.off
            return hub
        }
        let model = status(all)

        #expect(model.title == "home is off")
        #expect(model.summary == "GrouPN: home is off. 2 apps have their own adapters.")
    }

    @Test func aFileWithOnlyAdaptersCanBeImportedAndTheFirstAppsAreWarnedAbout() async throws {
        let picker = FakePicker()
        picker.picked = PickedFile(name: "rules.txt", content: Data("[app adapters]\n".utf8))
        gateway.set {
            $0.importRulesReply = { _, _ in
                .with {
                    $0.report.added = Groupn_Agent_V1_RuleCounts()
                    $0.report.adaptersApplied = 2
                    $0.report.exceptionsApplied = 1
                }
            }
        }
        let rules = RulesModel(gateway: gateway, picker: picker, saver: FakeSaver(), apps: catalog)
        rules.apply(SampleAppAdapters.status([]))
        await rules.load()

        let first = try #require(await rules.previewImport())
        #expect(first.summary == "There are no new always or never rules in this file.")
        #expect(
            first.adapters
                == "Rules for 2 adapters and the adapters of 1 app will be set. An adapter this device doesn't have waits until it is connected."
        )
        #expect(first.importLabel == "Import Adapters")
        #expect(first.canImport)
        #expect(first.warning?.title == "This changes more than these apps")

        #expect(await rules.importRules(first))
        #expect(rules.notice == "Set rules for 2 adapters and the adapters of 1 app.")

        rules.apply(
            SampleAppAdapters.status([SampleAppAdapters.app([SampleAppAdapters.preferred(wifi)])])
        )
        await rules.load()
        let next = try #require(await rules.previewImport())
        #expect(next.warning == nil)
    }
}
