import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct LocalServicesTests {
    let gateway = FakeGateway()

    func loaded() async -> LocalServicesModel {
        let model = LocalServicesModel(gateway: gateway)
        await model.load()
        return model
    }

    nonisolated static func invalid(_ message: String) -> ResponseError {
        .with { $0.server.invalid.message = message }
    }

    @Test func thePageShowsEachServiceWithTheDesignsLine() async {
        let model = LocalServicesModel(gateway: gateway)
        #expect(model.linkLabel == "This device's services")
        #expect(!model.canEdit)

        await model.load()

        #expect(model.linkLabel == "This device's services · 1 announced")
        #expect(model.rows.count == 2)
        #expect(model.rows[0].name == "Game server")
        #expect(model.rows[0].detail == "UDP 27015 · Announced to peers")
        #expect(model.rows[1].detail == "TCP 631 · Not announced")
        #expect(model.rows[0].switchName == "Announce Game server to peers")
        #expect(model.rows[1].accessibleName == "Printer settings page, TCP 631, Not announced")
        #expect(model.canEdit)
        #expect(model.hasRows)
        #expect(!model.isEmpty)
    }

    @Test func anEmptyListShowsTheEmptyText() async {
        gateway.set {
            $0.localReply = { .with { $0.services = Groupn_Agent_V1_LocalServiceList() } }
        }

        let model = await loaded()

        #expect(model.isEmpty)
        #expect(!model.hasRows)
        #expect(model.linkLabel == "This device's services · 0 announced")
    }

    @Test func aFailedFirstReadOffersTryAgain() async {
        gateway.set { $0.localReply = { () throws(AgentCallError) in throw .unavailable("") } }

        let model = await loaded()

        #expect(model.isLoadFailed)
        #expect(model.error == "Can't reach the GrouPN service.")
        #expect(!model.canEdit)

        gateway.set { $0.localReply = { .with { $0.services = Device.sample() } } }
        await model.load()
        #expect(!model.isLoadFailed)
        #expect(model.error == nil)
    }

    @Test func aSwitchSendsTheWholeListWithThatServiceChanged() async {
        let model = await loaded()

        await model.setAnnounced(model.rows[1], true)

        #expect(gateway.localSaves.count == 1)
        let sent = gateway.localSaves[0]
        #expect(sent.count == 2)
        #expect(sent[0].announced)
        #expect(sent[1].announced)
        #expect(model.linkLabel == "This device's services · 2 announced")
        #expect(model.rows[1].detail == "TCP 631 · Announced to peers")
    }

    @Test func aSwitchSetToItsOwnValueSendsNothing() async {
        let model = await loaded()

        await model.setAnnounced(model.rows[0], true)

        #expect(gateway.localSaves.isEmpty)
    }

    @Test func aRefusedSwitchGoesBackAndSaysWhy() async {
        gateway.set {
            $0.setLocalReply = { _ in
                .with {
                    $0.error = Bundles.agentError(
                        .agentFailure(Groupn_Agent_V1_AgentError.AgentFailure())
                    )
                }
            }
        }
        let model = await loaded()
        let shown = model.rowsShown

        await model.setAnnounced(model.rows[1], true)

        #expect(model.error == "The GrouPN service ran into a problem. Try again.")
        #expect(!model.rows[1].announced)
        // The rows are drawn again after the refusal, so a moved switch goes back.
        #expect(model.rowsShown == shown + 1)
        #expect(model.canEdit)
    }

    @Test func removeSendsTheListWithoutThatService() async {
        let model = await loaded()

        await model.remove(model.rows[0])

        #expect(gateway.localSaves.count == 1)
        #expect(gateway.localSaves[0].map(\.service.name) == ["Printer settings page"])
        #expect(model.rows.count == 1)
        #expect(model.linkLabel == "This device's services · 0 announced")
    }

    @Test func oneChangeAtATime() async {
        let answer = Gate<Groupn_Agent_V1_SetLocalServicesResponse>()
        gateway.set { $0.setLocalReply = { _ in await answer.wait() } }
        let model = await loaded()
        let rows = model.rows

        let first = Task { await model.setAnnounced(rows[1], true) }
        await waitUntil { model.isBusy }
        #expect(!model.canEdit)
        await model.setAnnounced(rows[0], false)

        answer.open(.with { $0.services = Device.sample() })
        await first.value
        #expect(gateway.localSaves.count == 1)
        #expect(model.canEdit)
    }

    @Test func aNewServiceIsAnnouncedAndAddedAtTheEnd() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)
        #expect(editor.title == "Add a Service")
        #expect(editor.saveLabel == "Add")
        #expect(!editor.canSave)

        editor.name = "  File share "
        editor.port = "445"

        #expect(editor.canSave)
        #expect(await model.saveEditor(editor, nil))
        let added = gateway.localSaves[0][2]
        #expect(added.service.name == "File share")
        #expect(added.service.transport == .tcp)
        #expect(added.service.port == 445)
        #expect(added.announced)
        #expect(model.rows.count == 3)
    }

    @Test func editingKeepsTheAnnounceSwitchAndThePlace() async {
        let model = await loaded()
        let editor = model.makeEditor(model.rows[1])
        #expect(editor.title == "Edit Printer settings page")
        #expect(editor.saveLabel == "Save")
        #expect(editor.port == "631")
        #expect(editor.canSave)

        editor.name = "Printer"
        editor.transport = .udp
        #expect(await model.saveEditor(editor, model.rows[1]))

        let sent = gateway.localSaves[0]
        #expect(sent[0].service.name == "Game server")
        #expect(sent[1].service.name == "Printer")
        #expect(sent[1].service.transport == .udp)
        #expect(!sent[1].announced)
    }

    @Test func fieldsWritingBackTheirEmptyTextShowNoErrorUntilSomethingIsTyped() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)

        editor.name = ""
        editor.port = ""
        #expect(editor.nameError == nil)
        #expect(editor.portError == nil)

        editor.name = "x"
        editor.name = ""
        #expect(editor.nameError == "Enter a name.")
    }

    @Test func theEditorChecksFieldsAsTheAgentDoes() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)
        #expect(editor.nameError == nil)
        #expect(editor.portError == nil)

        editor.name = "   "
        #expect(editor.nameError == "Enter a name.")
        editor.name = String(repeating: "x", count: LocalServiceEditor.maxNameLength + 1)
        #expect(editor.nameError == "Use at most 64 characters.")
        editor.name = "Tab\there"
        #expect(editor.nameError == "The name can't hold tabs or line breaks.")
        editor.name = "Game"
        #expect(editor.nameError == nil)

        for port in ["0", "65536", "80a", "-1"] {
            editor.port = port
            #expect(editor.portError == "Enter a port from 1 to 65535.", "\(port)")
            #expect(!editor.canSave, "\(port)")
        }

        editor.port = "27015"
        #expect(editor.portError == nil)
        editor.transport = .udp
        #expect(editor.portError == "UDP 27015 is already on this list.")
        #expect(!editor.canSave)
        #expect(!(await model.saveEditor(editor, nil)))
        #expect(gateway.localSaves.isEmpty)
    }

    @Test func aServiceEditedInPlaceDoesNotClashWithItself() async {
        let model = await loaded()
        let editor = model.makeEditor(model.rows[0])

        editor.name = "Game server (new)"

        #expect(editor.portError == nil)
        #expect(editor.canSave)
    }

    @Test func aRefusedSaveKeepsTheSheetOpenWithTheReason() async {
        gateway.set {
            let refusal = Self.invalid("port 445 is listed twice")
            $0.setLocalReply = { _ in .with { $0.error = refusal } }
        }
        let model = await loaded()
        let editor = model.makeEditor(nil)
        editor.name = "File share"
        editor.port = "445"

        #expect(!(await model.saveEditor(editor, nil)))

        #expect(editor.saveError == "The server refused this: port 445 is listed twice")
        #expect(!editor.isSaving)
        #expect(model.rows.count == 2)
    }

    @Test func aFullListTurnsAddOff() async {
        let full = Groupn_Agent_V1_LocalServiceList.with {
            $0.services = (1...UInt32(LocalServicesModel.maxServices)).map {
                Device.service("Service \($0)", .tcp, $0, on: false)
            }
        }
        gateway.set { $0.localReply = { .with { $0.services = full } } }

        let model = await loaded()

        #expect(model.isFull)
        #expect(!model.canAdd)
        #expect(model.canEdit)
    }
}
