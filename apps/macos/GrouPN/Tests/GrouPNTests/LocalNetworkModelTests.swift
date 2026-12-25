import AgentContract
import GrouPNCore
import Testing

@MainActor
struct LocalNetworkModelTests {
    let gateway = FakeGateway()

    func model(_ on: Bool?, _ hubs: [HubStatus] = SampleHubs.three()) -> LocalNetworkModel {
        let model = LocalNetworkModel(gateway: gateway)
        model.apply(status(on, hubs))
        return model
    }

    func status(_ on: Bool?, _ hubs: [HubStatus] = SampleHubs.three()) -> AgentStatus {
        var status = SampleHubs.status(hubs)
        if let on {
            status.lanDirect = on
        } else {
            status.clearLanDirect()
        }
        return status
    }

    @Test func nothingIsSaidBeforeTheFirstStatus() {
        let model = LocalNetworkModel(gateway: gateway)

        #expect(!model.isLoaded && !model.isNewerServiceNeeded)
        #expect(!model.canToggle && model.notes.isEmpty)
    }

    @Test func anOlderAgentHasNoSwitch() async {
        let model = model(nil)

        await model.setOn(true)

        #expect(model.isNewerServiceNeeded && !model.isLoaded)
        #expect(model.newerServiceNote == "Using the local network needs a newer GrouPN service.")
        #expect(gateway.lanDirectSet.isEmpty)
    }

    @Test func thePauseIsNamedOnlyWhileItIsOn() {
        #expect(
            model(true).note
                == """
                Devices on the same network reach each other without the hub. The traffic stays \
                encrypted. Turning this off can pause traffic between them for a few seconds.
                """
        )
        #expect(
            model(false).note
                == """
                Devices on the same network reach each other without the hub. The traffic stays \
                encrypted.
                """
        )
    }

    @Test func eachHubThatDoesNotTakePartHasALineWhileItIsOn() {
        var hubs = SampleHubs.three()
        hubs[0].lanDirect.offer = .turnedOff
        hubs[1].lanDirect.offer = .tooOld
        hubs[2].lanDirect.offer = .offered

        let notes = model(true, hubs).notes

        #expect(
            notes.map(\.title) == ["home has this turned off", "office needs a newer version"]
        )
        #expect(
            notes.map(\.body) == [
                "Its devices reach each other through home.",
                "Until then its devices reach each other through office.",
            ]
        )
        #expect(model(false, hubs).notes.isEmpty)
    }

    @Test func whatStopsThisMacIsSaidOnceForEveryHub() {
        var hubs = SampleHubs.three()
        for index in hubs.indices {
            hubs[index].lanDirect.offer = .offered
            hubs[index].lanDirect.problem = "The link couldn't be opened."
        }

        let notes = model(true, hubs).notes

        #expect(notes.map(\.title) == ["This device can't use the local network now"])
        #expect(notes.map(\.body) == ["The link couldn't be opened."])
    }

    @Test func theSwitchAsksTheAgentOnceAndKeepsWhatItAnswers() async {
        let model = model(true)

        await model.setOn(true)
        #expect(gateway.lanDirectSet.isEmpty)
        await model.setOn(false)

        #expect(gateway.lanDirectSet == [false])
        #expect(!model.isOn && model.canToggle && model.error == nil)
    }

    @Test func aChangeThatFailsPutsTheSwitchBackAndSaysWhy() async {
        gateway.set {
            $0.lanDirectReply = { () async throws(AgentCallError) in
                throw .unavailable("no agent")
            }
        }
        let model = model(true)

        await model.setOn(false)

        #expect(model.isOn && model.canToggle)
        #expect(model.error != nil)
    }
}
