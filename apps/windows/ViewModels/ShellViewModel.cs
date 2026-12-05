using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Local;
using GrouPN.ViewModels.Rules;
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
}

/// <summary>
/// The app's root: it holds the agent's status stream, retries while the agent is away, and
/// picks the page.
/// </summary>
public sealed partial class ShellViewModel : ObservableObject
{
    /// <summary>How long the app waits before asking a missing agent again.</summary>
    public static readonly TimeSpan RetryInterval = TimeSpan.FromSeconds(5);

    private readonly IAgentGateway _gateway;
    private readonly Delay _delay;
    private CancellationTokenSource? _retry;

    public ShellViewModel(
        IAgentGateway gateway,
        StatusViewModel status,
        FirstRunViewModel firstRun,
        LanViewModel lan,
        RulesViewModel rules,
        AdminViewModel admin,
        Delay delay)
    {
        _gateway = gateway;
        _delay = delay;
        Status = status;
        FirstRun = firstRun;
        Lan = lan;
        Rules = rules;
        Admin = admin;
        Local = new LocalServicesViewModel(gateway);
        FirstRun.Imported += (_, _) =>
        {
            if (Page == ShellPage.Import)
            {
                Page = ShellPage.Main;
            }
        };
    }

    public StatusViewModel Status { get; }

    public FirstRunViewModel FirstRun { get; }

    public LanViewModel Lan { get; }

    public LocalServicesViewModel Local { get; }

    public RulesViewModel Rules { get; }

    public AdminViewModel Admin { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsSwitcherVisible), nameof(IsBackVisible), nameof(Heading))]
    [NotifyPropertyChangedFor(nameof(IsServicesViewShown))]
    [NotifyCanExecuteChangedFor(nameof(ShowImportCommand), nameof(ShowLocalServicesCommand))]
    [NotifyCanExecuteChangedFor(nameof(ShowAdminCommand))]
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
            or ShellPage.Admin;

    partial void OnPageChanged(ShellPage oldValue, ShellPage newValue)
    {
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

    /// <summary>Opens a peer's page from the Peers view.</summary>
    public void OpenPeer(string name)
    {
        if (Page == ShellPage.Main)
        {
            Lan.OpenDetail(name);
            Page = ShellPage.PeerDetail;
        }
    }

    /// <summary>The bundle page's heading: first run or Import bundle.</summary>
    public string Heading =>
        Page == ShellPage.Import ? Strings.ImportBundleTitle : ProductText.FirstRunTitle;

    /// <summary>
    /// Follows the agent's status until <paramref name="cancellationToken"/> is cancelled.
    /// While the agent is away it shows the unreachable page and asks again every
    /// <see cref="RetryInterval"/>, or at once on Try again.
    /// </summary>
    public async Task RunAsync(CancellationToken cancellationToken)
    {
        while (!cancellationToken.IsCancellationRequested)
        {
            try
            {
                await foreach (var status in _gateway.WatchStatusAsync(cancellationToken))
                {
                    OnStatus(status);
                }
            }
            catch (AgentException)
            {
                // Handled below, the same way as a stream the agent ended.
            }
            catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
            {
                return;
            }
            if (cancellationToken.IsCancellationRequested)
            {
                return;
            }
            Page = ShellPage.Unreachable;
            Status.SetUnreachable();
            Lan.SetUnreachable();
            Admin.SetUnreachable();
            await WaitToRetryAsync(cancellationToken);
        }
    }

    [RelayCommand]
    private void Retry() => _retry?.Cancel();

    private bool CanShowImport() => Page == ShellPage.Main;

    [RelayCommand(CanExecute = nameof(CanShowImport))]
    private void ShowImport()
    {
        FirstRun.Reset();
        Page = ShellPage.Import;
    }

    private bool CanShowLocalServices() => Page == ShellPage.Main;

    /// <summary>Opens this device's services from the Services view.</summary>
    [RelayCommand(CanExecute = nameof(CanShowLocalServices))]
    private void ShowLocalServices() => Page = ShellPage.LocalServices;

    private bool CanShowAdmin() => Page == ShellPage.Main;

    /// <summary>Opens admin mode from More.</summary>
    [RelayCommand(CanExecute = nameof(CanShowAdmin))]
    private void ShowAdmin() => Page = ShellPage.Admin;

    /// <summary>
    /// Back: an admin area goes to the admin hub first, any other page to the views.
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
            Page = ShellPage.Main;
        }
    }

    private void OnStatus(AgentStatus status)
    {
        Status.Apply(status);
        Lan.Apply(status);
        Rules.Apply(status);
        Admin.Apply(status);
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
