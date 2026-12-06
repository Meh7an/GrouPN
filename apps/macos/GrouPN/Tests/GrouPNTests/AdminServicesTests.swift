import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct AdminServicesTests {
    let fixture = AdminFixture()

    var gateway: FakeGateway { fixture.gateway }

    func onServices(of peer: String) async -> AdminModel {
        let admin = await fixture.unlockedAdmin()
        await admin.openSection(.services)
        if let row = admin.services.rows.first(where: { $0.name == peer }) {
            admin.openPeerServices(row)
        }
        return admin
    }

    @Test func theListShowsEveryPeerWithItsServiceCount() async {
        let admin = await fixture.unlockedAdmin()
        await admin.openSection(.services)

        #expect(admin.title == "Admin · Services")
        let services = admin.services
        let nas = services.rows.first { $0.name == "nas-04" }
        #expect(nas?.detail == "10.66.0.24 · 3 services")
        #expect(nas?.kindSuffix == " · Node")
        #expect(nas?.accessibleName == "nas-04, Node, 10.66.0.24 · 3 services")
        let phone = services.rows.first { $0.name == "phone-05" }
        #expect(phone?.detail == "10.66.0.26 · 0 services")
        #expect(
            services.rows.map(\.name)
                == ["laptop-07", "desk-01", "laptop-02", "nas-04", "phone-03", "phone-05"],
            "by address"
        )
    }

    @Test func editingAServiceSignsThePeersWholeList() async {
        let admin = await onServices(of: "nas-04")
        let services = admin.services
        #expect(admin.section == .peerServices)
        #expect(admin.title == "Admin · Services of nas-04")
        #expect(services.serviceRows.count == 3)
        let reads = gateway.serviceReads

        let photos = services.serviceRows[1]
        let editor = services.makeEditor(photos)
        #expect(editor.name == "Photos web app")
        editor.port = "8081"
        #expect(await services.saveEditor(editor, photos))

        guard case .setPeerServices(let sent)? = gateway.challenges.last?.action else {
            Issue.record("no SetPeerServices was signed")
            return
        }
        #expect(sent.name == "nas-04")
        #expect(sent.services.map(\.port) == [445, 8081, 8096])
        #expect(services.notice == "Changed the services of nas-04")
        #expect(gateway.serviceReads == reads + 1, "the lists are read again")
    }

    @Test func addAndRemoveSendTheListWithAndWithoutTheService() async {
        let admin = await onServices(of: "desk-01")
        let services = admin.services

        let editor = services.makeEditor(nil)
        editor.name = "Web"
        editor.port = "22"
        #expect(!editor.isValid, "TCP 22 is on desk-01's list already")
        #expect(editor.portError?.contains("TCP 22") == true)
        editor.port = "8080"
        #expect(await services.saveEditor(editor, nil))
        #expect(gateway.challenges.last?.setPeerServices.services.count == 3)

        await services.remove(services.serviceRows[0])
        let left = gateway.challenges.last?.setPeerServices.services ?? []
        #expect(left.count == 1)
        #expect(left.first?.name == "SSH")
    }

    @Test func aRefusalKeepsTheSheetOpenWithTheReason() async {
        let admin = await onServices(of: "nas-04")
        let services = admin.services
        gateway.set {
            $0.challengeReply = { _, _ in
                .with { $0.error = Admins.refused(.with { $0.peerNotFound.name = "nas-04" }) }
            }
        }
        let editor = services.makeEditor(services.serviceRows[0])
        editor.name = "Files"

        #expect(!(await services.saveEditor(editor, services.serviceRows[0])))
        #expect(editor.saveError == "nas-04 is no longer on the server's peers list.")
        #expect(!editor.isSaving)
        #expect(services.notice == nil)
    }

    @Test func aNodesListSaysItsOwnAppMayReplaceIt() async {
        let admin = await onServices(of: "desk-01")
        #expect(admin.services.nodeNote?.contains("If desk-01 runs GrouPN") == true)

        #expect(admin.back())
        #expect(admin.section == .services)
        if let phone = admin.services.rows.first(where: { $0.name == "phone-05" }) {
            admin.openPeerServices(phone)
        }
        #expect(admin.services.nodeNote == nil, "a phone runs no app that announces")
        #expect(admin.services.isEmpty)
        #expect(admin.services.emptyText == "phone-05 announces no services.")

        #expect(admin.back())
        #expect(admin.back())
        #expect(admin.section == .hub)
    }

    @Test func aChangeAfterTheUnlockExpiredSendsNothing() async {
        let admin = await onServices(of: "nas-04")
        let asked = gateway.challenges.count
        fixture.time.now += AdminSession.unlockLifetime
        let editor = admin.services.makeEditor(admin.services.serviceRows[0])
        editor.name = "Files"

        #expect(!(await admin.services.saveEditor(editor, admin.services.serviceRows[0])))
        #expect(gateway.challenges.count == asked)
        #expect(admin.section == .unlock)
    }
}
