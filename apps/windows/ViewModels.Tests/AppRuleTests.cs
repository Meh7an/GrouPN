using GrouPN.Agent.V1;
using GrouPN.ViewModels.Rules;

namespace GrouPN.ViewModels.Tests;

/// <summary>Firefox installed, Discord running, Windows Terminal from the Store.</summary>
internal sealed class FakeApps : IAppCatalog
{
    public const string Firefox = @"C:\Program Files\Mozilla Firefox\firefox.exe";

    public const string Discord = @"C:\Users\mehran\AppData\Local\Discord\app-1.0.9198\Discord.exe";

    public const string Terminal =
        @"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.21.2361.0_x64__8wekyb3d8bbwe\WindowsTerminal.exe";

    public List<AppCandidate> Apps { get; } =
    [
        new(Firefox, "Firefox", IsRunning: false, IsStoreApp: false),
        new(Discord, "Discord", IsRunning: true, IsStoreApp: false),
        new(Terminal, "Windows Terminal", IsRunning: false, IsStoreApp: true),
    ];

    public AppCandidate? Browsed { get; set; }

    /// <summary>What ListAsync throws, as the device's catalog can.</summary>
    public Exception? Failure { get; set; }

    public Task<IReadOnlyList<AppCandidate>> ListAsync() =>
        Failure is { } failure
            ? Task.FromException<IReadOnlyList<AppCandidate>>(failure)
            : Task.FromResult<IReadOnlyList<AppCandidate>>([.. Apps]);

    public Task<AppCandidate?> BrowseAsync() => Task.FromResult(Browsed);

    public AppCandidate? Describe(string path) =>
        Apps.FirstOrDefault(app => RuleText.SameApp(app.Path, path));
}

[TestClass]
public sealed class AppRuleTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeApps _apps = new();

    private async Task<RulesViewModel> Loaded(AppEnforcement enforcement = AppEnforcement.BestEffort)
    {
        _gateway.Rules.Always.Insert(0, SampleRules.Parse("app:" + FakeApps.Firefox));
        _gateway.Rules.Never.Add(SampleRules.Parse(@"app:D:\Games\steam.exe"));
        var model = new RulesViewModel(_gateway, new NoFile(), new FakeSaver(), _apps);
        await model.LoadCommand.ExecuteAsync(null);
        var status = Statuses.Connected(always: 4, never: 3);
        status.AppRules = new AppRuleStatus { Stored = 2, Active = 2, Enforcement = enforcement };
        model.Apply(status);
        return model;
    }

    [TestMethod]
    public void App_values_parse_as_the_agent_checks_them()
    {
        var parsed = RuleText.Parse("app:" + FakeApps.Firefox, DomainMatch.WithSubdomains);
        Assert.AreEqual(FakeApps.Firefox, parsed.Rule?.App.Id);
        Assert.IsNotNull(RuleText.Parse("app:", DomainMatch.WithSubdomains).Error);
        Assert.IsNotNull(RuleText.Parse("app:a\u0001b", DomainMatch.WithSubdomains).Error);
        Assert.IsTrue(RuleText.SameApp(
            "c:/program files/mozilla firefox/FIREFOX.EXE",
            FakeApps.Firefox));
    }

    [TestMethod]
    public async Task App_rules_lead_the_list_with_name_and_path()
    {
        var model = await Loaded();

        var firefox = model.Rows[0];
        Assert.IsTrue(firefox.IsApp);
        Assert.AreEqual("Firefox", firefox.Display);
        Assert.AreEqual(@"App · C:\Program Files\Mozilla Firefox\firefox.exe", firefox.Detail);
        Assert.AreEqual(FakeApps.Firefox, firefox.AppPath);
        Assert.IsTrue(firefox.IsAppFound);
        Assert.IsFalse(firefox.CanEditValue);
        Assert.AreEqual("Remove Firefox", firefox.RemoveLabel);
        Assert.AreEqual("More options for Firefox", firefox.OptionsName);

        var steam = model.Rows[1];
        Assert.AreEqual("steam.exe", steam.Display);
        Assert.AreEqual("App · not found on this device", steam.Detail);
        Assert.IsFalse(steam.IsAppFound);
        Assert.AreEqual("Never via VPN, steam.exe, App · not found on this device", steam.AccessibleName);
        Assert.IsTrue(model.Rows.Skip(2).All(row => !row.IsApp));
    }

    [TestMethod]
    public async Task The_apps_filter_shows_only_app_rules()
    {
        var model = await Loaded();

        Assert.AreEqual("Apps · 2", model.AppsLabel);
        Assert.AreEqual("All · 7", model.AllLabel);
        model.Filter = RuleFilter.Apps;
        CollectionAssert.AreEqual(
            new[] { "Firefox", "steam.exe" },
            model.Rows.Select(row => row.Display).ToList());
    }

    [TestMethod]
    public async Task The_note_follows_how_far_this_device_applies_app_rules()
    {
        var model = await Loaded();
        StringAssert.StartsWith(model.AppsNote, "App rules are best-effort on Windows. GrouPN looks up");
        Assert.IsFalse(model.IsAppsNoteWarning);

        var status = Statuses.Connected(always: 4, never: 3);
        status.AppRules = new AppRuleStatus { Stored = 2, Enforcement = AppEnforcement.NotYet };
        model.Apply(status);
        Assert.AreEqual("App rules are saved, but this device does not apply them yet.", model.AppsNote);
        Assert.IsTrue(model.IsAppsNoteWarning);

        status.AppRules = new AppRuleStatus { Stored = 2, Enforcement = AppEnforcement.Exact };
        model.Apply(status);
        Assert.IsFalse(model.HasAppsNote);
    }

    [TestMethod]
    public async Task A_rule_the_agent_can_never_apply_is_marked()
    {
        var model = await Loaded();
        var status = Statuses.Connected(always: 4, never: 3);
        status.AppRules = new AppRuleStatus
        {
            Stored = 2,
            Enforcement = AppEnforcement.BestEffort,
            NotEnforceable = { @"D:\Games\steam.exe" },
        };

        model.Apply(status);

        Assert.AreEqual(
            "App · not found on this device · This device can't apply this rule",
            model.Rows[1].Detail);
    }

    [TestMethod]
    public async Task The_picker_lists_searches_and_says_when_nothing_matches()
    {
        var model = await Loaded();
        var picker = model.CreateAppPicker();
        var said = new List<string>();
        picker.Announced += (_, text) => said.Add(text);
        await picker.LoadCommand.ExecuteAsync(null);

        CollectionAssert.AreEqual(new[] { "3 apps found" }, said);
        Assert.IsFalse(picker.HasNoApps);
        CollectionAssert.AreEqual(
            new[] { "Discord", "Firefox", "Windows Terminal" },
            picker.Choices.Select(choice => choice.Name).ToList());
        Assert.AreEqual(@"Running · " + FakeApps.Discord, picker.Choices[0].Line);
        Assert.AreEqual("In Always via VPN · " + FakeApps.Firefox, picker.Choices[1].Line);
        Assert.AreEqual("Store app · add it again after it updates", picker.Choices[2].Line);

        picker.Search = "term";
        CollectionAssert.AreEqual(
            new[] { "Windows Terminal" },
            picker.Choices.Select(choice => choice.Name).ToList());
        picker.Search = "torrent";
        Assert.AreEqual("No app matches \"torrent\"", picker.NoMatch);
        Assert.AreEqual(0, picker.Choices.Count);
    }

    [TestMethod]
    public async Task A_device_with_no_apps_says_so_and_points_to_browse()
    {
        _apps.Apps.Clear();
        var model = await Loaded();
        var picker = model.CreateAppPicker();
        var said = new List<string>();
        picker.Announced += (_, text) => said.Add(text);

        await picker.LoadCommand.ExecuteAsync(null);

        Assert.AreEqual("No apps found", picker.NoApps);
        StringAssert.EndsWith(picker.NoAppsHint, "Browse for the app's .exe file instead.");
        CollectionAssert.AreEqual(
            new[] { "No apps found. Apps not in the Start menu and not running now are not listed. Browse for the app's .exe file instead." },
            said);

        picker.Search = "torrent";
        Assert.IsFalse(picker.HasNoApps);
        Assert.IsTrue(picker.HasNoMatch);
    }

    [TestMethod]
    public async Task A_list_that_cannot_be_read_says_so_and_browse_still_adds()
    {
        _apps.Failure = new UnauthorizedAccessException();
        _apps.Browsed = new AppCandidate(@"E:\Tools\putty.exe", "PuTTY", false, false);
        var model = await Loaded();
        var picker = model.CreateAppPicker();
        var said = new List<string>();
        picker.Announced += (_, text) => said.Add(text);

        await picker.LoadCommand.ExecuteAsync(null);

        Assert.IsFalse(picker.IsLoading);
        Assert.AreEqual("Couldn't list the apps on this device", picker.NoApps);
        StringAssert.StartsWith(picker.NoAppsHint, "Browse for the app's .exe file instead.");
        StringAssert.StartsWith(said.Single(), "Couldn't list the apps on this device. Browse for");

        await picker.BrowseCommand.ExecuteAsync(null);

        Assert.IsFalse(picker.HasNoApps);
        Assert.AreEqual("PuTTY", picker.Chosen?.Name);
        Assert.AreEqual("PuTTY chosen", said.Last());
    }

    [TestMethod]
    public async Task Adding_with_nothing_chosen_or_an_app_in_a_list_is_refused_in_place()
    {
        var model = await Loaded();
        var picker = model.CreateAppPicker();
        await picker.LoadCommand.ExecuteAsync(null);

        Assert.IsFalse(await model.SaveAppPickerAsync(picker));
        Assert.AreEqual("Choose an app from the list, or browse for its .exe file.", picker.ChoiceError);

        picker.Chosen = picker.Choices.Single(choice => choice.Name == "Firefox");
        picker.ListIndex = AppPicker.NeverIndex;
        Assert.IsFalse(await model.SaveAppPickerAsync(picker));
        StringAssert.StartsWith(picker.ChoiceError, "Firefox is already in Always via VPN");
        Assert.AreEqual(0, _gateway.RuleChanges.Count);
    }

    [TestMethod]
    public async Task A_chosen_app_is_added_by_its_path()
    {
        var model = await Loaded();
        var picker = model.CreateAppPicker();
        await picker.LoadCommand.ExecuteAsync(null);

        picker.Chosen = picker.Choices[0];
        Assert.AreEqual("Add Discord", picker.SaveLabel);
        Assert.IsTrue(await model.SaveAppPickerAsync(picker));

        CollectionAssert.AreEqual(new[] { "add always app:" + FakeApps.Discord }, _gateway.RuleChanges);
        Assert.IsTrue(model.Rows.Any(row => row.Display == "Discord"));
    }

    [TestMethod]
    public async Task Browsing_adds_the_executable_to_the_list_chosen()
    {
        _apps.Browsed = new AppCandidate(@"E:\Tools\putty.exe", "PuTTY", false, false);
        var model = await Loaded();
        var picker = model.CreateAppPicker();
        await picker.LoadCommand.ExecuteAsync(null);
        picker.Search = "nothing like it";

        await picker.BrowseCommand.ExecuteAsync(null);

        Assert.AreEqual("", picker.Search);
        Assert.AreEqual("PuTTY", picker.Chosen?.Name);
        Assert.AreEqual(4, picker.Choices.Count);
    }

    [TestMethod]
    public void An_error_names_an_app_rule_by_its_file_name()
    {
        var error = new Error
        {
            Rule = new RuleError
            {
                AlreadyInList = new RuleError.Types.AlreadyInList
                {
                    Rule = SampleRules.Parse("app:" + FakeApps.Firefox),
                    List = RuleList.Always,
                },
            },
        };

        StringAssert.StartsWith(Names.For(error), "firefox.exe is already in Always via VPN");
    }

    private sealed class NoFile : IFilePicker
    {
        public Task<PickedFile?> PickAsync() => Task.FromResult<PickedFile?>(null);
    }
}
