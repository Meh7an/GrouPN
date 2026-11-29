using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels;

/// <summary>What the main window shows.</summary>
public enum ShellPage
{
    /// <summary>Before the agent's first answer.</summary>
    Starting,
    /// <summary>The agent does not answer: "Can't reach the GrouPN service".</summary>
    Unreachable,
    /// <summary>No profile imported yet.</summary>
    FirstRun,
    /// <summary>The views: Status now, Peers, Services and Rules in M5.x.</summary>
    Main,
    /// <summary>More, then Import bundle: first run's page as a secondary page with Back.</summary>
    Import,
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
        Delay delay)
    {
        _gateway = gateway;
        _delay = delay;
        Status = status;
        FirstRun = firstRun;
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

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsSwitcherVisible), nameof(IsBackVisible), nameof(Heading))]
    [NotifyCanExecuteChangedFor(nameof(ShowImportCommand))]
    public partial ShellPage Page { get; private set; }

    /// <summary>
    /// The view switcher and More show on the views only, never on a secondary page.
    /// </summary>
    public bool IsSwitcherVisible => Page == ShellPage.Main;

    public bool IsBackVisible => Page == ShellPage.Import;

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

    [RelayCommand]
    private void Back()
    {
        if (Page == ShellPage.Import)
        {
            Page = ShellPage.Main;
        }
    }

    private void OnStatus(AgentStatus status)
    {
        Status.Apply(status);
        if (status.Selection is null)
        {
            if (Page != ShellPage.FirstRun)
            {
                FirstRun.Reset();
                Page = ShellPage.FirstRun;
            }
        }
        else if (Page != ShellPage.Import)
        {
            Page = ShellPage.Main;
        }
    }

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
