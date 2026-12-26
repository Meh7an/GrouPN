using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Network;
using GrouPN.ViewModels.Rules;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AppAdaptersTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeApps _apps = new();

    private static AdapterStatus Adapter(
        string id,
        string name,
        AdapterKind kind,
        AdapterSkip? skipped = null,
        bool never = false,
        bool present = true,
        bool inUse = false)
    {
        var adapter = new AdapterStatus
        {
            Id = id,
            Name = name,
            Kind = kind,
            Present = present,
            Usable = present && skipped is not AdapterSkip.LinkDown,
            Rule = new AdapterRule
            {
                Kind = never ? AdapterRuleKind.Never : AdapterRuleKind.Automatic,
            },
            CarriesTunnel = inUse,
            CarriesDirect = inUse,
        };
        if (skipped is { } skip)
        {
            adapter.Skipped = skip;
        }
        return adapter;
    }

    private static PreferredAdapter Preferred(
        string id,
        AdapterSkip? skipped = null,
        bool present = true,
        params string[] silentHubs)
    {
        var adapter = new PreferredAdapter { Id = id, Present = present };
        if (skipped is { } skip)
        {
            adapter.Skipped = skip;
        }
        adapter.FailingHubs.Add(silentHubs);
        return adapter;
    }

    private static AdapterExceptionStatus App(
        string? inUse,
        params PreferredAdapter[] adapters)
    {
        var entry = new AdapterExceptionStatus { App = FakeApps.Firefox };
        entry.Adapters.Add(adapters);
        if (inUse is not null)
        {
            entry.InUse = inUse;
        }
        return entry;
    }

    /// <summary>Ethernet, Wi-Fi, a second Ethernet set to never, Tailscale and GrouPN's own.</summary>
    private static AgentStatus With(AgentStatus status, params AdapterExceptionStatus[] apps)
    {
        status.Adapters.Add(
        [
            Adapter("eth", "Ethernet", AdapterKind.Wired, inUse: true),
            Adapter("wifi", "Wi-Fi", AdapterKind.Wireless),
            Adapter("eth2", "Ethernet 2", AdapterKind.Wired, AdapterSkip.Never, never: true),
            Adapter("ts", "Tailscale", AdapterKind.Tunnel, AdapterSkip.Tailscale),
            Adapter("own", "GrouPN", AdapterKind.Tunnel, AdapterSkip.GroupnTunnel),
        ]);
        status.AdapterEnforcement = AdapterEnforcement.Exact;
        status.AppRules = new AppRuleStatus { Enforcement = AppEnforcement.BestEffort };
        status.AdapterExceptions.Add(apps);
        return status;
    }

    private async Task<AppAdaptersViewModel> Page(params AdapterExceptionStatus[] apps)
    {
        var page = new AppAdaptersViewModel(_gateway, _apps);
        page.Apply(With(SampleHubs.Three(), apps));
        await page.CheckAsync();
        return page;
    }

    private StatusViewModel Status(AgentStatus status)
    {
        var model = new StatusViewModel(
            _gateway,
            new FakeClipboard(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            new ManualDelay().Wait);
        model.Apply(status);
        return model;
    }

    private static AdapterExceptionStatus[] Apps(int count) =>
    [
        .. Enumerable.Range(0, count).Select(index => new AdapterExceptionStatus
        {
            App = $@"C:\app-{index}.exe",
            Adapters = { Preferred("wifi") },
            InUse = "wifi",
        }),
    ];

    [TestMethod]
    public async Task A_row_says_what_the_app_prefers_and_uses()
    {
        var page = await Page(App("wifi", Preferred("wifi"), Preferred("eth2")));

        var row = page.Rows.Single();
        Assert.AreEqual("Firefox", row.Name);
        Assert.AreEqual("Prefers Wi-Fi, then Ethernet 2", row.Prefers);
        Assert.AreEqual("Uses Wi-Fi now", row.Uses);
        Assert.IsFalse(row.HasNote || row.HasWarning);
        Assert.AreEqual(
            "Firefox, Prefers Wi-Fi, then Ethernet 2, Uses Wi-Fi now",
            row.AccessibleName);
        Assert.AreEqual("More for Firefox", row.MenuName);
        Assert.AreEqual("Remove Firefox", row.RemoveLabel);
        Assert.IsTrue(page.IsKnown && page.HasRows);
    }

    [TestMethod]
    [DataRow(AdapterSkip.LinkDown, "Wi-Fi has no cable or network")]
    [DataRow(AdapterSkip.NoAddress, "Wi-Fi has no address yet")]
    [DataRow(AdapterSkip.NoDefaultRoute, "Wi-Fi has no internet route")]
    [DataRow(
        AdapterSkip.Failing,
        "Wi-Fi is passed over for now: a connection failed through it")]
    [DataRow(AdapterSkip.Virtual, "Wi-Fi can't be used now")]
    public async Task A_row_says_why_the_first_adapter_is_not_used(AdapterSkip skip, string why)
    {
        var next = await Page(App("eth2", Preferred("wifi", skip), Preferred("eth2")));
        Assert.AreEqual("Uses Ethernet 2 now", next.Rows[0].Uses);
        Assert.AreEqual(why, next.Rows[0].Note);

        var none = await Page(App(null, Preferred("wifi", skip)));
        Assert.AreEqual("Uses the device's order now", none.Rows[0].Uses);
        Assert.AreEqual(why, none.Rows[0].Note);
        Assert.IsTrue(none.Rows[0].HasNote);
    }

    [TestMethod]
    public async Task An_adapter_without_a_name_here_is_not_shown_by_its_guid()
    {
        var page = await Page(App(null, Preferred("{5E1A}", present: false), Preferred("wifi")));

        Assert.AreEqual(
            "Prefers an adapter not on this device, then Wi-Fi",
            page.Rows[0].Prefers);
        Assert.AreEqual("An adapter it prefers isn't connected", page.Rows[0].Note);
        var editor = page.CreateDialog(FakeApps.Firefox, "Firefox").Editor!;
        Assert.AreEqual("Adapter not on this device", editor.Rows[0].Name);
        Assert.AreEqual("{5E1A}", editor.Rows[0].IdLine);
        Assert.AreEqual("Not connected now", editor.Rows[0].State);
    }

    [TestMethod]
    public async Task A_row_names_the_hubs_that_do_not_answer_through_the_adapter()
    {
        var one = await Page(
            App("wifi", Preferred("wifi", null, true, SampleHubs.Home)));
        Assert.AreEqual(
            "home doesn't answer through Wi-Fi, so connections through home use the next adapter",
            one.Rows[0].Note);

        var two = await Page(
            App("wifi", Preferred("wifi", null, true, SampleHubs.Home, SampleHubs.Office)));
        Assert.AreEqual(
            "home and office don't answer through Wi-Fi, so connections through them use the next adapter",
            two.Rows[0].Note);
    }

    [TestMethod]
    public async Task The_dialog_chooses_an_app_then_its_adapters()
    {
        _gateway.Rules.Always.Insert(0, SampleRules.Parse("app:" + FakeApps.Discord));
        var page = await Page(App("wifi", Preferred("wifi")));
        var dialog = page.CreateDialog();
        var picker = dialog.Picker!;
        await picker.LoadCommand.ExecuteAsync(null);

        Assert.AreEqual("Choose an app", dialog.Title);
        Assert.AreEqual("Next", dialog.PrimaryLabel);
        Assert.AreEqual("", dialog.BackLabel);
        var firefox = picker.Choices.Single(choice => choice.Name == "Firefox");
        Assert.IsFalse(firefox.CanChoose);
        Assert.AreEqual("Has its own adapters already", firefox.Line);

        Assert.IsFalse(await dialog.GoOnAsync());
        Assert.IsTrue(dialog.IsChoosing);
        Assert.AreEqual(Strings.AppNoneChosen, picker.ChoiceError);
        picker.Chosen = firefox;
        Assert.IsFalse(await dialog.GoOnAsync());
        Assert.AreEqual("Firefox has its own adapters already.", picker.ChoiceError);

        picker.Chosen = picker.Choices.Single(choice => choice.Name == "Discord");
        Assert.IsFalse(await dialog.GoOnAsync());
        Assert.IsTrue(dialog.IsOrdering);
        Assert.AreEqual("Adapters for Discord", dialog.Title);
        Assert.AreEqual("Add Discord", dialog.PrimaryLabel);
        Assert.AreEqual("Back", dialog.BackLabel);
        Assert.IsFalse(dialog.CanGoOn);
        Assert.IsFalse(dialog.Editor!.HasWarning, "another app has adapters already");

        dialog.GoBack();
        Assert.IsTrue(dialog.IsChoosing && dialog.CanGoOn);
        Assert.AreEqual("Discord", picker.Chosen?.Name);
        picker.Chosen = picker.Choices.Single(choice => choice.Name == "Windows Terminal");
        await dialog.GoOnAsync();
        Assert.AreEqual("Add app", dialog.PrimaryLabel, "the name doesn't fit beside Back");
        dialog.GoBack();
        picker.Chosen = picker.Choices.Single(choice => choice.Name == "Discord");
        await dialog.GoOnAsync();
        dialog.Editor.Add("wifi");
        Assert.IsTrue(dialog.CanGoOn);
        Assert.IsTrue(await dialog.GoOnAsync());
        CollectionAssert.AreEqual(
            new[] { FakeApps.Discord + " wifi" },
            _gateway.AppAdapterChanges);
    }

    [TestMethod]
    public async Task The_first_app_is_warned_about_and_its_adapters_are_sent_in_order()
    {
        var page = await Page();
        var said = new List<string>();
        page.Changed += (_, changed) => said.Add(changed.Text);
        var editor = page.CreateDialog(FakeApps.Firefox, "Firefox").Editor!;
        editor.Changed += (_, changed) => said.Add(changed.Text);

        Assert.IsTrue(editor.HasWarning);
        Assert.AreEqual("This changes more than Firefox", editor.WarningTitle);
        StringAssert.StartsWith(
            AppAdaptersEditor.Warning,
            "While any app has its own adapters, GrouPN handles all of this device's traffic");
        Assert.AreEqual("Choose at least one adapter.", editor.Hint);
        Assert.IsFalse(await page.SaveAsync(editor));

        editor.Add("eth2");
        editor.Add("wifi");
        editor.Move("wifi", -1);
        editor.Move("wifi", -1);
        CollectionAssert.AreEqual(
            new[] { "Ethernet 2: 1st of 1", "Wi-Fi: 2nd of 2", "Wi-Fi: 1st of 2" },
            said);
        Assert.AreEqual("Wi-Fi, 1 of 2, Ready", editor.Rows[0].AccessibleName);
        Assert.IsTrue(!editor.Rows[0].CanMoveUp && editor.Rows[0].CanMoveDown);
        Assert.AreEqual("Ready. Set to never for everything else", editor.Rows[1].State);

        Assert.IsTrue(await page.SaveAsync(editor));
        CollectionAssert.AreEqual(
            new[] { FakeApps.Firefox + " wifi eth2" },
            _gateway.AppAdapterChanges);
        Assert.AreEqual("Firefox: Prefers Wi-Fi, then Ethernet 2", said[^1]);
    }

    [TestMethod]
    public async Task A_refused_save_stays_in_the_dialog_and_a_refused_removal_on_the_page()
    {
        var page = await Page(App("wifi", Preferred("wifi")));
        var editor = page.CreateDialog(FakeApps.Firefox, "Firefox").Editor!;
        Assert.AreEqual("Save changes", editor.SaveLabel);
        Assert.IsFalse(editor.HasWarning);

        _gateway.AppAdapterRefusal = Bundles.AgentError(new AgentError { Busy = new() });
        Assert.IsFalse(await page.SaveAsync(editor));
        Assert.IsTrue(editor.HasSaveError && editor.CanSave);
        Assert.IsFalse(page.HasError);

        await page.RemoveAsync(page.Rows[0]);
        Assert.AreEqual(editor.SaveError, page.Error);
        Assert.IsFalse(page.IsBusy);
        _gateway.AppAdapterRefusal = null;
        await page.RemoveAsync(page.Rows[0]);
        Assert.IsFalse(page.HasError);
        Assert.AreEqual("clear " + FakeApps.Firefox, _gateway.AppAdapterChanges[^1]);
    }

    [TestMethod]
    public async Task The_menu_offers_every_other_adapter_and_stops_at_four()
    {
        var page = await Page();
        var editor = page.CreateDialog(FakeApps.Firefox, "Firefox").Editor!;

        CollectionAssert.AreEqual(
            new[]
            {
                "Ethernet · In use: tunnel and direct traffic",
                "Wi-Fi · Ready",
                "Ethernet 2 · Ready. Set to never for everything else",
                "Tailscale · Another VPN",
            },
            editor.Options.Select(option => option.Label).ToList());
        foreach (var option in editor.Options)
        {
            editor.Add(option.Id);
        }
        Assert.IsFalse(editor.CanAdd);
        Assert.AreEqual(
            "An app can prefer 4 adapters at most. Remove one to add another.",
            editor.Hint);

        var kept = "";
        editor.Changed += (_, changed) => kept = changed.Id;
        editor.Remove("wifi");
        Assert.AreEqual("eth2", kept);
        Assert.IsTrue(editor.CanAdd);
    }

    [TestMethod]
    public async Task An_open_dialog_follows_the_adapters()
    {
        var page = await Page(App("wifi", Preferred("wifi")));
        var dialog = page.CreateDialog(FakeApps.Firefox, "Firefox");
        var status = With(SampleHubs.Three(), App(null, Preferred("wifi", AdapterSkip.LinkDown)));
        status.Adapters[1].Usable = false;
        status.Adapters[1].Skipped = AdapterSkip.LinkDown;

        page.Apply(status);

        Assert.AreEqual("No cable or network", dialog.Editor!.Rows[0].State);
        dialog.Close();
        page.Apply(With(SampleHubs.Three(), App("wifi", Preferred("wifi"))));
        Assert.AreEqual("No cable or network", dialog.Editor.Rows[0].State);
    }

    [TestMethod]
    public async Task An_older_agent_shows_nothing_and_is_asked_once_per_stream()
    {
        _gateway.AppAdapterFault = new AgentOutdatedException("old", null);
        var page = await Page();
        Assert.IsFalse(page.IsKnown);
        await page.CheckAsync();
        Assert.AreEqual(1, _gateway.AppAdapterReads);

        page.SetLost();
        _gateway.AppAdapterFault = new AgentUnavailableException("away", null);
        await page.CheckAsync();
        _gateway.AppAdapterFault = null;
        await page.CheckAsync();
        Assert.IsTrue(page.IsKnown);
        Assert.AreEqual(3, _gateway.AppAdapterReads);
    }

    [TestMethod]
    public void Off_with_apps_on_their_own_adapters_is_not_idle()
    {
        Assert.AreEqual(
            "Off · 1 app adapter active",
            Status(With(Statuses.Off(), Apps(1))).Title);

        var two = Status(With(Statuses.Off(), Apps(2)));
        Assert.AreEqual("Off · 2 app adapters active", two.Title);
        Assert.AreEqual("Nothing goes through the VPN", two.Subtitle);
        Assert.AreEqual(TrayMark.OffRules, two.TrayMark);
        Assert.AreEqual("GrouPN · Off · 2 app adapters active", two.TrayLine);
        Assert.AreEqual("GrouPN: off. 2 apps have their own adapters.", two.Tooltip);
        Assert.AreEqual("2 apps have their own adapters", two.NetworkApps);

        var ruled = Status(With(Statuses.Off(always: 3), Apps(2)));
        Assert.AreEqual("Off · 3 rules active", ruled.Title);
        Assert.AreEqual("GrouPN · Off", ruled.TrayLine);
        Assert.IsTrue(ruled.HasNetworkApps);
    }

    [TestMethod]
    public void The_tooltip_names_the_selected_hub_while_every_hub_is_off()
    {
        var status = With(Statuses.Off(), Apps(2));
        status.Profiles.Add(SampleHubs.Three().Profiles.Select(hub =>
        {
            var off = hub.Clone();
            off.Connection = SampleHubs.IsOff();
            return off;
        }));

        var model = Status(status);

        Assert.AreEqual("home is off", model.Title);
        Assert.AreEqual("GrouPN · home is off · 2 app adapters active", model.TrayLine);
        Assert.AreEqual("GrouPN: home is off. 2 apps have their own adapters.", model.Tooltip);
    }

    [TestMethod]
    public async Task An_apps_rule_says_what_it_prefers_and_leads_to_its_adapters()
    {
        _gateway.Rules.Always.Insert(0, SampleRules.Parse("app:" + FakeApps.Firefox));
        var rules = new RulesViewModel(_gateway, new Picker(), new FakeSaver(), _apps);
        await rules.LoadCommand.ExecuteAsync(null);
        Assert.IsFalse(rules.Rows[0].CanHaveAdapters || rules.Rows[0].HasPrefers);

        rules.SetAppAdapters([(FakeApps.Firefox.ToUpperInvariant(), "Prefers Wi-Fi")], known: true);

        var row = rules.Rows[0];
        Assert.IsTrue(row.CanHaveAdapters);
        Assert.AreEqual("Prefers Wi-Fi", row.Prefers);
        StringAssert.EndsWith(row.AccessibleName, ", Prefers Wi-Fi");
        Assert.IsTrue(rules.Rows.Skip(1).All(other => !other.CanHaveAdapters));
    }

    [TestMethod]
    public async Task A_file_with_only_adapters_can_be_imported()
    {
        _gateway.ImportRulesReply = (_, _) => new ImportRulesResponse
        {
            Report = new RuleImport
            {
                Added = new RuleCounts(),
                AdaptersApplied = 2,
                ExceptionsApplied = 1,
            },
        };
        var rules = new RulesViewModel(_gateway, new Picker(), new FakeSaver(), _apps);
        await rules.LoadCommand.ExecuteAsync(null);

        var first = await rules.PreviewImportAsync();
        Assert.IsNotNull(first);
        Assert.AreEqual("There are no new always or never rules in this file.", first.Summary);
        Assert.AreEqual(
            "Rules for 2 adapters and the adapters of 1 app will be set. "
                + "An adapter this device doesn't have waits until it is connected.",
            first.Adapters);
        Assert.AreEqual("Import adapters", first.ImportLabel);
        Assert.IsTrue(first.CanImport && first.HasWarning);
        Assert.IsTrue(await rules.ImportAsync(first));
        Assert.AreEqual("Set rules for 2 adapters and the adapters of 1 app.", rules.Notice);

        rules.SetAppAdapters([(FakeApps.Firefox, "Prefers Wi-Fi")], known: true);
        var next = await rules.PreviewImportAsync();
        Assert.IsFalse(next!.HasWarning, "an app has adapters already");
    }

    private sealed class Picker : IFilePicker
    {
        public Task<PickedFile?> PickAsync() =>
            Task.FromResult<PickedFile?>(new PickedFile("rules.txt", [1]));
    }
}
