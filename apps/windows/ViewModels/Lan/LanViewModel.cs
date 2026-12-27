using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Hubs;
using Phase = GrouPN.Agent.V1.ConnectionState.StateOneofCase;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// What a LAN page shows while it has no lists: a title and a text, with the one action that
/// helps.
/// </summary>
public sealed record MessagePage(
    string Title,
    string Body,
    bool IsConnectVisible = false,
    bool IsSwitchToLanVisible = false,
    bool IsTryAgainVisible = false,
    bool IsLoading = false);

/// <summary>
/// The peers and services lists the Peers view, the Services view and a peer's page share. It
/// reads them again every <see cref="RefreshInterval"/> while one of those pages shows, or all the
/// time while the tray menu lists the peers (<see cref="SetBackground"/>).
/// </summary>
/// <remarks>
/// The services are the selected hub's, read only while it is connected in LAN or Full. The peers
/// are every connected hub's. While the selected hub alone is connected, or with an agent that
/// lists one hub, they come from that hub's own list, with its errors and its message pages.
/// </remarks>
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
    private int _fetchingSaved = -1;
    private string? _hub;
    // The hubs as the last status has them.
    private IReadOnlyList<ProfileStatus> _hubs = [];
    // The peers of every connected hub; null before a read, and while the selected hub's own list
    // is the one to show.
    private DeviceList? _devices;
    private string? _devicesError;
    // The last answer came from an agent that lists the selected hub only.
    private bool _isOlderAgent;
    // Counts the changes of which hubs there are to list, so that an answer from before one is
    // dropped.
    private int _devicesGeneration;
    private int _fetchingDevices = -1;
    // The names of this device and of every hub's peers; null before a read, and from an agent
    // before there were any.
    private PeerNameList? _names;
    // Counts the reads of the names, so that the answer to an older one is dropped.
    private int _namesGeneration;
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

    /// <summary>
    /// Raised when <see cref="Snapshot"/> or the devices of the hubs change, including to null, and
    /// when a peer's path does.
    /// </summary>
    public event EventHandler? SnapshotChanged;

    /// <summary>Raised with what a screen reader says about hubs that stopped answering.</summary>
    public event EventHandler<string>? Announced;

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

    /// <summary>The message the Services view shows for its state.</summary>
    [ObservableProperty]
    public partial MessagePage ServicesMessage { get; private set; } = new("", "");

    /// <summary>
    /// What the Peers view and a peer's page show. With one hub it is <see cref="State"/>. With
    /// several, the page lists what there is, whichever of them answers.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsPeersReady), nameof(IsPeersMessageVisible))]
    public partial LanState PeersState { get; private set; } = LanState.NotConnected;

    public bool IsPeersReady => PeersState == LanState.Ready;

    public bool IsPeersMessageVisible => PeersState != LanState.Ready;

    /// <summary>The message the Peers view and a peer's page show for their state.</summary>
    [ObservableProperty]
    public partial MessagePage PeersMessage { get; private set; } = new("", "");

    /// <summary>
    /// Why the last read of the peers failed, while the ones from an earlier read still show.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasStalePeersError))]
    public partial string? StalePeersError { get; private set; }

    public bool HasStalePeersError => StalePeersError is not null;

    /// <summary>
    /// The link beside the peers' count, to the Hubs page: "Manage hubs" while several are
    /// connected.
    /// </summary>
    [ObservableProperty]
    public partial string HubsLink { get; private set; } = Strings.ChangeHub;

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
        var isAnotherHub = FollowHub(status);
        SetConnected(_phase == Phase.Connected && !_internet);
        SetSavedMode(_phase == Phase.Off || (_phase == Phase.Connected && _internet));
        if (isAnotherHub && _loop is not null)
        {
            _ = FetchAsync();
        }
        if (isAnotherHub && _savedMode && _active)
        {
            _ = FetchSavedAsync();
        }
        FollowHubs([.. status.Profiles]);
        Render();
    }

    // The peers of every hub

    /// <summary>Whether a hub other than the selected one is connected, or on its way.</summary>
    private static bool IsBeyondSelected(IEnumerable<ProfileStatus> hubs) =>
        hubs.Any(hub => !hub.Selected && HubText.StateOf(hub) != HubState.Off);

    /// <summary>
    /// The peers come from every connected hub: more than the selected one is connected, and the
    /// agent lists them.
    /// </summary>
    private bool ListsEveryHub => IsBeyondSelected(_hubs) && !_isOlderAgent;

    private bool CanRead => _connected || IsBeyondSelected(_hubs);

    /// <summary>
    /// Takes the hubs, and reads the peers of every hub again as soon as one of them connects,
    /// leaves or stops answering. The list before stays until then.
    /// </summary>
    private void FollowHubs(IReadOnlyList<ProfileStatus> hubs)
    {
        var before = _hubs;
        _hubs = hubs;
        if (!Named(before).SequenceEqual(Named(hubs)))
        {
            RenderNames();
            if (hubs.Count > 0)
            {
                _ = FetchNamesAsync();
            }
        }
        if (!IsBeyondSelected(hubs))
        {
            _devices = null;
            _devicesError = null;
        }
        if (!Paths(before).SequenceEqual(Paths(hubs)))
        {
            SnapshotChanged?.Invoke(this, EventArgs.Empty);
        }
        if ((IsBeyondSelected(before) || IsBeyondSelected(hubs))
            && !Standing(before).SequenceEqual(Standing(hubs)))
        {
            _devicesGeneration++;
            SnapshotChanged?.Invoke(this, EventArgs.Empty);
            if (!UpdateLoop() && _loop is not null)
            {
                _ = FetchDevicesAsync();
            }
        }
    }

    /// <summary>What the rows and pages say of the hubs beside their lists.</summary>
    private static IEnumerable<string> Paths(IEnumerable<ProfileStatus> hubs) =>
        hubs.Select(hub => string.Join(
            ' ',
            (hub.LanDirect?.Peers ?? []).Order(StringComparer.Ordinal).Prepend(hub.Name)));

    /// <summary>What the list of every hub's peers is made from.</summary>
    private static IEnumerable<(string, HubState, bool, bool)> Standing(
        IEnumerable<ProfileStatus> hubs) =>
        hubs.Select(hub => (
            hub.Id,
            HubText.StateOf(hub),
            hub.Selected,
            hub.Connection?.Connected?.Selection?.Profile == Profile.Internet));

    /// <summary>
    /// The list the Peers view shows, every hub's or else the selected one's; null while it shows
    /// a message.
    /// </summary>
    internal Devices? Shown
    {
        get
        {
            if (PeersStateNow() != LanState.Ready)
            {
                return null;
            }
            var list = ListsEveryHub && _devices is not null ? _devices
                : Snapshot is { } own
                    ? Devices.SelectedOnly(own, _hubs.FirstOrDefault(hub => hub.Selected))
                : null;
            return list is null
                ? null
                : new Devices(list, _hubs, Snapshot, PeerNames.Of(_names), Text);
        }
    }

    // The peers' names

    /// <summary>Whether some names of peers work with this system.</summary>
    internal bool HasPeerNames => PeerNames.Of(_names) is not null;

    /// <summary>
    /// Whether the agent knows names of peers, so a hub that takes none by hand is an older one.
    /// </summary>
    [ObservableProperty]
    public partial bool KnowsNames { get; private set; }

    /// <summary>
    /// The name others reach this device by on the selected hub, in the form that works; null
    /// while none answers.
    /// </summary>
    [ObservableProperty]
    public partial string? OwnName { get; private set; }

    private void RenderNames()
    {
        KnowsNames = _names is not null;
        OwnName = _hubs.FirstOrDefault(hub => hub.Selected) is { } selected
            ? PeerNames.Of(_names)?.Own(selected.Id, selected.Address)
            : null;
    }

    /// <summary>
    /// What the names follow of the hubs: they are asked for as soon as a hub is added, renamed or
    /// selected, or its connection changes, and with every read of the lists.
    /// </summary>
    private static IEnumerable<(string, string, string, HubState, bool)> Named(
        IEnumerable<ProfileStatus> hubs) =>
        hubs.Select(hub => (
            hub.Id,
            hub.Name,
            hub.Address,
            HubText.StateOf(hub),
            hub.Connection?.Connected?.Selection?.Profile == Profile.Internet));

    /// <summary>Reads the names; they stay as they were after a read that failed.</summary>
    private async Task FetchNamesAsync()
    {
        var generation = ++_namesGeneration;
        PeerNameList? names;
        try
        {
            var response = await _gateway.ListPeerNamesAsync(CancellationToken.None);
            if (response.Error is not null)
            {
                return;
            }
            names = response.Names;
        }
        catch (AgentOutdatedException)
        {
            names = null;
        }
        catch (AgentException)
        {
            return;
        }
        if (generation == _namesGeneration && !Equals(names, _names))
        {
            _names = names;
            RenderNames();
            SnapshotChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private LanState StateNow() =>
        _internet ? LanState.InternetProfile
            : !_connected ? LanState.NotConnected
            : Snapshot is not null ? LanState.Ready
            : Error is not null ? LanState.Failed
            : LanState.Loading;

    private LanState PeersStateNow() =>
        !ListsEveryHub ? StateNow()
            // A hub this device is still connecting to has nothing to show yet.
            : _devices is { } list
                ? list.Hubs.Any(hub => hub.Listing != HubListing.Connecting)
                    ? LanState.Ready
                    : LanState.Loading
            : StateNow() == LanState.Ready ? LanState.Ready
            : _devicesError is null ? LanState.Loading
            : LanState.Failed;

    /// <summary>
    /// The selected hub's name, which the pages show beside a way to change it; null with one
    /// hub.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasHubName))]
    public partial string? HubName { get; private set; }

    public bool HasHubName => HubName is not null;

    partial void OnHubNameChanged(string? value) => SnapshotChanged?.Invoke(this, EventArgs.Empty);

    /// <summary>"5 peers on home" where there are several hubs, else the count alone.</summary>
    internal string OnHub(string count) =>
        HubName is { } hub ? Names.Format(Strings.OnHub, count, hub) : count;

    /// <summary>
    /// Takes the selected hub. When it is another one, every list of the hub before goes, and
    /// late answers for it are ignored; returns true then.
    /// </summary>
    private bool FollowHub(AgentStatus status)
    {
        var before = _hub;
        _hub = status.Profiles.FirstOrDefault(hub => hub.Selected)?.Id;
        var isAnother = before is not null && _hub != before;
        if (isAnother)
        {
            _generation++;
            _knownPeers = new PeerList();
            Error = null;
            SavedSnapshot = null;
            SavedNote = "";
            SetSnapshot(null);
        }
        HubName = HubText.SelectedOfSeveral(status.Profiles)?.Name;
        return isAnother;
    }

    /// <summary>
    /// Sets this device's own access level for a row's service from its menu, for the hub alone
    /// where the row's level is; the default choice clears it.
    /// </summary>
    public Task SetLevelAsync(ServiceRow row, int index)
    {
        if (row.LevelIndex == index)
        {
            return Task.CompletedTask;
        }
        var level = LevelText.LevelAt(index);
        // Clearing only the hub's level would bring back one set for every hub.
        return !row.IsForHub ? ChangeLevelsAsync(row, (level, null))
            : level is null ? ChangeLevelsAsync(row, (null, _hub), (null, null))
            : ChangeLevelsAsync(row, (level, _hub));
    }

    /// <summary>
    /// Makes this device's own level for a row's service count only while the selected hub is
    /// selected, or for every hub again: the new one is set before the old one is cleared, so
    /// the service keeps its level throughout. A row that follows its peer's choice has none.
    /// </summary>
    public Task SetHubOnlyAsync(ServiceRow row, bool hubOnly)
    {
        if (row.IsForHub == hubOnly || LevelText.LevelAt(row.LevelIndex) is not { } level)
        {
            return Task.CompletedTask;
        }
        return hubOnly
            ? ChangeLevelsAsync(row, (level, _hub), (null, null))
            : ChangeLevelsAsync(row, (level, null), (null, _hub));
    }

    /// <summary>
    /// Sends level changes in order, up to one the agent refuses. Once any went through, the list
    /// is read again, so the row shows what the agent keeps.
    /// </summary>
    private async Task ChangeLevelsAsync(
        ServiceRow row,
        params (AccessLevel? Level, string? Hub)[] changes)
    {
        if (IsChangingLevel)
        {
            return;
        }
        IsChangingLevel = true;
        LevelError = null;
        var isChanged = false;
        try
        {
            foreach (var (level, hub) in changes)
            {
                var response = await _gateway.SetServiceLevelAsync(
                    row.Peer,
                    row.Transport,
                    row.Port,
                    level,
                    hub,
                    CancellationToken.None);
                if (response.Error is { } error)
                {
                    LevelError = Names.For(error);
                    break;
                }
                isChanged = true;
            }
        }
        catch (AgentException)
        {
            LevelError = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
        finally
        {
            IsChangingLevel = false;
        }
        if (isChanged)
        {
            await (_connected ? FetchAsync() : FetchSavedAsync());
        }
    }

    /// <summary>The agent stopped answering: the shell shows its own page; stop reading.</summary>
    public void SetUnreachable()
    {
        _phase = Phase.None;
        _internet = false;
        SetConnected(false);
        SetSavedMode(false);
        _names = null;
        _namesGeneration++;
        FollowHubs([]);
        RenderNames();
        _isOlderAgent = false;
        UpdateLoop();
        Render();
    }

    /// <summary>
    /// Tells whether the Peers view, the Services view or a peer's page shows. While one does and
    /// a hub can list its peers, the lists are read now and every <see cref="RefreshInterval"/>.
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
        if (shown && !started && CanRead)
        {
            // The tray's reads already run the loop; a page that opens still reads now.
            _ = FetchListsAsync();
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

    /// <summary>Opens the page of the device a row is about.</summary>
    public PeerDetailViewModel OpenDetail(PeerRow row)
    {
        Detail?.Close();
        Detail = new PeerDetailViewModel(this, row);
        return Detail;
    }

    [RelayCommand]
    private Task RefreshAsync() =>
        _savedMode ? Task.WhenAll(FetchSavedAsync(), FetchListsAsync()) : FetchListsAsync();

    /// <summary>
    /// Reads the peers of every hub, the selected hub's lists and the names, all at once: the agent
    /// may wait seconds for a slow hub.
    /// </summary>
    private Task FetchListsAsync() =>
        Task.WhenAll(FetchDevicesAsync(), FetchAsync(), FetchNamesAsync());

    [RelayCommand(AllowConcurrentExecutions = true)]
    private Task CopyAddressAsync(string address)
    {
        _clipboard.SetText(address);
        return ShowNoticeAsync(Strings.AddressCopied);
    }

    /// <summary>Copies a peer's name, or this device's own.</summary>
    [RelayCommand(AllowConcurrentExecutions = true)]
    private Task CopyNameAsync(string name)
    {
        _clipboard.SetText(name);
        return ShowNoticeAsync(Strings.NameCopied);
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
        if (!UpdateLoop() && _loop is not null)
        {
            // Another hub kept the loop running; the selected one's lists are read now.
            _ = FetchAsync();
        }
    }

    private void Render()
    {
        State = StateNow();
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
        ServicesMessage = new MessagePage(
            MessageTitle,
            MessageBody,
            IsConnectVisible,
            IsSwitchToLanVisible,
            IsTryAgainVisible,
            IsLoading);
        RenderPeers();
    }

    private void RenderPeers()
    {
        var peersState = PeersStateNow();
        PeersMessage = !ListsEveryHub ? ServicesMessage
            : peersState == LanState.Failed
                ? new MessagePage(
                    Strings.LanFailedTitle, _devicesError ?? "", IsTryAgainVisible: true)
            : new MessagePage("", Strings.LanLoading, IsLoading: true);
        PeersState = peersState;
        StalePeersError = peersState != LanState.Ready ? null
            : ListsEveryHub ? _devicesError
            : Error;
        var on = _hubs.Count(hub => HubText.StateOf(hub) != HubState.Off);
        HubsLink = on > 1 && !_isOlderAgent ? Strings.ManageHubs : Strings.ChangeHub;
    }

    /// <summary>Starts or stops the reading loop; true when it just started.</summary>
    private bool UpdateLoop()
    {
        var run = (_active || _background) && CanRead;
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
            await FetchListsAsync();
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

    private void UpdateRefreshing() =>
        IsRefreshing = _fetching != -1 || _fetchingDevices != -1 || _fetchingSaved != -1;

    /// <summary>
    /// Reads the devices on every connected hub; one read at a time per generation.
    /// </summary>
    private async Task FetchDevicesAsync()
    {
        var generation = _devicesGeneration;
        if (!IsBeyondSelected(_hubs) || _fetchingDevices == generation)
        {
            return;
        }
        _fetchingDevices = generation;
        UpdateRefreshing();
        try
        {
            var response = await _gateway.ListDevicesAsync(CancellationToken.None);
            if (generation != _devicesGeneration)
            {
                return;
            }
            _isOlderAgent = false;
            if (response.Error is { } error)
            {
                _devicesError = Names.For(error);
            }
            else
            {
                var list = response.Devices ?? new DeviceList();
                AnnounceSilent(list);
                _devicesError = null;
                _devices = list;
            }
        }
        catch (AgentOutdatedException)
        {
            if (generation == _devicesGeneration)
            {
                _isOlderAgent = true;
                _devices = null;
                _devicesError = null;
            }
        }
        catch (AgentException)
        {
            if (generation == _devicesGeneration)
            {
                _devicesError = ProductInfo.Fill(Strings.ErrorUnavailable);
            }
        }
        finally
        {
            if (_fetchingDevices == generation)
            {
                _fetchingDevices = -1;
            }
            UpdateRefreshing();
            if (generation == _devicesGeneration)
            {
                SnapshotChanged?.Invoke(this, EventArgs.Empty);
                Render();
            }
        }
    }

    /// <summary>
    /// Says once that a hub stopped answering. One the status has as down is announced with the
    /// status.
    /// </summary>
    private void AnnounceSilent(DeviceList list)
    {
        if (!_active || _devices is not { } before)
        {
            return;
        }
        var silent = list.Hubs.Where(hub =>
            hub.Listing == HubListing.LastKnown
            && before.Hubs.Any(was => was.Id == hub.Id && was.Listing == HubListing.Current)
            && !_hubs.Any(now =>
                now.Id == hub.Id && HubText.StateOf(now) == HubState.Unreachable));
        foreach (var hub in silent)
        {
            Announced?.Invoke(this, Names.Format(Strings.HubUnreachable, hub.Name));
        }
    }

    /// <summary>Reads the selected hub's own lists; one read at a time per generation.</summary>
    private async Task FetchAsync()
    {
        var generation = _generation;
        if (!_connected || _fetching == generation)
        {
            return;
        }
        _fetching = generation;
        UpdateRefreshing();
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
            UpdateRefreshing();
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
    /// or in the Internet profile; one read at a time per generation.
    /// </summary>
    private async Task FetchSavedAsync()
    {
        var generation = _generation;
        if (!_savedMode || _fetchingSaved == generation)
        {
            return;
        }
        _fetchingSaved = generation;
        UpdateRefreshing();
        try
        {
            var response = await _gateway.ListServicesAsync(CancellationToken.None);
            if (!_savedMode || generation != _generation || response.Error is not null)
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
            if (_fetchingSaved == generation)
            {
                _fetchingSaved = -1;
            }
            UpdateRefreshing();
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
