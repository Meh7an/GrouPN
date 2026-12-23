import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct TrayMenuTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()

    func status(_ status: AgentStatus?) -> StatusModel {
        let model = StatusModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            delay: delay.delay,
            clock: FixedTime.clock
        )
        if let status {
            model.apply(status)
        }
        return model
    }

    func menu(_ status: AgentStatus?, isReconnecting: Bool = false) -> TrayMenu {
        TrayMenu(
            status: self.status(status),
            peers: TrayPeers(),
            canChangeHubs: true,
            isReconnecting: isReconnecting
        )
    }

    @Test func severalHubsAreNamedAndGetASubmenu() {
        let menu = menu(SampleHubs.status(SampleHubs.three()))

        #expect(menu.stateLine == "GrouPN · home connected in Full")
        #expect(menu.heroLabel == "Disconnect home")
        #expect(menu.hubs.map(\.name) == ["home", "office", "lab"])
        #expect(menu.hubs.map(\.isSelected) == [true, false, false])
        #expect(menu.hubs.map(\.isOn) == [true, true, false])
        #expect(menu.canChangeHubs)
        #expect(!self.menu(Statuses.connected(), isReconnecting: true).canChangeHubs)
    }

    @Test func oneHubLeavesTheMenuAsItWas() {
        let one = SampleHubs.status(Array(SampleHubs.three().prefix(1)))

        #expect(menu(one) == menu(Statuses.connected()))
        #expect(menu(one).hubs.isEmpty)
    }

    @Test func connectedHoldsTheWindowsTrayItems() {
        let menu = menu(Statuses.connected())

        #expect(menu.stateLine == "GrouPN · Connected in Full")
        #expect(menu.heroLabel == "Disconnect")
        #expect(menu.isHeroEnabled)
        #expect(menu.profiles.map(\.title) == ["LAN", "Internet", "Full"])
        #expect(menu.profiles.map(\.isChecked) == [false, false, true])
        #expect(menu.exits.map(\.title) == ["REALITY", "CDN fallback (Not Set Up Yet)"])
        #expect(menu.exits.map(\.isEnabled) == [true, false])
        #expect(menu.exits.map(\.isChecked) == [true, false])
        #expect(menu.canSwitch)
        #expect(menu.copyLabel == "Copy My Address (10.66.0.21)")
        #expect(menu.isCopyEnabled)
        #expect(menu.quitLabel == "Quit GrouPN (VPN Stays On)")
    }

    @Test func offOffersConnectAndQuitsPlainly() {
        let menu = menu(Statuses.off())

        #expect(menu.stateLine == "GrouPN · Off")
        #expect(menu.heroLabel == "Connect")
        #expect(menu.quitLabel == "Quit GrouPN")
    }

    @Test func anUnreachableServiceTurnsTheActionsOff() {
        let menu = menu(nil)

        #expect(menu.stateLine == "GrouPN · Can't reach the service")
        #expect(!menu.isHeroEnabled)
        #expect(!menu.canSwitch)
        #expect(menu.copyLabel == "Copy My Address")
        #expect(!menu.isCopyEnabled)
        #expect(menu.profiles.allSatisfy { !$0.isChecked })
    }

    @Test func reconnectingToTheServiceHoldsTheActionsBack() {
        let menu = menu(Statuses.connected(), isReconnecting: true)

        #expect(!menu.isHeroEnabled)
        #expect(!menu.canSwitch)
        #expect(!menu.isCopyEnabled)
    }
}
