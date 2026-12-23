using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Rules;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

/// <summary>Every page but Hubs on a device with several hubs, and with one as before.</summary>
[TestClass]
public sealed class SeveralHubsTests
{
    private readonly FakeGateway _gateway = new();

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

    private LanViewModel Lan(AgentStatus status)
    {
        var model = new LanViewModel(
            _gateway,
            new FakeClipboard(),
            new FakeLauncher(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            new ManualDelay().Wait);
        model.Apply(status);
        model.SetActive(true);
        return model;
    }

    private async Task<RulesViewModel> Rules(AgentStatus status, params (string Rule, string Hub)[] via)
    {
        foreach (var (rule, hub) in via)
        {
            _gateway.Rules.Always.Add(SampleRules.Via(SampleRules.Parse(rule), hub));
        }
        var model = new RulesViewModel(_gateway, new NoPicker(), new FakeSaver());
        model.Apply(status);
        await model.LoadCommand.ExecuteAsync(null);
        return model;
    }

    private static RuleRow Rule(RulesViewModel model, string value) =>
        model.Rows.Single(row => row.Value == value);

    // Status and the tray.

    [TestMethod]
    public void One_hub_is_never_named()
    {
        var one = Status(SampleHubs.One());
        var none = Status(Statuses.Connected());

        Assert.AreEqual("Connected", one.Title);
        Assert.AreEqual(none.Subtitle, one.Subtitle);
        Assert.AreEqual(none.TrayLine, one.TrayLine);
        Assert.AreEqual(none.Tooltip, one.Tooltip);
        Assert.AreEqual(none.TrayActionLabel, one.TrayActionLabel);
        Assert.AreEqual("My address", one.AddressLabel);
        Assert.IsFalse(one.IsHubsRowVisible);
        Assert.AreEqual(0, one.TrayHubs.Count);
        CollectionAssert.AreEqual(
            none.Routes.Select(line => line.Label).ToList(),
            one.Routes.Select(line => line.Label).ToList());
        var lan = Lan(SampleHubs.One());
        Assert.IsFalse(lan.HasHubName);
        Assert.AreEqual("5 peers · 4 online", lan.Peers.CountLine);
    }

    [TestMethod]
    public void Status_and_the_tray_name_the_selected_hub()
    {
        var model = Status(SampleHubs.Three());

        Assert.AreEqual("Connected to home", model.Title);
        Assert.AreEqual("My address on home", model.AddressLabel);
        Assert.IsTrue(model.IsHubsRowVisible);
        Assert.AreEqual("2 of 3 connected", model.HubsSummary);
        Assert.IsFalse(model.HasHubsProblem);
        Assert.AreEqual("2 of 3 hubs connected", model.PopupHubsLine);
        Assert.AreEqual("Disconnect home", model.TrayActionLabel);
        CollectionAssert.AreEqual(
            new[]
            {
                new TrayHub(SampleHubs.Home, "home", true, true),
                new TrayHub(SampleHubs.Office, "office", false, true),
                new TrayHub(SampleHubs.Lab, "lab", false, false),
            },
            model.TrayHubs.ToList());
        Assert.IsTrue(model.Tooltip.Length <= 127, model.Tooltip);
        StringAssert.Contains(model.Tooltip, "2 of 3 hubs connected.");
    }

    [TestMethod]
    public void A_hub_that_cant_be_reached_shows_on_the_hubs_row()
    {
        var model = Status(SampleHubs.Three(office: SampleHubs.Lost()));

        Assert.AreEqual("1 of 3 connected", model.HubsSummary);
        Assert.AreEqual("office can't be reached", model.HubsProblem);
    }

    [TestMethod]
    public void Off_says_which_hub_stays_connected()
    {
        var model = Status(SampleHubs.On(Statuses.Off()));

        Assert.AreEqual("home is off", model.Title);
        Assert.AreEqual("office stays connected", model.Subtitle);
        Assert.AreEqual("Connect home with", model.ConnectWithLabel);
        Assert.AreEqual("Connect home", model.TrayActionLabel);
        Assert.AreEqual(TrayMark.OffRules, model.TrayMark);
    }

    [TestMethod]
    public void Long_hub_names_leave_the_tooltip_within_windows_limit()
    {
        var status = SampleHubs.Three();
        SampleHubs.Of(status, SampleHubs.Home).Name = new string('h', 63);

        Assert.IsTrue(Status(status).Tooltip.Length <= 127);
    }

    // Peers and services.

    [TestMethod]
    public void The_lists_say_which_hub_they_are_of()
    {
        var model = Lan(SampleHubs.Three());

        Assert.AreEqual("home", model.HubName);
        Assert.AreEqual("5 peers on home · 4 online", model.Peers.CountLine);
        Assert.AreEqual("5 services on home", model.Services.CountLine);
    }

    [TestMethod]
    public async Task Selecting_another_hub_drops_its_lists_and_late_answers()
    {
        var model = Lan(SampleHubs.Three());
        var late = new TaskCompletionSource<ListPeersResponse>();
        _gateway.PeersReply = () => late.Task;
        model.RefreshCommand.Execute(null);
        var next = new TaskCompletionSource<ListPeersResponse>();
        _gateway.PeersReply = () => next.Task;

        model.Apply(SampleHubs.Selecting(SampleHubs.Three(), SampleHubs.Office));

        Assert.AreEqual("office", model.HubName);
        Assert.AreEqual(LanState.Loading, model.State);
        Assert.AreEqual(0, model.Peers.Rows.Count);

        late.SetResult(new ListPeersResponse { Peers = SampleLan.Peers() });
        await Task.Delay(50);
        Assert.AreEqual(LanState.Loading, model.State, "home's answer came late");

        next.SetResult(new ListPeersResponse { Peers = new PeerList() });
        await Wait.Until(() => model.State == LanState.Ready);
        Assert.AreEqual(0, model.Peers.Rows.Count);
    }

    [TestMethod]
    public async Task Selecting_another_hub_drops_the_saved_list_too()
    {
        var model = Lan(SampleHubs.On(Statuses.Off()));
        await Wait.Until(() => model.SavedSnapshot is not null);
        var reads = _gateway.ServiceReads;
        var next = new TaskCompletionSource<ListServicesResponse>();
        _gateway.ServicesReply = () => next.Task;

        model.Apply(SampleHubs.Selecting(
            SampleHubs.On(Statuses.Off(), office: SampleHubs.IsOff()),
            SampleHubs.Office));

        Assert.IsNull(model.SavedSnapshot);
        Assert.AreEqual(reads + 1, _gateway.ServiceReads);
    }

    private static ServiceRow Service(LanViewModel model, uint port) =>
        model.Services.Groups.SelectMany(group => group.Rows).Single(row => row.Port == port);

    private LanViewModel LanWithLevel(AgentStatus status, bool forHub)
    {
        var services = SampleLan.Services();
        var ssh = services.Services.Single(entry => entry.Service.Port == 22);
        ssh.LocalLevel = AccessLevel.Full;
        ssh.EffectiveLevel = AccessLevel.Full;
        ssh.LocalLevelForProfile = forHub;
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = services });
        return Lan(status);
    }

    [TestMethod]
    public void A_level_for_the_hub_alone_says_so()
    {
        var row = Service(LanWithLevel(SampleHubs.Three(), forHub: true), 22);

        Assert.AreEqual(
            "Access: always, even while GrouPN is off · only while home is selected",
            row.AccessLine);
        Assert.IsTrue(row.HasHubChoice);
        Assert.IsTrue(row.CanSetHubOnly);
        Assert.IsTrue(row.IsForHub);
        Assert.AreEqual("Only while home is selected", row.HubOnlyLabel);

        var everywhere = Service(LanWithLevel(SampleHubs.Three(), forHub: false), 22);
        StringAssert.EndsWith(everywhere.AccessLine, " · set by you");
        Assert.IsFalse(Service(LanWithLevel(SampleHubs.One(), forHub: true), 22).HasHubChoice);
    }

    [TestMethod]
    public async Task Narrowing_a_level_sets_the_hubs_before_it_clears_the_other()
    {
        var model = LanWithLevel(SampleHubs.Three(), forHub: false);

        await model.SetHubOnlyAsync(Service(model, 22), hubOnly: false);
        await model.SetHubOnlyAsync(Service(model, 445), hubOnly: true);
        Assert.AreEqual(0, _gateway.LevelsSet.Count, "nothing to change");

        await model.SetHubOnlyAsync(Service(model, 22), hubOnly: true);

        CollectionAssert.AreEqual(
            new AccessLevel?[] { AccessLevel.Full, null },
            _gateway.LevelsSet.Select(set => set.Level).ToList());
        CollectionAssert.AreEqual(new[] { SampleHubs.Home, null }, _gateway.LevelHubs);
    }

    [TestMethod]
    public async Task A_level_for_the_hub_alone_changes_and_clears_for_that_hub()
    {
        var model = LanWithLevel(SampleHubs.Three(), forHub: true);

        await model.SetLevelAsync(Service(model, 22), LevelText.InternetIndex);
        await model.SetLevelAsync(Service(model, 22), LevelText.DefaultIndex);
        await model.SetHubOnlyAsync(Service(model, 22), hubOnly: false);

        CollectionAssert.AreEqual(
            new AccessLevel?[] { AccessLevel.Internet, null, null, AccessLevel.Full, null },
            _gateway.LevelsSet.Select(set => set.Level).ToList());
        CollectionAssert.AreEqual(
            new[] { SampleHubs.Home, SampleHubs.Home, null, null, SampleHubs.Home },
            _gateway.LevelHubs);
    }

    // Rules.

    [TestMethod]
    public async Task Each_always_rule_says_its_hub_and_what_it_does_now()
    {
        var status = SampleHubs.Three(office: SampleHubs.Lost());
        var model = await Rules(
            status,
            ("shop.example", SampleHubs.Office),
            ("lab.example", SampleHubs.Lab),
            ("old.example", "id-gone"));

        StringAssert.EndsWith(Rule(model, "example.com").Detail, " · selected hub");
        Assert.IsFalse(Rule(model, "media.example.com").Detail.Contains("hub"), "a never rule");
        var shop = Rule(model, "shop.example");
        StringAssert.EndsWith(shop.Detail, " · through office");
        Assert.AreEqual("Skipped: office can't be reached", shop.Problem);
        Assert.IsTrue(shop.HasProblemWarning);
        var lab = Rule(model, "lab.example");
        Assert.AreEqual("lab is off, still used for this rule", lab.Problem);
        Assert.IsTrue(lab.HasProblemNote);
        var old = Rule(model, "old.example");
        Assert.AreEqual("Inactive: its hub was removed", old.Problem);
        Assert.IsTrue(old.IsInactive);
        StringAssert.Contains(old.AccessibleName, "Inactive: its hub was removed");
    }

    [TestMethod]
    public async Task An_off_hub_whose_exit_is_down_skips_its_rules()
    {
        var status = SampleHubs.Three();
        SampleHubs.Of(status, SampleHubs.Lab).ExitUp = false;

        var model = await Rules(status, ("lab.example", SampleHubs.Lab));

        Assert.AreEqual("Skipped: lab can't be reached", Rule(model, "lab.example").Problem);
    }

    [TestMethod]
    public async Task With_one_hub_rules_say_nothing_of_it()
    {
        var model = await Rules(SampleHubs.One(), ("own.example", SampleHubs.Home));

        Assert.IsTrue(model.Rows.All(row => !row.Detail.Contains("hub") && row.Problem is null));
        Assert.IsNull(model.CreateEditor(null).Through);
    }

    [TestMethod]
    public async Task The_uses_of_each_hub_are_counted_when_the_lists_are_read()
    {
        IReadOnlyDictionary<string, int>? uses = null;
        var model = await Rules(
            SampleHubs.Three(),
            ("a.example", SampleHubs.Office),
            ("b.example", SampleHubs.Office));
        model.HubUsesChanged += (_, counted) => uses = counted;

        await model.LoadCommand.ExecuteAsync(null);

        Assert.AreEqual(1, uses!.Count);
        Assert.AreEqual(2, uses[SampleHubs.Office]);
    }

    [TestMethod]
    public async Task A_new_rule_goes_through_the_hub_picked_and_a_never_rule_through_none()
    {
        var model = await Rules(SampleHubs.Three());
        var editor = model.CreateEditor(null);
        CollectionAssert.AreEqual(
            new[] { "Selected hub (home now)", "home", "office", "lab (off)" },
            editor.Through!.Labels.ToList());
        Assert.IsFalse(editor.Through.HasNote);
        editor.Value = "shop.example";
        editor.Through.ChosenIndex = 2;
        Assert.AreEqual(
            "If office can't be reached, GrouPN skips this rule.",
            editor.Through.Note);

        Assert.IsTrue(await model.SaveEditorAsync(editor));
        StringAssert.EndsWith(Rule(model, "shop.example").Detail, " · through office");

        var never = model.CreateEditor(null);
        never.Value = "bank.example";
        never.Through!.ChosenIndex = 3;
        never.ListIndex = RuleEditor.NeverIndex;
        Assert.IsFalse(never.IsThroughShown);
        Assert.IsTrue(await model.SaveEditorAsync(never));
        CollectionAssert.AreEqual(new[] { SampleHubs.Office, null }, _gateway.RuleHubs);
    }

    [TestMethod]
    public async Task Editing_a_rule_keeps_its_hub_unless_another_is_picked()
    {
        var model = await Rules(
            SampleHubs.Three(),
            ("shop.example", SampleHubs.Office),
            ("old.example", "id-gone"));

        var kept = model.CreateEditor(Rule(model, "shop.example"));
        Assert.AreEqual(2, kept.Through!.ChosenIndex);
        kept.Value = "shop2.example";
        Assert.IsTrue(await model.SaveEditorAsync(kept));
        StringAssert.EndsWith(Rule(model, "shop2.example").Detail, " · through office");

        var gone = model.CreateEditor(Rule(model, "old.example"));
        Assert.AreEqual("A removed hub", gone.Through!.Labels[gone.Through.ChosenIndex]);
        Assert.IsTrue(gone.Through.HasNote);
        gone.Through.ChosenIndex = 0;
        Assert.IsTrue(await model.SaveEditorAsync(gone));
        CollectionAssert.AreEqual(new[] { null, "" }, _gateway.RuleHubs);
        Assert.IsFalse(Rule(model, "old.example").IsInactive);
    }

    [TestMethod]
    [DataRow("tcp/3000", "tcp/3000")]
    [DataRow("TCP/3000", "tcp/3000")]
    [DataRow("udp/5000-6000", "udp/5000-6000")]
    public void Ports_are_read_as_the_agent_stores_them(string typed, string stored)
    {
        var parsed = RuleText.Parse(typed, DomainMatch.WithSubdomains);

        Assert.IsNull(parsed.Error);
        Assert.AreEqual(stored, parsed.Rule!.Port);
    }

    [TestMethod]
    [DataRow("tcp/")]
    [DataRow("tcp/0")]
    [DataRow("tcp/70000")]
    [DataRow("tcp/90-80")]
    [DataRow("udp/http")]
    public void Bad_ports_are_refused_in_the_form(string typed)
    {
        var parsed = RuleText.Parse(typed, DomainMatch.WithSubdomains);

        Assert.IsNull(parsed.Rule);
        StringAssert.StartsWith(parsed.Error, $"{typed} ");
    }

    [TestMethod]
    public async Task A_port_rule_is_listed_last_and_can_be_edited()
    {
        _gateway.Rules.Always.Insert(0, SampleRules.Parse("tcp/3000"));
        var model = await Rules(Statuses.Connected());

        Assert.AreEqual("tcp/3000", model.Rows[^1].Value);
        Assert.IsTrue(model.Rows[^1].CanEditValue);
        var editor = model.CreateEditor(model.Rows[^1]);
        Assert.IsTrue(editor.IsPortsNoteShown);
        Assert.IsFalse(editor.IsMatchShown);
        editor.Value = "tcp/3000-3010";
        Assert.IsTrue(await model.SaveEditorAsync(editor));
        Assert.AreEqual("tcp/3000-3010", model.Rows[^1].Value);
    }

    // Admin.

    private readonly FakeSshAgent _agent = new();

    private AdminFixture Admin => new(
        _gateway,
        _agent,
        new FakeSaver(),
        new FakeClipboard(),
        new FixedTime());

    [TestMethod]
    public async Task Selecting_another_hub_locks_admin_and_forgets_the_one_before()
    {
        var admin = await Admin.UnlockedAdmin();
        admin.Apply(SampleHubs.Three());
        Assert.IsTrue(admin.Session.IsUnlocked, "the hub was always this one");
        Assert.AreEqual("Admin for home", admin.Title);
        await Wait.Until(() => admin.Peers.Rows.Count > 0);

        admin.Apply(SampleHubs.Selecting(SampleHubs.Three(), SampleHubs.Office));

        Assert.IsFalse(admin.Session.IsUnlocked);
        Assert.AreEqual(AdminSection.Unlock, admin.Section);
        Assert.AreEqual(Strings.AdminLockedHub, admin.UnlockError);
        Assert.AreEqual(0, admin.Peers.Rows.Count);
        Assert.AreEqual("office", admin.HubName);
    }

    [TestMethod]
    public async Task An_unlock_of_the_hub_before_does_not_unlock_the_next()
    {
        var admin = Admin.NewAdmin();
        admin.Apply(SampleHubs.Three());
        admin.Open();
        await Wait.Until(() => admin.SelectedKey is not null);
        var answer = new TaskCompletionSource<RunAdminActionResponse>();
        _gateway.RunReply = _ => answer.Task;
        var unlock = admin.UnlockCommand.ExecuteAsync(null);

        admin.Apply(SampleHubs.Selecting(SampleHubs.Three(), SampleHubs.Office));
        answer.SetResult(new RunAdminActionResponse
        {
            Outcome = Admins.Outcome(new AdminAction { Unlock = new AdminAction.Types.Unlock() }),
        });
        await unlock;

        Assert.IsFalse(admin.Session.IsUnlocked);
        Assert.AreEqual(AdminSection.Unlock, admin.Section);
        Assert.IsTrue(admin.UnlockCommand.CanExecute(null));
    }

    [TestMethod]
    public void The_admin_forms_use_the_selected_hubs_network()
    {
        var admin = Admin.NewAdmin();
        admin.Apply(SampleHubs.Selecting(SampleHubs.Three(), SampleHubs.Office));

        var form = admin.Peers.NewAddForm();

        Assert.AreEqual("10.67.0.", form.Host.Prefix);
        form.Subnets = "10.67.0.0/16";
        Assert.IsTrue(form.HasSubnetsError);
        form.Subnets = "10.66.0.0/24";
        Assert.IsFalse(form.HasSubnetsError);
        var row = new AdminPeerRow("nas-04", DeviceKind.Node, "10.67.0.24", "");
        var field = admin.Peers.NewMoveField(row);
        Assert.AreEqual("10.67.0.", field.Prefix);
        field.Input = "24";
        Assert.AreEqual(Strings.AdminMoveSameAddress, field.Error);
    }

    [TestMethod]
    public void An_agent_that_lists_no_hubs_gives_the_network_by_its_address()
    {
        var status = Statuses.Connected();
        status.Address = "10.70.0.5";
        var admin = Admin.NewAdmin();

        admin.Apply(status);

        Assert.AreEqual("10.70.0.", admin.Peers.NewAddForm().Host.Prefix);
    }

    // Importing a bundle.

    private static readonly PickedFile File = new("shop.groupn", [1, 2, 3]);

    private async Task<FirstRunViewModel> Review(HubsNow now, BundleSummary summary)
    {
        _gateway.PreviewReply = _ => new PreviewBundleResponse { Summary = summary };
        var model = new FirstRunViewModel(_gateway, new NoPicker()) { Now = () => now };
        await model.LoadAsync(File);
        return model;
    }

    private static HubsNow Now(AgentStatus status, uint max = 8) =>
        new(HubText.InOrder(status.Profiles), max, Profile.Lan);

    [TestMethod]
    public async Task A_bundle_of_another_hub_is_added_under_the_name_typed()
    {
        var model = await Review(
            Now(SampleHubs.Three()),
            Bundles.For("id-shop", "hub-70", "10.70.0"));
        ImportDone? done = null;
        model.Imported += (_, imported) => done = imported;

        Assert.AreEqual(ImportKind.Add, model.ImportKind);
        Assert.AreEqual("Add hub", model.Title);
        Assert.AreEqual("hub-70", model.HubName);
        Assert.AreEqual("Add and connect", model.ImportLabel);
        Assert.AreEqual("Add only", model.ImportOnlyLabel);
        Assert.AreEqual(
            "home stays your selected hub. hub-70 carries only its own LAN until you select it "
                + "or a rule uses it.",
            model.HubNote);
        model.HubName = "my shop";
        Assert.IsTrue(model.HasNameError);
        Assert.IsFalse(model.ImportAndConnectCommand.CanExecute(null));
        model.HubName = "shop ";

        await model.ImportAndConnectCommand.ExecuteAsync(null);

        CollectionAssert.AreEqual(new[] { "shop" }, _gateway.ImportNames);
        Assert.IsFalse(_gateway.LastImport!.Value.Connect, "connecting is a call of its own");
        Assert.AreEqual(new ImportDone("id-shop", true), done);
    }

    [TestMethod]
    public async Task A_new_bundle_for_the_selected_hub_keeps_its_profile_and_reconnects()
    {
        var model = await Review(
            Now(SampleHubs.Three()),
            Bundles.For(SampleHubs.Home, "home", "10.66.0"));

        Assert.AreEqual(ImportKind.Replace, model.ImportKind);
        Assert.AreEqual("Replace home", model.Title);
        Assert.AreEqual("10.66.0.21", model.AddressNow);
        Assert.AreEqual("10.66.0.30", model.Address);
        Assert.AreEqual("New address", model.AddressLabel);
        Assert.IsFalse(model.HasSecondImport);

        await model.ImportAndConnectCommand.ExecuteAsync(null);

        Assert.AreEqual((Profile.Lan, true), _gateway.LastImport);
        CollectionAssert.AreEqual(new string?[] { null }, _gateway.ImportNames);
    }

    [TestMethod]
    [DataRow(true)]
    [DataRow(false)]
    public async Task A_new_bundle_leaves_an_off_or_unselected_hub_as_it_is(bool office)
    {
        var status = office ? SampleHubs.Three() : SampleHubs.On(Statuses.Off());
        var model = await Review(Now(status), office
            ? Bundles.For(SampleHubs.Office, "office", "10.67.0")
            : Bundles.For(SampleHubs.Home, "home", "10.66.0"));

        await model.ImportAndConnectCommand.ExecuteAsync(null);

        Assert.IsFalse(_gateway.LastImport!.Value.Connect);
    }

    [TestMethod]
    public async Task A_full_device_can_replace_a_hub_but_not_add_one()
    {
        var now = Now(SampleHubs.Three(), max: 3);

        var added = await Review(now, Bundles.For("id-shop", "hub-70", "10.70.0"));
        Assert.IsTrue(added.HasLimitNote);
        Assert.IsFalse(added.ImportOnlyCommand.CanExecute(null));

        var replaced = await Review(now, Bundles.For(SampleHubs.Office, "office", "10.67.0"));
        Assert.IsFalse(replaced.HasLimitNote);
        Assert.IsTrue(replaced.ImportAndConnectCommand.CanExecute(null));
    }

    [TestMethod]
    public async Task The_first_hub_is_imported_as_before()
    {
        var model = await Review(HubsNow.None, Bundles.For("id-home", "hub-66", "10.66.0"));

        Assert.AreEqual(ImportKind.First, model.ImportKind);
        Assert.IsNull(model.Title);
        Assert.IsFalse(model.HasHubNote);
        await model.ImportAndConnectCommand.ExecuteAsync(null);
        Assert.AreEqual((Profile.Full, true), _gateway.LastImport);
        CollectionAssert.AreEqual(new string?[] { null }, _gateway.ImportNames);
    }

    private sealed class NoPicker : IFilePicker
    {
        public Task<PickedFile?> PickAsync() => Task.FromResult<PickedFile?>(null);
    }
}
