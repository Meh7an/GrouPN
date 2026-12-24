using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Settings;

/// <summary>
/// The Settings page (More, then Settings): the Updates group, read when the page opens and
/// every <see cref="RefreshInterval"/> while it shows, and the About line. An agent before
/// revision 10 has no update calls, so the group then says a newer service is needed.
/// </summary>
public sealed partial class SettingsViewModel : ObservableObject
{
    public static readonly TimeSpan RefreshInterval = TimeSpan.FromSeconds(30);

    /// <summary>
    /// The waits before each read after Check now, 30 s in all. The reads stop once the result
    /// changes.
    /// </summary>
    public static readonly IReadOnlyList<TimeSpan> CheckReads =
    [
        TimeSpan.FromSeconds(2),
        TimeSpan.FromSeconds(3),
        TimeSpan.FromSeconds(5),
        TimeSpan.FromSeconds(10),
        TimeSpan.FromSeconds(10),
    ];

    private readonly IAgentGateway _gateway;
    private readonly UpdatesText _text;
    private readonly Delay _delay;
    private CancellationTokenSource? _open;
    private CancellationTokenSource? _following;
    private Updates? _updates;
    private string? _resultKey;
    private bool _heard;
    private bool _readFailed;
    private bool _versionKnown;

    public SettingsViewModel(
        IAgentGateway gateway,
        TimeProvider time,
        CultureInfo culture,
        Delay delay)
    {
        _gateway = gateway;
        _text = new UpdatesText(time, culture);
        _delay = delay;
    }

    /// <summary>A new result's sentence, for a screen reader to say.</summary>
    public event EventHandler<string>? Announced;

    /// <summary>The agent answered the first read since the page opened, either way.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsUpdates), nameof(CanToggle))]
    public partial bool IsLoaded { get; private set; }

    /// <summary>The agent is older than revision 10 and has no update calls.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(ShowsUpdates), nameof(CanToggle))]
    [NotifyCanExecuteChangedFor(nameof(CheckNowCommand))]
    public partial bool NeedsNewerService { get; private set; }

    /// <summary>The switch, the rows and Check now show.</summary>
    public bool ShowsUpdates => IsLoaded && !NeedsNewerService && _updates is not null;

    /// <summary>"Install updates automatically".</summary>
    [ObservableProperty]
    public partial bool AutoUpdate { get; private set; }

    /// <summary>A change of the switch is on its way to the agent.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanToggle))]
    public partial bool IsSaving { get; private set; }

    public bool CanToggle => ShowsUpdates && !IsSaving;

    /// <summary>"GrouPN 0.2.0".</summary>
    [ObservableProperty]
    public partial string Installed { get; private set; } = "";

    /// <summary>That the running service is older than this app; empty when it is not.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasOlderService))]
    public partial string OlderService { get; private set; } = "";

    public bool HasOlderService => OlderService.Length > 0;

    /// <summary>"12 min ago", or "Never".</summary>
    [ObservableProperty]
    public partial string LastChecked { get; private set; } = "";

    /// <summary>The Result row's sentence; empty before any check or install.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasResult))]
    public partial string Result { get; private set; } = "";

    public bool HasResult => Result.Length > 0;

    /// <summary>The Result row's icon and color.</summary>
    [ObservableProperty]
    public partial UpdateTone ResultTone { get; private set; }

    /// <summary>"GrouPN 0.1.2 · service 0.2.0"; the app's version alone before an answer.</summary>
    [ObservableProperty]
    public partial string About { get; private set; } =
        Names.Format(Strings.ProductVersion, ProductInfo.Name, ProductInfo.Version);

    /// <summary>Why the last read or change failed; null when it did not.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(CheckNowCommand))]
    public partial bool IsChecking { get; private set; }

    /// <summary>The page opened: a read now and every <see cref="RefreshInterval"/>.</summary>
    public void Open()
    {
        Close();
        Error = null;
        _readFailed = false;
        _heard = false;
        _open = new CancellationTokenSource();
        _ = LoopAsync(_open.Token);
    }

    /// <summary>The page closed: the reads stop.</summary>
    public void Close()
    {
        _following?.Cancel();
        _following = null;
        _open?.Cancel();
        _open = null;
    }

    [RelayCommand]
    private Task RefreshAsync() => ReadAsync();

    /// <summary>The switch moved: the agent turns updates on or off, then a read.</summary>
    public async Task SetAutoUpdateAsync(bool enabled)
    {
        if (enabled == AutoUpdate || !CanToggle)
        {
            return;
        }
        var was = AutoUpdate;
        AutoUpdate = enabled;
        IsSaving = true;
        ClearActionError();
        try
        {
            var response = await _gateway.SetAutoUpdateAsync(enabled, CancellationToken.None);
            if (response.Error is { } error)
            {
                AutoUpdate = was;
                Fail(Names.For(error));
                return;
            }
        }
        catch (AgentOutdatedException)
        {
            AutoUpdate = was;
            NeedsNewerService = true;
            return;
        }
        catch (AgentException)
        {
            AutoUpdate = was;
            Fail(ProductInfo.Fill(Strings.ErrorUnavailable));
            return;
        }
        finally
        {
            IsSaving = false;
        }
        await ReadAsync();
    }

    private bool CanCheckNow() =>
        ShowsUpdates
        && !IsChecking
        && (_updates is null || UpdatesText.Outcome(_updates)?.Result != UpdateResult.Installing);

    /// <summary>
    /// Asks the agent to check now, then reads again at each of <see cref="CheckReads"/> until
    /// the result changes.
    /// </summary>
    [RelayCommand(CanExecute = nameof(CanCheckNow))]
    private async Task CheckNowAsync()
    {
        var before = _resultKey;
        IsChecking = true;
        ClearActionError();
        try
        {
            var response = await _gateway.CheckForUpdatesAsync(CancellationToken.None);
            if (response.Error is { } error)
            {
                Fail(Names.For(error));
                return;
            }
        }
        catch (AgentOutdatedException)
        {
            NeedsNewerService = true;
            return;
        }
        catch (AgentException)
        {
            Fail(ProductInfo.Fill(Strings.ErrorUnavailable));
            return;
        }
        finally
        {
            IsChecking = false;
        }
        if (_open is { } open)
        {
            _following?.Cancel();
            _following = CancellationTokenSource.CreateLinkedTokenSource(open.Token);
            _ = FollowCheckAsync(before, _following.Token);
        }
    }

    private async Task FollowCheckAsync(string? before, CancellationToken cancellationToken)
    {
        foreach (var wait in CheckReads)
        {
            try
            {
                await _delay(wait, cancellationToken);
            }
            catch (OperationCanceledException)
            {
                return;
            }
            await ReadAsync();
            if (_resultKey != before)
            {
                return;
            }
        }
    }

    private async Task LoopAsync(CancellationToken cancellationToken)
    {
        while (!cancellationToken.IsCancellationRequested)
        {
            await ReadAsync();
            try
            {
                await _delay(RefreshInterval, cancellationToken);
            }
            catch (OperationCanceledException)
            {
                return;
            }
        }
    }

    private async Task ReadAsync()
    {
        try
        {
            var response = await _gateway.GetUpdatesAsync(CancellationToken.None);
            if (response.Updates is not { } updates)
            {
                FailRead(Names.For(response.Error ?? new Error()));
                return;
            }
            ClearReadError();
            NeedsNewerService = false;
            Show(updates);
        }
        catch (AgentOutdatedException)
        {
            ClearReadError();
            NeedsNewerService = true;
            IsLoaded = true;
            await ReadAgentVersionAsync();
        }
        catch (AgentException)
        {
            FailRead(ProductInfo.Fill(Strings.ErrorUnavailable));
        }
    }

    /// <summary>An agent without the update calls still names its version for About.</summary>
    private async Task ReadAgentVersionAsync()
    {
        if (_versionKnown)
        {
            return;
        }
        try
        {
            var response = await _gateway.GetAgentInfoAsync(CancellationToken.None);
            if (response.Info is { } info)
            {
                SetAgentVersion(info.Version);
            }
        }
        catch (AgentException)
        {
            // About keeps the app's version alone.
        }
    }

    private void Show(Updates updates)
    {
        _updates = updates;
        // A read during a change of the switch would undo it on screen until the change lands.
        if (!IsSaving)
        {
            AutoUpdate = updates.Enabled;
        }
        SetAgentVersion(updates.InstalledVersion);
        IsLoaded = true;
        OnPropertyChanged(nameof(ShowsUpdates));
        OnPropertyChanged(nameof(CanToggle));
        Installed = UpdatesText.Installed(updates);
        OlderService = UpdatesText.OlderService(updates.InstalledVersion, ProductInfo.Version);
        LastChecked = _text.LastChecked(updates);
        var line = _text.Result(updates);
        Result = line.Text;
        ResultTone = line.Tone;
        var key = UpdatesText.Key(updates);
        if (_heard && key != _resultKey && HasResult)
        {
            Announced?.Invoke(this, Result);
        }
        _resultKey = key;
        _heard = true;
        CheckNowCommand.NotifyCanExecuteChanged();
    }

    private void SetAgentVersion(string version)
    {
        if (version.Length == 0)
        {
            return;
        }
        _versionKnown = true;
        About = Names.Format(Strings.AboutLine, ProductInfo.Name, ProductInfo.Version, version);
    }

    private void Fail(string error)
    {
        _readFailed = false;
        Error = error;
    }

    private void FailRead(string error)
    {
        _readFailed = true;
        Error = error;
    }

    private void ClearActionError()
    {
        if (!_readFailed)
        {
            Error = null;
        }
    }

    private void ClearReadError()
    {
        if (_readFailed)
        {
            _readFailed = false;
            Error = null;
        }
    }
}
