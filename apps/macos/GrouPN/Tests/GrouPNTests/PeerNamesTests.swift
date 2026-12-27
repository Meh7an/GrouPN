import AgentContract
import GrouPNCore
import Testing

/// The names of the peers of home (hub-0, selected) and office (hub-1).
@MainActor
struct PeerNamesTests {
    typealias Names = Groupn_Agent_V1_PeerNameList
    typealias Entry = Groupn_Agent_V1_PeerNameEntry

    let gateway = FakeGateway()
    let clipboard = FakeClipboard()
    let delay = ManualDelay()

    nonisolated static let hubs = ["home", "office"]

    /// The peer `peer` at `host` of a hub, by `name`; `short` when its short name leads to it.
    nonisolated static func entry(
        _ hub: Int, _ peer: String, _ host: Int, _ name: String? = nil, short: Bool = true
    ) -> Entry {
        .with {
            $0.hub = "hub-\(hub)"
            $0.hubName = hubs[hub]
            $0.peer = peer
            $0.name = name ?? peer
            $0.address = "10.\(66 + hub).0.\(host)"
            $0.active = true
            $0.short = short
        }
    }

    nonisolated static let sample =
        [entry(0, "laptop-07", 21), entry(0, "desk-01", 22)]
        + ["cache", "docs", "photos", "media", "backup", "print", "git", "web"]
            .map { entry(0, "desk-01", 22, $0) }
        + [
            entry(0, "nas-04", 24), entry(0, "nas-04", 24, "bank"), entry(0, "nas-04", 24, "files"),
            entry(0, "phone-05", 26), entry(1, "laptop-07", 21),
            entry(1, "build-01", 15), entry(1, "desk-01", 22, short: false),
            entry(1, "desk-01", 22, "workshop"), entry(1, "nas-04", 40),
            entry(1, "work-phone", 42),
        ]

    nonisolated static func names(
        _ entries: [Entry] = sample, _ support: Groupn_Agent_V1_NameSupport = .short
    ) -> Names {
        .with {
            $0.zone = "groupn.internal"
            $0.support = support
            $0.entries = entries
        }
    }

    private func answer(_ names: Names) {
        gateway.set { $0.namesReply = { .with { $0.names = names } } }
    }

    private func model(_ names: Names?) async -> LanModel {
        if let names {
            answer(names)
        }
        gateway.set { $0.devicesReply = { .with { $0.devices = DevicesModelTests.both } } }
        let model = LanModel(
            gateway: gateway, clipboard: clipboard, launcher: FakeLauncher(),
            clock: FixedTime.clock, delay: delay.delay
        )
        model.apply(SampleHubs.status(SampleHubs.three()))
        model.setActive(true)
        await waitUntil { delay.pending == 1 && !model.isRefreshing }
        return model
    }

    private func page(_ model: LanModel, _ name: String, _ index: Int = 0) -> PeerNamesPart? {
        model.openDetail(model.peers.rows.filter { $0.name == name }[index].id).names
    }

    /// Each row's last line, for the rows that have one.
    private func also(_ model: LanModel) -> [String] {
        model.peers.rows.compactMap { row in row.also.map { "\(row.name): \($0)" } }
    }

    @Test func aRowHasTheNamesSetByHandTwoAtMost() async {
        let model = await model(Self.names())

        #expect(
            also(model) == [
                "desk-01: Also cache, docs, 6 more", "desk-01: Also workshop",
                "nas-04: Also bank, files",
            ]
        )
        #expect(
            model.peers.rows[3].accessibleName.hasPrefix("nas-04, Also bank, files, Node, Online")
        )
    }

    @Test func searchFindsAnyNameAndShowsTheMatchFirst() async {
        let model = await model(Self.names())

        model.peers.query = "Photos"
        #expect(also(model) == ["desk-01: Also photos, cache, 6 more"])
        model.peers.query = "work"
        #expect(also(model) == ["desk-01: Also workshop", "phone-05: Also work-phone"])
        model.peers.query = "nas"
        #expect(also(model) == ["nas-04: Also bank, files"])
    }

    @Test func aPeersPageHasEachNameOnceWithWhatItIs() async {
        let model = await model(Self.names())

        let nas = page(model, "nas-04")
        #expect(
            nas?.intro == "Use them wherever you would type the address. They lead to 10.66.0.24."
        )
        #expect(nas?.rows.map(\.name) == ["nas-04", "bank", "files"])
        #expect(nas?.rows.map(\.note) == ["Its own name", "Set by hand", "Set by hand"])
        #expect(nas?.rows[1].fullName == "bank.groupn.internal")
        #expect(nas?.rows[1].copyName == "Copy bank")
        #expect(
            nas?.clash
                == """
                If this Mac's network or another VPN also has a device called nas-04, the short \
                name leads there. The full name always leads here.
                """
        )

        let phone = page(model, "phone-05")
        #expect(phone?.rows.map(\.name) == ["phone-05", "work-phone"])
        #expect(phone?.rows.map(\.note) == ["Its name on home", "Its name on office"])
    }

    @Test func aShortNameThatLeadsElsewhereShowsInFullWithTheReason() async {
        let desk = page(await model(Self.names()), "desk-01", 1)
        #expect(desk?.intro == "Use them wherever you would type the address.")
        #expect(desk?.rows.map(\.name) == ["desk-01.office.groupn.internal", "workshop"])
        #expect(
            desk?.rows[0].note == "Its full name. The short one leads to desk-01 on home"
        )
        #expect(desk?.rows[0].fullName == "desk-01.office.groupn.internal")
        #expect(desk?.clash?.contains("called workshop,") == true)
    }

    @Test func aShortNameGivenToAnotherPeerByHandSaysAnotherDevice() async {
        let entries = [
            Self.entry(0, "nas-04", 24, "build-01"), Self.entry(1, "build-01", 15, short: false),
        ]
        let build = page(await model(Self.names(entries)), "build-01")
        #expect(
            build?.rows.map(\.note)
                == ["Its full name. The short one leads to another device on home"]
        )
        #expect(build?.clash == nil, "only its full name shows")
    }

    @Test func fullNamesOnlyShowAndCopyWithTheEnding() async {
        let model = await model(Self.names(Self.sample, .fullOnly))

        #expect(
            page(model, "nas-04")?.rows.map(\.name)
                == ["nas-04.groupn.internal", "bank.groupn.internal", "files.groupn.internal"]
        )
        #expect(model.ownName == "laptop-07.groupn.internal")
        #expect(model.trayPeers.names?.first?.label == "build-01.groupn.internal · Online")
    }

    @Test func whereNoNameWorksNoneShows() async {
        let model = await model(Self.names(Self.sample, .unsupported))

        #expect(page(model, "nas-04") == nil)
        #expect(also(model).isEmpty)
        #expect(model.trayPeers.names == nil)
        #expect(model.ownName == nil)
        #expect(model.knowsNames)
    }

    @Test func anOlderAgentHasNoNamesAndAFailedReadKeepsThem() async {
        let older = await model(nil)
        #expect(!older.knowsNames && older.trayPeers.names == nil)
        #expect(page(older, "nas-04") == nil)

        answer(Self.names())
        await older.refresh()
        #expect(also(older).count == 3)
        gateway.set {
            $0.namesReply = { () async throws(AgentCallError) in throw .unavailable("gone") }
        }
        await older.refresh()
        #expect(also(older).count == 3)
        older.setUnreachable()
        #expect(!older.knowsNames)
    }

    @Test func aNameThatDoesNotAnswerNowIsLeftOut() async {
        let entries = Self.sample.map { entry in
            var entry = entry
            entry.active = entry.hub == "hub-1"
            return entry
        }
        let model = await model(Self.names(entries))

        #expect(page(model, "nas-04")?.rows.map(\.name) == ["nas-04"], "bank is home's")
        #expect(model.ownName == nil, "home is the selected hub")
    }

    @Test func theMenuCopiesTheFirstNameOfEachDevice() async {
        let model = await model(Self.names())

        #expect(
            model.trayPeers.names?.map(\.label) == [
                "build-01 · Online", "desk-01 · Online",
                "desk-01.office.groupn.internal · Online", "nas-04 · Online", "phone-05 · Online",
            ]
        )
        #expect(model.trayPeers.names?[2].name == "desk-01.office.groupn.internal")
        #expect(model.ownName == "laptop-07")

        let copy = Task { await model.copyName("bank") }
        await waitUntil { model.notice == "Name copied" }
        #expect(clipboard.text == "bank")
        copy.cancel()
    }

    @Test func theMenuListsTenNamesAtMost() async {
        let devices = (1...14).map { number in
            DevicesModelTests.device(
                DevicesModelTests.online, DevicesModelTests.place(0, "node-\(number)", 100 + number)
            )
        }
        let model = await model(Self.names((1...14).map { Self.entry(0, "node-\($0)", 100 + $0) }))
        gateway.set {
            $0.devicesReply = { .with { $0.devices = DevicesModelTests.list(devices) } }
        }
        await model.refresh()

        #expect(model.trayPeers.names?.count == 10)
    }

    @Test func namesAreAskedForWhenTheHubsChangeWithNoPageShown() async {
        answer(Self.names())
        let model = LanModel(
            gateway: gateway, clipboard: clipboard, launcher: FakeLauncher(),
            clock: FixedTime.clock, delay: delay.delay
        )
        model.apply(SampleHubs.status(SampleHubs.three()))
        await waitUntil { model.ownName == "laptop-07" }
        let reads = gateway.nameReads
        model.apply(SampleHubs.status(SampleHubs.three()))
        var renamed = SampleHubs.three()
        renamed[1].name = "work"
        model.apply(SampleHubs.status(renamed))
        await waitUntil { gateway.nameReads > reads }
        #expect(gateway.nameReads == reads + 1, "the same status asks for nothing")
        #expect(gateway.deviceReads == 0)
    }
}

/// The Names sheet of a peer in Admin.
@MainActor
struct PeerNamesFormTests {
    private let fixture = AdminFixture()

    private var gateway: FakeGateway { fixture.gateway }

    /// The hub's peers with the names an admin gave them, by peer; nil from an older hub.
    private func answer(_ given: [String: [String]]?) {
        var list = SampleLan.peers()
        for index in list.peers.indices {
            list.peers[index].manualNames = given?[list.peers[index].peer.name] ?? []
        }
        list.takesManualNames = given != nil
        gateway.set { [list] in $0.peersReply = { .with { $0.peers = list } } }
    }

    private static let given = ["nas-04": ["bank", "files"], "desk-01": ["photos"]]

    private func openPeers(_ given: [String: [String]]?) async -> AdminModel {
        answer(given)
        let admin = await fixture.unlockedAdmin()
        admin.apply(SampleHubs.status(SampleHubs.three()))
        await admin.openSection(.peers)
        return admin
    }

    private func open(_ peers: AdminPeersModel, _ name: String = "nas-04") async throws
        -> PeerNamesForm
    {
        let row = try #require(peers.rows.first { $0.name == name })
        let form = try #require(peers.newNamesForm(row))
        #expect(!form.canEdit, "the hub's list is read first")
        await peers.prepare(form)
        return form
    }

    private func add(_ name: String, to form: PeerNamesForm) -> String? {
        form.input = name
        form.add()
        return form.inputError
    }

    private func refuse(_ reason: ResponseError) {
        gateway.set { $0.challengeReply = { _, _ in .with { $0.error = reason } } }
    }

    @Test func namesAreAddedAndRemovedAndSignedOnceAsAWholeList() async throws {
        let admin = await openPeers(Self.given)
        let form = try await open(admin.peers)
        #expect(form.title == "Names of nas-04")
        #expect(
            form.intro == "Peers on home reach nas-04 by these names too. Its own name stays."
        )
        #expect(form.count == "2 of 8")
        #expect(!form.canSave && !form.canAdd)

        #expect(add(" cloud ", to: form) == nil)
        #expect(form.input == "")
        #expect(form.announcement == "cloud added, 3 of 8")
        #expect(form.canSave)
        form.remove("cloud")
        #expect(!form.canSave, "as before")
        form.remove("bank")
        form.input = "media"

        #expect(await admin.peers.saveNames(form))
        #expect(gateway.challenges.last?.setPeerNames.name == "nas-04")
        #expect(gateway.challenges.last?.setPeerNames.names == ["files", "media"])
        #expect(admin.peers.notice == "Changed the names of nas-04")
    }

    @Test func aNameThatCannotBeIsRefusedAsItIsAdded() async throws {
        let admin = await openPeers(Self.given)
        let form = try await open(admin.peers)
        let challenges = gateway.challenges.count
        for (name, why) in [
            ("Two words", "Use lowercase letters, digits and inner hyphens, at most 63."),
            ("wpad", "Programs look up wpad by themselves, so no peer can have this name."),
            ("bank", "nas-04 already has the name bank."),
            ("nas-04", "nas-04 already has the name nas-04."),
            ("photos", "photos is used by desk-01. Pick another name."),
            ("desk-01", "desk-01 is already a peer. Pick another name."),
        ] {
            #expect(add(name, to: form) == why)
            #expect(!form.canSave)
        }
        form.input = "photo"
        #expect(form.inputError == nil)

        form.input = "photos"
        #expect(!(await admin.peers.saveNames(form)), "checked on Save too")
        #expect(form.inputError != nil)
        #expect(gateway.challenges.count == challenges)
    }

    @Test func eightNamesLeaveASentenceInPlaceOfTheField() async throws {
        let admin = await openPeers(Self.given)
        let form = try await open(admin.peers)
        for name in ["a", "b", "c", "d", "e", "f"] {
            #expect(form.limit == nil)
            #expect(add(name, to: form) == nil)
        }
        #expect(form.limit == "A peer can have 8 more names at most. Remove one to add another.")
        #expect(form.canSave)
        form.remove("a")
        #expect(form.count == "7 of 8")
    }

    @Test func aNameTakenMeanwhileIsMarkedAndTheOthersCanBeSaved() async throws {
        let admin = await openPeers(Self.given)
        let form = try await open(admin.peers)
        _ = add("cloud", to: form)
        refuse(Admins.refused(.with { $0.nameTaken.name = "cloud" }))
        answer(["nas-04": ["bank", "files"], "phone-05": ["cloud"]])

        #expect(!(await admin.peers.saveNames(form)))
        #expect(
            form.error(of: "cloud")
                == "cloud is used by phone-05 now. Remove it here to save the others."
        )
        #expect(form.error(of: "bank") == nil)
        #expect(form.error == nil && !form.isSaving && !form.canSave)
        form.remove("cloud")
        form.remove("bank")
        #expect(form.canSave)
    }

    @Test func aSaveThatFailsKeepsTheNamesUnderTheReason() async throws {
        let admin = await openPeers(Self.given)
        let form = try await open(admin.peers)
        _ = add("cloud", to: form)
        refuse(.with { $0.agent.serverUnreachable = .init() })
        #expect(!(await admin.peers.saveNames(form)))
        #expect(form.error == "The server didn't answer. Check this device's internet connection.")
        #expect(form.names == ["bank", "files", "cloud"])
        #expect(form.canSave)

        refuse(.with { $0.agent.agentFailure.detail = "home is too old for names set by hand" })
        #expect(!(await admin.peers.saveNames(form)))
        #expect(form.error == "home is too old for names set by hand", "the agent's own sentence")
    }

    @Test func theSheetTakesWhatTheHubHasNow() async throws {
        let admin = await openPeers(Self.given)
        let row = try #require(admin.peers.rows.first { $0.name == "nas-04" })
        let form = try #require(admin.peers.newNamesForm(row))
        answer(["nas-04": ["music"]])
        await admin.peers.prepare(form)
        #expect(form.names == ["music"])

        #expect(form.noneText == "nas-04 has only its own name.")
        #expect(form.removeName("music") == "Remove music")
    }

    @Test func onlyAnOlderHubBesideAnAgentWithNamesGetsTheLine() async throws {
        let old = await openPeers(nil).peers
        #expect(
            old.oldNamesHub(knowsNames: true)
                == "home needs a newer version to give peers more names."
        )
        #expect(old.oldNamesHub(knowsNames: false) == nil, "the agent is the older one")
        #expect(!old.canNamePeers)
        #expect(old.newNamesForm(old.rows[0]) == nil)

        answer([:])
        await old.load()
        #expect(old.oldNamesHub(knowsNames: true) == nil && old.canNamePeers)
    }

    @Test func aRowAndItsRevokeSayTheNamesSetByHand() async throws {
        let peers = await openPeers(Self.given).peers
        let nas = try #require(peers.rows.first { $0.name == "nas-04" })
        #expect(nas.also == "Also bank, files")
        #expect(
            nas.accessibleName == "nas-04, Also bank, files, Node, 10.66.0.24 · 192.168.50.0/24"
        )
        let lost =
            "nas-04 loses access now. Its keys can't be restored; it would need a new bundle."
        for (names, end) in [
            ([], ""),
            (["a"], " Its name a becomes free."),
            (["a", "b"], " Its names a and b become free."),
            (["a", "b", "c"], " Its names a, b and c become free."),
            (["a", "b", "c", "d", "e"], " Its 5 other names become free."),
        ] {
            var row = nas
            row.names = names
            #expect(row.revokeBody == lost + end)
        }
    }

    @Test func aNewPeerUnderANameSetByHandSaysWhoHasIt() async {
        let peers = await openPeers(Self.given).peers
        let form = peers.newAddForm()
        form.name = "bank"
        form.host.input = "40"
        refuse(Admins.refused(.with { $0.nameTaken.name = "bank" }))

        #expect(!(await peers.add(form)))
        #expect(form.nameError == "bank is used by nas-04. Pick another name.")
    }
}
