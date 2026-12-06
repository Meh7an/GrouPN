import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct SwitchingTests {
    let gateway = FakeGateway()
    let delay = ManualDelay()

    func model(_ status: AgentStatus) -> StatusModel {
        let model = StatusModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            delay: delay.delay,
            clock: FixedTime.clock
        )
        model.apply(status)
        return model
    }

    nonisolated static let busy = Bundles.agentError(.busy(Groupn_Agent_V1_AgentError.Busy()))

    @Test func pickersTakeAChangeOnlyWhileOffUpOrDown() {
        #expect(model(Statuses.off()).canSwitch)
        #expect(model(Statuses.connected()).canSwitch)
        #expect(model(Statuses.down()).canSwitch)
        #expect(!model(Statuses.connecting()).canSwitch)
        #expect(!model(Statuses.reconnecting()).canSwitch)
        #expect(!model(Statuses.firstRun()).canSwitch)

        let model = model(Statuses.connected())
        model.setUnreachable()
        #expect(!model.canSwitch)
    }

    @Test func pickingAProfileWhileConnectedShowsWhatTheAgentReports() async {
        let model = model(Statuses.connected())

        await model.selectProfile(.lan)

        #expect(gateway.profilesSet == [.lan])
        // Nothing moves ahead of the agent: the status stream brings the new profile.
        #expect(model.profile == .full)
        model.apply(Statuses.selecting(Statuses.connected(), .lan, .reality))
        #expect(model.profile == .lan)
        #expect(model.subtitle == "LAN profile · since \(FixedTime.at0914)")
        #expect(model.actionError == nil)
        #expect(model.canSwitch)
    }

    @Test func pickingAProfileWhileOffDoesNotConnect() async {
        let model = model(Statuses.off())

        await model.selectProfile(.internet)

        #expect(gateway.profilesSet == [.internet])
        #expect(gateway.connects == 0)
        model.apply(Statuses.selecting(Statuses.off(), .internet, .reality))
        #expect(model.profile == .internet)
        #expect(model.heroAction == .connect)
    }

    @Test func pickingFromDownRestartsWithTheNewProfile() async {
        let model = model(Statuses.down())

        await model.selectProfile(.lan)
        model.apply(Statuses.selecting(Statuses.connecting(), .lan, .reality))

        #expect(gateway.profilesSet == [.lan])
        #expect(model.heroState == .connecting)
        #expect(model.subtitle == "LAN profile")
        #expect(model.profile == .lan)
        #expect(!model.canSwitch)
        #expect(model.isProfileHintVisible)
    }

    @Test func pickingTheCurrentChoiceSendsNothingAndShowsItAgain() async {
        let model = model(Statuses.connected())
        let shown = model.selectionShown

        await model.selectProfile(.full)
        await model.selectExit(.reality)

        #expect(gateway.profilesSet.isEmpty)
        #expect(gateway.exitsSet.isEmpty)
        #expect(model.selectionShown == shown + 2)
    }

    @Test func pickingWhileTheTunnelStartsSendsNothing() async {
        let model = model(Statuses.connecting())

        await model.selectProfile(.lan)
        await model.selectExit(.cdn)

        #expect(gateway.profilesSet.isEmpty)
        #expect(gateway.exitsSet.isEmpty)
    }

    @Test func aSwitchInFlightHoldsEveryPicker() async {
        let answer = Gate<Groupn_Agent_V1_SetProfileResponse>()
        gateway.set { $0.setProfileReply = { await answer.wait() } }
        let model = model(Statuses.withCdn(Statuses.connected()))

        let first = Task { await model.selectProfile(.lan) }
        await waitUntil { model.isSwitching }
        #expect(!model.canSwitch)
        // A second pick, from the popover say, is dropped while the first is in flight.
        await model.selectProfile(.internet)
        await model.selectExit(.cdn)
        #expect(gateway.profilesSet == [.lan])
        #expect(gateway.exitsSet.isEmpty)

        answer.open(.with { $0.done = Groupn_Agent_V1_Done() })
        await first.value
        #expect(model.canSwitch)
    }

    @Test func aRefusedSwitchSaysWhyAndThePickerGoesBack() async {
        gateway.set { $0.setProfileReply = { .with { $0.error = Self.busy } } }
        let model = model(Statuses.connected())
        let shown = model.selectionShown

        await model.selectProfile(.internet)

        #expect(model.actionError == "GrouPN is busy with another change. Try again in a moment.")
        #expect(model.profile == .full)
        #expect(model.heroState == .connected)
        #expect(model.canSwitch)
        // The pickers are drawn again after the refusal, so a moved one goes back.
        #expect(model.selectionShown == shown + 1)
    }

    @Test func anExitRouteTheDeviceLacksIsRefusedInWords() async {
        gateway.set {
            $0.setExitReply = {
                .with {
                    $0.error = Bundles.agentError(.exitUnavailable(.with { $0.exit = .cdn }))
                }
            }
        }
        let model = model(Statuses.withCdn(Statuses.connected()))

        await model.selectExit(.cdn)

        #expect(model.actionError == "This device can't use the CDN fallback exit route.")
        #expect(model.exit == .reality)
    }

    @Test func aSwitchToAnAgentThatWentAwaySaysSo() async {
        gateway.set {
            $0.setProfileReply = { () throws(AgentCallError) in throw .unavailable("gone") }
        }
        let model = model(Statuses.connected())

        await model.selectProfile(.lan)

        #expect(model.actionError == "Can't reach the GrouPN service.")
        #expect(model.canSwitch)
    }

    @Test func aSwitchThatSucceedsClearsAnEarlierRefusal() async {
        gateway.set { $0.setProfileReply = { .with { $0.error = Self.busy } } }
        let model = model(Statuses.connected())
        await model.selectProfile(.lan)
        #expect(model.actionError != nil)

        gateway.set { $0.setProfileReply = { .with { $0.done = Groupn_Agent_V1_Done() } } }
        await model.selectProfile(.lan)

        #expect(model.actionError == nil)
    }

    @Test func changingTheExitShowsTheReconnectThenTheNewRoute() async {
        let model = model(Statuses.withCdn(Statuses.connected()))

        await model.selectExit(.cdn)
        #expect(gateway.exitsSet == [.cdn])

        model.apply(Statuses.withCdn(Statuses.selecting(Statuses.reconnecting(), .full, .cdn)))
        #expect(model.heroState == .reconnecting)
        #expect(model.exitName == "CDN fallback")
        #expect(model.isExitRowVisible)
        #expect(!model.canSwitch)

        model.apply(Statuses.withCdn(Statuses.selecting(Statuses.connected(), .full, .cdn)))
        #expect(model.heroState == .connected)
        #expect(model.canSwitch)
        #expect(model.routes[1].label == "Internet · through the CDN fallback")
    }

    @Test func anExitRouteNotOfferedSendsNothing() async {
        let model = model(Statuses.connected())

        await model.selectExit(.cdn)

        #expect(gateway.exitsSet.isEmpty)
    }

    @Test func theExitSheetOffersOnlyARouteTheDeviceCanUse() {
        let picker = model(Statuses.connected()).makeExitPicker()

        #expect(picker.chosen == .reality)
        #expect(picker.isRealityOffered)
        #expect(!picker.isCdnOffered)
        #expect(picker.isCdnNoteVisible)
        #expect(picker.useLabel == "Use REALITY")
        #expect(!picker.canUse)

        picker.chosen = .cdn
        #expect(picker.useLabel == "Use CDN fallback")
        #expect(!picker.canUse)
    }

    @Test func theExitSheetSwitchesOnlyToAnotherRoute() {
        let picker = model(Statuses.withCdn(Statuses.connected())).makeExitPicker()
        #expect(!picker.isCdnNoteVisible)

        picker.chosen = .cdn
        #expect(picker.canUse)

        picker.chosen = .reality
        #expect(!picker.canUse)
    }
}
