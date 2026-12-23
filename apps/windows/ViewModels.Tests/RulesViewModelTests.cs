using System.Text;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Rules;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class RulesViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeSaver _saver = new();
    private PickedFile? _picked;

    private RulesViewModel NewRules() => new(_gateway, new Picker(() => _picked), _saver);

    private async Task<RulesViewModel> Loaded()
    {
        var model = NewRules();
        await model.LoadCommand.ExecuteAsync(null);
        return model;
    }

    private static Error AlreadyIn(string value, RuleList list) =>
        new()
        {
            Rule = new RuleError
            {
                AlreadyInList = new RuleError.Types.AlreadyInList
                {
                    Rule = SampleRules.Parse(value),
                    List = list,
                },
            },
        };

    [TestMethod]
    public async Task The_lists_show_as_one_most_specific_first_with_the_designs_lines()
    {
        var model = await Loaded();

        CollectionAssert.AreEqual(
            new[]
            {
                "intranet.example.org",
                "media.example.com",
                "example.com",
                "198.51.100.7",
                "203.0.113.0/24",
            },
            model.Rows.Select(row => row.Value).ToArray());
        Assert.AreEqual("Never", model.Rows[1].Tag);
        Assert.AreEqual("And subdomains · overrides example.com", model.Rows[1].Detail);
        Assert.AreEqual("This domain only", model.Rows[0].Detail);
        Assert.AreEqual("And subdomains", model.Rows[2].Detail);
        Assert.AreEqual("One address", model.Rows[3].Detail);
        Assert.AreEqual("Address range", model.Rows[4].Detail);
        Assert.AreEqual(
            "Never via VPN, media.example.com, And subdomains · overrides example.com",
            model.Rows[1].AccessibleName);
        Assert.AreEqual("Move to Always via VPN", model.Rows[1].MoveLabel);
        Assert.AreEqual("Remove example.com", model.Rows[2].RemoveLabel);
        Assert.AreEqual("All · 5", model.AllLabel);
        Assert.AreEqual("Always · 3", model.AlwaysLabel);
        Assert.AreEqual("Never · 2", model.NeverLabel);
        Assert.IsTrue(model.HasRows);
        Assert.IsFalse(model.IsEmpty);
    }

    [TestMethod]
    public async Task An_address_inside_a_range_of_the_other_list_overrides_it()
    {
        _gateway.Rules = new RuleLists
        {
            Always = { SampleRules.Parse("10.20.0.0/16") },
            Never = { SampleRules.Parse("10.20.30.0/24"), SampleRules.Parse("10.99.0.1") },
        };

        var model = await Loaded();

        Assert.AreEqual("10.99.0.1", model.Rows[0].Value);
        Assert.AreEqual("One address", model.Rows[0].Detail);
        Assert.AreEqual("Address range · overrides 10.20.0.0/16", model.Rows[1].Detail);
        Assert.AreEqual("Address range", model.Rows[2].Detail);
    }

    [TestMethod]
    public async Task The_filter_shows_one_list_and_says_when_it_is_empty()
    {
        _gateway.Rules = new RuleLists { Always = { SampleRules.Parse("example.com") } };
        var model = await Loaded();

        model.Filter = RuleFilter.Never;

        Assert.AreEqual(0, model.Rows.Count);
        Assert.IsTrue(model.IsFilteredEmpty);
        Assert.IsFalse(model.IsEmpty);
        Assert.AreEqual("No rules in this list.", model.FilteredEmpty);

        model.Filter = RuleFilter.Apps;

        Assert.IsTrue(model.IsFilteredEmpty);
        Assert.AreEqual(
            "No app rules yet. To add one, choose Add rule, then App.",
            model.FilteredEmpty);

        model.Filter = RuleFilter.Always;

        Assert.AreEqual("example.com", model.Rows.Single().Value);
    }

    [TestMethod]
    public async Task No_rules_show_the_empty_page()
    {
        _gateway.Rules = new RuleLists();

        var model = await Loaded();

        Assert.IsTrue(model.IsEmpty);
        Assert.IsFalse(model.HasRows);
        Assert.IsFalse(model.IsFilteredEmpty);
    }

    [TestMethod]
    public async Task A_failed_first_read_shows_the_error_with_try_again()
    {
        _gateway.RulesUnavailable = true;
        var model = await Loaded();

        Assert.IsTrue(model.IsLoadFailed);
        Assert.AreEqual("Can't reach the GrouPN service.", model.Error);
        Assert.IsFalse(model.CanEdit);

        _gateway.RulesUnavailable = false;
        await model.LoadCommand.ExecuteAsync(null);

        Assert.IsFalse(model.IsLoadFailed);
        Assert.IsNull(model.Error);
        Assert.IsTrue(model.CanEdit);
    }

    [TestMethod]
    [DataRow(
        "Off",
        "Off. Always rules still use the VPN. Never rules take effect when you connect.")]
    [DataRow(
        "Connected",
        "Connected in Full. Always rules use the VPN; never rules go direct.")]
    [DataRow("Down", "VPN down. Always rules go direct until the tunnel is back.")]
    [DataRow(
        "Connecting",
        "Connecting. Always rules keep using the VPN; never rules take effect once connected.")]
    public void The_line_on_top_says_what_the_rules_do_in_each_state(string state, string line)
    {
        var model = NewRules();
        var status = state switch
        {
            "Off" => Statuses.Off(3, 2),
            "Connected" => Statuses.Connected(),
            "Down" => Statuses.Down(),
            _ => Statuses.Connecting(),
        };

        model.Apply(status);

        Assert.AreEqual(line, model.StateLine);
        Assert.AreEqual(state == "Down", model.IsBypassed);
    }

    [TestMethod]
    public async Task A_rule_count_change_from_elsewhere_reads_the_lists_again()
    {
        var model = await Loaded();
        Assert.AreEqual(1, _gateway.RuleReads);

        model.Apply(Statuses.Connected(3, 2));
        Assert.AreEqual(1, _gateway.RuleReads);

        _gateway.Rules.Never.Add(SampleRules.Parse("cdn.example.net"));
        model.Apply(Statuses.Connected(3, 3));
        await Wait.Until(() => model.Rows.Count == 6);

        Assert.AreEqual(2, _gateway.RuleReads);
    }

    [TestMethod]
    public async Task Adding_a_rule_sends_it_and_shows_the_lists_again()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(null);
        Assert.AreEqual("Add rule", editor.Title);
        Assert.IsFalse(editor.CanSave);
        Assert.IsNull(editor.ValueError);

        editor.Value = " Docs.Example.NET ";
        editor.MatchIndex = RuleEditor.ExactIndex;
        editor.ListIndex = RuleEditor.NeverIndex;

        Assert.IsTrue(editor.CanSave);
        Assert.IsTrue(await model.SaveEditorAsync(editor));
        CollectionAssert.AreEqual(
            new[] { "add never Docs.Example.NET" },
            _gateway.RuleChanges);
        Assert.AreEqual("docs.example.net", model.Rows[1].Value);
        Assert.AreEqual("This domain only", model.Rows[1].Detail);
        Assert.AreEqual("Never · 3", model.NeverLabel);
    }

    private const string AddressHelp = " isn't a valid address. Use four numbers from 0 to 255, "
        + "such as 203.0.113.7.";

    private const string RangeHelp = " isn't a valid range. Use an address and a prefix length, "
        + "such as 203.0.113.0/24.";

    private const string DomainHelp = " isn't a valid domain. Each part between dots needs 1 to "
        + "63 letters, digits or hyphens, with no hyphen at either end.";

    [TestMethod]
    [DataRow("300.1.1.1", "300.1.1.1" + AddressHelp)]
    [DataRow("203.0.113.07", "203.0.113.07" + AddressHelp)]
    [DataRow("203.0.113.7/24", "203.0.113.7/24 doesn't start its range. Use 203.0.113.0/24.")]
    [DataRow("0.0.0.0/0", "A range of every address (/0) can't be a rule.")]
    [DataRow("10.0.0.0/33", "10.0.0.0/33" + RangeHelp)]
    [DataRow("https://example.com/", "https://example.com/" + RangeHelp)]
    [DataRow("-bad.example", "-bad.example" + DomainHelp)]
    [DataRow("example.123", "example.123 isn't a valid domain: its last part is all digits.")]
    [DataRow("   ", "Enter a domain, an address, a range or ports.")]
    public void The_form_refuses_what_the_agent_refuses(string value, string error)
    {
        var editor = NewRules().CreateEditor(null);

        editor.Value = value;

        Assert.AreEqual(error, editor.ValueError);
        Assert.IsFalse(editor.CanSave);
    }

    [TestMethod]
    [DataRow("203.0.113.7/32", "203.0.113.7")]
    [DataRow("example.com.", "example.com")]
    [DataRow("10.1.0.0/16", "10.1.0.0/16")]
    public void The_form_reads_values_as_the_agent_stores_them(string value, string stored)
    {
        var parsed = RuleText.Parse(value, DomainMatch.WithSubdomains);

        Assert.IsNull(parsed.Error);
        Assert.AreEqual(stored, RuleText.Value(parsed.Rule!));
    }

    [TestMethod]
    public async Task A_rule_in_the_other_list_is_refused_with_the_designs_words()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(null);

        editor.ListIndex = RuleEditor.NeverIndex;
        editor.Value = "example.com";

        Assert.AreEqual(
            "example.com is already in Always via VPN. A rule can be in one list only: edit it "
                + "there, or remove it first.",
            editor.ValueError);
        Assert.IsFalse(editor.CanSave);

        editor.MatchIndex = RuleEditor.ExactIndex;

        Assert.IsNull(editor.ValueError);
    }

    [TestMethod]
    public async Task The_match_choice_hides_for_addresses()
    {
        var editor = (await Loaded()).CreateEditor(null);

        editor.Value = "198.51.100.0/24";
        Assert.IsFalse(editor.IsMatchShown);

        editor.Value = "example.org";
        Assert.IsTrue(editor.IsMatchShown);
    }

    [TestMethod]
    public async Task Editing_a_rule_keeps_its_value_and_replaces_it()
    {
        var model = await Loaded();
        var row = model.Rows.Single(row => row.Value == "intranet.example.org");
        var editor = model.CreateEditor(row);
        Assert.AreEqual("Edit intranet.example.org", editor.Title);
        Assert.AreEqual(RuleEditor.ExactIndex, editor.MatchIndex);
        Assert.IsTrue(editor.CanSave);

        editor.Value = "wiki.example.org";

        Assert.IsTrue(await model.SaveEditorAsync(editor));
        CollectionAssert.AreEqual(
            new[] { "update intranet.example.org to always wiki.example.org" },
            _gateway.RuleChanges);
        Assert.IsTrue(model.Rows.Any(shown => shown.Value == "wiki.example.org"));
    }

    [TestMethod]
    public async Task A_refused_save_keeps_the_dialog_open_with_the_reason()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(null);
        editor.Value = "new.example";
        _gateway.RuleRefusal = AlreadyIn("new.example", RuleList.Never);

        Assert.IsFalse(await model.SaveEditorAsync(editor));

        Assert.AreEqual(
            "new.example is already in Never via VPN. A rule can be in one list only: edit it "
                + "there, or remove it first.",
            editor.SaveError);
        Assert.IsFalse(editor.IsSaving);
        Assert.IsTrue(model.CanEdit);
    }

    [TestMethod]
    public async Task Move_and_remove_change_the_rule_at_once()
    {
        var model = await Loaded();

        RuleRow Shown(string value) => model.Rows.Single(row => row.Value == value);

        await model.MoveCommand.ExecuteAsync(Shown("198.51.100.7"));
        await model.RemoveCommand.ExecuteAsync(Shown("example.com"));

        CollectionAssert.AreEqual(
            new[] { "update 198.51.100.7 to always 198.51.100.7", "remove example.com" },
            _gateway.RuleChanges);
        Assert.AreEqual("Always · 3", model.AlwaysLabel);
        Assert.AreEqual("Never · 1", model.NeverLabel);
        Assert.IsFalse(model.Rows.Any(row => row.Value == "example.com"));
    }

    [TestMethod]
    public async Task Import_previews_with_a_dry_run_then_imports_the_same_file()
    {
        var file = Encoding.UTF8.GetBytes("[always]\nexample.com\n[never]\n300.1.1.1\n");
        _picked = new PickedFile("rules.txt", file);
        _gateway.ImportRulesReply = (_, _) => new ImportRulesResponse
        {
            Report = new RuleImport
            {
                Added = new RuleCounts { Always = 6, Never = 3 },
                Skipped =
                {
                    new SkippedLine
                    {
                        Line = 2,
                        Text = "example.com",
                        AlreadyIn = RuleList.Always,
                    },
                    new SkippedLine
                    {
                        Line = 7,
                        Text = "300.1.1.1",
                        Invalid = new ValidationError
                        {
                            Address = new ValidationError.Types.Address { Input = "300.1.1.1" },
                        },
                    },
                    new SkippedLine
                    {
                        Line = 9,
                        Text = "[sometimes]",
                        Invalid = new ValidationError
                        {
                            RuleListHeader = new ValidationError.Types.RuleListHeader
                            {
                                Input = "[sometimes]",
                            },
                        },
                    },
                },
            },
        };
        var model = await Loaded();

        var preview = await model.PreviewImportAsync();

        Assert.IsNotNull(preview);
        Assert.AreEqual("Import rules from rules.txt?", preview.Title);
        Assert.AreEqual(
            "9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN.",
            preview.Summary);
        Assert.AreEqual("3 lines are skipped.", preview.SkippedSummary);
        CollectionAssert.AreEqual(
            new[]
            {
                "Line 2: example.com, already in Always via VPN",
                "Line 7: 300.1.1.1, not a valid address",
                "Line 9: [sometimes], not [always] or [never]",
            },
            preview.SkippedLines.ToArray());
        Assert.AreEqual("Import 9 rules", preview.ImportLabel);
        Assert.IsTrue(preview.CanImport);
        Assert.AreEqual(1, _gateway.RuleReads);

        Assert.IsTrue(await model.ImportAsync(preview));

        Assert.AreEqual(2, _gateway.RuleImports.Count);
        Assert.IsTrue(_gateway.RuleImports[0].DryRun);
        Assert.IsFalse(_gateway.RuleImports[1].DryRun);
        CollectionAssert.AreEqual(file, _gateway.RuleImports[1].Content);
        Assert.AreEqual("Added 9 rules.", model.Notice);
        Assert.AreEqual(2, _gateway.RuleReads);
    }

    [TestMethod]
    public async Task A_file_with_nothing_new_cannot_be_imported()
    {
        _picked = new PickedFile("rules.txt", Encoding.UTF8.GetBytes("[always]\n"));
        var model = await Loaded();

        var preview = await model.PreviewImportAsync();

        Assert.IsNotNull(preview);
        Assert.AreEqual("There are no new rules in this file.", preview.Summary);
        Assert.IsFalse(preview.CanImport);
        Assert.IsFalse(preview.HasSkipped);
    }

    [TestMethod]
    public async Task One_new_rule_reads_in_the_singular()
    {
        _picked = new PickedFile("mine.txt", Encoding.UTF8.GetBytes("[never]\nx.example\n"));
        _gateway.ImportRulesReply = (_, _) => new ImportRulesResponse
        {
            Report = new RuleImport { Added = new RuleCounts { Never = 1 } },
        };
        var model = await Loaded();

        var preview = await model.PreviewImportAsync();

        Assert.AreEqual("1 new rule will be added to Never via VPN.", preview!.Summary);
        Assert.AreEqual("Import 1 rule", preview.ImportLabel);
    }

    [TestMethod]
    [DataRow(null, "This file can't be read. Choose another copy of the rules file.")]
    [DataRow(0, "This file is empty.")]
    [DataRow(PickedFile.MaxBytes + 1, "This file is too large to be a rules file.")]
    public async Task A_file_that_cannot_be_a_rules_file_is_refused_before_the_agent(
        int? length,
        string error)
    {
        _picked = new PickedFile("rules.txt", length is { } bytes ? new byte[bytes] : null);
        var model = await Loaded();

        Assert.IsNull(await model.PreviewImportAsync());

        Assert.AreEqual(error, model.Error);
        Assert.AreEqual(0, _gateway.RuleImports.Count);
    }

    [TestMethod]
    public async Task A_cancelled_pick_changes_nothing()
    {
        var model = await Loaded();

        Assert.IsNull(await model.PreviewImportAsync());

        Assert.IsNull(model.Error);
        Assert.AreEqual(0, _gateway.RuleImports.Count);
    }

    [TestMethod]
    public async Task Export_saves_the_agents_file_and_says_so()
    {
        var model = await Loaded();

        await model.ExportCommand.ExecuteAsync(null);

        Assert.AreEqual("groupn-rules.txt", _saver.Saves.Single().Single().Name);
        Assert.AreEqual("Rules exported.", model.Notice);
    }

    [TestMethod]
    public async Task A_failed_export_says_so_and_a_cancelled_one_says_nothing()
    {
        var model = await Loaded();
        _saver.Result = SaveResult.Failed;

        await model.ExportCommand.ExecuteAsync(null);

        Assert.AreEqual("The rules file couldn't be saved. Pick another place.", model.Error);

        _saver.Result = SaveResult.Cancelled;
        await model.ExportCommand.ExecuteAsync(null);

        Assert.IsNull(model.Error);
        Assert.IsNull(model.Notice);
    }

    [TestMethod]
    public void The_agents_refusals_read_by_kind()
    {
        var notFound = new Error
        {
            Agent = new AgentError { RuleNotFound = new AgentError.Types.RuleNotFound() },
        };
        var invalid = new Error
        {
            Invalid = new ValidationError
            {
                RuleOutsideList = new ValidationError.Types.RuleOutsideList(),
            },
        };

        Assert.AreEqual("That rule is no longer in either list.", Names.For(notFound));
        Assert.AreEqual(
            "This rule isn't valid: not under [always] or [never].",
            Names.For(invalid));
    }

    private sealed class Picker(Func<PickedFile?> picked) : IFilePicker
    {
        public Task<PickedFile?> PickAsync() => Task.FromResult(picked());
    }
}
