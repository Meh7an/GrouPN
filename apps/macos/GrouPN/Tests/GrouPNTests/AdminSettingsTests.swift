import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct AdminSettingsTests {
    let fixture = AdminFixture()

    var gateway: FakeGateway { fixture.gateway }

    static let impactCdn =
        "Every node and phone gets the new site. Nodes connected over REALITY lose the server until they read it over the CDN fallback or import a new bundle; phones need new profiles."
    static let impactNoCdn =
        "Every node and phone gets the new site. The CDN fallback is off, so every node connected over REALITY loses the server until it imports a new bundle, and phones need new profiles."
    static let domainInvalid = "Enter a domain name such as www.example.org."

    func onSettings(cdn: CdnSettings?) async -> AdminModel {
        gateway.set { state in
            state.settingsReply = { .with { $0.settings = Admins.settings(cdn: cdn) } }
        }
        let admin = await fixture.unlockedAdmin()
        await admin.openSection(.settings)
        return admin
    }

    func answerRootStep(_ step: String) {
        gateway.set {
            $0.runReply = { _ in .with { $0.outcome.settingsChanged.rootStep = step } }
        }
    }

    @Test func thePageShowsTheServersCurrentValues() async {
        let admin = await onSettings(cdn: Admins.cdn())
        let settings = admin.settings

        #expect(admin.title == "Admin · Server Settings")
        #expect(settings.sni == "www.example.com")
        #expect(settings.isCdnOn)
        #expect(settings.cdnSummary == "cdn.example.com")
        #expect(settings.cdnDetail == "Port 2053 · edge 198.51.100.7")
        #expect(settings.cdnSetLabel == "Change…")
        #expect(settings.sniImpact == Self.impactCdn)
    }

    @Test func aPageWithTheCdnOffSaysSo() async {
        let settings = await onSettings(cdn: nil).settings

        #expect(!settings.isCdnOn)
        #expect(settings.cdnSummary == "Off")
        #expect(settings.cdnDetail == "")
        #expect(settings.cdnSetLabel == "Turn On…")
        #expect(settings.sniImpact == Self.impactNoCdn)
    }

    @Test func aReadAfterTheServersUnlockWindowLocksAdmin() async {
        let admin = await onSettings(cdn: nil)
        gateway.set {
            $0.settingsReply = {
                .with { $0.error = Admins.refused(.with { $0.adminOnly = ApiError.AdminOnly() }) }
            }
        }

        await admin.settings.load()

        #expect(admin.settings.error == AdminTests.lockedExpired)
        #expect(!admin.session.isUnlocked)
        #expect(admin.section == .unlock)
    }

    @Test func theSniIsCheckedThenSignedAndReadAgain() async {
        let settings = await onSettings(cdn: nil).settings
        let form = settings.newSniForm()
        #expect(form.now == "Now www.example.com.")

        form.input = "www.example.com"
        #expect(form.inputError == "The server uses this SNI already.")
        form.input = "not a domain"
        #expect(form.inputError == Self.domainInvalid)
        #expect(!form.canSave)
        form.input = "WWW.Example.org."
        #expect(form.inputError == nil)
        #expect(form.sni == "www.example.org")
        let reads = gateway.settingsReads

        #expect(await settings.changeSni(form))

        #expect(gateway.challenges.last?.setRealitySni.sni == "www.example.org")
        #expect(settings.notice == "Changed the SNI to www.example.org")
        #expect(settings.rootStep == nil)
        #expect(gateway.settingsReads == reads + 1)
    }

    @Test func turningTheCdnOnShowsTheRootStepToCopy() async {
        let admin = await onSettings(cdn: nil)
        let settings = admin.settings
        answerRootStep(Admins.onStep)
        let form = settings.newCdnForm()
        #expect(form.isNew)
        #expect(form.canPickPort)
        form.domain = "cdn.example.com"
        form.port = 8443

        #expect(await settings.setCdn(form))

        let sent = gateway.challenges.last?.setCdn.cdn
        #expect(sent?.domain == "cdn.example.com")
        #expect(sent?.originPort == 8443)
        #expect(sent?.hasEdge == false)
        #expect(settings.notice == "Turned on the CDN fallback at cdn.example.com")
        #expect(settings.rootStep == Admins.onStep)
        settings.copyRootStep()
        #expect(fixture.clipboard.text == Admins.onStep)
        settings.dismissRootStep()
        #expect(settings.rootStep == nil)
    }

    @Test func leavingThePageDropsTheRootStep() async {
        let admin = await onSettings(cdn: nil)
        answerRootStep(Admins.onStep)
        let form = admin.settings.newCdnForm()
        form.domain = "cdn.example.com"
        #expect(await admin.settings.setCdn(form))
        #expect(admin.settings.rootStep != nil)

        #expect(admin.back())
        await admin.openSection(.settings)

        #expect(admin.settings.rootStep == nil)
    }

    @Test func aRunningCdnKeepsItsPortAndAnUnchangedFormSendsNothing() async {
        let form = await onSettings(cdn: Admins.cdn()).settings.newCdnForm()

        #expect(form.isPortLocked)
        #expect(!form.canPickPort)
        #expect(form.port == 2053)
        #expect(!form.canSave, "nothing changed")

        form.edge = "1.2.3"
        #expect(form.edgeError == "Enter an IPv4 address or a domain name.")
        #expect(!form.canSave)
        form.edge = "edge.example.net"
        #expect(form.edgeError == nil)
        #expect(form.canSave)
    }

    @Test func turningTheCdnOffSendsNoSettings() async {
        let settings = await onSettings(cdn: Admins.cdn()).settings

        #expect(await settings.turnOffCdn())

        guard case .setCdn(let sent)? = gateway.challenges.last?.action else {
            Issue.record("no SetCdn was signed")
            return
        }
        #expect(!sent.hasCdn)
        #expect(settings.notice == "Turned off the CDN fallback")
    }

    @Test func aRefusedChangeShowsOnItsForm() async {
        let settings = await onSettings(cdn: Admins.cdn()).settings
        gateway.set {
            $0.challengeReply = { _, _ in
                .with {
                    $0.error = Admins.refused(.with { $0.invalid.message = "turn it off first" })
                }
            }
        }
        let form = settings.newCdnForm()
        form.domain = "cdn2.example.com"

        #expect(!(await settings.setCdn(form)))

        #expect(form.error?.contains("turn it off first") == true)
        #expect(!form.isBusy)
        #expect(settings.notice == nil)
    }

    @Test func domainNamesAndEdgesFollowTheAgentsRules() {
        #expect(DomainNames.normalize(" WWW.example.org. ") == "www.example.org")
        #expect(DomainNames.normalize("") == nil)
        #expect(DomainNames.normalize("-bad.example.com") == nil)
        #expect(DomainNames.normalize("bad..example.com") == nil)
        #expect(DomainNames.normalize("under_score.example.com") == nil)
        #expect(DomainNames.normalize("example.123") == nil, "a numeric last label")
        #expect(DomainNames.normalize(String(repeating: "a", count: 64) + ".com") == nil)
        let umlaut = String(Character(Unicode.Scalar(UInt8(0xFC))))
        #expect(DomainNames.normalize("b\(umlaut)cher.example") == nil, "only the xn-- form")

        #expect(DomainNames.normalizeHost("104.16.0.1") == "104.16.0.1")
        #expect(DomainNames.normalizeHost("104.16.0") == nil)
        #expect(DomainNames.normalizeHost("104.016.0.1") == nil)
        #expect(DomainNames.normalizeHost("edge.example.net") == "edge.example.net")
    }
}
