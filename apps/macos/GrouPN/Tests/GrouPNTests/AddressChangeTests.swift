import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct AddressChangeTests {
    let gateway = FakeGateway()

    func status(_ status: AgentStatus) -> StatusModel {
        let model = StatusModel(
            gateway: gateway,
            clipboard: FakeClipboard(),
            delay: ManualDelay().delay,
            clock: FixedTime.clock
        )
        model.apply(status)
        return model
    }

    func change() -> AddressChange {
        AddressChange(gateway: gateway, current: "10.66.0.21")
    }

    @Test func theChangeIsOfferedOnlyWhileConnectedInLanOrFull() {
        let connected = status(Statuses.connected())
        #expect(connected.canChangeAddress)
        #expect(connected.changeAddressLabel == "Change My Address…")
        #expect(connected.makeAddressChange() != nil)

        let lan = status(Statuses.selecting(Statuses.connected(), .lan, .reality))
        #expect(lan.canChangeAddress)

        let internet = status(Statuses.selecting(Statuses.connected(), .internet, .reality))
        #expect(!internet.canChangeAddress)
        #expect(internet.changeAddressLabel == "Change My Address (Not in the Internet Profile)")
        #expect(internet.makeAddressChange() == nil)

        for notUp in [
            Statuses.off(), Statuses.connecting(), Statuses.reconnecting(), Statuses.down(),
        ] {
            let model = status(notUp)
            #expect(!model.canChangeAddress)
            #expect(model.changeAddressLabel == "Change My Address (Once the Tunnel Is Up)")
        }

        connected.setUnreachable()
        #expect(!connected.canChangeAddress)
    }

    @Test func theSheetShowsThePrefixAndTheCurrentAddress() {
        let change = change()

        #expect(change.prefix == "10.66.0.")
        #expect(
            change.intro
                == "Now 10.66.0.21. Peers reach this device at the new address within a minute."
        )
        #expect(!change.canChange)
        #expect(change.fieldError == nil)
    }

    @Test func aNumberOutsideThePoolOrTheCurrentOneCannotBeSent() {
        let change = change()

        for input in ["1", "255", "0", "abc", "2.5", "-3", "99999999999"] {
            change.input = input
            #expect(change.fieldError == "Enter a number from 2 to 254.", "\(input)")
            #expect(!change.canChange, "\(input)")
        }

        change.input = "21"
        #expect(change.fieldError == "This device has 10.66.0.21 now. Pick another address.")
        #expect(!change.canChange)

        change.input = " 30 "
        #expect(change.fieldError == nil)
        #expect(change.host == 30)
        #expect(change.canChange)

        change.input = ""
        #expect(change.fieldError == nil)
        #expect(!change.canChange)
    }

    @Test func theFreeAddressesAreSuggestedAsTyped() async {
        let change = change()

        await change.load()

        #expect(change.suggestions == ["2", "3", "30", "31"])
        change.input = "3"
        #expect(change.suggestions == ["30", "31"])
        change.input = "30"
        #expect(change.suggestions.isEmpty)
        #expect(change.error == nil)
    }

    @Test func anEmptyPoolOrAFailedReadSaysSoAndTypingStillWorks() async {
        gateway.set { $0.freeReply = { .with { $0.free = Device.free() } } }
        var change = change()
        await change.load()
        #expect(change.error == "No free address is left. Ask an admin to free one.")

        gateway.set {
            $0.freeReply = {
                .with {
                    $0.error = Bundles.agentError(
                        .serverUnreachable(Groupn_Agent_V1_AgentError.ServerUnreachable())
                    )
                }
            }
        }
        change = self.change()
        await change.load()
        #expect(change.error != nil)
        change.input = "40"
        #expect(change.canChange)
    }

    @Test func aChangeSendsTheNumberAndReportsTheNewAddress() async {
        let change = change()
        change.input = "30"

        #expect(await change.change())

        #expect(gateway.addressesRequested == [30])
        #expect(change.moved == "10.66.0.30")
        #expect(!change.isChanging)
    }

    @Test func aTakenAddressNamesThePeerOnTheField() async {
        gateway.set {
            $0.addressReply = { host in .with { $0.error = Device.taken(host, by: "desk-01") } }
        }
        let change = change()
        change.input = "22"

        #expect(!(await change.change()))

        #expect(change.fieldError == "10.66.0.22 is used by desk-01. Pick a free address.")
        #expect(change.error == nil)
        #expect(!change.canChange)
        change.input = "30"
        #expect(change.fieldError == nil)
        #expect(change.canChange)
    }

    @Test func otherRefusalsShowAboveTheField() async {
        gateway.set {
            $0.addressReply = { _ in
                .with { $0.error = Bundles.agentError(.busy(Groupn_Agent_V1_AgentError.Busy())) }
            }
        }
        let change = change()
        change.input = "30"

        #expect(!(await change.change()))

        #expect(change.error == "GrouPN is busy with another change. Try again in a moment.")
        #expect(change.fieldError == nil)
        #expect(change.canChange)
    }

    @Test func aLostAnswerSaysTheChangeMayHaveHappened() async {
        gateway.set {
            $0.addressReply = { _ throws(AgentCallError) in throw .unavailable("late") }
        }
        let change = change()
        change.input = "30"

        #expect(!(await change.change()))

        #expect(
            change.error
                == "GrouPN can't tell whether the address changed. Check My address on Status."
        )
    }

    @Test func nothingIsSentTwiceWhileAChangeIsInFlight() async {
        let answer = Gate<Groupn_Agent_V1_RequestAddressResponse>()
        gateway.set { $0.addressReply = { _ in await answer.wait() } }
        let change = change()
        change.input = "30"

        let first = Task { await change.change() }
        await waitUntil { change.isChanging }
        #expect(!change.canChange)
        #expect(!change.canEdit)
        #expect(!(await change.change()))

        answer.open(.with { $0.lease = Device.lease(30) })
        #expect(await first.value)
        #expect(gateway.addressesRequested == [30])
    }
}
