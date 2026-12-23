import AgentContract
import Foundation
import GrouPNCore
import Testing

@MainActor
struct RulesModelTests {
    let gateway = FakeGateway()
    let picker = FakePicker()
    let saver = FakeSaver()

    func newRules() -> RulesModel {
        RulesModel(gateway: gateway, picker: picker, saver: saver)
    }

    func loaded() async -> RulesModel {
        let model = newRules()
        await model.load()
        return model
    }

    nonisolated static func alreadyIn(_ value: String, _ list: RuleList) -> ResponseError {
        .with {
            $0.rule.alreadyInList = .with {
                $0.rule = SampleRules.parse(value)
                $0.list = list
            }
        }
    }

    @Test func theListsShowAsOneMostSpecificFirstWithTheDesignsLines() async {
        let model = await loaded()

        #expect(
            model.rows.map(\.value) == [
                "intranet.example.org",
                "media.example.com",
                "example.com",
                "198.51.100.7",
                "203.0.113.0/24",
            ]
        )
        #expect(model.rows[1].tag == "Never")
        #expect(model.rows[1].detail == "And subdomains · overrides example.com")
        #expect(model.rows[0].detail == "This domain only")
        #expect(model.rows[2].detail == "And subdomains")
        #expect(model.rows[3].detail == "One address")
        #expect(model.rows[4].detail == "Address range")
        #expect(
            model.rows[1].accessibleName
                == "Never via VPN, media.example.com, And subdomains · overrides example.com"
        )
        #expect(model.rows[1].moveLabel == "Move to Always via VPN")
        #expect(model.rows[2].removeLabel == "Remove example.com")
        #expect(model.rows[2].optionsName == "More options for example.com")
        #expect(model.label(of: .all) == "All · 5")
        #expect(model.label(of: .always) == "Always · 3")
        #expect(model.label(of: .never) == "Never · 2")
        #expect(model.hasRows)
        #expect(!model.isEmpty)
    }

    @Test func anAddressInsideARangeOfTheOtherListOverridesIt() async {
        gateway.set {
            $0.rules = .with {
                $0.always = [SampleRules.parse("10.20.0.0/16")]
                $0.never = [SampleRules.parse("10.20.30.0/24"), SampleRules.parse("10.99.0.1")]
            }
        }

        let model = await loaded()

        #expect(model.rows[0].value == "10.99.0.1")
        #expect(model.rows[0].detail == "One address")
        #expect(model.rows[1].detail == "Address range · overrides 10.20.0.0/16")
        #expect(model.rows[2].detail == "Address range")
    }

    @Test func theFilterShowsOneListAndSaysWhenItIsEmpty() async {
        gateway.set { $0.rules = .with { $0.always = [SampleRules.parse("example.com")] } }
        let model = await loaded()

        model.filter = .never

        #expect(model.rows.isEmpty)
        #expect(model.isFilteredEmpty)
        #expect(model.filteredEmptyText == "No rules in this list.")
        #expect(!model.isEmpty)

        model.filter = .apps

        #expect(model.isFilteredEmpty)
        #expect(model.filteredEmptyText == "No app rules yet.")

        model.filter = .always

        #expect(model.rows.map(\.value) == ["example.com"])
    }

    @Test func noRulesShowTheEmptyPage() async {
        gateway.set { $0.rules = RuleLists() }

        let model = await loaded()

        #expect(model.isEmpty)
        #expect(!model.hasRows)
        #expect(!model.isFilteredEmpty)
        #expect(!model.isFilterShown)
    }

    @Test func aFailedFirstReadShowsTheErrorWithTryAgain() async {
        gateway.set { $0.rulesUnavailable = true }
        let model = await loaded()

        #expect(model.isLoadFailed)
        #expect(model.error == "Can't reach the GrouPN service.")
        #expect(!model.canEdit)

        gateway.set { $0.rulesUnavailable = false }
        await model.load()

        #expect(!model.isLoadFailed)
        #expect(model.error == nil)
        #expect(model.canEdit)
    }

    @Test(
        arguments: [
            (
                "off",
                "Off. Always rules still use the VPN. Never rules take effect when you connect."
            ),
            ("connected", "Connected in Full. Always rules use the VPN; never rules go direct."),
            ("down", "VPN down. Always rules go direct until the tunnel is back."),
            (
                "connecting",
                "Connecting. Always rules keep using the VPN; never rules take effect once "
                    + "connected."
            ),
        ]
    )
    func theLineOnTopSaysWhatTheRulesDoInEachState(state: String, line: String) {
        let model = newRules()
        let status =
            switch state {
            case "off": Statuses.off(always: 3, never: 2)
            case "connected": Statuses.connected()
            case "down": Statuses.down()
            default: Statuses.connecting()
            }

        model.apply(status)

        #expect(model.stateLine == line)
        #expect(model.isBypassed == (state == "down"))
    }

    @Test func aRuleCountChangeFromElsewhereReadsTheListsAgain() async {
        let model = await loaded()
        #expect(gateway.ruleReads == 1)

        model.apply(Statuses.connected(always: 3, never: 2))
        #expect(gateway.ruleReads == 1)

        gateway.set { $0.rules.never.append(SampleRules.parse("cdn.example.net")) }
        model.apply(Statuses.connected(always: 3, never: 3))
        await waitUntil { model.rows.count == 6 }

        #expect(gateway.ruleReads == 2)
    }

    @Test func addingARuleSendsItAndShowsTheListsAgain() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)
        #expect(editor.title == "Add Rule")
        #expect(!editor.canSave)
        #expect(editor.valueError == nil)

        editor.value = " Docs.Example.NET "
        editor.match = .exact
        editor.list = .never

        #expect(editor.canSave)
        #expect(await model.saveEditor(editor))
        #expect(gateway.ruleChanges == ["add never Docs.Example.NET"])
        #expect(model.rows[1].value == "docs.example.net")
        #expect(model.rows[1].detail == "This domain only")
        #expect(model.label(of: .never) == "Never · 3")
    }

    @Test func aFieldWritingBackItsEmptyTextShowsNoErrorUntilSomethingIsTyped() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)

        editor.value = ""
        #expect(editor.valueError == nil)
        #expect(!editor.canSave)

        editor.value = "x"
        editor.value = ""
        #expect(editor.valueError == "Enter a domain, an address, a range or ports.")
    }

    nonisolated static let addressHelp =
        " isn't a valid address. Use four numbers from 0 to 255, such as 203.0.113.7."
    nonisolated static let rangeHelp =
        " isn't a valid range. Use an address and a prefix length, such as 203.0.113.0/24."
    nonisolated static let domainHelp = """
         isn't a valid domain. Each part between dots needs 1 to 63 letters, digits or hyphens, \
        with no hyphen at either end.
        """

    @Test(
        arguments: [
            ("300.1.1.1", "300.1.1.1" + addressHelp),
            ("203.0.113.07", "203.0.113.07" + addressHelp),
            ("203.0.113.7/24", "203.0.113.7/24 doesn't start its range. Use 203.0.113.0/24."),
            ("0.0.0.0/0", "A range of every address (/0) can't be a rule."),
            ("10.0.0.0/33", "10.0.0.0/33" + rangeHelp),
            ("https://example.com/", "https://example.com/" + rangeHelp),
            ("-bad.example", "-bad.example" + domainHelp),
            ("example.123", "example.123 isn't a valid domain: its last part is all digits."),
            ("   ", "Enter a domain, an address, a range or ports."),
        ]
    )
    func theFormRefusesWhatTheAgentRefuses(value: String, error: String) {
        let editor = newRules().makeEditor(nil)

        editor.value = value

        #expect(editor.valueError == error)
        #expect(!editor.canSave)
    }

    @Test(
        arguments: [
            ("203.0.113.7/32", "203.0.113.7"),
            ("example.com.", "example.com"),
            ("10.1.0.0/16", "10.1.0.0/16"),
        ]
    )
    func theFormReadsValuesAsTheAgentStoresThem(value: String, stored: String) throws {
        let parsed = RuleText.parse(value, .withSubdomains)

        #expect(parsed.error == nil)
        let rule = try #require(parsed.rule)
        #expect(RuleText.value(of: rule) == stored)
    }

    @Test func aRuleInTheOtherListIsRefusedWithTheDesignsWords() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)

        editor.list = .never
        editor.value = "example.com"

        #expect(
            editor.valueError
                == "example.com is already in Always via VPN. A rule can be in one list only: "
                + "edit it there, or remove it first."
        )
        #expect(!editor.canSave)

        editor.match = .exact

        #expect(editor.valueError == nil)
    }

    @Test func theMatchChoiceHidesForAddresses() async {
        let editor = await loaded().makeEditor(nil)

        editor.value = "198.51.100.0/24"
        #expect(!editor.isMatchShown)

        editor.value = "example.org"
        #expect(editor.isMatchShown)
    }

    @Test func editingARuleKeepsItsValueAndReplacesIt() async throws {
        let model = await loaded()
        let row = try #require(model.rows.first { $0.value == "intranet.example.org" })
        let editor = model.makeEditor(row)
        #expect(editor.title == "Edit intranet.example.org")
        #expect(editor.saveLabel == "Save")
        #expect(editor.match == .exact)
        #expect(editor.canSave)

        editor.value = "wiki.example.org"

        #expect(await model.saveEditor(editor))
        #expect(gateway.ruleChanges == ["update intranet.example.org to always wiki.example.org"])
        #expect(model.rows.contains { $0.value == "wiki.example.org" })
    }

    @Test func aRefusedSaveKeepsTheSheetOpenWithTheReason() async {
        let model = await loaded()
        let editor = model.makeEditor(nil)
        editor.value = "new.example"
        gateway.set { $0.ruleRefusal = Self.alreadyIn("new.example", .never) }

        #expect(!(await model.saveEditor(editor)))

        #expect(
            editor.saveError
                == "new.example is already in Never via VPN. A rule can be in one list only: "
                + "edit it there, or remove it first."
        )
        #expect(!editor.isSaving)
        #expect(model.canEdit)
    }

    @Test func moveAndRemoveChangeTheRuleAtOnce() async throws {
        let model = await loaded()

        await model.move(try #require(model.rows.first { $0.value == "198.51.100.7" }))
        await model.remove(try #require(model.rows.first { $0.value == "example.com" }))

        #expect(
            gateway.ruleChanges == [
                "update 198.51.100.7 to always 198.51.100.7", "remove example.com",
            ]
        )
        #expect(model.label(of: .always) == "Always · 3")
        #expect(model.label(of: .never) == "Never · 1")
        #expect(!model.rows.contains { $0.value == "example.com" })
    }

    @Test func importPreviewsWithADryRunThenImportsTheSameFile() async throws {
        let file = Data("[always]\nexample.com\n[never]\n300.1.1.1\n".utf8)
        picker.picked = PickedFile(name: "rules.txt", content: file)
        gateway.set {
            $0.importRulesReply = { _, _ in
                .with {
                    $0.report.added = .with {
                        $0.always = 6
                        $0.never = 3
                    }
                    $0.report.skipped = [
                        .with {
                            $0.line = 2
                            $0.text = "example.com"
                            $0.alreadyIn = .always
                        },
                        .with {
                            $0.line = 7
                            $0.text = "300.1.1.1"
                            $0.invalid.address.input = "300.1.1.1"
                        },
                        .with {
                            $0.line = 9
                            $0.text = "[sometimes]"
                            $0.invalid.ruleListHeader.input = "[sometimes]"
                        },
                    ]
                }
            }
        }
        let model = await loaded()

        let preview = try #require(await model.previewImport())

        #expect(preview.title == "Import rules from rules.txt?")
        #expect(
            preview.summary
                == "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."
        )
        #expect(preview.skippedSummary == "3 lines are skipped.")
        #expect(
            preview.skippedLines == [
                "Line 2: example.com, already in Always via VPN",
                "Line 7: 300.1.1.1, not a valid address",
                "Line 9: [sometimes], not [always] or [never]",
            ]
        )
        #expect(preview.importLabel == "Import 9 Rules")
        #expect(preview.canImport)
        #expect(gateway.ruleReads == 1)

        #expect(await model.importRules(preview))

        let imports = gateway.ruleImports
        #expect(imports.count == 2)
        #expect(imports[0].dryRun)
        #expect(!imports[1].dryRun)
        #expect(imports[1].content == [UInt8](file))
        #expect(model.notice == "Added 9 rules.")
        #expect(gateway.ruleReads == 2)
    }

    @Test func aFileWithNothingNewCannotBeImported() async throws {
        picker.picked = PickedFile(name: "rules.txt", content: Data("[always]\n".utf8))
        let model = await loaded()

        let preview = try #require(await model.previewImport())

        #expect(preview.summary == "There are no new rules in this file.")
        #expect(!preview.canImport)
        #expect(!preview.hasSkipped)
    }

    @Test func oneNewRuleReadsInTheSingular() async throws {
        picker.picked = PickedFile(name: "mine.txt", content: Data("[never]\nx.example\n".utf8))
        gateway.set {
            $0.importRulesReply = { _, _ in .with { $0.report.added.never = 1 } }
        }
        let model = await loaded()

        let preview = try #require(await model.previewImport())

        #expect(preview.summary == "1 new rule will be added to Never via VPN.")
        #expect(preview.importLabel == "Import 1 Rule")
    }

    @Test(
        arguments: [
            (nil, "This file can't be read. Choose another copy of the rules file."),
            (0, "This file is empty."),
            (RulesModel.maxFileBytes + 1, "This file is too large to be a rules file."),
        ] as [(Int?, String)]
    )
    func aFileThatCannotBeARulesFileIsRefusedBeforeTheAgent(length: Int?, error: String) async {
        picker.picked = PickedFile(name: "rules.txt", content: length.map { Data(count: $0) })
        let model = await loaded()

        #expect(await model.previewImport() == nil)

        #expect(model.error == error)
        #expect(gateway.ruleImports.isEmpty)
    }

    @Test func aCancelledPickChangesNothing() async {
        let model = await loaded()

        #expect(await model.previewImport() == nil)

        #expect(model.error == nil)
        #expect(gateway.ruleImports.isEmpty)
    }

    @Test func exportSavesTheAgentsFileAndSaysSo() async {
        let model = await loaded()

        await model.export()

        #expect(saver.saves.map(\.name) == ["groupn-rules.txt"])
        #expect(model.notice == "Rules exported.")
    }

    @Test func exportWorksWhileBothListsAreEmpty() async {
        gateway.set { $0.rules = RuleLists() }
        let model = await loaded()

        await model.export()

        #expect(saver.saves.count == 1)
    }

    @Test func aFailedExportSaysSoAndACancelledOneSaysNothing() async {
        let model = await loaded()
        saver.result = .failed

        await model.export()

        #expect(model.error == "The rules file couldn't be saved. Pick another place.")

        saver.result = .cancelled
        await model.export()

        #expect(model.error == nil)
        #expect(model.notice == nil)
    }

    @Test func theAgentsRefusalsReadByKind() {
        let notFound = ResponseError.with { $0.agent.ruleNotFound = .init() }
        let invalid = ResponseError.with { $0.invalid.ruleOutsideList = .init() }
        let app = ResponseError.with { $0.invalid.appID = .init() }

        #expect(Names.describe(notFound) == "That rule is no longer in either list.")
        #expect(Names.describe(invalid) == "This rule isn't valid: not under [always] or [never].")
        #expect(Names.describe(app) == "That isn't a valid app. Choose the app again.")
    }
}
