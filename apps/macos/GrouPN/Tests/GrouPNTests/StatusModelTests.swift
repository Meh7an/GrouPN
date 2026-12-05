import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Testing

@MainActor
struct StatusModelTests {
    let gateway = FakeGateway()
    let clipboard = FakeClipboard()
    let delay = ManualDelay()

    func model(_ status: AgentStatus) -> StatusModel {
        let model = StatusModel(
            gateway: gateway,
            clipboard: clipboard,
            delay: delay.delay,
            clock: FixedTime.clock
        )
        model.apply(status)
        return model
    }

    func labels(_ model: StatusModel) -> [String] {
        model.routes.map(\.label)
    }

    @Test func offWithoutRulesOffersConnectAndShowsEverythingDirect() {
        let model = model(Statuses.off())

        #expect(model.heroState == .off)
        #expect(model.heroAction == .connect)
        #expect(model.actionLabel == "Connect")
        #expect(model.title == "Off")
        #expect(model.subtitle == "Nothing goes through the VPN")
        #expect(labels(model) == ["Everything · direct"])
        #expect(model.trayMark == .off)
        #expect(model.summary == "GrouPN: off.")
        #expect(model.quitLabel == "Quit GrouPN")
        #expect(model.isConnectWithVisible)
        #expect(model.addressNote == "Reachable by peers once you connect")
        #expect(model.rulesSummary == "No rules")
    }

    @Test func offWithAlwaysRulesShowsThemThroughReality() {
        let model = model(Statuses.off(always: 3, never: 2))

        #expect(model.heroState == .offRules)
        #expect(model.title == "Off · 3 rules active")
        #expect(model.subtitle == "Always rules still use the VPN")
        #expect(labels(model) == ["3 always rules · through REALITY", "Everything else · direct"])
        #expect(model.routes.map(\.pattern) == [.through, .direct])
        #expect(model.trayMark == .offRules)
        #expect(model.summary == "GrouPN: off. 3 always rules still use the VPN.")
        #expect(model.rulesSummary == "3 always via VPN, 2 never via VPN")
    }

    @Test func offWithOneAlwaysRuleUsesTheSingular() {
        let model = model(Statuses.off(always: 1))

        #expect(model.title == "Off · 1 rule active")
        #expect(model.routes.first?.label == "1 always rule · through REALITY")
        #expect(model.summary == "GrouPN: off. 1 always rule still uses the VPN.")
    }

    @Test func connectedMatchesTheDesign() {
        let model = model(Statuses.connected())

        #expect(model.heroState == .connected)
        #expect(model.actionLabel == "Disconnect")
        #expect(model.title == "Connected")
        #expect(model.subtitle == "Full profile · since \(FixedTime.at0914)")
        #expect(
            labels(model) == [
                "LAN · through the VPN",
                "Internet · through REALITY",
                "2 never rules · direct",
            ]
        )
        #expect(
            model.routesName
                == "Routes now: LAN · through the VPN; Internet · through REALITY; 2 never rules · direct"
        )
        #expect(
            model.summary == "GrouPN: connected in Full since \(FixedTime.at0914). 3 always rules, 2 never rules."
        )
        #expect(model.quitLabel == "Quit GrouPN (VPN Stays On)")
        #expect(model.profile == .full)
        #expect(model.exitName == "REALITY")
        #expect(model.isAddressRowVisible)
        #expect(model.isExitRowVisible)
        #expect(model.isRulesRowVisible)
        #expect(!model.isDownBannerVisible)
        #expect(model.addressNote == nil)
    }

    @Test func connectedSinceYesterdayShowsTheDay() {
        let yesterday = Google_Protobuf_Timestamp(date: FixedTime.utc(2026, 11, 27, 9, 30))
        let model = model(Statuses.connected(since: yesterday))

        #expect(model.subtitle == "Full profile · since 27 November")
    }

    @Test func connectingOffersCancelAndHoldsTheProfile() {
        let model = model(Statuses.connecting())

        #expect(model.heroAction == .cancel)
        #expect(model.actionLabel == "Cancel")
        #expect(model.title == "Connecting…")
        #expect(model.subtitle == "Full profile")
        #expect(labels(model) == ["Starting the tunnel to the server"])
        #expect(model.routes.first?.pattern == .waiting)
        #expect(model.isProfileHintVisible)
        #expect(model.isExitRowVisible)
        #expect(!model.isRulesRowVisible)
        #expect(model.trayMark == .connecting)
        #expect(model.summary == "GrouPN: connecting in Full.")
    }

    @Test func downWithAlwaysRulesShowsThemBypassed() {
        let model = model(Statuses.down())

        #expect(model.heroState == .down)
        #expect(model.heroAction == .disconnect)
        #expect(model.title == "VPN down, rules bypassed")
        #expect(model.subtitle == "Full profile · down since \(FixedTime.at0914)")
        #expect(
            labels(model) == [
                "LAN · unreachable until the tunnel returns",
                "3 always rules · direct for now",
                "Internet · waiting for the tunnel",
            ]
        )
        #expect(model.routes.map(\.pattern) == [.unreachable, .bypassed, .waiting])
        #expect(model.isDownBannerVisible)
        #expect(!model.isAddressRowVisible)
        #expect(model.trayMark == .down)
        #expect(
            model.summary
                == "GrouPN: VPN down, reconnecting. 3 always rules go direct until it is back."
        )
    }

    @Test func downWithoutRulesSaysVpnDown() {
        let model = model(Statuses.down(always: 0, never: 0))

        #expect(model.title == "VPN down")
        #expect(model.summary == "GrouPN: VPN down, reconnecting.")
    }

    @Test func reconnectingKeepsTheTunnelLookAndSaysWhenItDropped() {
        var status = Statuses.connected()
        let since = status.connection.connected.since
        status.connection.reconnecting.selection = Statuses.full
        status.connection.reconnecting.since = since
        let model = model(status)

        #expect(model.heroState == .reconnecting)
        #expect(model.heroAction == .disconnect)
        #expect(model.title == "Reconnecting…")
        #expect(model.subtitle == "Full profile · dropped at \(FixedTime.at0914)")
        #expect(model.trayMark == .connecting)
        #expect(model.isProfileHintVisible)
    }

    @Test func theCdnExitNamesTheFallbackOnTheRoutes() {
        var status = Statuses.connected()
        status.connection.connected.selection.exit = .cdn
        let model = model(status)

        #expect(model.exitName == "CDN fallback")
        #expect(model.routes[1].label == "Internet · through the CDN fallback")
    }

    @Test func unreachableAndFirstRunHaveTheirOwnSummaries() {
        let model = model(Statuses.firstRun())
        #expect(!model.hasProfile)
        #expect(model.summary == "GrouPN: not set up yet.")
        #expect(model.address == nil)

        model.setUnreachable()
        #expect(model.summary == "GrouPN: can't reach the GrouPN service.")
        #expect(model.trayMark == .off)
        #expect(model.quitLabel == "Quit GrouPN")
    }

    @Test func anUnreachableAgentKeepsTheLastStatusOnScreen() {
        let model = model(Statuses.connected())
        model.setUnreachable()

        #expect(model.title == "Connected")
        #expect(model.trayMark == .off)
        #expect(!model.isReachable)
    }

    @Test func heroConnectsWhileOffAndDisconnectsWhileUp() async {
        let model = model(Statuses.off())
        await model.performHeroAction()
        #expect(gateway.connects == 1)

        model.apply(Statuses.connected())
        await model.performHeroAction()
        #expect(gateway.disconnects == 1)

        model.apply(Statuses.connecting())
        await model.performHeroAction()
        #expect(gateway.disconnects == 2)
        #expect(model.actionError == nil)
    }

    @Test func heroShowsWhyTheAgentRefused() async {
        gateway.state.withLock {
            $0.connectReply = { .with { $0.error = Bundles.agentError(.busy(.init())) } }
        }
        let model = model(Statuses.off())

        await model.performHeroAction()

        #expect(model.actionError == "GrouPN is busy with another change. Try again in a moment.")

        // The next call that succeeds takes the banner away.
        gateway.state.withLock {
            $0.connectReply = { .with { $0.done = Groupn_Agent_V1_Done() } }
        }
        await model.performHeroAction()
        #expect(model.actionError == nil)
    }

    @Test func heroReportsAnAgentThatWentAway() async {
        gateway.state.withLock {
            $0.connectReply = { () throws(AgentCallError) in throw .unavailable("gone") }
        }
        let model = model(Statuses.off())

        await model.performHeroAction()

        #expect(model.actionError == "Can't reach the GrouPN service.")
    }

    @Test func copyAddressFillsTheClipboardAndShowsTheNotice() async {
        let model = model(Statuses.connected())

        let copy = Task { await model.copyAddress() }
        await waitUntil { model.isAddressCopied }
        #expect(clipboard.text == "10.66.0.21")

        await waitUntil { delay.pending == 1 }
        delay.releaseAll()
        await copy.value
        #expect(!model.isAddressCopied)
    }

    @Test func copyAddressDoesNothingWithoutAnAddress() async {
        let model = model(Statuses.firstRun())

        await model.copyAddress()

        #expect(clipboard.text == nil)
        #expect(!model.isAddressCopied)
    }
}
