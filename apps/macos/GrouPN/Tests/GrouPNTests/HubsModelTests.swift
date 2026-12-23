import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct HubsModelTests {
    let gateway = FakeGateway()

    func model(_ hubs: [HubStatus], max: UInt32 = 8) -> HubsModel {
        let model = HubsModel(gateway: gateway)
        model.apply(SampleHubs.status(hubs, max: max))
        return model
    }

    nonisolated static func conflict() -> ResponseError {
        Bundles.agentError(.profileConflict(.with { $0.detail = "lab's overlay overlaps home's" }))
    }

    @Test func rowsSayEachHubsState() {
        let rows = model(SampleHubs.three()).rows(SampleHubs.rules([("example.org", 2)]))

        #expect(rows.map(\.name) == ["home", "office", "lab"])
        #expect(
            rows.map(\.stateLine) == [
                "Connected · selected",
                "Connected · LAN only",
                "Off · 1 rule still uses it",
            ]
        )
        #expect(rows.map(\.action) == [nil, .disconnect, .connect])
        #expect(rows[1].actionName == "Disconnect office")
        #expect(rows[1].optionsName == "More for office")
        #expect(rows.allSatisfy { $0.note == nil })
    }

    @Test func rowsKeepTheirPlaceWhenAnotherHubIsSelected() {
        var hubs = SampleHubs.three()
        hubs[0].selected = false
        hubs[1].selected = true
        hubs.swapAt(0, 1)

        let rows = model(hubs).rows(RuleLists())

        #expect(rows[0].name == "home")
        #expect(rows[1].isSelected)
    }

    @Test func aSelectedHubThatIsOffOffersConnect() {
        let rows = model([SampleHubs.hub(0, "home", SampleHubs.off)]).rows(RuleLists())

        #expect(rows[0].stateLine == "Off · selected")
        #expect(rows[0].action == .connect)
    }

    @Test func anUnreachableHubNamesTheRulesItSkips() {
        var hubs = SampleHubs.three()
        hubs[1].connection = SampleHubs.down
        let model = model(hubs)

        #expect(model.summary == "1 of 3 connected · 1 can't be reached")
        #expect(model.rows(RuleLists())[1].note?.text == "GrouPN keeps trying.")
        let one = model.rows(SampleHubs.rules([("example.org", 1)]))[1].note
        #expect(
            one?.text == "GrouPN keeps trying. 1 rule that uses office is skipped until it answers."
        )
        #expect(one?.isError == false)
        let two = SampleHubs.rules([("example.org", 1), ("example.net", 1)])
        #expect(
            model.rows(two)[1].note?.text
                == "GrouPN keeps trying. 2 rules that use office are skipped until it answers."
        )
    }

    @Test func anOffHubWithItsExitDownSaysItsRulesAreSkipped() {
        var hubs = SampleHubs.three()
        hubs[2].exitUp = false
        let model = model(hubs)

        let used = model.rows(SampleHubs.rules([("example.org", 2)]))[2]
        let unused = model.rows(RuleLists())[2]

        #expect(used.stateLine == "Off")
        #expect(
            used.note?.text
                == "GrouPN keeps trying. 1 rule that uses lab is skipped until it answers."
        )
        #expect(unused.stateLine == "Off")
        #expect(unused.note == nil)
    }

    @Test func anOverlappingHubSaysWhichToDisconnectUntilThatIsOff() async {
        var hubs = SampleHubs.three()
        let model = model(hubs)
        gateway.set { $0.hubReply = { Self.conflict() } }

        await model.change(.connect("hub-2"))

        #expect(gateway.hubCalls == ["connect hub-2"])
        let text = "lab and home both use 10.66.0.0/24. Disconnect home first, then connect lab."
        #expect(model.rows(RuleLists())[2].note?.text == text)
        #expect(model.rows(RuleLists())[2].note?.isError == true)
        #expect(model.errorText == text)

        hubs[0].connection = SampleHubs.off
        model.apply(SampleHubs.status(hubs))
        #expect(model.rows(RuleLists())[2].note == nil)
    }

    @Test func aHubTheAgentKeepsOffSaysWhy() {
        var hubs = SampleHubs.three()
        hubs[2].refused = "overlaps"
        #expect(
            model(hubs).rows(RuleLists())[2].note?.text.hasPrefix("lab and home both use") == true
        )

        hubs[2].overlay = "10.68.0.0/24"
        #expect(model(hubs).rows(RuleLists())[2].note?.text == "overlaps")
    }

    @Test func oneChangeRunsAtATimeAndNoneWithoutTheAgent() async {
        let model = model(SampleHubs.three())
        let gate = ManualDelay()
        let wait = gate.delay
        gateway.set {
            $0.hubReply = {
                try? await wait(.zero)
                return nil
            }
        }

        let first = Task { await model.change(.select("hub-1")) }
        await waitUntil { gate.pending == 1 }
        #expect(!model.canAct)
        await model.change(.disconnect("hub-1"))
        gate.releaseAll()
        await first.value
        #expect(model.canAct)

        model.setLost()
        await model.change(.disconnect("hub-1"))
        #expect(gateway.hubCalls == ["select hub-1"])
    }

    @Test func picksThatChangeNothingOnlyRedrawTheRadios() async {
        let model = model(SampleHubs.three())
        let shown = model.selectionShown

        await model.change(.select("hub-0"))
        await model.change(.remove("hub-0"))
        await model.change(.connect("hub-1"))

        #expect(gateway.hubCalls.isEmpty)
        #expect(model.selectionShown == shown + 3)
    }

    @Test func theLimitTurnsAddOff() {
        let full = model(SampleHubs.three(), max: 3)
        #expect(!full.canAdd)
        #expect(full.limitNote == "This device holds 3 hubs at most. Remove one to add another.")

        #expect(model(SampleHubs.three(), max: 0).canAdd, "an older agent does not say its limit")
    }

    @Test func nameProblemsSuggestAName() {
        #expect(HubNames.problem("head-office") == nil)
        #expect(HubNames.problem(" Office ") == nil)
        #expect(HubNames.problem("  ") == "Enter a name.")
        #expect(
            HubNames.problem("Head office") == "A name can't contain spaces. Try head-office."
        )
        #expect(
            HubNames.problem("head_office")
                == "Use only letters, digits and hyphens. Try head-office."
        )
        #expect(
            HubNames.problem("office-") == "A name can't start or end with a hyphen. Try office."
        )
        #expect(HubNames.problem("!") == "Use only letters, digits and hyphens.")
        let long = HubNames.problem(String(repeating: "a", count: 64))
        #expect(long?.hasPrefix("Use at most 63 characters.") == true)
    }

    @Test func renameNeedsANewNameAndKeepsARefusal() async throws {
        let model = model(SampleHubs.three())
        model.openRename("hub-1")
        let dialog = try #require(model.renaming)
        #expect(dialog.title == "Rename office")
        #expect(!dialog.canSave)
        #expect(dialog.error == nil)

        dialog.input = "OFFICE"
        #expect(!dialog.canSave)
        dialog.input = "head office"
        await model.saveRename(dialog)
        #expect(gateway.hubCalls.isEmpty)

        gateway.set {
            $0.hubReply = { () async throws(AgentCallError) in throw .unavailable("gone") }
        }
        dialog.input = "head-office"
        await model.saveRename(dialog)
        #expect(gateway.hubCalls == ["rename hub-1 head-office"])
        #expect(dialog.error == "Can't reach the GrouPN service.")
        #expect(model.renaming === dialog)

        gateway.set { $0.hubReply = { nil } }
        await model.saveRename(dialog)
        #expect(model.renaming == nil)
    }

    @Test func removeNamesTheRulesLeftBehind() throws {
        let model = model(SampleHubs.three())
        model.openRemove("hub-0", RuleLists())
        #expect(model.removing == nil, "the selected hub stays")

        model.openRemove("hub-1", SampleHubs.rules([("example.org", 1)]))
        let question = try #require(model.removing)
        #expect(question.title == "Remove office from this device?")
        #expect(question.confirmLabel == "Remove office")
        #expect(question.body.contains("deletes its keys"))
        #expect(
            question.body.hasSuffix(
                "1 rule uses office. It stays in the list but does nothing until you add office again."
            )
        )
    }

    @Test func aHubThatGoesTakesItsDialogs() {
        let model = model(SampleHubs.three())
        model.openRename("hub-2")
        model.openRemove("hub-2", RuleLists())

        model.apply(SampleHubs.status(Array(SampleHubs.three().prefix(2))))

        #expect(model.renaming == nil)
        #expect(model.removing == nil)
    }

    @Test func otherHubsChangesAreSaidOnceWithTheName() {
        var hubs = SampleHubs.three()
        let model = model(hubs)
        #expect(model.announcement == nil, "the first status is no news")

        hubs[0].connection = SampleHubs.down
        hubs[1].connection = SampleHubs.down
        model.apply(SampleHubs.status(hubs))
        model.apply(SampleHubs.status(hubs))

        #expect(model.announcement?.text == "office can't be reached")
        #expect(model.announcement?.number == 1)
    }
}

@MainActor
struct HubRulesTests {
    let gateway = FakeGateway()

    func rules(_ lists: RuleLists, _ hubs: [HubStatus]) async -> RulesModel {
        gateway.set { $0.rules = lists }
        let model = RulesModel(gateway: gateway, picker: FakePicker(), saver: FakeSaver())
        await model.load()
        var status = SampleHubs.status(hubs)
        status.rules.always = UInt32(lists.always.count)
        status.rules.never = UInt32(lists.never.count)
        model.apply(status)
        return model
    }

    @Test func rowsSayWhichHubARuleGoesThrough() async {
        var hubs = SampleHubs.three()
        var lists = SampleHubs.rules([
            ("a.example", nil), ("b.example", 1), ("c.example", 2), ("d.example", 5),
        ])
        lists.never = [SampleRules.parse("e.example")]
        let model = await rules(lists, hubs)

        #expect(
            model.rows.map(\.detail) == [
                "And subdomains · selected hub",
                "And subdomains · through office",
                "And subdomains · through lab",
                "And subdomains",
                "And subdomains",
            ]
        )
        #expect(
            model.rows.map(\.problem?.text) == [
                nil, nil, "lab is off, still used for this rule", "Inactive: its hub was removed",
                nil,
            ]
        )
        #expect(model.rows.map(\.isInactive) == [false, false, false, true, false])
        #expect(
            model.rows[2].accessibleName
                == "Always via VPN, c.example, And subdomains · through lab, "
                + "lab is off, still used for this rule"
        )
        #expect(
            model.stateLine
                == "Connected to home in Full. Always rules use home unless they name another hub."
        )

        hubs[1].connection = SampleHubs.down
        hubs[2].exitUp = false
        let skipped = await rules(lists, hubs)
        #expect(skipped.rows[1].problem?.text == "Skipped: office can't be reached")
        #expect(skipped.rows[1].problem?.isWarning == true)
        #expect(skipped.rows[2].problem?.text == "Skipped: lab can't be reached")

        hubs[1].connection = SampleHubs.connecting
        hubs[1].clearExitUp()
        #expect(await rules(lists, hubs).rows[1].problem == nil)
    }

    @Test func oneHubShowsNoHubButARemovedOne() async {
        let lists = SampleHubs.rules([("a.example", nil), ("b.example", 0), ("c.example", 5)])
        let model = await rules(lists, Array(SampleHubs.three().prefix(1)))

        #expect(model.rows.allSatisfy { $0.detail == "And subdomains" })
        #expect(model.rows.map(\.isInactive) == [false, false, true])
        #expect(model.stateLine.hasPrefix("Connected in Full."))
    }

    @Test func theFieldOffersTheSelectedHubThenEachHub() async throws {
        let model = await rules(RuleLists(), SampleHubs.three())
        let editor = model.makeEditor(nil)

        var through = try #require(editor.through)
        #expect(through.labels == ["Selected hub (home now)", "home", "office", "lab (off)"])
        #expect(through.note == nil)
        through.chosen = 2
        #expect(through.note == "If office can't be reached, GrouPN skips this rule.")
        through.chosen = 3
        #expect(
            through.note
                == "lab is off. GrouPN still uses it for this rule, without joining its LAN."
        )
        through.chosen = 9
        #expect(through.chosen == 3)

        editor.list = .never
        #expect(editor.through == nil, "a never rule goes direct")
        #expect(model.makeAppPicker().through != nil)
    }

    @Test func theFieldIsLeftOutWithOneHubUnlessTheRulesHubIsGone() async throws {
        let one = Array(SampleHubs.three().prefix(1))
        let model = await rules(SampleHubs.rules([("a.example", 5)]), one)

        #expect(model.makeEditor(nil).through == nil)
        let through = try #require(model.makeEditor(model.rows[0]).through)
        #expect(through.labels == ["Selected hub (home now)", "home", "A removed hub"])
        #expect(through.chosen == 2)
    }

    @Test func theEditorSendsTheHubOnlyWhenItChanged() async {
        let model = await rules(
            SampleHubs.rules([("a.example", 1), ("b.example", nil)]), SampleHubs.three()
        )

        let same = model.makeEditor(model.rows[0])
        #expect(same.isValid, "its own rule is no conflict")
        same.value = "c.example"
        #expect(await model.saveEditor(same))

        let cleared = model.makeEditor(model.rows.first { $0.value == "c.example" })
        cleared.through?.chosen = 0
        #expect(await model.saveEditor(cleared))

        let added = model.makeEditor(nil)
        added.value = "udp/50000-65535"
        added.through?.chosen = 2
        #expect(await model.saveEditor(added))

        #expect(
            gateway.ruleChanges == [
                "update a.example to always c.example",
                "update c.example to always c.example via selected",
                "add always udp/50000-65535 via hub-1",
            ]
        )
    }

    @Test func movingARuleSendsNoHubAndNamesTheRuleAlone() async throws {
        let model = await rules(SampleHubs.rules([("a.example", 1)]), SampleHubs.three())
        let row = try #require(model.rows.first)
        #expect(!row.rule.hasProfile)

        await model.move(row)

        #expect(gateway.ruleChanges == ["update a.example to never a.example"])
        #expect(model.rows.map(\.isAlways) == [false])
    }

    @Test func portsAreReadAsTheAgentReadsThem() {
        func stored(_ text: String) -> String? {
            RuleText.parse(text, .withSubdomains).rule.map(RuleText.value(of:))
        }
        #expect(stored("tcp/443") == "tcp/443")
        #expect(stored(" UDP/50000-65535 ") == "udp/50000-65535")
        #expect(stored("tcp/80-80") == "tcp/80")
        for bad in ["tcp/", "tcp/0", "tcp/65536", "tcp/90-80", "tcp/1-2-3", "tcp/+1", "udp/a"] {
            #expect(
                RuleText.parse(bad, .withSubdomains).error?.hasPrefix("\(bad) isn't valid.") == true
            )
        }
    }

    @Test func portRulesComeLastTheNarrowerFirst() async {
        let lists = RuleLists.with {
            $0.always = [SampleRules.parse("tcp/1-1000"), SampleRules.parse("203.0.113.0/24")]
            $0.never = [SampleRules.parse("tcp/443"), SampleRules.parse("udp/443")]
        }
        let model = await rules(lists, Array(SampleHubs.three().prefix(1)))

        #expect(
            model.rows.map(\.value) == ["203.0.113.0/24", "tcp/443", "udp/443", "tcp/1-1000"]
        )
        #expect(model.rows[1].detail.hasSuffix("overrides tcp/1-1000"))
        #expect(!model.rows[2].detail.contains("overrides"))
    }

    @Test func theFormSaysWhatPortRulesCover() async {
        let editor = await rules(RuleLists(), []).makeEditor(nil)
        editor.value = "tcp/"
        #expect(editor.isPortsNoteShown)
        #expect(!editor.isMatchShown)
        editor.value = "example.com"
        #expect(!editor.isPortsNoteShown)
        #expect(editor.isMatchShown)
    }
}

@MainActor
struct HubStatusTests {
    func model(_ status: AgentStatus) -> StatusModel {
        let model = StatusModel(
            gateway: FakeGateway(),
            clipboard: FakeClipboard(),
            clock: FixedTime.clock
        )
        model.apply(status)
        return model
    }

    @Test func severalHubsAreNamedOnStatus() {
        let model = model(SampleHubs.status(SampleHubs.three(), on: Statuses.connected(always: 0)))

        #expect(model.title == "Connected to home")
        #expect(model.addressLabel == "My address on home")
        #expect(model.actionLabel == "Disconnect")
        #expect(
            model.routes.map(\.label).prefix(2)
                == ["LAN · home and office", "Internet · home, through REALITY"]
        )
        #expect(model.hubsSummary?.count == "2 of 3 connected")
        #expect(model.hubsSummary?.problem == nil)
        #expect(
            model.summary
                == "GrouPN: home connected in Full since \(FixedTime.at0914). 2 of 3 hubs connected."
        )
    }

    @Test func anotherHubDownIsAProblemBesideTheSelectedOne() {
        var hubs = SampleHubs.three()
        hubs[1].connection = SampleHubs.down
        let model = model(SampleHubs.status(hubs, on: Statuses.connected(always: 0, never: 0)))

        #expect(model.title == "Connected to home")
        #expect(
            model.routes.map(\.label) == [
                "LAN · home",
                "LAN · office can't be reached",
                "Internet · home, through REALITY",
            ]
        )
        #expect(model.hubsSummary?.problem == "office can't be reached")
        #expect(
            model.summary == "GrouPN: home connected in Full. office can't be reached."
        )
    }

    @Test func aSelectedHubThatIsOffSaysWhichHubsStayConnected() {
        var hubs = SampleHubs.three()
        hubs[0].connection = SampleHubs.off
        let model = model(SampleHubs.status(hubs, on: Statuses.off()))

        #expect(model.title == "home is off")
        #expect(model.subtitle == "office stays connected")
        #expect(model.connectWithLabel == "Connect home with")
        #expect(model.routes.map(\.label) == ["LAN · office", "Everything else · direct"])
        #expect(model.trayMark == .offRules)
        #expect(model.summary == "GrouPN: home is off. office stays connected.")
        #expect(model.quitLabel == "Quit GrouPN (VPN Stays On)")
    }

    @Test func oneHubIsNeverNamed() {
        let one = model(SampleHubs.status(Array(SampleHubs.three().prefix(1))))
        let none = model(Statuses.connected())

        #expect(one.title == "Connected")
        #expect(one.hubsSummary == nil)
        #expect(one.addressLabel == none.addressLabel)
        #expect(one.connectWithLabel == none.connectWithLabel)
        #expect(one.routes == none.routes)
        #expect(one.summary == none.summary)
    }
}

@MainActor
struct HubLanTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()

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
        await waitUntil { delay.pending == 1 }
        return model
    }

    @Test func theListsNameTheSelectedHubAndStartOverWithAnother() async {
        let model = await lan(SampleHubs.selecting(0))
        #expect(model.peers.countLine == "5 peers on home · 4 online")
        #expect(model.services.countLine == "5 services on home")
        #expect(model.hubName == "home")

        model.apply(SampleHubs.selecting(1))

        #expect(model.state == .loading)
        #expect(model.hubName == "office")
        await waitUntil { model.state == .ready }
        #expect(gateway.peerReads == 2)
    }

    @Test func aLateAnswerOfTheHubBeforeIsDropped() async {
        let gate = ManualDelay()
        let wait = gate.delay
        gateway.set {
            $0.peersReply = {
                try? await wait(.zero)
                return .with { $0.peers = SampleLan.peers() }
            }
        }
        let model = LanModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            launcher: FakeLauncher(),
            clock: FixedTime.clock,
            delay: delay.delay
        )
        model.apply(SampleHubs.selecting(0))
        let late = Task { await model.refresh() }
        await waitUntil { gate.pending == 1 }

        model.apply(SampleHubs.selecting(1))
        gate.releaseAll()
        await late.value

        #expect(model.state == .loading, "home's late answer is not office's list")
    }

    @Test func oneHubIsNotNamedInTheCounts() async {
        let model = await lan(Statuses.connected())

        #expect(model.hubName == nil)
        #expect(model.services.countLine == nil)
    }

    @Test func aLevelMovesBetweenOneHubAndEveryHub() async throws {
        gateway.set {
            $0.servicesReply = { .with { $0.services = SampleLevels.services() } }
        }
        let model = await lan(SampleHubs.selecting(0))
        let rows = model.services.groups.flatMap(\.rows)
        var desktop = try #require(rows.first { $0.name == "Remote desktop" })
        let ssh = try #require(rows.first { $0.name == "SSH" })

        #expect(await model.setHubOnly(ssh, true) == nil, "the peer's choice is for every hub")
        let said = await model.setHubOnly(desktop, true)
        #expect(said?.hasSuffix(" · only while home is selected") == true)

        desktop.isForHub = true
        await model.setHubOnly(desktop, false)
        await model.setLevel(desktop, .level(.internet))
        await model.setLevel(desktop, .byDefault)

        #expect(
            gateway.levelChanges == [
                "desk-01 tcp/3389 full for hub-0",
                "desk-01 tcp/3389 default",
                "desk-01 tcp/3389 full",
                "desk-01 tcp/3389 default for hub-0",
                "desk-01 tcp/3389 internet for hub-0",
                "desk-01 tcp/3389 default for hub-0",
                "desk-01 tcp/3389 default",
            ]
        )
    }

    @Test func aLevelForOneHubSaysSo() async throws {
        gateway.set {
            $0.servicesReply = {
                var list = SampleLevels.services()
                list.services[0].localLevelForProfile = true
                return .with { $0.services = list }
            }
        }
        let model = await lan(SampleHubs.selecting(0))
        let row = try #require(model.services.groups.flatMap(\.rows).first { $0.isForHub })

        #expect(
            row.accessLine
                == "Access: always, even while GrouPN is off · only while home is selected"
        )
    }
}

@MainActor
struct HubAdminTests {
    let fixture = AdminFixture()

    @Test func selectingAnotherHubLocksAdminAtOnce() async {
        let admin = fixture.newAdmin()
        admin.apply(SampleHubs.selecting(0))
        await admin.open()
        await admin.unlock()
        await waitUntil { !admin.peers.rows.isEmpty }
        #expect(admin.title == "Admin for home")
        #expect(admin.hubName == "home")

        admin.apply(SampleHubs.selecting(1))

        #expect(!admin.session.isUnlocked)
        #expect(admin.peers.rows.isEmpty)
        #expect(admin.section == .unlock)
        #expect(
            admin.unlockError
                == "Admin locked when you selected another hub. Unlock it again to go on."
        )
        #expect(admin.peers.newAddForm().host.prefix == "10.67.0.")
    }

    @Test func aHubsFirstNameKeepsAdminUnlocked() async {
        let admin = await fixture.unlockedAdmin()

        admin.apply(SampleHubs.selecting(0))

        #expect(admin.session.isUnlocked, "the hub was always this one")
    }

    @Test func anUnlockOfTheHubBeforeDoesNotUnlockTheNext() async {
        let admin = fixture.newAdmin()
        admin.apply(SampleHubs.selecting(0))
        await admin.open()
        // The hub changes while the first one checks the signature.
        fixture.gateway.set {
            $0.beforeRun = { await admin.apply(SampleHubs.selecting(1)) }
        }

        await admin.unlock()

        #expect(!admin.session.isUnlocked)
        #expect(admin.canUnlock)
    }
}
