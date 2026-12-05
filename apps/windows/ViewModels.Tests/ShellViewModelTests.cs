using System.Globalization;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Rules;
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
        var shell = new ShellViewModel(
            _gateway,
            status,
            firstRun,
            lan,
            rules,
            admin,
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
    public async Task A_stream_the_agent_ends_counts_as_unreachable()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Off());
        await Wait.Until(() => shell.Page == ShellPage.Main);

        _gateway.EndStream();

        await Wait.Until(() => shell.Page == ShellPage.Unreachable);
        Assert.IsFalse(shell.Status.IsReachable);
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
    public async Task A_peer_opens_as_a_secondary_page_with_back()
    {
        var (shell, _) = Start();
        _gateway.Push(Statuses.Connected());
        await Wait.Until(() => shell.Page == ShellPage.Main);
        shell.ShowView(ShellView.Peers);
        await Wait.Until(() => shell.Lan.State == LanState.Ready);

        shell.OpenPeer("nas-04");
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
