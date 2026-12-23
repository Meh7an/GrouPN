using System.Collections.Concurrent;
using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Diagnostics;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Rules;
using GrouPN.ViewModels.Settings;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class ShellViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly ManualDelay _delay = new();
    private readonly CancellationTokenSource _stop = new();

    private (ShellViewModel Shell, Task Running) Start()
    {
        var status = new StatusViewModel(
            _gateway,
            new FakeClipboard(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        var firstRun = new FirstRunViewModel(_gateway, new NoPicker());
        var lan = new LanViewModel(
            _gateway,
            new FakeClipboard(),
            new FakeLauncher(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        var admin = new AdminViewModel(
            _gateway,
            new FakeSshAgent(),
            new FakeSaver(),
            new FakeClipboard(),
            new FixedTime());
        var rules = new RulesViewModel(_gateway, new NoPicker(), new FakeSaver());
        var diagnostics = new DiagnosticsViewModel(
            _gateway,
            new FakeSaver(),
            new FixedTime(),
            CultureInfo.InvariantCulture);
        var settings = new SettingsViewModel(
            _gateway,
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        var shell = new ShellViewModel(
            _gateway,
            status,
            new HubsViewModel(_gateway, new FakeClipboard()),
            firstRun,
            lan,
            rules,
            admin,
            diagnostics,
            settings,
            _delay.Wait);
        return (shell, shell.RunAsync(_stop.Token));
    }

    [TestCleanup]
    public void Stop() => _stop.Cancel();

    [TestMethod]
    public async Task Admin_opens_from_more_and_back_leads_through_its_hub()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        shell.ShowAdminCommand.Execute(null);
        Assert.AreEqual(ShellPage.Admin, shell.Page);
        Assert.IsTrue(shell.IsBackVisible);
        await Wait.Until(() => shell.Admin.SelectedKey is not null);
        await shell.Admin.UnlockCommand.ExecuteAsync(null);
        await Wait.Until(() => shell.Admin.Section == AdminSection.Hub);
        shell.Admin.OpenSectionCommand.Execute(AdminSection.AuditLog);

        shell.BackCommand.Execute(null);
        Assert.AreEqual(AdminSection.Hub, shell.Admin.Section);
        Assert.AreEqual(ShellPage.Admin, shell.Page);
        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
    }

    [TestMethod]
    public async Task Starts_on_the_starting_page_until_the_first_status()
    {
        var (shell, _) = Start();
        Assert.AreEqual(ShellPage.Starting, shell.Page);
        Assert.IsFalse(shell.IsSwitcherVisible);

        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.IsTrue(shell.IsSwitcherVisible);
    }

    [TestMethod]
    public async Task A_status_without_a_profile_shows_first_run()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.FirstRun());
        await Wait.Until(() => shell.Page == ShellPage.FirstRun);
        Assert.AreEqual("Set up GrouPN", shell.Heading);

        _gateway.Push(Statuses.Connecting());
        await Wait.Until(() => shell.Page == ShellPage.Main);
    }

    [TestMethod]
    public async Task A_missing_agent_shows_the_unreachable_page_and_retries()
    {
        _gateway.Unavailable = true;
        var (shell, _) = Start();
        await Wait.Until(() => shell.Page == ShellPage.Unreachable);
        Assert.AreEqual("GrouPN · Can't reach the service", shell.Status.TrayLine);
        Assert.AreEqual(1, _gateway.Watches);

        _gateway.Unavailable = false;
        _gateway.Push(Statuses.Connected());
        _delay.ReleaseAll();
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.AreEqual(2, _gateway.Watches);
        Assert.AreEqual(HeroState.Connected, shell.Status.HeroState);
    }

    [TestMethod]
    public async Task Try_again_retries_without_waiting()
    {
        _gateway.Unavailable = true;
        var (shell, _) = Start();
        await Wait.Until(() => _delay.Pending == 1);

        shell.RetryCommand.Execute(null);

        await Wait.Until(() => _gateway.Watches == 2);
    }

    [TestMethod]
    public async Task A_stream_the_agent_ends_counts_as_unreachable_once_the_grace_is_over()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        _gateway.EndStream();

        await Wait.Until(() => shell.Status.IsServiceReconnecting);
        Assert.AreEqual(ShellPage.Main, shell.Page);
        await Wait.Until(() => _delay.PendingDurations.Contains(ShellViewModel.GraceTime));
        _delay.Release(ShellViewModel.GraceTime);
        await Wait.Until(() => shell.Page == ShellPage.Unreachable);
        Assert.IsFalse(shell.Status.IsReachable);
        Assert.IsFalse(shell.Status.IsServiceReconnecting);
    }

    [TestMethod]
    public async Task The_grace_asks_again_at_half_a_second_one_and_two_then_shows_unreachable()
    {
        var half = TimeSpan.FromSeconds(0.5);
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        _gateway.Unavailable = true;

        _gateway.EndStream();

        await Wait.Until(() => _delay.PendingDurations.Contains(half));
        Assert.IsTrue(shell.Status.IsServiceReconnecting);
        Assert.AreEqual(HeroState.Connected, shell.Status.HeroState);
        Assert.IsFalse(shell.Status.CanSwitch);
        CollectionAssert.AreEqual(
            new[] { ShellViewModel.GraceTime, half },
            _delay.PendingDurations.ToList());

        _delay.Release(half);
        await Wait.Until(() => _gateway.Watches == 2 && _delay.PendingDurations.Contains(half));
        _delay.Release(half);
        var second = TimeSpan.FromSeconds(1);
        await Wait.Until(() => _gateway.Watches == 3 && _delay.PendingDurations.Contains(second));
        _delay.Release(second);
        await Wait.Until(() => _gateway.Watches == 4);

        // The last retry failed at 2 s; the page waits for the rest of the 5 s.
        Assert.AreEqual(ShellPage.Main, shell.Page);
        Assert.IsTrue(shell.Status.IsServiceReconnecting);
        _delay.Release(ShellViewModel.GraceTime);
        await Wait.Until(() => shell.Page == ShellPage.Unreachable);
        await Wait.Until(() => _delay.PendingDurations.Contains(ShellViewModel.RetryInterval));
        Assert.AreEqual(4, _gateway.Watches);
    }

    [TestMethod]
    public async Task A_status_during_the_grace_ends_it_without_the_unreachable_page()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        _gateway.EndStream();
        await Wait.Until(() => shell.Status.IsServiceReconnecting);
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => _delay.PendingDurations.Contains(TimeSpan.FromSeconds(0.5)));
        _delay.Release(TimeSpan.FromSeconds(0.5));

        await Wait.Until(() => shell.Status.HeroState == HeroState.Off);
        Assert.IsFalse(shell.Status.IsServiceReconnecting);
        Assert.IsTrue(shell.Status.IsReachable);
        Assert.AreEqual(ShellPage.Main, shell.Page);
        await Wait.Until(() => _delay.Pending == 0);
    }

    [TestMethod]
    public async Task A_grace_keeps_a_secondary_page_and_a_status_after_it_still_does()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        shell.ShowDiagnosticsCommand.Execute(null);

        _gateway.EndStream();
        await Wait.Until(() => shell.Status.IsServiceReconnecting);
        Assert.AreEqual(ShellPage.Diagnostics, shell.Page);
        _gateway.Push(Statuses.Connected());
        // The grace shows before its first wait begins; releasing that wait earlier is a no-op.
        await Wait.Until(() => _delay.PendingDurations.Contains(TimeSpan.FromSeconds(0.5)));
        _delay.Release(TimeSpan.FromSeconds(0.5));

        await Wait.Until(() => !shell.Status.IsServiceReconnecting);
        Assert.AreEqual(ShellPage.Diagnostics, shell.Page);
    }

    [TestMethod]
    public async Task Diagnostics_opens_from_more_follows_the_status_and_back_returns()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        shell.ShowDiagnosticsCommand.Execute(null);
        Assert.AreEqual(ShellPage.Diagnostics, shell.Page);
        Assert.IsTrue(shell.IsBackVisible);
        Assert.IsFalse(shell.IsSwitcherVisible);
        Assert.IsFalse(shell.ShowDiagnosticsCommand.CanExecute(null));
        Assert.AreEqual("Off", shell.Diagnostics.Rows[0].Value);

        _gateway.Push(Statuses.CrashLoop());
        await Wait.Until(() => shell.Diagnostics.Rows[0].Value == "Connected since 09:14");
        Assert.AreEqual(ShellPage.Diagnostics, shell.Page);

        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
    }

    [TestMethod]
    public async Task Settings_opens_from_more_reads_the_updates_and_back_stops_the_reads()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.AreEqual(0, _gateway.UpdateReads);

        shell.ShowSettingsCommand.Execute(null);
        Assert.AreEqual(ShellPage.Settings, shell.Page);
        Assert.IsTrue(shell.IsBackVisible);
        Assert.IsFalse(shell.IsSwitcherVisible);
        Assert.IsFalse(shell.ShowSettingsCommand.CanExecute(null));
        await Wait.Until(() => shell.Settings.IsLoaded);
        Assert.AreEqual(1, _gateway.UpdateReads);
        Assert.IsTrue(
            _delay.PendingDurations.Contains(SettingsViewModel.RefreshInterval));

        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
        Assert.IsFalse(
            _delay.PendingDurations.Contains(SettingsViewModel.RefreshInterval));
    }

    [TestMethod]
    public async Task Import_bundle_is_a_secondary_page_with_back()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        shell.ShowImportCommand.Execute(null);
        Assert.AreEqual(ShellPage.Import, shell.Page);
        Assert.IsTrue(shell.IsBackVisible);
        Assert.IsFalse(shell.IsSwitcherVisible);
        Assert.AreEqual("Import bundle", shell.Heading);
        Assert.IsFalse(shell.ShowImportCommand.CanExecute(null));

        // A status while importing keeps the page.
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Status.HeroState == HeroState.Connected);
        Assert.AreEqual(ShellPage.Import, shell.Page);

        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
    }

    [TestMethod]
    public async Task A_finished_import_returns_to_the_views()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        shell.ShowImportCommand.Execute(null);

        await shell.FirstRun.LoadAsync(new PickedFile("laptop-07.groupn", [1, 2, 3]));
        await shell.FirstRun.ImportOnlyCommand.ExecuteAsync(null);

        Assert.AreEqual(ShellPage.Main, shell.Page);
    }

    [TestMethod]
    public async Task The_lan_is_read_only_while_peers_or_services_shows()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.AreEqual(0, _gateway.PeerReads);

        shell.ShowView(ShellView.Services);
        await Wait.Until(() => shell.Lan.State == LanState.Ready);
        Assert.AreEqual(1, _gateway.PeerReads);

        shell.ShowView(ShellView.Status);
        await Wait.Until(() => _delay.Pending == 0);
    }

    [TestMethod]
    public async Task Edit_rules_opens_the_rules_view_which_reads_the_lists_and_follows_status()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Down());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.AreEqual(0, _gateway.RuleReads);

        shell.ShowRulesCommand.Execute(null);

        Assert.AreEqual(ShellView.Rules, shell.View);
        await Wait.Until(() => shell.Rules.IsLoaded);
        Assert.AreEqual(1, _gateway.RuleReads);
        Assert.AreEqual(5, shell.Rules.Rows.Count);
        Assert.IsTrue(shell.Rules.IsBypassed);
        Assert.AreEqual(0, _gateway.PeerReads);
    }

    [TestMethod]
    public async Task The_trays_all_peers_opens_the_peers_view()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        shell.ShowPeersCommand.Execute(null);

        Assert.AreEqual(ShellView.Peers, shell.View);
    }

    [TestMethod]
    public async Task A_peer_opens_as_a_secondary_page_with_back()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        shell.ShowView(ShellView.Peers);
        await Wait.Until(() => shell.Lan.State == LanState.Ready);

        shell.OpenPeer(shell.Lan.Peers.Rows.Single(row => row.Name == "nas-04"));
        Assert.AreEqual(ShellPage.PeerDetail, shell.Page);
        Assert.AreEqual("nas-04", shell.Lan.Detail?.Name);
        Assert.IsTrue(shell.IsBackVisible);
        Assert.IsFalse(shell.IsSwitcherVisible);

        // A status while on the peer's page keeps it.
        _gateway.Push(Statuses.Connected(always: 1));
        await Wait.Until(() => shell.Status.RulesSummary == "1 always via VPN, 2 never via VPN");
        Assert.AreEqual(ShellPage.PeerDetail, shell.Page);

        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
        Assert.AreEqual(ShellView.Peers, shell.View);
    }

    [TestMethod]
    public async Task This_devices_services_open_from_services_in_any_state_with_back()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.IsFalse(shell.IsServicesViewShown);

        shell.ShowView(ShellView.Services);
        Assert.IsTrue(shell.IsServicesViewShown);
        await Wait.Until(() => shell.Local.IsLoaded);
        Assert.AreEqual("This device's services · 1 announced", shell.Local.LinkLabel);

        shell.ShowLocalServicesCommand.Execute(null);
        Assert.AreEqual(ShellPage.LocalServices, shell.Page);
        Assert.IsTrue(shell.IsBackVisible);
        Assert.IsFalse(shell.IsServicesViewShown);
        Assert.IsFalse(shell.ShowLocalServicesCommand.CanExecute(null));
        await Wait.Until(() => _gateway.LocalReads == 2);

        // A status while on the page keeps it.
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Status.HeroState == HeroState.Connected);
        Assert.AreEqual(ShellPage.LocalServices, shell.Page);

        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
        Assert.AreEqual(ShellView.Services, shell.View);
    }

    [TestMethod]
    public void Page_announcements_name_the_page_that_replaced_the_views_and_the_state_after_it()
    {
        Assert.AreEqual(
            ProductText.UnreachableTitle,
            ShellViewModel.PageAnnouncement(ShellPage.Main, ShellPage.Unreachable, "Connected"));
        Assert.AreEqual(
            ProductText.UnreachableTitle,
            ShellViewModel.PageAnnouncement(ShellPage.Starting, ShellPage.Unreachable, ""));
        Assert.AreEqual(
            "Set up GrouPN",
            ShellViewModel.PageAnnouncement(ShellPage.Main, ShellPage.FirstRun, "Off"));
        Assert.AreEqual(
            "Connected",
            ShellViewModel.PageAnnouncement(ShellPage.Unreachable, ShellPage.Main, "Connected"));
        Assert.AreEqual(
            "Off",
            ShellViewModel.PageAnnouncement(ShellPage.FirstRun, ShellPage.Main, "Off"));
        // The app's own start, and moves the user made, say nothing more.
        Assert.IsNull(ShellViewModel.PageAnnouncement(ShellPage.Starting, ShellPage.FirstRun, ""));
        Assert.IsNull(ShellViewModel.PageAnnouncement(ShellPage.Starting, ShellPage.Main, "Off"));
        Assert.IsNull(
            ShellViewModel.PageAnnouncement(ShellPage.Main, ShellPage.Diagnostics, "Off"));
        Assert.IsNull(ShellViewModel.PageAnnouncement(ShellPage.PeerDetail, ShellPage.Main, "Off"));
    }

    [TestMethod]
    public async Task State_titles_are_announced_on_any_view_but_not_as_first_run_replaces_them()
    {
        var (shell, _) = Start();
        var said = new ConcurrentQueue<string>();
        shell.Announced += (_, text) => said.Enqueue(text);
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        Assert.IsTrue(said.IsEmpty);

        shell.ShowView(ShellView.Rules);
        _gateway.Push(Statuses.Down());
        await Wait.Until(() => said.Count == 1);
        Assert.AreEqual(HeroState.Down, shell.Status.HeroState);
        var down = shell.Status.Title;

        _gateway.Push(Statuses.FirstRun());
        await Wait.Until(() => said.Count == 2);

        Assert.AreEqual(ShellPage.FirstRun, shell.Page);
        Assert.AreEqual(string.Join(" | ", down, "Set up GrouPN"), string.Join(" | ", said));
    }

    [TestMethod]
    public async Task The_unreachable_page_and_the_return_from_it_are_announced_once_each()
    {
        var (shell, _) = Start();
        var said = new ConcurrentQueue<string>();
        shell.Announced += (_, text) => said.Enqueue(text);
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        _gateway.EndStream();
        await Wait.Until(() => _delay.PendingDurations.Contains(ShellViewModel.GraceTime));
        _delay.Release(ShellViewModel.GraceTime);
        await Wait.Until(() => shell.Page == ShellPage.Unreachable);

        await Wait.Until(() => _delay.PendingDurations.Contains(ShellViewModel.RetryInterval));
        _gateway.Push(Statuses.Connected());
        _delay.Release(ShellViewModel.RetryInterval);
        await Wait.Until(() => said.Count == 2);

        Assert.AreEqual(ShellPage.Main, shell.Page);
        Assert.AreEqual(
            string.Join(" | ", ProductText.UnreachableTitle, "Connected"),
            string.Join(" | ", said));
    }

    private async Task<ShellViewModel> StartOn(AgentStatus status)
    {
        var (shell, _) = Start();
        _gateway.Push(status);
        await Wait.Until(() => shell.Page == ShellPage.Main);
        return shell;
    }

    private static readonly PickedFile Bundle = new("shop.groupn", [1, 2, 3]);

    [TestMethod]
    public async Task Hubs_opens_from_any_page_with_back_and_knows_the_rules_that_use_each()
    {
        _gateway.Rules.Always.Add(
            SampleRules.Via(SampleRules.Parse("lab.example"), SampleHubs.Lab));
        var shell = await StartOn(SampleHubs.Three());
        Assert.IsFalse(shell.ShowAddHubCommand.CanExecute(null));
        shell.ShowAdminCommand.Execute(null);

        shell.ShowHubsCommand.Execute(null);

        Assert.AreEqual(ShellPage.Hubs, shell.Page);
        Assert.IsTrue(shell.IsBackVisible);
        Assert.IsTrue(shell.ShowAddHubCommand.CanExecute(null));
        await Wait.Until(() => shell.Hubs.Rows[2].StateLine == "Off \u00b7 1 rule still uses it");
        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
    }

    [TestMethod]
    public async Task Hubs_is_closed_before_the_first_hub()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.FirstRun());
        await Wait.Until(() => shell.Page == ShellPage.FirstRun);

        Assert.IsFalse(shell.ShowHubsCommand.CanExecute(null));
    }

    [TestMethod]
    public async Task Add_hub_goes_back_to_hubs_and_its_heading_follows_the_bundle()
    {
        var shell = await StartOn(SampleHubs.Three());
        shell.ShowHubsCommand.Execute(null);
        shell.ShowAddHubCommand.Execute(null);
        Assert.AreEqual(ShellPage.Import, shell.Page);
        Assert.AreEqual("Add hub", shell.Heading);
        var headings = 0;
        shell.PropertyChanged += (_, args) =>
            headings += args.PropertyName == nameof(ShellViewModel.Heading) ? 1 : 0;
        _gateway.PreviewReply = _ => new PreviewBundleResponse
        {
            Summary = Bundles.For(SampleHubs.Office, "office", "10.67.0"),
        };

        await shell.FirstRun.LoadAsync(Bundle);

        Assert.AreEqual("Replace office", shell.Heading);
        Assert.IsTrue(headings > 0);
        shell.FirstRun.CancelCommand.Execute(null);
        Assert.AreEqual(ShellPage.Hubs, shell.Page);

        shell.BackCommand.Execute(null);
        shell.ShowImportCommand.Execute(null);
        Assert.AreEqual("Import bundle", shell.Heading);
        shell.BackCommand.Execute(null);
        Assert.AreEqual(ShellPage.Main, shell.Page);
    }

    [TestMethod]
    public async Task An_added_hub_shows_on_hubs_and_connects_when_asked()
    {
        var shell = await StartOn(SampleHubs.Three());
        shell.ShowImportCommand.Execute(null);
        _gateway.PreviewReply = _ => new PreviewBundleResponse
        {
            Summary = Bundles.For("id-shop", "shop", "10.70.0"),
        };
        await shell.FirstRun.LoadAsync(Bundle);

        await shell.FirstRun.ImportAndConnectCommand.ExecuteAsync(null);

        Assert.AreEqual(ShellPage.Hubs, shell.Page);
        CollectionAssert.AreEqual(new[] { "connect id-shop" }, _gateway.HubChanges);
    }

    [TestMethod]
    public async Task A_refused_hub_change_shows_on_the_page_the_user_is_on()
    {
        var shell = await StartOn(SampleHubs.Three());
        var gone = Bundles.AgentError(new AgentError
        {
            ProfileNotFound = new AgentError.Types.ProfileNotFound(),
        });
        _gateway.HubReply = () => Task.FromResult<Error?>(gone);

        await shell.Hubs.SelectAsync(SampleHubs.Office);
        Assert.AreEqual(Strings.ErrorHubGone, shell.Status.ActionError);

        _gateway.HubReply = () => Task.FromResult<Error?>(null);
        await shell.Hubs.SelectAsync(SampleHubs.Office);
        Assert.IsFalse(shell.Status.HasActionError);

        shell.ShowHubsCommand.Execute(null);
        _gateway.HubReply = () => Task.FromResult<Error?>(gone);
        await shell.Hubs.SelectAsync(SampleHubs.Office);
        Assert.IsFalse(shell.Status.HasActionError);
        Assert.AreEqual(Strings.ErrorHubGone, shell.Hubs.Rows[1].Note);
    }

    [TestMethod]
    public async Task Another_selected_hub_closes_dialogs_about_the_one_before()
    {
        var shell = await StartOn(SampleHubs.Three());
        var switched = 0;
        shell.HubSwitched += (_, _) => switched++;

        _gateway.Push(SampleHubs.Three(office: SampleHubs.Lost()));
        await Wait.Until(() => shell.Status.HasHubsProblem);
        Assert.AreEqual(0, switched);

        _gateway.Push(SampleHubs.Selecting(SampleHubs.Three(), SampleHubs.Office));
        await Wait.Until(() => shell.Status.Title == "Connected to office");
        Assert.AreEqual(1, switched);
    }

    [TestMethod]
    public async Task Stopping_ends_the_loop()
    {
        var (_, running) = Start();
        _stop.Cancel();
        await running.WaitAsync(TimeSpan.FromSeconds(2));
    }

    private sealed class NoPicker : IFilePicker
    {
        public Task<PickedFile?> PickAsync() => Task.FromResult<PickedFile?>(null);
    }
}
