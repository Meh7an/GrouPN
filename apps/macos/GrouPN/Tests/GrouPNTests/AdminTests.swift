import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Testing

@MainActor
struct AdminTests {
    let fixture = AdminFixture()

    var gateway: FakeGateway { fixture.gateway }
    var agent: FakeSshAgent { fixture.agent }
    var saver: FakeSaver { fixture.saver }

    static let needsConnection =
        "Admin needs the VPN connected in LAN or Full, since the server answers only through the VPN."
    static let lockedExpired = "Admin locked after 15 minutes. Unlock it again to go on."
    static let keyNotAdmin =
        "The server didn't accept this key. Choose a key on the admin list, or ask an admin to add yours."

    func connectedIn(_ profile: Profile) -> AgentStatus {
        Statuses.selecting(Statuses.connected(), profile, .reality)
    }

    @Test func adminNeedsTheVpnUpInLanOrFull() async {
        let admin = fixture.newAdmin()
        admin.apply(Statuses.off())
        await admin.open()
        #expect(admin.section == .unavailable)
        #expect(admin.unavailableBody == Self.needsConnection)

        admin.apply(connectedIn(.internet))
        #expect(admin.section == .unavailable)
        #expect(
            admin.unavailableBody
                == "Admin needs the LAN, which the Internet profile turns off. Switch to LAN or Full."
        )
        #expect(gateway.challenges.isEmpty)
    }

    @Test func openingListsTheAgentsKeysAndPicksTheFirst() async {
        let admin = fixture.newAdmin()
        admin.apply(Statuses.connected())
        await admin.open()

        #expect(admin.section == .unlock)
        #expect(admin.title == "Unlock Admin")
        #expect(admin.keys.count == 2)
        #expect(admin.selectedKey?.key == FakeSshAgent.ed25519)
        #expect(admin.keys[0].title == "you@laptop-07 · ed25519")
        #expect(admin.keys[1].title == "Security key · sk-ed25519")
        #expect(admin.keys[1].detail.contains("Touch the key"))
        #expect(admin.canUnlock)
    }

    @Test func noAgentShowsHowToStartOne() async {
        agent.set { $0.unavailable = true }
        let admin = fixture.newAdmin()
        admin.apply(Statuses.connected())
        await admin.open()

        #expect(admin.hasNoKeys)
        #expect(admin.noKeysText.hasPrefix("No SSH agent answered."))
        #expect(!admin.canUnlock)
    }

    @Test func anAgentWithOnlyOtherKeysSaysWhatIsNeeded() async {
        agent.set {
            $0.keys = []
            $0.others = 2
        }
        let admin = fixture.newAdmin()
        admin.apply(Statuses.connected())
        await admin.open()

        #expect(admin.hasNoKeys)
        #expect(
            admin.noKeysText
                == "Your SSH agent has 2 keys, but GrouPN needs an ed25519 key or a security key."
        )

        agent.set { $0.others = 0 }
        await admin.loadKeys()
        #expect(admin.noKeysText.hasPrefix("No keys found?"))
    }

    @Test func unlockSignsTheServersTextAndOpensTheHub() async {
        let admin = await fixture.unlockedAdmin()

        guard case .unlock? = gateway.challenges.first?.action else {
            Issue.record("the first challenge is not Unlock")
            return
        }
        let expected = SshSignature.signedData(
            namespace: SshSignature.adminNamespace,
            message: "GrouPN admin challenge v1\nnonce: \(gateway.runs[0].nonce)\n"
        )
        #expect(agent.signed.first == expected)
        #expect(gateway.runs[0].signature.hasPrefix("-----BEGIN SSH SIGNATURE-----\n"))
        #expect(admin.session.isUnlocked)
        #expect(admin.section == .hub)
        #expect(admin.unlockedAs.contains("you@laptop-07"))
        await waitUntil { admin.peers.rows.count == 6 }
        #expect(admin.peers.hubDetail == "Add, re-address or revoke · 6 peers")
    }

    @Test func aKeyOffTheAdminListStaysLockedWithTheReason() async {
        gateway.set {
            $0.runReply = { _ in .with { $0.error = Admins.keyNotAdmin() } }
        }
        let admin = fixture.newAdmin()
        admin.apply(Statuses.connected())
        await admin.open()

        await admin.unlock()

        #expect(admin.section == .unlock)
        #expect(!admin.session.isUnlocked)
        #expect(admin.unlockError == Self.keyNotAdmin)
    }

    @Test func aSignatureTheAgentRefusesSendsNothing() async {
        agent.set { $0.refuses = true }
        let admin = fixture.newAdmin()
        admin.apply(Statuses.connected())
        await admin.open()

        await admin.unlock()

        #expect(admin.unlockError?.hasPrefix("Your SSH agent didn't sign the change") == true)
        #expect(gateway.runs.isEmpty)
    }

    @Test func adminLocksAfter15MinutesAndWhenTheVpnLeavesLan() async {
        let admin = await fixture.unlockedAdmin()
        fixture.time.now += AdminSession.unlockLifetime

        let result = await admin.session.run(.with { $0.revokePeer.name = "laptop-02" })

        #expect(!result.succeeded)
        #expect(admin.section == .unlock)
        #expect(admin.unlockError == Self.lockedExpired)
        #expect(gateway.challenges.count == 1, "only the Unlock was asked for")

        let later = AdminFixture()
        let again = await later.unlockedAdmin()
        again.apply(connectedIn(.internet))
        #expect(again.section == .unavailable)
        later.time.now += AdminSession.reconnectGrace + 1
        again.apply(Statuses.connected())
        await waitUntil { again.section == .unlock }
        #expect(!again.session.isUnlocked)
        #expect(
            again.unlockError
                == "Admin locked when the VPN left LAN or Full. Unlock it again to go on."
        )
    }

    @Test func adminBackWithinTheGraceStaysUnlocked() async {
        let admin = await fixture.unlockedAdmin()
        admin.apply(connectedIn(.internet))
        #expect(admin.section == .unavailable)
        fixture.time.now += AdminSession.reconnectGrace

        admin.apply(Statuses.connected())

        await waitUntil { admin.section == .hub }
        #expect(admin.session.isUnlocked)
        #expect(admin.unlockError == nil)
    }

    @Test func addingAPeerSignsItAndOffersItsBundle() async {
        let admin = await fixture.unlockedAdmin()
        let peers = admin.peers
        let form = peers.newAddForm()
        await peers.prepare(form)
        #expect(form.error == nil)
        #expect(form.host.input == "2")
        form.name = "test-01"
        form.host.input = "30"
        form.subnets = "192.168.60.0/24"

        #expect(await peers.add(form))

        let added = gateway.challenges.last?.addPeer.peer
        #expect(added?.name == "test-01")
        #expect(added?.kind == .node)
        #expect(added?.host.number == 30)
        #expect(added?.subnets == ["192.168.60.0/24"])
        #expect(peers.added == "test-01")
        #expect(peers.addedNotice == "Added test-01. Save its bundle and send it to the device.")

        await peers.saveBundle("test-01")
        #expect(saver.saves.first?.name == "test-01.groupn")
        #expect(peers.added == nil)
        #expect(peers.notice == "Saved the bundle for test-01")
    }

    @Test func aTakenNameOrAddressShowsOnItsField() async {
        let admin = await fixture.unlockedAdmin()
        let peers = admin.peers
        await peers.load()
        let form = peers.newAddForm()
        form.name = "desk-01"
        form.host.input = "40"
        gateway.set {
            $0.challengeReply = { _, _ in
                .with { $0.error = Admins.refused(.with { $0.nameTaken.name = "desk-01" }) }
            }
        }

        #expect(!(await peers.add(form)))
        #expect(form.nameError == "desk-01 is already a peer. Pick another name.")

        form.name = "test-01"
        form.host.input = "22"
        gateway.set {
            $0.challengeReply = { _, _ in .with { $0.error = Device.taken(22, by: "desk-01") } }
        }
        #expect(!(await peers.add(form)))
        #expect(form.host.error?.contains("desk-01") == true)
        #expect(form.error == nil)
    }

    @Test func revokeAndMoveAreSignedAndReadTheListAgain() async {
        let admin = await fixture.unlockedAdmin()
        let peers = admin.peers
        await peers.load()
        let reads = gateway.peerReads
        guard let laptop = peers.rows.first(where: { $0.name == "laptop-02" }),
            let nas = peers.rows.first(where: { $0.name == "nas-04" })
        else {
            Issue.record("the sample peers are missing")
            return
        }
        #expect(nas.detail == "10.66.0.24 · 192.168.50.0/24")
        #expect(laptop.revokeTitle == "Revoke laptop-02?")

        await peers.revoke(laptop)
        #expect(gateway.challenges.last?.revokePeer.name == "laptop-02")
        #expect(peers.notice == "Revoked laptop-02")
        #expect(gateway.peerReads == reads + 1)

        let field = peers.newMoveField(nas)
        field.input = "24"
        #expect(field.error == "The peer is at this address already.")
        field.input = "31"
        #expect(await peers.move(nas, to: field))
        #expect(gateway.challenges.last?.readdressPeer.host.number == 31)
        #expect(peers.notice == "Moved nas-04 to 10.66.0.31")
    }

    @Test func aGroupnPhonesCodeIsShownAndNeverSaved() async {
        let admin = await fixture.unlockedAdmin()
        gateway.set {
            $0.runReply = { action in
                if case .exportBundle? = action.action {
                    return .with {
                        $0.outcome = .with {
                            $0.bundleExported.qr = .with {
                                $0.size = 2
                                $0.modules = Data([1, 0, 0, 1])
                            }
                        }
                    }
                }
                return .with { $0.outcome = Admins.outcome(action) }
            }
        }

        let showing = Task { await admin.peers.showCode("phone-06") }
        while admin.peers.code == nil && !showing.isCancelled {
            await Task.yield()
        }

        let code = admin.peers.code
        #expect(code?.title == "Scan this code on phone-06")
        #expect(code?.isDark(row: 1, column: 1) == true)
        #expect(code?.isDark(row: 0, column: 1) == false)
        #expect(saver.saves.isEmpty && saver.folderSaves.isEmpty)
        admin.peers.hideCode()
        #expect(admin.peers.code == nil)
        showing.cancel()
    }

    @Test func aPhonesProfilesGoIntoAFolderAndNeverOverAFile() async {
        let admin = await fixture.unlockedAdmin()
        gateway.set {
            $0.runReply = { action in
                if case .exportBundle(let export)? = action.action {
                    return .with { $0.outcome = Admins.phoneBundle(export.name) }
                }
                return .with { $0.outcome = Admins.outcome(action) }
            }
        }
        saver.result = .exists

        await admin.peers.saveBundle("phone-05")

        #expect(saver.saves.isEmpty)
        #expect(saver.folderSaves.first?.map(\.name) == [
            "phone-05-lan.json", "phone-05-internet.json", "phone-05-full.json",
        ])
        #expect(
            admin.peers.notice
                == "A file with that name is there already. Pick another folder; bundles never replace a file."
        )
        #expect(gateway.challenges.last?.exportBundle.name == "phone-05")
    }

    @Test func theAuditLogLocksAdminWhenTheServerSaysAdminIsNeeded() async {
        let admin = await fixture.unlockedAdmin()
        gateway.set {
            $0.auditReply = {
                .with {
                    $0.error = Admins.refused(.with { $0.adminOnly = ApiError.AdminOnly() })
                }
            }
        }

        await admin.openSection(.auditLog)

        #expect(admin.audit.error == Self.lockedExpired)
        #expect(!admin.session.isUnlocked)
        #expect(admin.section == .unlock)
    }

    @Test func backGoesFromAnAreaToTheHubAndCommandRReadsAgain() async {
        let admin = await fixture.unlockedAdmin()
        await admin.openSection(.peers)
        #expect(admin.title == "Admin · Peers")
        let reads = gateway.peerReads

        await admin.refresh()
        #expect(gateway.peerReads == reads + 1)

        #expect(admin.back())
        #expect(admin.section == .hub)
        #expect(!admin.back(), "the hub's Back leaves the page")

        admin.lock()
        #expect(admin.section == .unlock)
        #expect(admin.unlockError == nil, "the Lock button gives no reason")
    }

    @Test func namesAndSubnetsAreCheckedBeforeAnythingIsSent() {
        #expect(AddPeerForm.checkName("desk-02") == nil)
        #expect(AddPeerForm.checkName("Desk-02") != nil)
        #expect(AddPeerForm.checkName("-desk") != nil)
        #expect(AddPeerForm.checkName(String(repeating: "a", count: 64)) != nil)

        #expect(subnetsError("192.168.50.0/24, 10.1.0.0/16") == nil)
        #expect(subnetsError("192.168.50.1/24") != nil, "host bits set")
        #expect(subnetsError("192.168.050.0/24") != nil, "a leading zero")
        #expect(subnetsError("192.168.50.0/024") != nil, "a leading zero")
        #expect(subnetsError("192.168.50.0/33") != nil, "too long a prefix")
        #expect(subnetsError("10.66.0.0/16") != nil, "holds the overlay")
        #expect(subnetsError("10.0.0.0/8") != nil, "holds the overlay")
        #expect(subnetsError("192.168.50.0/24, 192.168.50.0/24") != nil)
        #expect(AddPeerForm.splitSubnets("a, b;c  d") == ["a", "b", "c", "d"])
    }

    @Test func subnetsAreCheckedAgainstTheHubsOwnNetwork() {
        #expect(subnetsError("10.67.0.0/24", prefix: "10.66.0.") == nil)
        #expect(subnetsError("10.67.0.0/24", prefix: "10.67.0.") != nil)
        #expect(subnetsError("10.66.0.0/24", prefix: "10.67.0.") == nil)
    }

    private func subnetsError(_ subnets: String, prefix: String = "10.66.0.") -> String? {
        let form = AddPeerForm(prefix: prefix)
        form.subnets = subnets
        return form.subnetsError
    }

    @Test func aPhonesSubnetsAreIgnored() {
        let form = AddPeerForm(prefix: "10.66.0.")
        form.subnets = "not a subnet"
        #expect(form.subnetsError != nil)
        form.kind = .app
        form.name = "phone-06"
        form.host.input = "40"

        #expect(form.canAdd, "a phone's subnets are ignored")
        #expect(form.toPeer()?.subnets.isEmpty == true)
        #expect(form.toPeer()?.kind == .app)
    }

    @Test func auditLinesReadAsTheDesignShowsThem() {
        let clock = FixedTime.clock
        let revoked = AuditEntry.with {
            $0.at = SampleLan.at(9, 12)
            $0.action.revokePeer.name = "laptop-02"
            $0.signer.comment = "you@laptop-07"
            $0.signer.fingerprint = "SHA256:x"
            $0.outcome.done = Groupn_Agent_V1_Done()
        }
        let row = AuditText.row(revoked, id: 0, clock: clock)
        #expect(row.title == "Revoked laptop-02")
        #expect(row.detail.hasPrefix("Today "))
        #expect(row.detail.hasSuffix(" · signed by you@laptop-07 · done"))
        #expect(!row.isRefused)

        let refused = AuditEntry.with {
            $0.at = Google_Protobuf_Timestamp(date: FixedTime.now.addingTimeInterval(-86_400))
            $0.action.unlock = AdminAction.Unlock()
            $0.outcome.refused.reason.keyNotAdmin = ApiError.KeyNotAdmin()
        }
        let refusedRow = AuditText.row(refused, id: 1, clock: clock)
        #expect(refusedRow.title == "Unlock refused")
        #expect(refusedRow.detail.hasPrefix("Yesterday "))
        #expect(refusedRow.detail.hasSuffix(" · key not on the admin list · refused"))
        #expect(refusedRow.isRefused)

        let moved = AdminAction.with {
            $0.readdressPeer.name = "nas-04"
            $0.readdressPeer.host = Device.host(24)
        }
        #expect(AuditText.describe(moved, done: true) == "Moved nas-04 to 10.66.0.24")
        let switched = AdminAction.with {
            $0.setPhoneApp.name = "phone-03"
            $0.setPhoneApp.groupnApp = true
        }
        #expect(AuditText.describe(switched, done: true) == "Switched phone-03 to GrouPN")
        let back = AdminAction.with { $0.setPhoneApp.name = "phone-03" }
        #expect(AuditText.describe(back, done: false) == "Switch phone-03 to the sing-box app")
        let named = AdminAction.with {
            $0.setPeerNames.name = "nas-04"
            $0.setPeerNames.names = ["bank"]
        }
        #expect(AuditText.describe(named, done: true) == "Changed the names of nas-04")
        #expect(
            AuditText.describe(nil, done: true) == "An admin change this app doesn't know")
        #expect(AuditText.when(nil, clock: clock) == "Time unknown")
    }
}
