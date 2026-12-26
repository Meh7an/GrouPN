import AgentContract
import Foundation
import GrouPNCore
import Testing

/// The peers of two hubs in one list: home (hub-0, selected) and office (hub-1).
@MainActor
struct DevicesModelTests {
    typealias List = Groupn_Agent_V1_DeviceList
    typealias Entry = Groupn_Agent_V1_Device
    typealias Place = Groupn_Agent_V1_DeviceAddress
    typealias Listing = Groupn_Agent_V1_HubListing

    let gateway = FakeGateway()
    let delay = ManualDelay()

    // What the agent answers

    nonisolated static let online = SampleLan.online(SampleLan.at(9, 29, 30))

    nonisolated static func place(
        _ hub: Int, _ name: String, _ host: Int, _ presence: Presence? = online,
        subnets: [String] = []
    ) -> Place {
        .with {
            $0.hub = "hub-\(hub)"
            $0.peer.name = name
            $0.peer.host.address = "10.\(66 + hub).0.\(host)"
            $0.peer.subnets = subnets
            if let presence { $0.presence = presence }
        }
    }

    nonisolated static func device(
        _ presence: Presence?, _ places: Place..., kind: DeviceKind = .node
    ) -> Entry {
        .with {
            $0.name = places[0].peer.name
            $0.kind = kind
            if let presence { $0.presence = presence }
            $0.addresses = places
            for index in $0.addresses.indices {
                $0.addresses[index].peer.kind = kind
                $0.addresses[index].peer.groupnApp = kind == .app
            }
        }
    }

    nonisolated static func list(
        _ devices: [Entry], _ home: Listing = .current, _ office: Listing = .current
    ) -> List {
        .with {
            $0.hubs = [("home", home), ("office", office)].enumerated().map { slot, hub in
                .with {
                    $0.id = "hub-\(slot)"
                    $0.name = hub.0
                    $0.listing = hub.1
                }
            }
            $0.devices = devices
        }
    }

    nonisolated static let build = device(online, place(1, "build-01", 15))
    nonisolated static let homeDesk = device(online, place(0, "desk-01", 22))
    nonisolated static let officeDesk = device(online, place(1, "desk-01", 22))
    nonisolated static let nas = device(
        online, place(0, "nas-04", 24, subnets: ["192.168.50.0/24"]), place(1, "nas-04", 40)
    )
    nonisolated static let phone = device(
        online, place(0, "phone-05", 26), place(1, "work-phone", 42), kind: .app
    )
    nonisolated static let both = list([build, homeDesk, officeDesk, nas, phone])

    // The model

    private func answer(_ list: List) {
        gateway.set { $0.devicesReply = { .with { $0.devices = list } } }
    }

    private func model(_ list: List, _ status: AgentStatus = SampleHubs.status(SampleHubs.three()))
        async -> LanModel
    {
        answer(list)
        let model = LanModel(
            gateway: gateway, clipboard: FakeClipboard(), launcher: FakeLauncher(),
            clock: FixedTime.clock, delay: delay.delay
        )
        model.apply(status)
        model.setActive(true)
        await waitUntil { delay.pending == 1 && !model.isRefreshing }
        return model
    }

    private func status(home: Groupn_Agent_V1_ConnectionState, office: Groupn_Agent_V1_ConnectionState)
        -> AgentStatus
    {
        var hubs = SampleHubs.three()
        hubs[0].connection = home
        hubs[1].connection = office
        var status = SampleHubs.status(hubs)
        status.connection = home
        return status
    }

    @discardableResult
    private func open(_ model: LanModel, _ name: String) throws -> PeerDetailModel {
        model.openDetail(try #require(model.peers.rows.first { $0.name == name }).id)
    }

    private func line(_ row: PeerRow) -> String {
        row.line.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    @Test func twoHubsListEveryDeviceOnceWithItsAddresses() async {
        let model = await model(Self.both)
        let rows = model.peers.rows

        #expect(rows.map(\.name) == ["build-01", "desk-01", "desk-01", "nas-04", "phone-05"])
        #expect(Set(rows.map(\.id)).count == 5, "one name on two devices")
        #expect(model.peers.countLine == "5 peers on 2 hubs · 5 online")
        #expect(model.hubsLink == "Manage Hubs")
        #expect(model.peers.notices.isEmpty)
        #expect(
            rows[3].accessibleName
                == """
                nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24 on home, \
                10.67.0.40 on office
                """
        )
        #expect(line(rows[1]) == "Node · Online · 2 services")
        #expect(line(rows[2]) == "Node · Online", "home's desk-01 has the services")
        #expect(model.trayPeers.items[3].label == "nas-04 · Online · 10.66.0.24 on home")
    }

    @Test func aRowShowsTwoAddressesAndCountsTheRest() async {
        var many = Self.nas
        many.addresses.append(Self.place(1, "nas-04", 41))

        let row = await model(Self.list([many])).peers.rows[0]

        #expect(row.addresses.map(\.address) == ["10.66.0.24", "10.67.0.40"])
        #expect(row.more == "1 more")
        #expect(row.accessibleName.hasSuffix(", 1 more address"))
    }

    @Test func searchFindsEveryNameAddressAndHub() async {
        let model = await model(Self.both)

        model.peers.query = "WORK"
        #expect(model.peers.rows.map(\.name) == ["phone-05"])
        model.peers.query = "10.67.0.4"
        #expect(model.peers.rows.map(\.name) == ["nas-04", "phone-05"])
        model.peers.query = "office"
        #expect(model.peers.rows.count == 4)
    }

    @Test func aDeviceOnTwoHubsHasAnEntryPerAddress() async throws {
        var hubs = SampleHubs.three()
        hubs[0].lanDirect.peers = ["10.66.0.24"]
        let model = await model(Self.both, SampleHubs.status(hubs))

        let nas = try open(model, "nas-04")
        #expect(nas.subtitle == "Node · Online")
        #expect(nas.entries.map(\.label) == ["On home", "On office"])
        #expect(
            nas.entries.map(\.state)
                == ["Online · Local network, encrypted", "Online · Through office"]
        )
        #expect(nas.entries[1].copyName == "Copy 10.67.0.40, On office")
        #expect(nas.subnets.map(\.label) == ["Published Subnet on home"])
        #expect(nas.servicesTitle == "Services on home")
        #expect(nas.services.count == 3)

        let phone = try open(model, "phone-05")
        #expect(phone.entries[1].label == "On office, as work-phone")
        #expect(!phone.isPhoneNoteVisible)
        #expect(!phone.isServicesVisible)

        let build = try open(model, "build-01")
        #expect(build.servicesTitle == "Services")
        #expect(build.servicesNote == "Services show for the selected hub, home.")
        #expect(!build.isServicesVisible)
    }

    @Test func anOpenPageFollowsItsDeviceWhenTheFirstAddressChanges() async throws {
        let model = await model(Self.both)
        let page = try open(model, "phone-05")
        #expect(page.entries[0].address == "10.66.0.26")

        let offline = SampleLan.offline(SampleLan.at(7, 30))
        var moved = Self.device(
            Self.online, Self.place(1, "work-phone", 42), Self.place(0, "phone-05", 26, offline),
            kind: .app
        )
        moved.name = "phone-05"
        answer(Self.list([moved]))
        await model.refresh()

        #expect(!page.isGone)
        #expect(page.name == "phone-05")
        #expect(page.entries.map(\.address) == ["10.67.0.42", "10.66.0.26"])
        #expect(page.entries[1].state == "Last seen 2 h ago")
        #expect(model.trayPeers.items[0].address == "10.67.0.42")
    }

    @Test func aHubThatStopsAnsweringLeavesItsPeersUnknownAndIsSaidOnce() async throws {
        let model = await model(Self.both)
        let build = Self.device(nil, Self.place(1, "build-01", 15, nil))
        let nas = Self.device(
            Self.online, Self.place(0, "nas-04", 24), Self.place(1, "nas-04", 40, nil)
        )
        answer(Self.list([nas, build], .current, .lastKnown))

        await model.refresh()

        #expect(model.peers.rows[1].presence == .unknown)
        #expect(line(model.peers.rows[1]) == "Node · Unknown")
        #expect(model.peers.countLine == "2 peers on 2 hubs · 1 online")
        #expect(model.peers.notices.map(\.title) == ["office can't be reached"])
        #expect(
            model.peers.notices.map(\.body) == ["Its peers show as Unknown until it answers."]
        )
        #expect(try open(model, "nas-04").entries[1].state == "Unknown · office can't be reached")
        #expect(model.announcement?.text == "office can't be reached")
        await model.refresh()
        #expect(model.announcement?.number == 1)
    }

    @Test func aHubThatNeverAnsweredLeavesTheOtherUnnamedBesideAddresses() async {
        let model = await model(Self.list([Self.homeDesk], .current, .unanswered))

        #expect(model.peers.countLine == "1 peer on home · 1 online")
        #expect(model.peers.rows[0].addresses[0].hub == nil)
        #expect(model.peers.notices.map(\.body) == ["Its peers show once it answers."])
    }

    @Test func theInternetProfileLeavesTheOtherHubsPeersListed() async {
        var status = Statuses.selecting(Statuses.connected(), .internet, .reality)
        var hubs = SampleHubs.three()
        hubs[0].connection = status.connection
        status = SampleHubs.status(hubs, on: status)

        let model = await model(Self.list([Self.build], .unused, .current), status)

        #expect(model.peersState == .ready)
        #expect(model.state == .internetProfile)
        #expect(model.peers.countLine == "1 peer on office · 1 online")
        #expect(model.peers.notices.map(\.title) == ["home's peers aren't listed"])
        #expect(model.peers.notices.allSatisfy { !$0.isWarning })
        #expect(gateway.peerReads == 0)
    }

    @Test func disconnectingTheOtherHubLeavesTheSelectedOnesPeers() async throws {
        let model = await model(Self.both)
        let build = try open(model, "build-01")

        model.apply(status(home: SampleHubs.up, office: SampleHubs.off))

        #expect(model.peers.countLine == "5 peers on home · 4 online")
        #expect(model.hubsLink == "Change Hub")
        #expect(build.isGone)
        #expect(
            build.goneText
                == """
                build-01 is no longer on the peers list. Its hub may be disconnected, or an \
                admin may have changed its address or removed it.
                """
        )
        model.apply(status(home: SampleHubs.up, office: SampleHubs.up))
        await waitUntil { !build.isGone }
    }

    @Test func theOtherHubsPeersShowWhileTheSelectedOneIsOff() async {
        let model = await model(Self.both)
        var office = Self.list([Self.build])
        office.hubs.removeFirst()
        answer(office)

        model.apply(status(home: SampleHubs.off, office: SampleHubs.up))
        await waitUntil { model.peers.rows.count == 1 }

        #expect(model.peers.countLine == "1 peer on office · 1 online")
        #expect(model.peers.notices.isEmpty)
        #expect(model.state == .notConnected)

        model.apply(status(home: SampleHubs.up, office: SampleHubs.up))
        await waitUntil { model.state == .ready }
        #expect(delay.pending == 1, "read at once, not with the next regular read")
    }

    @Test func aChangeOfAHubIsReadAtOnceAndAnAnswerFromBeforeItIsDropped() async {
        let model = await model(Self.both)
        let held = Gate<Groupn_Agent_V1_ListDevicesResponse>()
        gateway.set { $0.devicesReply = { await held.wait() } }
        let late = Task { await model.refresh() }
        await waitUntil { gateway.deviceReads == 2 }
        answer(Self.list([Self.homeDesk], .current, .lastKnown))

        model.apply(status(home: SampleHubs.up, office: SampleHubs.down))
        await waitUntil { model.peers.rows.count == 1 }
        held.open(.with { $0.devices = Self.both })
        await late.value

        #expect(model.peers.rows.count == 1)
        #expect(model.announcement == nil, "the status says a hub that is down")
    }

    @Test func anOlderAgentShowsTheSelectedHubsList() async {
        gateway.set {
            $0.devicesReply = { () throws(AgentCallError) in throw .unimplemented("") }
        }
        let model = LanModel(
            gateway: gateway, clipboard: FakeClipboard(), launcher: FakeLauncher(),
            clock: FixedTime.clock, delay: delay.delay
        )
        model.apply(SampleHubs.status(SampleHubs.three()))
        model.setActive(true)
        await waitUntil { delay.pending == 1 && !model.isRefreshing }

        #expect(model.peers.countLine == "5 peers on home · 4 online")
        #expect(model.peers.rows[0].addresses[0].hub == nil)
        #expect(model.hubsLink == "Change Hub")
    }

    @Test func aFailedReadKeepsTheListUnderABanner() async {
        let model = await model(Self.both)
        gateway.set {
            $0.devicesReply = { () throws(AgentCallError) in throw .unavailable("gone") }
        }

        await model.refresh()

        #expect(model.peers.rows.count == 5)
        #expect(model.stalePeersError == "Can't reach the GrouPN service.")
        #expect(!model.hasStaleError, "the services were read")
    }
}
