import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Testing

@MainActor
struct LanModelTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()
    let clipboard = FakeClipboard()
    let launcher = FakeLauncher()

    /// A model that has taken `status`; while active, its first read has finished.
    func model(_ status: AgentStatus, active: Bool = true) async -> LanModel {
        let model = LanModel(
            gateway: gateway,
            clipboard: clipboard,
            launcher: launcher,
            clock: FixedTime.clock,
            delay: delay.delay
        )
        model.apply(status)
        model.setActive(active)
        if active {
            await waitUntil { delay.pending == 1 || !model.isRefreshing && model.state != .loading }
        }
        return model
    }

    func row(_ model: LanModel, _ port: UInt32) -> ServiceRow? {
        model.services.groups.flatMap(\.rows).first { $0.endpoint.hasSuffix(":\(port)") }
    }

    @Test func peersListOthersOnlineFirstWithTheDesignsLines() async {
        let model = await model(Statuses.connected())

        #expect(model.state == .ready)
        #expect(model.peers.countLine == "5 peers · 4 online")
        #expect(
            model.peers.rows.map(\.name)
                == ["desk-01", "laptop-02", "nas-04", "phone-05", "phone-03"]
        )
        let nas = model.peers.rows[2]
        #expect(line(nas) == "Node · Online · 1 subnet · 3 services")
        #expect(nas.addresses.map(\.address) == ["10.66.0.24"])
        #expect(nas.accessibleName == "nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24")
        #expect(line(model.peers.rows[4]) == "Phone · Last seen 2 h ago")
        #expect(model.peers.rows[4].presence == .offline)
        #expect(line(model.peers.rows[1]) == "Node · Online")
    }

    @Test func aRowsLineWrapsOnlyAfterASeparator() async {
        let model = await model(Statuses.connected())

        let pieces = model.peers.rows[2].line.split(separator: " ")

        #expect(pieces.count == 4)
        #expect(pieces.dropLast().allSatisfy { $0.hasSuffix("·") })
    }

    @Test func aPeerOnTheLocalNetworkSaysSoEverywhereAsTheStatusChanges() async {
        let model = await model(Statuses.connected())
        #expect(open(model, "nas-04").path == nil, "no hub is named")

        model.apply(local(["10.66.0.24", "10.66.0.26"]))
        let nas = open(model, "nas-04")

        let row = model.peers.rows[2]
        #expect(line(row) == "Node · Online · Local network · 1 subnet · 3 services")
        #expect(
            row.accessibleName
                == "nas-04, Node, Online, Local network, 1 subnet, 3 services, 10.66.0.24"
        )
        #expect(line(model.peers.rows[1]) == "Node · Online")
        #expect(
            model.trayPeers.items[2].label == "nas-04 · Online · Local network · 10.66.0.24"
        )
        #expect(nas.path == "Local network, encrypted")

        model.apply(local([]))

        #expect(nas.path == "Through home")
        #expect(line(model.peers.rows[2]) == "Node · Online · 1 subnet · 3 services")
    }

    @Test func aPeerTheListHasAsOfflineIsNotOnTheLocalNetwork() async {
        let model = await model(Statuses.connected())

        model.apply(local(["10.66.0.25"]))

        #expect(line(model.peers.rows[4]) == "Phone · Last seen 2 h ago")
        #expect(model.trayPeers.items[4].label == "phone-03 · Last seen 2 h ago · 10.66.0.25")
        #expect(open(model, "phone-03").path == "Through home")
    }

    /// The page of the peer called `name`, as its row opens it.
    private func open(_ model: LanModel, _ name: String) -> PeerDetailModel {
        let row = model.peers.rows.first { $0.name == name }
        return model.openDetail(row?.id ?? DeviceKey(hub: "", name: name))
    }

    /// A row's line with ordinary spaces.
    private func line(_ row: PeerRow) -> String {
        row.line.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    /// Connected to home alone, which reaches the peers at `addresses` over the local network.
    private func local(_ addresses: [String]) -> AgentStatus {
        var home = SampleHubs.three()[0]
        home.lanDirect.peers = addresses
        return SampleHubs.status([home])
    }

    @Test func searchMatchesANameOrAnAddress() async {
        let model = await model(Statuses.connected())

        model.peers.query = "PHONE"
        #expect(model.peers.rows.map(\.name) == ["phone-05", "phone-03"])

        model.peers.query = "0.24"
        #expect(model.peers.rows.map(\.name) == ["nas-04"])

        model.peers.query = "printer"
        #expect(model.peers.isNoMatch)
        #expect(model.peers.noMatchText == "No peers match printer.")
        #expect(model.peers.countLine == "5 peers · 4 online")
    }

    @Test func aLanOfThisDeviceAloneShowsTheEmptyPages() async {
        gateway.set {
            let own = SampleLan.peers().peers.filter { $0.peer.name == "laptop-07" }
            $0.peersReply = { .with { $0.peers.peers = own } }
            $0.servicesReply = { .with { $0.services = Groupn_Agent_V1_ServiceList() } }
        }

        let model = await model(Statuses.connected())

        #expect(model.peers.isEmpty)
        #expect(!model.peers.isNoMatch)
        #expect(model.peers.countLine == "0 peers · 0 online")
        #expect(model.services.isEmpty)
        #expect(model.services.groups.isEmpty)
    }

    @Test func servicesGroupByPeerWithoutThisDevicesOwn() async {
        let model = await model(Statuses.connected())

        #expect(model.services.allLabel == "All · 5")
        #expect(model.services.reachableLabel == "Reachable · 3")
        #expect(
            model.services.groups.map(\.heading)
                == ["desk-01 · 10.66.0.22", "nas-04 · 10.66.0.24"]
        )
        #expect(model.services.groups[0].rows.map(\.name) == ["Remote desktop", "SSH"])

        model.services.filter = .reachable
        #expect(
            model.services.groups.flatMap(\.rows).map(\.name)
                == ["Remote desktop", "SSH", "File share"]
        )
    }

    @Test func eachServiceRowSaysItsStateAndOffersOneAction() async throws {
        let model = await model(Statuses.connected())

        let share = try #require(row(model, 445))
        #expect(share.detail == "TCP 445 · Reachable")
        #expect(share.action == .copy)
        #expect(share.actionLabel == "Copy")
        #expect(share.actionName == "Copy 10.66.0.24:445")
        #expect(share.note == nil)

        let at0902 = FixedTime.clock.describe(FixedTime.utc(2026, 11, 28, 9, 2))
        let photos = try #require(row(model, 8080))
        #expect(photos.detail == "TCP 8080 · Not reachable")
        #expect(photos.note == "No answer at \(at0902)")
        #expect(photos.action == .checkAgain)
        #expect(photos.actionName == "Check Photos web app again")
        #expect(photos.link == URL(string: "http://10.66.0.24:8080/"))
        #expect(
            photos.accessibleName
                == """
                Photos web app, TCP 8080, Not reachable, No answer at \(at0902), \
                Access: follows the profile
                """
        )

        let media = try #require(row(model, 8096))
        #expect(media.detail == "TCP 8096 · Checking…")
        #expect(media.action == .copy)
    }

    @Test func onlyTcpServicesOnWebPortsGetABrowserLink() {
        func spec(_ transport: Transport, _ port: UInt32) -> ServiceSpec {
            .with {
                $0.name = "Web"
                $0.transport = transport
                $0.port = port
            }
        }

        func link(_ transport: Transport, _ port: UInt32) -> String? {
            LanText.webLink(spec(transport, port), "10.66.0.24")?.absoluteString
        }

        #expect(link(.tcp, 8080) == "http://10.66.0.24:8080/")
        #expect(link(.tcp, 80) == "http://10.66.0.24/")
        #expect(link(.tcp, 443) == "https://10.66.0.24/")
        #expect(link(.tcp, 8443) == "https://10.66.0.24:8443/")
        #expect(link(.tcp, 22) == nil)
        #expect(link(.udp, 8080) == nil)
    }

    @Test func aReachableWebServiceOpensInTheBrowser() async throws {
        var services = SampleLan.services()
        services.services[1].reachability = SampleLan.reachable()
        gateway.set { [services] in $0.servicesReply = { .with { $0.services = services } } }
        let model = await model(Statuses.connected())

        let photos = try #require(row(model, 8080))
        #expect(photos.action == .open)
        #expect(photos.actionLabel == "Open in Browser")
        await model.performAction(photos)

        #expect(launcher.opened == [URL(string: "http://10.66.0.24:8080/")!])
        #expect(model.notice == nil)
    }

    @Test func aLinkNothingOpensSaysSo() async throws {
        launcher.succeeds = false
        let model = await model(Statuses.connected())
        let photos = try #require(row(model, 8080))

        let opening = Task { await model.openService(photos) }
        await waitUntil { model.notice != nil && delay.pending == 2 }

        #expect(model.notice == "Couldn't open http://10.66.0.24:8080/.")
        delay.releaseAll()
        await opening.value
    }

    @Test func copyPutsTheAddressAndPortOnTheClipboardForAMoment() async throws {
        let model = await model(Statuses.connected(), active: false)
        await model.refresh()
        let share = try #require(row(model, 445))

        let copying = Task { await model.performAction(share) }
        await waitUntil { model.notice != nil && delay.pending == 1 }
        #expect(clipboard.text == "10.66.0.24:445")
        #expect(model.notice == "Copied 10.66.0.24:445")
        delay.releaseAll()
        await copying.value
        #expect(model.notice == nil)

        let address = Task { await model.copyAddress("10.66.0.24") }
        await waitUntil { model.notice != nil && delay.pending == 1 }
        #expect(clipboard.text == "10.66.0.24")
        #expect(model.notice == "Address copied")
        delay.releaseAll()
        await address.value
    }

    @Test func checkAgainReadsTheListsNow() async throws {
        let model = await model(Statuses.connected())
        #expect(gateway.serviceReads == 1)

        await model.performAction(try #require(row(model, 8080)))

        #expect(gateway.serviceReads == 2)
        #expect(gateway.peerReads == 2)
    }

    @Test func aPeersPageShowsPresenceAddressSubnetsAndServices() async {
        let model = await model(Statuses.connected())

        let nas = open(model, "nas-04")

        #expect(nas.subtitle == "Node · Online · seen 48 s ago")
        #expect(nas.address == "10.66.0.24")
        #expect(nas.entries.isEmpty)
        #expect(nas.subnets.map(\.subnets) == [["192.168.50.0/24"]])
        #expect(nas.subnets.map(\.label) == ["Published subnet"])
        #expect(
            nas.subnets.map(\.hint) == ["Devices on nas-04's network, reached through nas-04"]
        )
        #expect(nas.servicesTitle == "Services")
        #expect(nas.services.map(\.name) == ["File share", "Photos web app", "Media server"])
        #expect(nas.isServicesVisible)
        #expect(!nas.isPhoneNoteVisible)

        let laptop = open(model, "laptop-02")
        #expect(laptop.subtitle == "Node · Online · seen 1 min ago")
        #expect(laptop.subnets.isEmpty)
        #expect(laptop.isNoServicesVisible)
        #expect(laptop.noServicesText == "laptop-02 announces no services.")
        #expect(model.detail?.name == "laptop-02")
    }

    @Test func aSingBoxPhonesPageHasThePhoneNoteInsteadOfServices() async {
        let model = await model(Statuses.connected())

        let phone = open(model, "phone-03")

        #expect(phone.subtitle == "Phone · Last seen 2 h ago")
        #expect(phone.isPhoneNoteVisible)
        #expect(!phone.isServicesVisible)
        #expect(!phone.isNoServicesVisible)
    }

    @Test func aPhoneWithGrouPNsAppHasNoNoteAndOnlyTheServicesItAnnounces() async {
        let model = await model(Statuses.connected())
        let phone = open(model, "phone-05")
        #expect(!phone.isPhoneNoteVisible)
        #expect(!phone.isServicesVisible)

        var services = SampleLan.services()
        services.services[0].peer = "phone-05"
        gateway.set { [services] in $0.servicesReply = { .with { $0.services = services } } }
        await model.refresh()

        #expect(phone.isServicesVisible)
        #expect(phone.services.map(\.name) == ["File share"])
    }

    @Test func aPeersPageFollowsEachReadAndSaysWhenItIsGone() async {
        let model = await model(Statuses.connected(), active: false)
        await model.refresh()
        let phone = open(model, "phone-03")
        var peers = SampleLan.peers()
        peers.peers[1].presence = SampleLan.online(SampleLan.at(9, 29, 50))
        gateway.set { [peers] in $0.peersReply = { .with { $0.peers = peers } } }

        await model.refresh()

        #expect(phone.subtitle == "Phone · Online · seen 10 s ago")
        #expect(!phone.isGone)
        peers.peers.remove(at: 1)
        gateway.set { [peers] in $0.peersReply = { .with { $0.peers = peers } } }
        await model.refresh()
        #expect(phone.isGone)
        #expect(
            phone.goneText
                == "phone-03 is no longer on the peers list. An admin may have changed its "
                + "address or removed it."
        )
    }

    @Test func listsAreReadAgainEveryThirtySecondsWhileShown() async {
        let model = await model(Statuses.connected())
        #expect(gateway.peerReads == 1)
        await waitUntil { delay.pending == 1 }

        delay.releaseAll()
        await waitUntil { gateway.peerReads == 2 && delay.pending == 1 }

        model.setActive(false)
        await waitUntil { delay.pending == 0 }
        #expect(gateway.peerReads == 2)

        model.setActive(true)
        await waitUntil { gateway.peerReads == 3 }
    }

    @Test func nothingIsReadWhileNoLanPageShows() async {
        let model = await model(Statuses.connected(), active: false)

        #expect(gateway.peerReads == 0)
        #expect(model.state == .loading)
    }

    @Test func theMenuReadsTheListsEveryThirtySecondsWithNoPageShown() async {
        let model = await model(Statuses.connected(), active: false)

        model.setBackground(true)
        await waitUntil { gateway.peerReads == 1 && delay.pending == 1 }
        delay.releaseAll()
        await waitUntil { gateway.peerReads == 2 && delay.pending == 1 }

        // A page that opens reads now, and closing it leaves the menu's reads running.
        model.setActive(true)
        await waitUntil { gateway.peerReads == 3 }
        model.setActive(false)
        #expect(delay.pending == 1)

        model.setBackground(false)
        await waitUntil { delay.pending == 0 }
    }

    @Test func theMenuListsPeersInThePeersOrderAndEachCopiesItsAddress() async {
        let model = await model(Statuses.connected())

        let peers = model.trayPeers
        #expect(
            peers.items.map(\.name) == ["desk-01", "laptop-02", "nas-04", "phone-05", "phone-03"]
        )
        #expect(peers.items[2].label == "nas-04 · Online · 10.66.0.24")
        #expect(peers.items[4].label == "phone-03 · Last seen 2 h ago · 10.66.0.25")
        #expect(peers.items.allSatisfy { $0.canCopy })
        #expect(peers.moreLabel == nil)

        // The copy's notice holds it until its delay ends, so it runs on its own.
        let address = peers.items[2].address
        Task { await model.copyAddress(address) }
        await waitUntil { clipboard.text == "10.66.0.24" }
    }

    @Test func theMenuListsTenPeersAndOffersAllOfThem() async {
        var list = Groupn_Agent_V1_PeerList()
        list.peers = SampleLan.peers().peers.filter { $0.peer.name == "laptop-07" }
        for number in 1...14 {
            let presence =
                number.isMultiple(of: 2)
                ? SampleLan.online(SampleLan.at(9, 29)) : SampleLan.offline(SampleLan.at(8, 0))
            let name = "peer-" + (number < 10 ? "0\(number)" : "\(number)")
            list.peers.append(SampleLan.peer(name, .node, UInt32(30 + number), presence))
        }
        gateway.set { [list] in $0.peersReply = { .with { $0.peers = list } } }

        let model = await model(Statuses.connected())

        #expect(
            model.trayPeers.items.map(\.name) == [
                "peer-02", "peer-04", "peer-06", "peer-08", "peer-10", "peer-12", "peer-14",
                "peer-01", "peer-03", "peer-05",
            ]
        )
        #expect(model.trayPeers.moreLabel == "All 14 Peers…")
    }

    @Test func theMenuDropsItsPeersWhenTheVpnGoesDown() async {
        let model = await model(Statuses.connected())
        #expect(model.trayPeers.items.count == 5)

        model.apply(Statuses.down())

        #expect(model.trayPeers == TrayPeers())
    }

    @Test func offShowsTheNotConnectedPageWithConnectAndReadsNothing() async {
        let model = await model(Statuses.off())

        #expect(model.state == .notConnected)
        #expect(model.messageTitle == "Not connected")
        #expect(model.messageBody == "Peers and their services show while GrouPN is connected.")
        #expect(model.isConnectVisible)
        #expect(model.isMessageVisible)
        #expect(gateway.peerReads == 0)

        model.apply(Statuses.connecting())
        #expect(!model.isConnectVisible)
        #expect(model.messageBody == "Peers and their services show once the tunnel is up.")

        model.apply(Statuses.connected())
        await waitUntil { model.state == .ready }
        #expect(gateway.peerReads == 1)
    }

    @Test func goingDownDropsTheListsSoOldPresenceNeverShows() async {
        let model = await model(Statuses.connected())
        #expect(model.peers.rows.count == 5)

        model.apply(Statuses.down())

        #expect(model.state == .notConnected)
        #expect(
            model.messageBody == "The VPN is down. Peers and their services show once it is back."
        )
        #expect(model.snapshot == nil)
        #expect(model.peers.rows.isEmpty)
        #expect(model.services.groups.isEmpty)
    }

    @Test func theInternetProfileOffersSwitchToLanAndReadsNothing() async {
        let status = Statuses.selecting(Statuses.connected(), .internet, .reality)

        let model = await model(status)

        #expect(model.state == .internetProfile)
        #expect(model.messageTitle == "LAN features are off in the Internet profile")
        #expect(
            model.messageBody.hasPrefix("This profile sends only internet traffic through GrouPN")
        )
        #expect(model.isSwitchToLanVisible)
        #expect(!model.isConnectVisible)
        #expect(gateway.peerReads == 0)
    }

    @Test func aFirstReadTheServerRefusesShowsWhyWithTryAgain() async {
        gateway.set {
            $0.peersReply = {
                .with {
                    $0.error = Bundles.agentError(
                        .serverUnreachable(Groupn_Agent_V1_AgentError.ServerUnreachable())
                    )
                }
            }
        }

        let model = await model(Statuses.connected())

        #expect(model.state == .failed)
        #expect(model.messageTitle == "Couldn't load peers")
        #expect(
            model.messageBody
                == "The server didn't answer. Check this device's internet connection."
        )
        #expect(model.isTryAgainVisible)
        #expect(gateway.serviceReads == 0)

        gateway.set { $0.peersReply = { .with { $0.peers = SampleLan.peers() } } }
        await model.refresh()
        #expect(model.state == .ready)
        #expect(model.error == nil)
    }

    @Test func aLaterFailedReadKeepsTheListsWithABanner() async {
        let model = await model(Statuses.connected())
        gateway.set {
            $0.servicesReply = { () throws(AgentCallError) in throw .unavailable("gone") }
        }

        await model.refresh()

        #expect(model.state == .ready)
        #expect(model.hasStaleError)
        #expect(model.error == "Can't reach the GrouPN service.")
        #expect(model.peers.rows.count == 5)
    }

    @Test func anAnswerThatArrivesAfterADisconnectIsDropped() async {
        let held = Gate<Groupn_Agent_V1_ListPeersResponse>()
        gateway.set { $0.peersReply = { await held.wait() } }
        let model = await model(Statuses.connected(), active: false)
        let reading = Task { await model.refresh() }
        await waitUntil { model.isRefreshing }

        model.apply(Statuses.off())
        held.open(.with { $0.peers = SampleLan.peers() })
        await reading.value

        #expect(!model.isRefreshing)
        #expect(model.snapshot == nil)
        #expect(model.state == .notConnected)
    }

    @Test func timesReadInSecondsMinutesHoursThenADate() {
        let text = LanText(clock: FixedTime.clock)
        let now = FixedTime.now

        #expect(text.ago(SampleLan.at(9, 30, 5)) == "0 s ago")
        #expect(text.ago(SampleLan.at(9, 29, 1)) == "59 s ago")
        #expect(text.ago(SampleLan.at(9, 25)) == "5 min ago")
        let hours23 = Google_Protobuf_Timestamp(date: now.addingTimeInterval(-23 * 3600))
        #expect(text.ago(hours23) == "23 h ago")
        let hours48 = now.addingTimeInterval(-48 * 3600)
        #expect(
            text.ago(Google_Protobuf_Timestamp(date: hours48)) == FixedTime.clock.describe(hours48)
        )
        #expect(text.presenceLine(SampleLan.offline(nil)) == "Never seen")
    }
}
