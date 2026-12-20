using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using Phase = GrouPN.Agent.V1.ConnectionState.StateOneofCase;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The peers and services lists the Peers view, the Services view and a peer's page share. It
/// reads them only while connected in LAN or Full, and again every
/// <see cref="RefreshInterval"/> while one of those pages shows, or all the time while the tray
/// menu lists the peers (<see cref="SetBackground"/>).
/// </summary>
public sealed partial class LanViewModel : ObservableObject
{
    /// <summary>
    /// How often a shown list is read again: the server's presence window is 3 minutes and its
    /// service checks run every minute (Mehran, M5.2).
    /// </summary>
    public static readonly TimeSpan RefreshInterval = TimeSpan.FromSeconds(30);

    private static readonly TimeSpan NoticeTime = TimeSpan.FromSeconds(2);

    private readonly IAgentGateway _gateway;
    private readonly IClipboard _clipboard;
    private readonly ILauncher _launcher;
    private readonly Delay _delay;
    private string? _ownAddress;
    private Phase _phase = Phase.None;
    private bool _internet;
    private bool _connected;
    private bool _active;
    private bool _background;
    private int _generation;
    private int _fetching = -1;
    private int _notices;
    private CancellationTokenSource? _loop;
    private bool _savedMode;
    private bool _readingSaved;
    private PeerList _knownPeers = new();

    public LanViewModel(
        IAgentGateway gateway,
        IClipboard clipboard,
        ILauncher launcher,
        TimeProvider time,
        CultureInfo culture,
        Delay delay)
    {
        _gateway = gateway;
        _clipboard = clipboard;
        _launcher = launcher;
        _delay = delay;
        Text = new LanText(time, culture);
        Peers = new PeersViewModel(this);
        Services = new ServicesViewModel(this);
        TrayPeers = new TrayPeersViewModel(this);
    }

    public LanText Text { get; }

    public PeersViewModel Peers { get; }

    public ServicesViewModel Services { get; }

    public TrayPeersViewModel TrayPeers { get; }

    /// <summary>The last read that worked since connecting; null before one.</summary>
    public LanSnapshot? Snapshot { get; private set; }

    /// <summary>Raised when <see cref="Snapshot"/> changes, including to null.</summary>
    public event EventHandler? SnapshotChanged;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsReady), nameof(IsMessageVisible))]
    public partial LanState State { get; private set; } = LanState.NotConnected;

    public bool IsReady => State == LanState.Ready;

    /// <summary>Whether a page shows a message instead of the lists.</summary>
    public bool IsMessageVisible => State != LanState.Ready;

    /// <summary>Why the last read failed; null after one that worked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasStaleError))]
    public partial string? Error { get; private set; }

    /// <summary>A failed read while the lists from an earlier one still show.</summary>
    public bool HasStaleError => State == LanState.Ready && Error is not null;

    [ObservableProperty]
    public partial bool IsRefreshing { get; private set; }

    /// <summary>The message page's title and text for the current state.</summary>
    [ObservableProperty]
    public partial string MessageTitle { get; private set; } = "";

    [ObservableProperty]
    public partial string MessageBody { get; private set; } = "";

    /// <summary>The message page offers Connect: GrouPN is off.</summary>
    [ObservableProperty]
    public partial bool IsConnectVisible { get; private set; }

    /// <summary>The message page offers Switch to LAN: the Internet profile is in use.</summary>
    [ObservableProperty]
    public partial bool IsSwitchToLanVisible { get; private set; }

    /// <summary>The message page offers Try again: the first read failed.</summary>
    [ObservableProperty]
    public partial bool IsTryAgainVisible { get; private set; }

    [ObservableProperty]
    public partial bool IsLoading { get; private set; }

    /// <summary>"Address copied", "Copied 10.66.0.24:445" for a moment after an action.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNotice))]
    public partial string? Notice { get; private set; }

    public bool HasNotice => Notice is not null;

    /// <summary>
    /// The services list the agent saved at its last sync, read while off or in the Internet
    /// profile; null in any other state and before a read. The peers in it are the ones last
    /// read live, for their addresses only.
    /// </summary>
    public LanSnapshot? SavedSnapshot { get; private set; }

    /// <summary>Whether <see cref="SavedSnapshot"/> is for the off state, else Internet.</summary>
    public bool IsSavedOff { get; private set; }

    /// <summary>The line above the saved list: what is reachable now, and when it was saved.</summary>
    [ObservableProperty]
    public partial string SavedNote { get; private set; } = "";

    /// <summary>A level change is in flight: the level menus are off.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChangeLevel))]
    public partial bool IsChangingLevel { get; private set; }

    public bool CanChangeLevel => !IsChangingLevel;

    /// <summary>Why the last level change failed; null after one that worked.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasLevelError))]
    public partial string? LevelError { get; private set; }

    public bool HasLevelError => LevelError is not null;

    /// <summary>The page of the peer the user picked; null before one is picked.</summary>
    [ObservableProperty]
    public partial PeerDetailViewModel? Detail { get; private set; }

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        var connection = status.Connection ?? new ConnectionState();
        var profile = ActiveProfile(connection) ?? status.Selection?.Profile;
        _ownAddress = status.HasAddress ? status.Address : null;
        _phase = connection.StateCase;
        _internet = profile == Profile.Internet;
        SetConnected(_phase == Phase.Connected && !_internet);
        SetSavedMode(_phase == Phase.Off || (_phase == Phase.Connected && _internet));
        Render();
    }

    /// <summary>
    /// Sets this device's own access level for a row's service from its menu; the default
    /// choice clears it. The list is read again after, so the row shows what the agent keeps.
    /// </summary>
    public async Task SetLevelAsync(ServiceRow row, int index)
    {
        if (row.LevelIndex == index || IsChangingLevel)
        {
            return;
        }
        IsChangingLevel = true;
        LevelError = null;
        try
        {
            var response = await _gateway.SetServiceLevelAsync(
                row.Peer,
                row.Transport,
                row.Port,
                LevelText.LevelAt(index),
                CancellationToken.None);
            if (response.Error is { } error)
            {
                LevelError = Names.For(error);
                return;
            }
        }
        catch (AgentException)
        {
            LevelError = ProductInfo.Fill(Strings.ErrorUnavailable);
            return;
        }
        finally
        {
            IsChangingLevel = false;
        }
        await (_connected ? FetchAsync() : FetchSavedAsync());
    }

    /// <summary>The agent stopped answering: the shell shows its own page; stop reading.</summary>
    public void SetUnreachable()
    {
        _phase = Phase.None;
        _internet = false;
        SetConnected(false);
        SetSavedMode(false);
        Render();
    }

    /// <summary>
    /// Tells whether the Peers view, the Services view or a peer's page shows. While one does
    /// and the LAN can be read, the lists are read now and every <see cref="RefreshInterval"/>.
    /// </summary>
    public void SetActive(bool active)
    {
        var shown = active && !_active;
        _active = active;
        var started = UpdateLoop();
        if (shown && _savedMode)
        {
            _ = FetchSavedAsync();
        }
        else if (shown && !started && _connected)
        {
            // The tray's reads already run the loop; a page that opens still reads now.
            _ = FetchAsync();
        }
    }

    /// <summary>
    /// Tells whether the tray menu lists the peers. While it does and the LAN can be read, the
    /// lists are read every <see cref="RefreshInterval"/> with no page shown (Mehran, 2026-12-20).
    /// </summary>
    public void SetBackground(bool background)
    {
        _background = background;
        UpdateLoop();
    }

    /// <summary>Opens the page of the peer named <paramref name="name"/>.</summary>
    public PeerDetailViewModel OpenDetail(string name)
    {
        Detail?.Close();
        Detail = new PeerDetailViewModel(this, name);
        return Detail;
    }

    [RelayCommand]
    private Task RefreshAsync() => _savedMode ? FetchSavedAsync() : FetchAsync();

    [RelayCommand(AllowConcurrentExecutions = true)]
    private Task CopyAddressAsync(string address)
    {
        _clipboard.SetText(address);
        return ShowNoticeAsync(Strings.AddressCopied);
    }

    [RelayCommand(AllowConcurrentExecutions = true)]
    private Task CopyServiceAsync(ServiceRow row)
    {
        _clipboard.SetText(row.Endpoint);
        return ShowNoticeAsync(Names.Format(Strings.CopiedEndpoint, row.Endpoint));
    }

    [RelayCommand(AllowConcurrentExecutions = true)]
    private async Task OpenServiceAsync(ServiceRow row)
    {
        if (row.Link is { } link && !await _launcher.OpenAsync(link))
        {
            await ShowNoticeAsync(Names.Format(Strings.OpenFailed, link));
        }
    }

    /// <summary>A service row's button: copy, open, or check again.</summary>
    [RelayCommand(AllowConcurrentExecutions = true)]
    private Task ServiceActionAsync(ServiceRow row) =>
        row.Action switch
        {
            ServiceAction.Open => OpenServiceAsync(row),
            ServiceAction.CheckAgain => FetchAsync(),
            _ => CopyServiceAsync(row),
        };

    internal static Profile? ActiveProfile(ConnectionState connection) =>
        connection.StateCase switch
        {
            Phase.Connecting => connection.Connecting.Selection?.Profile,
            Phase.Connected => connection.Connected.Selection?.Profile,
            Phase.Reconnecting => connection.Reconnecting.Selection?.Profile,
            Phase.Down => connection.Down.Selection?.Profile,
            _ => null,
        };

    /// <summary>
    /// Leaving or reaching a readable LAN starts a new generation: older lists are dropped, so
    /// presence is never shown from before a disconnect, and late answers are ignored.
    /// </summary>
    private void SetConnected(bool connected)
    {
        if (connected == _connected)
        {
            return;
        }
        _connected = connected;
        _generation++;
        Error = null;
        SetSnapshot(null);
        UpdateLoop();
    }

    private void Render()
    {
        State = _internet ? LanState.InternetProfile
            : !_connected ? LanState.NotConnected
            : Snapshot is not null ? LanState.Ready
            : Error is not null ? LanState.Failed
            : LanState.Loading;
        OnPropertyChanged(nameof(HasStaleError));
        IsConnectVisible = State == LanState.NotConnected && _phase == Phase.Off;
        IsSwitchToLanVisible = State == LanState.InternetProfile;
        IsTryAgainVisible = State == LanState.Failed;
        IsLoading = State == LanState.Loading;
        (MessageTitle, MessageBody) = State switch
        {
            LanState.InternetProfile => (
                Strings.LanInternetTitle,
                ProductInfo.Fill(Strings.LanInternetBody)),
            LanState.NotConnected => (
                Strings.LanOffTitle,
                _phase switch
                {
                    Phase.Connecting or Phase.Reconnecting => Strings.LanWaitingBody,
                    Phase.Down => Strings.LanDownBody,
                    _ => ProductInfo.Fill(Strings.LanOffBody),
                }),
            LanState.Failed => (Strings.LanFailedTitle, Error ?? ""),
            LanState.Loading => ("", Strings.LanLoading),
            _ => ("", ""),
        };
    }

    /// <summary>Starts or stops the reading loop; true when it just started.</summary>
    private bool UpdateLoop()
    {
        var run = (_active || _background) && _connected;
        if (run == (_loop is not null))
        {
            return false;
        }
        if (run)
        {
            _loop = new CancellationTokenSource();
            _ = LoopAsync(_loop.Token);
            return true;
        }
        _loop!.Cancel();
        _loop = null;
        return false;
    }

    private async Task LoopAsync(CancellationToken cancellationToken)
    {
        while (!cancellationToken.IsCancellationRequested)
        {
            await FetchAsync();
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

    /// <summary>Reads both lists; one read at a time per generation.</summary>
    private async Task FetchAsync()
    {
        var generation = _generation;
        if (!_connected || _fetching == generation)
        {
            return;
        }
        _fetching = generation;
        IsRefreshing = true;
        try
        {
            var peers = await _gateway.ListPeersAsync(CancellationToken.None);
            var services = peers.Error is null
                ? await _gateway.ListServicesAsync(CancellationToken.None)
                : null;
            if (generation != _generation)
            {
                return;
            }
            var error = peers.Error ?? services?.Error;
            if (error is not null)
            {
                Error = Names.For(error);
            }
            else
            {
                Error = null;
                _knownPeers = peers.Peers ?? new PeerList();
                SetSnapshot(LanSnapshot.From(_knownPeers, services!.Services, _ownAddress));
            }
        }
        catch (AgentException)
        {
            if (generation == _generation)
            {
                Error = ProductInfo.Fill(Strings.ErrorUnavailable);
            }
        }
        finally
        {
            if (_fetching == generation)
            {
                _fetching = -1;
            }
            IsRefreshing = _fetching != -1;
            if (generation == _generation)
            {
                Render();
            }
        }
    }

    private void SetSnapshot(LanSnapshot? snapshot)
    {
        Snapshot = snapshot;
        SnapshotChanged?.Invoke(this, EventArgs.Empty);
    }

    /// <summary>
    /// Entering the off state or the Internet profile, or switching between them, drops the
    /// saved list shown and reads it again while a page shows it.
    /// </summary>
    private void SetSavedMode(bool saved)
    {
        var off = _phase == Phase.Off;
        if (saved == _savedMode && off == IsSavedOff)
        {
            return;
        }
        _savedMode = saved;
        IsSavedOff = off;
        SavedSnapshot = null;
        SavedNote = "";
        SnapshotChanged?.Invoke(this, EventArgs.Empty);
        if (saved && _active)
        {
            _ = FetchSavedAsync();
        }
    }

    /// <summary>
    /// Reads the services list the agent saved, which it answers without the server while off
    /// or in the Internet profile; one read at a time.
    /// </summary>
    private async Task FetchSavedAsync()
    {
        if (!_savedMode || _readingSaved)
        {
            return;
        }
        _readingSaved = true;
        IsRefreshing = true;
        try
        {
            var response = await _gateway.ListServicesAsync(CancellationToken.None);
            if (!_savedMode || response.Error is not null)
            {
                return;
            }
            var services = response.Services ?? new ServiceList();
            SavedSnapshot = LanSnapshot.From(_knownPeers, services, _ownAddress);
            var asOf = services.AsOf is { } at ? Text.When(at) : null;
            var note = IsSavedOff
                ? ProductInfo.Fill(Strings.SavedListOff)
                : Strings.SavedListInternet;
            SavedNote = asOf is null ? note : Names.Format(Strings.SavedListAsOf, note, asOf);
            SnapshotChanged?.Invoke(this, EventArgs.Empty);
        }
        catch (AgentException)
        {
            // The saved list stays as it was; the status stream says when the agent is away.
        }
        finally
        {
            _readingSaved = false;
            IsRefreshing = _fetching != -1;
        }
    }

    private async Task ShowNoticeAsync(string notice)
    {
        Notice = notice;
        var shown = ++_notices;
        await _delay(NoticeTime, CancellationToken.None);
        // A newer notice keeps its own full time.
        if (shown == _notices)
        {
            Notice = null;
        }
    }
}
