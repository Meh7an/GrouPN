import AgentContract
import Foundation
import GrouPNCore
import Testing

/// The apps a Mac lists, and what Browse… picks.
@MainActor
final class FakeAppCatalog: AppCatalog {
    var apps = [
        AppInfo(id: "org.mozilla.firefox", name: "Firefox", path: "/Applications/Firefox.app", isRunning: true),
        AppInfo(id: "com.apple.Safari", name: "Safari", path: "/Applications/Safari.app"),
        AppInfo(id: "com.microsoft.VSCode", name: "Visual Studio Code", path: "/Applications/Visual Studio Code.app"),
        AppInfo(id: "com.hnc.Discord", name: "Discord", path: "/Applications/Discord.app"),
    ]
    var browsed: AppInfo?

    func list() async -> [AppInfo] { apps }

    func find(_ id: String) -> AppInfo? {
        apps.first { $0.id == id || $0.path == id }
    }

    func browse() async -> AppInfo? { browsed }
}

@MainActor
struct AppRuleTests {
    let gateway = FakeGateway()
    let catalog = FakeAppCatalog()

    init() {
        gateway.set {
            $0.rules.always.insert(SampleRules.app("org.mozilla.firefox"), at: 0)
            $0.rules.never.append(SampleRules.app("/Users/mehran/bin/steam"))
        }
    }

    func model(_ enforcement: AppEnforcement = .bestEffort, blocked: [String] = []) async -> RulesModel {
        let model = RulesModel(gateway: gateway, picker: FakePicker(), saver: FakeSaver(), apps: catalog)
        var status = Statuses.connected(always: 4, never: 3)
        status.appRules = .with {
            $0.stored = 2
            $0.active = 2
            $0.enforcement = enforcement
            $0.notEnforceable = blocked
        }
        model.apply(status)
        await model.load()
        return model
    }

    @Test func appRulesLeadTheListWithNameAndWhereTheAppIs() async {
        let rows = await model().rows

        #expect(rows.prefix(2).map(\.title) == ["Firefox", "steam"])
        #expect(rows[0].isApp && !rows[0].isAddress)
        #expect(rows[0].detail == "App · /Applications/Firefox.app")
        #expect(rows[0].appPath == "/Applications/Firefox.app")
        #expect(rows[0].value == "app:org.mozilla.firefox")
        #expect(rows[0].accessibleName == "Always via VPN, Firefox, App · /Applications/Firefox.app")
        #expect(rows[0].removeLabel == "Remove Firefox")
        #expect(rows[1].detail == "App · not found on this Mac")
        #expect(rows[1].appPath == nil)
    }

    @Test func theAppsFilterShowsOnlyAppRules() async {
        let model = await model()

        #expect(RuleFilter.allCases.map(model.label(of:)) == ["All · 7", "Always · 4", "Never · 3", "Apps · 2"])
        model.filter = .apps
        #expect(model.rows.map(\.title) == ["Firefox", "steam"])
    }

    @Test func theNoteFollowsHowFarThisMacAppliesAppRules() async {
        let bestEffort = await model(.bestEffort)
        #expect(bestEffort.appNote?.hasPrefix("App rules are best-effort on macOS.") == true)
        #expect(bestEffort.appNote?.contains("Safari") == true)
        #expect(!bestEffort.isAppNoteWarning)

        let notYet = await model(.notYet)
        #expect(notYet.appNote == "App rules are saved, but this device does not apply them yet.")
        #expect(notYet.isAppNoteWarning)

        let exact = await model(.exact)
        #expect(exact.appNote == nil)

        gateway.set { $0.rules = SampleRules.lists() }
        let none = await model(.bestEffort)
        #expect(none.appNote == nil)
    }

    @Test func aRuleTheAgentCanNeverApplyIsMarked() async {
        gateway.set { $0.rules.always.append(SampleRules.app("com.apple.Safari")) }
        let rows = await model(blocked: ["com.apple.Safari"]).rows

        let safari = rows.first { $0.title == "Safari" }
        #expect(safari?.isNotEnforceable == true)
        #expect(safari?.detail == "App · /Applications/Safari.app · Rules can't be applied to this app on this Mac")
        #expect(rows[0].isNotEnforceable == false)
    }

    @Test func thePickerListsSearchesAndSaysWhenNothingMatches() async {
        let rules = await model()
        let picker = rules.makeAppPicker()
        await picker.load()

        #expect(picker.shown.map(\.name) == ["Discord", "Firefox", "Safari", "Visual Studio Code"])
        #expect(picker.line(picker.shown[0]) == "/Applications/Discord.app")
        #expect(picker.line(picker.shown[1]) == "In Always via VPN")
        #expect(picker.line(picker.shown[2]) == "Rules can't be applied to Safari on this Mac")
        #expect(picker.isTaken(picker.shown[1]))
        #expect(picker.hint == "Choose an app from the list, or browse for it.")

        picker.query = "STUDIO"
        #expect(picker.shown.map(\.name) == ["Visual Studio Code"])
        picker.query = "applications/disc"
        #expect(picker.shown.map(\.name) == ["Discord"])
        picker.query = "torrent"
        #expect(picker.isNoMatch)
        #expect(picker.noMatchText == "No app matches \"torrent\"")
    }

    @Test func aRunningAppSaysSo() async {
        catalog.apps[0].id = "org.mozilla.firefox.nightly"
        let picker = await model().makeAppPicker()
        await picker.load()

        let firefox = picker.shown.first { $0.name == "Firefox" }
        #expect(firefox.map(picker.line) == "Running · /Applications/Firefox.app")
    }

    @Test func anAppAlreadyInAListOrNothingChosenCannotBeAdded() async {
        let rules = await model()
        let picker = rules.makeAppPicker()
        await picker.load()

        #expect(!picker.canAdd)
        #expect(picker.addLabel == "Add Rule")
        picker.chosen = picker.shown.first { $0.name == "Firefox" }
        #expect(!picker.canAdd)
        #expect(await !rules.addApp(picker))
        #expect(gateway.ruleChanges.isEmpty)
    }

    @Test func aChosenAppIsAddedByItsBundleIdToTheListChosen() async {
        let rules = await model()
        rules.filter = .never
        let picker = rules.makeAppPicker()
        await picker.load()
        #expect(picker.list == .never)

        picker.chosen = picker.shown.first { $0.name == "Discord" }
        picker.list = .always
        #expect(picker.addLabel == "Add Discord")
        #expect(await rules.addApp(picker))

        #expect(gateway.ruleChanges == ["add always app:com.hnc.Discord"])
        rules.filter = .apps
        #expect(rules.rows.map(\.title) == ["Firefox", "Discord", "steam"])
    }

    @Test func browsingAddsAProgramByItsPath() async {
        catalog.browsed = AppInfo(id: "/usr/local/bin/aria2c", name: "aria2c", path: "/usr/local/bin/aria2c")
        let rules = await model()
        let picker = rules.makeAppPicker()
        await picker.load()
        picker.query = "firefox"

        #expect(await picker.browse() == "aria2c chosen")

        #expect(picker.chosen?.id == "/usr/local/bin/aria2c")
        #expect(picker.query.isEmpty)
        #expect(picker.shown.first?.name == "aria2c")
        #expect(picker.hint == nil)
        #expect(await rules.addApp(picker))
        #expect(gateway.ruleChanges == ["add always app:/usr/local/bin/aria2c"])
    }

    @Test func browsingAnAppAlreadyInAListSaysWhyItCannotBeAdded() async {
        catalog.browsed = AppInfo(id: "org.mozilla.firefox", name: "Firefox", path: "/Applications/Firefox.app")
        let picker = await model().makeAppPicker()
        await picker.load()

        let said = await picker.browse()

        #expect(picker.chosen?.isRunning == true)
        #expect(picker.shown.count == 4)
        #expect(!picker.canAdd)
        #expect(picker.list == .always)
        #expect(said == "Firefox is already in Always via VPN.")
        picker.list = .never
        #expect(
            picker.hint
                == "Firefox is already in Always via VPN. A rule can be in one list only: edit it there, or remove it first."
        )
    }

    @Test func aMacWithNoAppsFoundSaysSoAfterLoading() async {
        catalog.apps = []
        let picker = await model().makeAppPicker()
        #expect(!picker.isNoneFound)

        await picker.load()

        #expect(picker.isNoneFound)
        #expect(!picker.isNoMatch)
    }

    @Test func aRefusedAddKeepsTheSheetOpenWithWhy() async {
        let rules = await model()
        let picker = rules.makeAppPicker()
        await picker.load()
        picker.chosen = picker.shown.first { $0.name == "Discord" }
        gateway.set { $0.ruleRefusal = Bundles.agentError(.busy(.init())) }

        #expect(await !rules.addApp(picker))
        #expect(picker.saveError == "GrouPN is busy with another change. Try again in a moment.")
        #expect(!picker.isSaving)
    }
}
