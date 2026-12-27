using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Lan;
using Phase = GrouPN.Agent.V1.ConnectionState.StateOneofCase;

namespace GrouPN.ViewModels.Admin;

/// <summary>What the Admin page shows.</summary>
public enum AdminSection
{
    /// <summary>Admin needs the VPN up in LAN or Full.</summary>
    Unavailable,
    /// <summary>Pick a key from the SSH agent and unlock.</summary>
    Unlock,
    /// <summary>Unlocked: the list of admin areas.</summary>
    Hub,
    Peers,
    Bundles,
    AuditLog,
    /// <summary>Every peer with its services.</summary>
    Services,
    /// <summary>One peer's services, to edit.</summary>
    PeerServices,
    /// <summary>The REALITY SNI and the CDN fallback.</summary>
    Settings,
}

/// <summary>A key on the unlock page.</summary>
public sealed record AdminKeyRow(SshKey Key)
{
    /// <summary>"you@laptop-07 · ed25519", or "Security key · sk-ed25519".</summary>
    public string Title => Names.Format(
        Strings.AdminKeyTitle,
        Key.Comment.Length > 0
            ? Key.Comment
            : Key.IsSecurityKey ? Strings.AdminSecurityKey : Strings.AdminSshKey,
        Key.IsSecurityKey ? Strings.AdminKindSk : Strings.AdminKindEd25519);

    public string Detail => Key.IsSecurityKey
        ? Names.Format(Strings.AdminKeyTouch, Key.Fingerprint)
        : Key.Fingerprint;
}

/// <summary>
/// The Admin page (More, then Admin; design/screens/ScreenAdmin.dc.html): unlock with a key
/// from the SSH agent, then Peers, Bundles, Services, Server settings and the audit log. Admin
/// works only while the VPN is up in LAN or Full, since the server answers only over the
/// overlay; leaving that state locks it.
/// </summary>
public sealed partial class AdminViewModel : ObservableObject
{
    private bool _reachable;
    private bool _isOpen;
    private string? _hub;

    public AdminViewModel(
        IAgentGateway gateway,
        ISshAgent agent,
        IFileSaver saver,
        IClipboard clipboard,
        TimeProvider clock)
    {
        Session = new AdminSession(gateway, agent, clock);
        Peers = new AdminPeersViewModel(gateway, Session, saver);
        Services = new AdminServicesViewModel(gateway, Session);
        Settings = new AdminSettingsViewModel(Session, clipboard);
        Audit = new AuditLogViewModel(Session, clock);
        Session.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(AdminSession.Key))
            {
                OnKeyChanged();
            }
        };
    }

    public AdminSession Session { get; }

    public AdminPeersViewModel Peers { get; }

    public AdminServicesViewModel Services { get; }

    public AdminSettingsViewModel Settings { get; }

    public AuditLogViewModel Audit { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(Title), nameof(CanGoBack))]
    public partial AdminSection Section { get; private set; } = AdminSection.Unavailable;

    /// <summary>The page's heading for its section.</summary>
    public string Title => Section switch
    {
        AdminSection.Peers => Strings.AdminPeersTitle,
        AdminSection.Bundles => Strings.AdminBundlesTitle,
        AdminSection.AuditLog => Strings.AdminAuditTitle,
        AdminSection.Services or AdminSection.PeerServices => Services.Title,
        AdminSection.Settings => Strings.AdminSettingsTitle,
        AdminSection.Hub => HubName is { } hub
            ? Names.Format(Strings.AdminTitleFor, hub)
            : Strings.AdminTitle,
        _ => Strings.AdminUnlockTitle,
    };

    /// <summary>
    /// The selected hub's name, which the page shows beside a way to change it; null with one
    /// hub.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(Title), nameof(HasHubName))]
    public partial string? HubName { get; private set; }

    public bool HasHubName => HubName is not null;

    /// <summary>
    /// Back leads from a peer's services to the list, from an admin area to the hub, and from
    /// the hub off the page.
    /// </summary>
    public bool CanGoBack => Section is not (AdminSection.Unavailable or AdminSection.Unlock
        or AdminSection.Hub);

    [ObservableProperty]
    public partial string UnavailableBody { get; private set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNoKeys))]
    public partial IReadOnlyList<AdminKeyRow> Keys { get; private set; } = [];

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(SigningHint))]
    [NotifyCanExecuteChangedFor(nameof(UnlockCommand))]
    public partial AdminKeyRow? SelectedKey { get; set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNoKeys))]
    public partial bool IsLoadingKeys { get; private set; }

    /// <summary>The agent answered with no usable key, or no agent answered.</summary>
    public bool HasNoKeys => !IsLoadingKeys && Keys.Count == 0;

    /// <summary>Why no keys show: the agent is not running, or it holds no usable key.</summary>
    [ObservableProperty]
    public partial string NoKeysText { get; private set; } = Strings.AdminNoKeys;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasUnlockError))]
    public partial string? UnlockError { get; private set; }

    public bool HasUnlockError => UnlockError is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(SigningHint), nameof(CanPickKey))]
    [NotifyCanExecuteChangedFor(nameof(UnlockCommand))]
    public partial bool IsUnlocking { get; private set; }

    public bool CanPickKey => !IsUnlocking;

    /// <summary>"Touch the key when it blinks" while a security key signs.</summary>
    public string SigningHint => IsUnlocking && SelectedKey?.Key.IsSecurityKey == true
        ? Strings.AdminTouchKey
        : "";

    /// <summary>"Unlocked as you@laptop-07. Each change asks your key to sign."</summary>
    public string UnlockedAs => Session.Key is { } key
        ? Names.Format(
            Strings.AdminUnlockedAs,
            key.Comment.Length > 0 ? key.Comment : key.Fingerprint)
        : "";

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        var connection = status.Connection ?? new ConnectionState();
        var profile = LanViewModel.ActiveProfile(connection) ?? status.Selection?.Profile;
        var internet = profile == Profile.Internet;
        FollowHub(status);
        SetReachable(
            connection.StateCase == Phase.Connected && !internet,
            internet ? Strings.AdminNeedsLan : Strings.AdminNeedsConnection);
    }

    /// <summary>
    /// Another selected hub has its own admins, peers and settings: admin locks at once and
    /// forgets what it read from the one before.
    /// </summary>
    private void FollowHub(AgentStatus status)
    {
        var selected = status.Profiles.FirstOrDefault(hub => hub.Selected);
        HubName = HubText.SelectedOfSeveral(status.Profiles)?.Name;
        Peers.SetOverlay(selected?.Overlay, status.HasAddress ? status.Address : null);
        Peers.Hub = selected?.Name;
        var before = _hub;
        _hub = selected?.Id;
        if (before is null || _hub == before)
        {
            return;
        }
        Peers.Reset();
        Services.Reset();
        Audit.Reset();
        Settings.Reset();
        Session.ChangeHub();
    }

    /// <summary>The agent stopped answering.</summary>
    public void SetUnreachable() =>
        SetReachable(false, ProductInfo.Fill(Strings.ErrorUnavailable));

    /// <summary>The shell opened the page: the hub when unlocked, else the unlock page.</summary>
    public void Open()
    {
        _isOpen = true;
        if (!_reachable)
        {
            Section = AdminSection.Unavailable;
            return;
        }
        if (Session.CheckExpiry())
        {
            Section = AdminSection.Hub;
            Peers.LoadCommand.Execute(null);
        }
        else
        {
            ShowUnlock();
        }
    }

    /// <summary>F5: reads the section's list again.</summary>
    public void Refresh()
    {
        switch (Section)
        {
            case AdminSection.Unlock:
                LoadKeysCommand.Execute(null);
                break;
            case AdminSection.Hub or AdminSection.Peers or AdminSection.Bundles:
                Peers.LoadCommand.Execute(null);
                break;
            case AdminSection.AuditLog:
                Audit.LoadCommand.Execute(null);
                break;
            case AdminSection.Services or AdminSection.PeerServices:
                Services.LoadCommand.Execute(null);
                break;
            case AdminSection.Settings:
                Settings.LoadCommand.Execute(null);
                break;
        }
    }

    /// <summary>The shell left the page; admin stays unlocked until it locks.</summary>
    public void Close() => _isOpen = false;

    /// <summary>Goes from an admin area to the hub; false when there is no area open.</summary>
    public bool Back()
    {
        if (!CanGoBack)
        {
            return false;
        }
        if (!Session.CheckExpiry())
        {
            Section = AdminSection.Unlock;
        }
        else if (Section == AdminSection.PeerServices && Services.Close())
        {
            Section = AdminSection.Services;
        }
        else
        {
            Section = AdminSection.Hub;
        }
        return true;
    }

    [RelayCommand]
    private void OpenSection(AdminSection section)
    {
        if (!Session.CheckExpiry())
        {
            return;
        }
        if (section == AdminSection.Services)
        {
            Services.Close();
        }
        Section = section;
        switch (section)
        {
            case AdminSection.Peers or AdminSection.Bundles:
                Peers.LoadCommand.Execute(null);
                break;
            case AdminSection.AuditLog:
                Audit.LoadCommand.Execute(null);
                break;
            case AdminSection.Services:
                Services.LoadCommand.Execute(null);
                break;
            case AdminSection.Settings:
                Settings.LoadCommand.Execute(null);
                break;
        }
    }

    /// <summary>Opens one peer's services from the Services list.</summary>
    public void OpenPeerServices(AdminServicesPeerRow row)
    {
        if (!Session.CheckExpiry())
        {
            return;
        }
        Services.Open(row);
        Section = AdminSection.PeerServices;
    }

    [RelayCommand]
    public async Task LoadKeysAsync()
    {
        IsLoadingKeys = true;
        try
        {
            var keys = await Session.Agent.ListKeysAsync(CancellationToken.None);
            Keys = [.. keys.Select(key => new AdminKeyRow(key))];
            NoKeysText = Strings.AdminNoKeys;
        }
        catch (SshAgentException error)
        {
            Keys = [];
            NoKeysText = error.Unavailable ? Strings.AdminNoAgent : Strings.AdminNoKeys;
        }
        finally
        {
            IsLoadingKeys = false;
        }
        if (SelectedKey is null || !Keys.Contains(SelectedKey))
        {
            SelectedKey = Keys.FirstOrDefault();
        }
    }

    private bool CanUnlock() => SelectedKey is not null && !IsUnlocking;

    [RelayCommand(CanExecute = nameof(CanUnlock))]
    private async Task UnlockAsync()
    {
        if (SelectedKey is not { } row)
        {
            return;
        }
        IsUnlocking = true;
        UnlockError = null;
        try
        {
            var result = await Session.UnlockAsync(row.Key);
            if (!result.Succeeded)
            {
                UnlockError = result.Error;
            }
        }
        finally
        {
            IsUnlocking = false;
        }
    }

    [RelayCommand]
    private void Lock() => Session.Lock();

    private void OnKeyChanged()
    {
        OnPropertyChanged(nameof(UnlockedAs));
        if (Session.IsUnlocked)
        {
            if (Section == AdminSection.Unlock)
            {
                Section = AdminSection.Hub;
                Peers.LoadCommand.Execute(null);
            }
        }
        else if (Section != AdminSection.Unavailable)
        {
            ShowUnlock();
        }
    }

    /// <summary>The unlock page; the agent's keys are read only while the page is open.</summary>
    private void ShowUnlock()
    {
        Section = AdminSection.Unlock;
        UnlockError = Session.LockReason;
        if (_isOpen)
        {
            LoadKeysCommand.Execute(null);
        }
    }

    private void SetReachable(bool reachable, string reason)
    {
        UnavailableBody = reason;
        if (reachable == _reachable)
        {
            return;
        }
        _reachable = reachable;
        if (!reachable)
        {
            Session.Suspend();
            Section = AdminSection.Unavailable;
            return;
        }
        Session.Resume();
        if (_isOpen)
        {
            Open();
        }
    }
}
