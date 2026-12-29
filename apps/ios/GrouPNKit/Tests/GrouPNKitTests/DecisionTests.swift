import Foundation
import MobileCore
import NetworkExtension
import Testing

@testable import GrouPNKit

let lan = Selection(profile: .lan, exit: .reality)

func hub(_ name: String, _ connection: Connection, selected: Bool = false) -> HubRecord {
    HubRecord(
        id: "id-\(name)", name: name, overlay: "10.201.0.0/24", address: "10.201.0.9", slot: 0, selected: selected,
        connection: connection, refused: nil, exitUp: nil, lanDirect: nil, lanDirectProblem: nil, directPeers: [])
}

func status(_ hubs: HubRecord..., always: UInt32 = 0, kept: UInt32 = 0) -> Status {
    Status(
        connection: hubs.first(where: \.selected)?.connection ?? .off, selection: lan, exits: [.reality],
        routes: Routes(lan: nil, internet: nil, always: nil, never: nil), alwaysRules: always, neverRules: 0,
        servicesKept: kept, address: nil, tunnel: nil, checkedAt: nil, hubs: hubs, maxHubs: 8, lanDirect: true)
}

let on = Connection.connected(selection: lan, since: 1)
let down = Connection.down(selection: lan, since: 1)
let again = Connection.reconnecting(selection: lan, since: 1, cause: nil)

struct NetworkTests {
    @Test func hubsGoOffOnANetworkNotChosenAndComeBack() {
        let choice = NetworkChoice(onlyChosen: true, wifi: ["home"], mobile: false)
        let step = { (now: NetworkNow, waits: Bool, held: Bool) in HubRun.step(now, choice, waits: waits, held: held) }

        #expect(step(.wifi(name: "cafe"), true, false) == .hold)
        #expect(step(.mobile, true, false) == .hold)
        #expect(step(.wifi(name: "home"), true, true) == .comeBack)
        #expect(step(.wifi(name: "home"), true, false) == .stay)
        #expect(step(.wifi(name: "cafe"), true, true) == .stay)
        #expect(step(.none, true, false) == .stay)
        #expect(step(.wifi(name: "cafe"), false, false) == .stay, "nothing was left on")
        #expect(step(.wifi(name: nil), true, false) == .stay, "a name that can't be read leaves it on")
        #expect(HubRun.step(.mobile, NetworkChoice(), waits: true, held: true) == .comeBack)
    }

    @Test func seenNetworksAreKeptOnceNewestFirst() {
        var settings = TunnelSettings()
        for name in ["a", "b", "a"] + (0..<30).map({ "n\($0)" }) { settings.saw(name, at: .now) }
        #expect(settings.seen.first?.name == "n29")
        #expect(settings.seen.count == TunnelSettings.mostSeen)
        #expect(Set(settings.seen.map(\.name)).count == settings.seen.count)
    }
}

struct AlertTests {
    @Test func theVPNIsToldDownOnceAndBackOnce() {
        var watch = AlertWatch()
        let home = { status(hub("home", $0, selected: true)) }
        #expect(watch.vpn(home(on)) == nil)
        #expect(watch.vpn(home(down)) == .down)
        #expect(watch.vpn(home(down)) == nil)
        #expect(watch.vpn(home(again)) == nil)
        #expect(watch.vpn(home(on)) == .back)
        #expect(watch.vpn(home(down)) == .down)
        #expect(watch.vpn(home(.off)) == .gone, "turned off is not back")
        #expect(watch.vpn(status(hub("office", down, selected: true))) == .gone, "another hub is no outage")
    }

    @Test func anotherHubsOutageIsToldOnceAndEndedOnce() {
        var watch = AlertWatch()
        let home = hub("home", on, selected: true)
        let next = { (watch: inout AlertWatch, office: Connection) in
            watch.others([home, hub("office", office)]).map(\.change)
        }
        #expect(next(&watch, on).isEmpty)
        #expect(next(&watch, down) == [.down])
        #expect(next(&watch, down).isEmpty)
        #expect(next(&watch, again).isEmpty)
        #expect(next(&watch, on) == [.back])
        #expect(next(&watch, down) == [.down])
        #expect(next(&watch, .off) == [.gone])
        #expect(next(&watch, down) == [.down])
        #expect(watch.others([home]).map(\.change) == [.gone])
    }

    @Test func anAlertSaysWhatStaysAndWhatTheRulesDo() {
        let down = HubAlert(id: "1", name: "office", change: .down)
        let back = HubAlert(id: "1", name: "office", change: .back)
        #expect(
            down.text(connected: "home", rules: 1)
                == ("office can't be reached", "home stays connected. 1 rule that uses office is skipped until it answers."))
        #expect(down.text(connected: nil, rules: 0) == ("office can't be reached", "GrouPN keeps trying."))
        #expect(back.text(connected: "home", rules: 1) == ("office is back", "1 rule uses office again."))
        #expect(back.text(connected: "home", rules: 0) == ("office is back", "Its LAN can be reached again."))
    }
}

struct SettingsTests {
    private let request = TunRequest(
        addresses: ["10.201.0.9/24", "198.18.0.1/15", "fd67:726f:7570:6e::1/64"],
        routes: ["10.201.0.0/24", "0.0.0.0/1", "::/1", "198.18.0.2/32"], excludedRoutes: ["192.168.1.0/24"],
        dnsServers: ["198.18.0.2"], searchDomains: ["groupn.internal"],
        matchDomains: ["example.com", "groupn.internal"], mtu: 4064, allowedApps: [], disallowedApps: [])

    @Test func theCoresRequestIsSplitIntoIPv4AndIPv6() throws {
        let settings = NEPacketTunnelNetworkSettings(request)
        let ipv4 = try #require(settings.ipv4Settings)
        let ipv6 = try #require(settings.ipv6Settings)

        #expect(ipv4.addresses == ["10.201.0.9", "198.18.0.1"])
        #expect(ipv4.subnetMasks == ["255.255.255.0", "255.254.0.0"])
        #expect(ipv4.includedRoutes?.map(\.destinationSubnetMask) == ["255.255.255.0", "128.0.0.0", "255.255.255.255"])
        #expect(ipv4.excludedRoutes?.map(\.destinationAddress) == ["192.168.1.0"])
        #expect(ipv6.addresses == ["fd67:726f:7570:6e::1"])
        #expect(ipv6.includedRoutes?.map(\.destinationNetworkPrefixLength) == [1])
        #expect(settings.mtu == 4064)
    }

    @Test func onlyTheNamesAskedForGoToTheVPN() {
        let dns = NEPacketTunnelNetworkSettings(request).dnsSettings
        #expect(dns?.matchDomains == ["groupn.internal", "example.com"], "a bare name is tried in the zone first")
        #expect(dns?.searchDomains == ["groupn.internal"])
        #expect(dns?.matchDomainsNoSearch == false)

        var every = request
        every.matchDomains = []
        #expect(NEPacketTunnelNetworkSettings(every).dnsSettings?.matchDomains == [""])
        every.dnsServers = []
        #expect(NEPacketTunnelNetworkSettings(every).dnsSettings == nil)
    }

    @Test func aPrefixThatIsNoneIsLeftOut() {
        #expect(["10.0.0.0", "10.0.0.0/33", "::/129", "10.0.0.0/x"].compactMap(Prefix.init).isEmpty)
        #expect(Prefix("0.0.0.0/0")?.mask == "0.0.0.0")
    }
}
