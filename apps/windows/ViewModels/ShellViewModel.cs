using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Diagnostics;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Local;
using GrouPN.ViewModels.Network;
using GrouPN.ViewModels.Rules;
using GrouPN.ViewModels.Settings;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels;

/// <summary>The view the switcher shows on the main page.</summary>
public enum ShellView
{
    Status,
    Peers,
    Services,
    Rules,
}

/// <summary>What the main window shows.</summary>
public enum ShellPage
{
    /// <summary>Before the agent's first answer.</summary>
    Starting,
    /// <summary>The agent does not answer: "Can't reach the GrouPN service".</summary>
    Unreachable,
    /// <summary>No profile imported yet.</summary>
    FirstRun,
    /// <summary>The views the switcher picks (<see cref="ShellView"/>).</summary>
    Main,
    /// <summary>More, then Import bundle: first run's page as a secondary page with Back.</summary>
    Import,
    /// <summary>A peer picked on the Peers view, as a secondary page with Back.</summary>
    PeerDetail,
    /// <summary>This device's services, opened from the Services view, with Back.</summary>
    LocalServices,
    /// <summary>More, then Admin: unlock and the admin areas, with Back.</summary>
    Admin,
    /// <summary>More, then Diagnostics, or Open diagnostics on Status, with Back.</summary>
    Diagnostics,
    /// <summary>More, then Settings: updates and About, with Back.</summary>
    Settings,
    /// <summary>More, then Network adapters, or Adapters on Status's Network row, with Back.</summary>
    Adapters,
    /// <summary>More, then Hubs, or a Manage hubs or Change hub link, with Back.</summary>
    Hubs,
}

/// <summary>
/// The app's root: it holds the agent's status stream, retries while the agent is away, and
/// picks the page.
/// </summary>
public sealed partial class ShellViewModel : ObservableObject
{
    /// <summary>How long the app waits before asking a missing agent again.</summary>
    public static readonly TimeSpan RetryInterval = TimeSpan.FromSeconds(5);

    /// <summary>
    /// When the app asks again after a status stream ends, counted from its end, so an agent
    /// restart is over before the unreachable page could show.
    /// </summary>
    public static readonly IReadOnlyList<TimeSpan> GraceRetries =
        [TimeSpan.FromSeconds(0.5), TimeSpan.FromSeconds(1), TimeSpan.FromSeconds(2)];

    /// <summary>How long the last status stays on screen before the unreachable page.</summary>
    public static readonly TimeSpan GraceTime = TimeSpan.FromSeconds(5);

    private readonly IAgentGateway _gateway;
    private readonly Delay _delay;
    private CancellationTokenSource? _retry;
    private CancellationTokenSource? _grace;
    // The Hubs page opened the import page, so Back leads there.
    private bool _addsFromHubs;

    public ShellViewModel(
        IAgentGateway gateway,
        StatusViewModel status,
        HubsViewModel hubs,
        FirstRunViewModel firstRun,
        LanViewModel lan,
        RulesViewModel rules,
        AdminViewModel admin,
        DiagnosticsViewModel diagnostics,
        SettingsViewModel settings,
        Delay delay)
    {
        _gateway = gateway;
        _delay = delay;
        Status = status;
        Hubs = hubs;
        FirstRun = firstRun;
        Lan = lan;
        Rules = rules;
        Admin = admin;
        Diagnostics = diagnostics;
        Settings = settings;
        Local = new LocalServicesViewModel(gateway);
        Adapters = new AdaptersViewModel(gateway);
        AppAdapters = new AppAdaptersViewModel(gateway, rules.Apps);
        AppAdapters.PreferencesChanged += (_, _) =>
            Rules.SetAppAdapters(AppAdapters.Preferences, AppAdapters.IsKnown);
        LocalNetwork = new LocalNetworkViewModel(gateway);
        FirstRun.Now = () => new HubsNow(Hubs.All, Hubs.Max, Status.ProfileInUse);
        FirstRun.Imported += (_, done) => OnImported(done);
        FirstRun.Canceled += (_, _) => Back();
        FirstRun.PropertyChanged += (_, changed) =>
        {
            if (changed.PropertyName == nameof(FirstRunViewModel.Title))
            {
                OnPropertyChanged(nameof(Heading));
            }
        };
        Rules.HubUsesChanged += (_, uses) => Hubs.SetRuleUses(uses);
        Hubs.PropertyChanged += (_, changed) =>
        {
            if (changed.PropertyName == nameof(HubsViewModel.CanAdd))
            {
                ShowAddHubCommand.NotifyCanExecuteChanged();
            }
        };
        Hubs.Announced += (_, sentence) =>
        {
            if (AnnouncesState)
            {
                Announced?.Invoke(this, sentence);
            }
        };
        Lan.Announced += (_, sentence) => Announced?.Invoke(this, sentence);
        Hubs.Finished += (_, refusal) =>
        {
            if (Page != ShellPage.Hubs)
            {
                Status.ShowRefusal(refusal);
            }
            else if (refusal is not null)
            {
                Announced?.Invoke(this, refusal);
            }
        };
        Status.PropertyChanged += (_, changed) =>
        {
            if (changed.PropertyName == nameof(StatusViewModel.Title) && AnnouncesState)
            {
                Announced?.Invoke(this, Status.Title);
            }
        };
    }

    /// <summary>
    /// A sentence for a screen reader to say now, whichever view is on screen: the connection's
    /// new state title, or the page that replaced the one on screen.
    /// </summary>
    public event EventHandler<string>? Announced;

    /// <summary>
    /// Another hub was selected: a dialog still open is about the one before, so it closes.
    /// </summary>
    public event EventHandler? HubSwitched;

    public StatusViewModel Status { get; }

    public HubsViewModel Hubs { get; }

    public FirstRunViewModel FirstRun { get; }

    public LanViewModel Lan { get; }

    public LocalServicesViewModel Local { get; }

    public RulesViewModel Rules { get; }

    public AdminViewModel Admin { get; }

    public DiagnosticsViewModel Diagnostics { get; }

    public SettingsViewModel Settings { get; }

    public AdaptersViewModel Adapters { get; }

    /// <summary>The adapters page's second part, which app rules lead to as well.</summary>
    public AppAdaptersViewModel AppAdapters { get; }

    /// <summary>Settings' Local network group.</summary>
    public LocalNetworkViewModel LocalNetwork { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsSwitcherVisible), nameof(IsBackVisible), nameof(Heading))]
    [NotifyPropertyChangedFor(nameof(IsServicesViewShown))]
    [NotifyCanExecuteChangedFor(nameof(ShowImportCommand), nameof(ShowLocalServicesCommand))]
    [NotifyCanExecuteChangedFor(nameof(ShowAdminCommand), nameof(ShowDiagnosticsCommand))]
    [NotifyCanExecuteChangedFor(nameof(ShowSettingsCommand), nameof(ShowAdaptersCommand))]
    [NotifyCanExecuteChangedFor(nameof(ShowHubsCommand), nameof(ShowAddHubCommand))]
    public partial ShellPage Page { get; private set; }

    /// <summary>The view the switcher shows while <see cref="Page"/> is the main page.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsServicesViewShown))]
    public partial ShellView View { get; private set; }

    /// <summary>
    /// The Services view shows, so its message page keeps the way to this device's services,
    /// which the agent keeps in any state.
    /// </summary>
    public bool IsServicesViewShown => Page == ShellPage.Main && View == ShellView.Services;

    /// <summary>
    /// The view switcher and More show on the views only, never on a secondary page.
    /// </summary>
    public bool IsSwitcherVisible => Page == ShellPage.Main;

    public bool IsBackVisible =>
        Page is ShellPage.Import or ShellPage.PeerDetail or ShellPage.LocalServices
            or ShellPage.Admin or ShellPage.Diagnostics or ShellPage.Settings
            or ShellPage.Adapters or ShellPage.Hubs;

    /// <summary>
    /// What to announce when the page changes from <paramref name="from"/> to
    /// <paramref name="to"/>: the unreachable page's title, first run's title once the agent
    /// has none of this device's profile, and the state title when the views come back. Other
    /// moves follow a user's own action, and focus on the new page says enough.
    /// </summary>
    public static string? PageAnnouncement(ShellPage from, ShellPage to, string stateTitle) =>
        to switch
        {
            ShellPage.Unreachable => ProductText.UnreachableTitle,
            ShellPage.FirstRun when from != ShellPage.Starting => ProductText.FirstRunTitle,
            ShellPage.Main when from is ShellPage.Unreachable or ShellPage.FirstRun => stateTitle,
            _ => null,
        };

    /// <summary>
    /// State titles are announced on the views and the pages opened from them; the start,
    /// unreachable and first-run pages say what they are instead.
    /// </summary>
    private bool AnnouncesState =>
        Status.HasProfile
        && Page is not (ShellPage.Starting or ShellPage.Unreachable or ShellPage.FirstRun);

    partial void OnPageChanged(ShellPage oldValue, ShellPage newValue)
    {
        if (PageAnnouncement(oldValue, newValue, Status.Title) is { } text)
        {
            Announced?.Invoke(this, text);
        }
        UpdateLanActive();
        if (newValue == ShellPage.LocalServices)
        {
            Local.LoadCommand.Execute(null);
        }
        if (newValue == ShellPage.Admin)
        {
            Admin.Open();
        }
        else if (oldValue == ShellPage.Admin)
        {
            Admin.Close();
        }
        if (newValue == ShellPage.Diagnostics)
        {
            Diagnostics.Open();
        }
        if (newValue == ShellPage.Hubs)
        {
            // The rows say how many rules use each hub.
            Rules.LoadCommand.Execute(null);
        }
        if (newValue == ShellPage.Settings)
        {
            Settings.Open();
        }
        else if (oldValue == ShellPage.Settings)
        {
            Settings.Close();
            LocalNetwork.Close();
        }
    }

    partial void OnViewChanged(ShellView value)
    {
        UpdateLanActive();
        // The Services view's link counts this device's announced services.
        if (value == ShellView.Services)
        {
            Local.LoadCommand.Execute(null);
        }
        if (value == ShellView.Rules)
        {
            Rules.LoadCommand.Execute(null);
        }
    }

    /// <summary>The switcher picked a view.</summary>
    public void ShowView(ShellView view) => View = view;

    /// <summary>Status's Edit rules: the Rules view.</summary>
    [RelayCommand]
    private void ShowRules()
    {
        if (Page == ShellPage.Main)
        {
            View = ShellView.Rules;
        }
    }

    /// <summary>The tray menu's "All 14 peers…": the Peers view.</summary>
    [RelayCommand]
    private void ShowPeers()
    {
        if (Page == ShellPage.Main)
        {
            View = ShellView.Peers;
        }
    }

    /// <summary>Status's Services link beside the kept services: the Services view.</summary>
    [RelayCommand]
    private void ShowServices()
    {
        if (Page == ShellPage.Main)
        {
            View = ShellView.Services;
        }
    }

    /// <summary>Opens a peer's page from the Peers view.</summary>
    public void OpenPeer(PeerRow row)
    {
        if (Page == ShellPage.Main)
        {
            Lan.OpenDetail(row);
            Page = ShellPage.PeerDetail;
        }
    }

    /// <summary>
    /// The bundle page's heading: first run, what the reviewed bundle does, or what opened the
    /// page.
    /// </summary>
    public string Heading =>
        Page != ShellPage.Import ? ProductText.FirstRunTitle
            : FirstRun.Title
                ?? (_addsFromHubs ? Strings.AddHubTitle : Strings.ImportBundleTitle);

    /// <summary>
    /// Follows the agent's status until <paramref name="cancellationToken"/> is cancelled.
    /// When a stream that brought a status ends, the last status stays on screen while the app
    /// asks again at each of <see cref="GraceRetries"/>; only after <see cref="GraceTime"/> does
    /// the unreachable page show. While the agent is away the app asks again every
    /// <see cref="RetryInterval"/>, or at once on Try again.
    /// </summary>
    public async Task RunAsync(CancellationToken cancellationToken)
    {
        var received = await FollowAsync(cancellationToken);
        while (!cancellationToken.IsCancellationRequested)
        {
            if (received)
            {
                received = await GraceAsync(cancellationToken);
                continue;
            }
            ShowUnreachable();
            await WaitToRetryAsync(cancellationToken);
            if (cancellationToken.IsCancellationRequested)
            {
                return;
            }
            received = await FollowAsync(cancellationToken);
        }
    }

    /// <summary>
    /// Reads one status stream to its end; returns whether it brought any status. A stream the
    /// agent ends and one that fails end the same way.
    /// </summary>
    private async Task<bool> FollowAsync(CancellationToken cancellationToken)
    {
        var received = false;
        try
        {
            await foreach (var status in _gateway.WatchStatusAsync(cancellationToken))
            {
                received = true;
                OnStatus(status);
            }
        }
        catch (AgentException)
        {
            // The agent is away, as when it ends the stream.
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            // The app is closing; the loop checks.
        }
        AppAdapters.SetLost();
        return received;
    }

    /// <summary>
    /// Keeps the last status on screen and asks again at each of <see cref="GraceRetries"/>.
    /// Returns true when a status came back (and that stream has since ended too), false once
    /// the grace is over and the unreachable page shows.
    /// </summary>
    private async Task<bool> GraceAsync(CancellationToken cancellationToken)
    {
        using var grace = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        _grace = grace;
        Status.SetServiceReconnecting();
        Hubs.SetServiceReconnecting();
        var over = EndGraceAsync(grace);
        var waited = TimeSpan.Zero;
        foreach (var at in GraceRetries)
        {
            try
            {
                await _delay(at - waited, grace.Token);
            }
            catch (OperationCanceledException)
            {
                // The grace ran out during an earlier attempt, or the app is closing.
                break;
            }
            waited = at;
            if (await FollowAsync(cancellationToken))
            {
                return true;
            }
        }
        await over;
        return false;
    }

    /// <summary>Shows the unreachable page when the grace runs out, unless a status ended it.</summary>
    private async Task EndGraceAsync(CancellationTokenSource grace)
    {
        try
        {
            await _delay(GraceTime, grace.Token);
        }
        catch (OperationCanceledException)
        {
            return;
        }
        if (_grace == grace)
        {
            ShowUnreachable();
        }
    }

    /// <summary>Ends the grace, if any: a status came back or the page now says so.</summary>
    private void EndGrace()
    {
        if (_grace is { } grace)
        {
            _grace = null;
            grace.Cancel();
        }
    }

    private void ShowUnreachable()
    {
        EndGrace();
        Page = ShellPage.Unreachable;
        Status.SetUnreachable();
        Hubs.SetUnreachable();
        Lan.SetUnreachable();
        Admin.SetUnreachable();
    }

    [RelayCommand]
    private void Retry() => _retry?.Cancel();

    private bool CanShowImport() => Page == ShellPage.Main;

    [RelayCommand(CanExecute = nameof(CanShowImport))]
    private void ShowImport() => OpenImport(fromHubs: false);

    private bool CanShowAddHub() => Page == ShellPage.Hubs && Hubs.CanAdd;

    /// <summary>Opens Add hub from the Hubs page: the import page, with Back to Hubs.</summary>
    [RelayCommand(CanExecute = nameof(CanShowAddHub))]
    private void ShowAddHub() => OpenImport(fromHubs: true);

    private void OpenImport(bool fromHubs)
    {
        FirstRun.Reset();
        _addsFromHubs = fromHubs;
        Page = ShellPage.Import;
    }

    /// <summary>
    /// An added hub shows on the Hubs page, whichever page the import started from, and connects
    /// there when that was asked; any other import goes back.
    /// </summary>
    private void OnImported(ImportDone done)
    {
        if (Page == ShellPage.Import)
        {
            Page = done.AddedHub is not null || _addsFromHubs ? ShellPage.Hubs : ShellPage.Main;
        }
        if (done is { AddedHub: { } added, Connect: true })
        {
            _ = Hubs.ConnectAddedAsync(added);
        }
    }

    private bool CanShowHubs() =>
        Hubs.All.Count > 0 && Status.HasProfile && (Page == ShellPage.Main || IsBackVisible);

    /// <summary>
    /// Opens the Hubs page from More, a Manage hubs or Change hub link, or the tray, which may
    /// find any page on screen.
    /// </summary>
    [RelayCommand(CanExecute = nameof(CanShowHubs))]
    private void ShowHubs() => Page = ShellPage.Hubs;

    private bool CanShowLocalServices() => Page == ShellPage.Main;

    /// <summary>Opens this device's services from the Services view.</summary>
    [RelayCommand(CanExecute = nameof(CanShowLocalServices))]
    private void ShowLocalServices() => Page = ShellPage.LocalServices;

    private bool CanShowAdmin() => Page == ShellPage.Main;

    /// <summary>Opens admin mode from More.</summary>
    [RelayCommand(CanExecute = nameof(CanShowAdmin))]
    private void ShowAdmin() => Page = ShellPage.Admin;

    private bool CanShowDiagnostics() => Page == ShellPage.Main;

    /// <summary>Opens Diagnostics from More, or from a Status banner's Open diagnostics.</summary>
    [RelayCommand(CanExecute = nameof(CanShowDiagnostics))]
    private void ShowDiagnostics() => Page = ShellPage.Diagnostics;

    private bool CanShowSettings() => Page == ShellPage.Main;

    /// <summary>Opens Settings from More.</summary>
    [RelayCommand(CanExecute = nameof(CanShowSettings))]
    private void ShowSettings() => Page = ShellPage.Settings;

    private bool CanShowAdapters() => Page == ShellPage.Main;

    /// <summary>Opens Network adapters from More or from Status's Network row.</summary>
    [RelayCommand(CanExecute = nameof(CanShowAdapters))]
    private void ShowAdapters() => Page = ShellPage.Adapters;

    /// <summary>
    /// Back: an admin area goes to the admin hub first, Add hub to the Hubs page, any other page
    /// to the views.
    /// </summary>
    [RelayCommand]
    private void Back()
    {
        if (Page == ShellPage.Admin && Admin.Back())
        {
            return;
        }
        if (IsBackVisible)
        {
            Page = Page == ShellPage.Import && _addsFromHubs ? ShellPage.Hubs : ShellPage.Main;
        }
    }

    private void OnStatus(AgentStatus status)
    {
        EndGrace();
        var selected = Hubs.Selected?.Id;
        Hubs.Apply(status);
        if (selected is not null && Hubs.Selected?.Id != selected)
        {
            HubSwitched?.Invoke(this, EventArgs.Empty);
        }
        Status.Apply(status);
        Lan.Apply(status);
        LocalNetwork.Apply(status);
        Rules.Apply(status);
        Adapters.Apply(status);
        AppAdapters.Apply(status);
        _ = AppAdapters.CheckAsync();
        Admin.Apply(status);
        Diagnostics.Apply(status);
        if (status.Selection is null)
        {
            if (Page != ShellPage.FirstRun)
            {
                FirstRun.Reset();
                Page = ShellPage.FirstRun;
            }
        }
        else if (!IsBackVisible)
        {
            Page = ShellPage.Main;
        }
        ShowHubsCommand.NotifyCanExecuteChanged();
    }

    /// <summary>The LAN lists are read only while a page that shows them is on screen.</summary>
    private void UpdateLanActive() =>
        Lan.SetActive(
            Page == ShellPage.PeerDetail
            || (Page == ShellPage.Main && View is ShellView.Peers or ShellView.Services));

    private async Task WaitToRetryAsync(CancellationToken cancellationToken)
    {
        using var retry = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        _retry = retry;
        try
        {
            await _delay(RetryInterval, retry.Token);
        }
        catch (OperationCanceledException)
        {
            // Try again, or the app is closing; the loop checks which.
        }
        finally
        {
            _retry = null;
        }
    }
}
