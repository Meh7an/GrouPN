using System.Net;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// A peer on the admin lists, this device included. <paramref name="GroupnApp"/> marks a phone
/// that runs GrouPN's Android app, whose bundle also shows as a code to scan.
/// </summary>
public sealed record AdminPeerRow(
    string Name,
    DeviceKind Kind,
    string Address,
    string Subnets,
    bool GroupnApp = false)
{
    public string KindLabel => GroupnApp
        ? Strings.KindAndroidPhone
        : Kind == DeviceKind.App ? Strings.KindPhone : Strings.KindNode;

    /// <summary>" · Node", after the name on the row's first line.</summary>
    public string KindSuffix => $" · {KindLabel}";

    public string OptionsName => Names.Format(Strings.AdminPeerOptions, Name);

    /// <summary>"10.66.0.24 · 192.168.50.0/24", the row's second line.</summary>
    public string Detail => Subnets.Length == 0 ? Address : $"{Address} · {Subnets}";

    public string RevokeTitle => Names.Format(Strings.AdminRevokeTitle, Name);

    /// <summary>The names an admin gave it besides its own, in their order.</summary>
    public IReadOnlyList<string> PeerNames { get; init; } = [];

    /// <summary>The hub takes such names, so the row's menu has Names….</summary>
    public bool CanName { get; init; }

    /// <summary>
    /// "Also bank, files", the row's last line; empty for a peer with its own name only.
    /// </summary>
    public string Also => Lan.PeerNames.AlsoLine(PeerNames);

    public bool HasAlso => PeerNames.Count > 0;

    /// <summary>Whether the peer has a name, as its own or by hand.</summary>
    internal bool Has(string name) => Name == name || PeerNames.Contains(name);

    /// <summary>
    /// The confirmation's text, with what happens to the names the peer was given: all of them up
    /// to three, else how many.
    /// </summary>
    public string RevokeBody
    {
        get
        {
            var body = Names.Format(Strings.AdminRevokeBody, Name);
            return PeerNames.Count switch
            {
                0 => body,
                1 => $"{body} {Names.Format(Strings.AdminRevokeNameOne, PeerNames[0])}",
                <= 3 => $"{body} {Names.Format(Strings.AdminRevokeNames, Names.Join(PeerNames))}",
                var count => $"{body} {Names.Format(Strings.AdminRevokeNamesMany, count)}",
            };
        }
    }

    public string RevokeButton => Names.Format(Strings.AdminRevokeButton, Name);

    public string MoveTitle => Names.Format(Strings.AdminMoveTitle, Name);

    public string MoveIntro => Names.Format(Strings.AdminMoveIntro, Name, Address);

    public string AccessibleName => Names.Format(
        Strings.AdminPeerRowName,
        HasAlso ? string.Join(Strings.NameSeparator, Name, Also) : Name,
        KindLabel,
        Detail);
}

/// <summary>
/// Admin's Peers and Bundles pages (design/screens/ScreenAdmin.dc.html): every peer with add,
/// move to another address, revoke and save its bundle. Each change is signed and audited, one
/// at a time, and the list is read again after it.
/// </summary>
public sealed partial class AdminPeersViewModel : ObservableObject
{
    /// <summary>The network of a hub that says none, as before hubs had one each.</summary>
    private static readonly IPNetwork DefaultOverlay = IPNetwork.Parse("10.66.0.0/24");

    private readonly IAgentGateway _gateway;
    private readonly AdminSession _session;
    private readonly IFileSaver _saver;

    public AdminPeersViewModel(IAgentGateway gateway, AdminSession session, IFileSaver saver)
    {
        _gateway = gateway;
        _session = session;
        _saver = saver;
    }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HubDetail))]
    public partial IReadOnlyList<AdminPeerRow> Rows { get; private set; } = [];

    /// <summary>"Add, re-address or revoke · 6 peers", the admin hub's Peers row.</summary>
    public string HubDetail => Names.Format(
        Strings.AdminHubPeersDetail,
        Names.Format(Strings.AdminPeerCount, Rows.Count));

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChange))]
    [NotifyCanExecuteChangedFor(nameof(SaveBundleCommand))]
    public partial bool IsBusy { get; private set; }

    public bool CanChange => !IsBusy;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>What the last change did, such as "Revoked laptop-02".</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNotice))]
    public partial string? Notice { get; private set; }

    public bool HasNotice => Notice is not null;

    /// <summary>The peer just added, whose bundle the page offers; null otherwise.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasAdded), nameof(AddedNotice))]
    public partial string? Added { get; private set; }

    public bool HasAdded => Added is not null;

    public string AddedNotice =>
        Added is null ? "" : Names.Format(Strings.AdminAddedSaveBundle, Added);

    /// <summary>The selected hub's network, which the address fields and checks go by.</summary>
    internal IPNetwork Overlay { get; private set; } = DefaultOverlay;

    /// <summary>
    /// Takes the selected hub's network, such as "10.67.0.0/24", or this device's
    /// <paramref name="address"/> on it from an agent that lists no hubs.
    /// </summary>
    internal void SetOverlay(string? overlay, string? address) =>
        Overlay = IPNetwork.TryParse(overlay, out var network) ? network
            : address is not null
                && address.LastIndexOf('.') is var dot and > 0
                && IPNetwork.TryParse($"{address[..dot]}.0/24", out var own) ? own
            : DefaultOverlay;

    /// <summary>The selected hub's name.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(OldHubNote))]
    internal partial string? Hub { get; set; }

    /// <summary>
    /// Whether the hub takes names set by hand; an older one does not. Null before its peers were
    /// read.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanNamePeers), nameof(OldHubNote))]
    internal partial bool? TakesNames { get; private set; }

    /// <summary>Whether a peer's menu has Names….</summary>
    public bool CanNamePeers => TakesNames == true;

    /// <summary>
    /// The line under the peers for a hub from before names set by hand; empty for one that takes
    /// them.
    /// </summary>
    public string OldHubNote =>
        TakesNames == false && Hub is { } hub ? Names.Format(Strings.AdminNamesOldHub, hub) : "";

    /// <summary>Another hub was selected: forgets the peers of the one before.</summary>
    internal void Reset()
    {
        TakesNames = null;
        Rows = [];
        Added = null;
        Notice = null;
        Error = null;
    }

    /// <summary>Reads the peers from the server.</summary>
    [RelayCommand]
    public async Task LoadAsync()
    {
        var hub = _session.HubTurn;
        try
        {
            var response = await _gateway.ListPeersAsync(CancellationToken.None);
            if (hub != _session.HubTurn)
            {
                return;
            }
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return;
            }
            TakesNames = response.Peers.TakesManualNames;
            Rows = [.. response.Peers.Peers
                .OrderBy(status => status.Peer.Host?.Number ?? 0)
                .Select(ToRow)];
            Error = null;
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
    }

    public AddPeerForm NewAddForm() => new(Overlay);

    public HostField NewMoveField(AdminPeerRow row)
    {
        var prefix = HostNumbers.Prefix(Overlay);
        var number = row.Address.StartsWith(prefix, StringComparison.Ordinal)
            ? row.Address[prefix.Length..]
            : row.Address;
        return new(prefix, HostNumbers.TryParse(number, out var host) ? host : null);
    }

    /// <summary>Fills a host field's suggestions from the server's free numbers.</summary>
    public async Task<string?> LoadFreeAsync(HostField field, bool fillLowest)
    {
        try
        {
            var response = await _gateway.ListFreeAddressesAsync(CancellationToken.None);
            if (response.Error is { } error)
            {
                return Names.For(error);
            }
            var free = response.Free.Hosts.Select(host => host.Number).ToList();
            field.SetFree(free, fillLowest);
            return free.Count == 0 ? Strings.ErrorPoolFull : null;
        }
        catch (AgentException)
        {
            return ProductInfo.Fill(Strings.ErrorUnavailable);
        }
    }

    /// <summary>
    /// Adds the form's peer. Returns true once added; otherwise the reason shows on the form's
    /// field or above it.
    /// </summary>
    public async Task<bool> AddAsync(AddPeerForm form)
    {
        if (form.ToPeer() is not { } peer || IsBusy)
        {
            return false;
        }
        form.IsBusy = true;
        form.Error = null;
        var result = await RunAsync(new AdminAction
        {
            AddPeer = new AdminAction.Types.AddPeer { Peer = peer },
        });
        form.IsBusy = false;
        if (!result.Succeeded)
        {
            ShowOn(form, result);
            return false;
        }
        var added = result.Outcome!.PeerAdded.Peer ?? peer;
        Added = added.Name;
        Notice = null;
        return true;
    }

    /// <summary>Moves a peer to the field's number; false with the reason on the field.</summary>
    public async Task<bool> MoveAsync(AdminPeerRow row, HostField field)
    {
        if (!field.IsValid || field.Host is not { } host || IsBusy)
        {
            return false;
        }
        var result = await RunAsync(new AdminAction
        {
            ReaddressPeer = new AdminAction.Types.ReaddressPeer
            {
                Name = row.Name,
                Host = new OverlayHost { Number = host },
            },
        });
        if (!result.Succeeded)
        {
            field.Error = result.Error;
            return false;
        }
        Notice = Names.Format(Strings.AdminMoved, row.Name, field.Prefix + host);
        return true;
    }

    /// <summary>The Names dialog of a peer; null where the hub takes none.</summary>
    public PeerNamesForm? NewNamesForm(AdminPeerRow row) =>
        CanNamePeers && Hub is { } hub ? new PeerNamesForm(row, hub, Rows) : null;

    /// <summary>
    /// Reads the hub's list again for the dialog, so it starts from what the hub has now.
    /// </summary>
    public async Task PrepareAsync(PeerNamesForm form)
    {
        await LoadAsync();
        form.FinishRead(Rows, Error);
    }

    /// <summary>
    /// Signs the peer's whole list of names once, a typed one included. Returns true once saved. A
    /// name another peer took meanwhile is marked in the list; any other refusal shows above it.
    /// </summary>
    public async Task<bool> SaveNamesAsync(PeerNamesForm form)
    {
        if (IsBusy || form.BeginSave() is not { } action)
        {
            return false;
        }
        var result = await RunAsync(action);
        if (result.Succeeded)
        {
            form.FinishSave();
            Notice = Names.Format(Strings.AuditNamesChanged, form.Peer);
            return true;
        }
        if (result.Refusal?.NameTaken is { } taken && form.Refuse(taken.Name))
        {
            await LoadAsync();
            form.FinishRead(Rows, Error);
        }
        else
        {
            form.Fail(result.Error);
        }
        return false;
    }

    /// <summary>Revokes a peer, once the user confirmed it.</summary>
    public async Task RevokeAsync(AdminPeerRow row)
    {
        if (IsBusy)
        {
            return;
        }
        var result = await RunAsync(new AdminAction
        {
            RevokePeer = new AdminAction.Types.RevokePeer { Name = row.Name },
        });
        if (result.Succeeded)
        {
            Notice = Names.Format(Strings.AdminRevoked, row.Name);
            if (Added == row.Name)
            {
                Added = null;
            }
        }
        else
        {
            Error = result.Error;
        }
    }

    private bool CanSaveBundle() => !IsBusy;

    /// <summary>Exports a peer's bundle and saves it where the user picks.</summary>
    [RelayCommand(CanExecute = nameof(CanSaveBundle))]
    public async Task SaveBundleAsync(string name)
    {
        var result = await RunAsync(
            new AdminAction
            {
                ExportBundle = new AdminAction.Types.ExportBundle { Name = name },
            },
            reload: false);
        if (!result.Succeeded)
        {
            Error = result.Error;
            return;
        }
        var bundle = result.Outcome!.BundleExported;
        List<ExportedFile> files = bundle.Files.Count > 0 ? [.. bundle.Files] : [bundle.File];
        var saved = await _saver.SaveAsync(files);
        Notice = saved switch
        {
            SaveResult.Saved => Names.Format(Strings.AdminBundleSaved, name),
            SaveResult.Exists => Strings.AdminBundleExists,
            SaveResult.Failed => Strings.AdminBundleFailed,
            _ => null,
        };
        if (saved == SaveResult.Saved && Added == name)
        {
            Added = null;
        }
    }

    /// <summary>
    /// Exports a GrouPN phone's bundle as a code for the page to show; null, with the reason in
    /// <see cref="Error"/>, when there is none. Nothing is saved.
    /// </summary>
    public async Task<BundleCode?> ShowCodeAsync(string name)
    {
        if (IsBusy)
        {
            return null;
        }
        var result = await RunAsync(
            new AdminAction
            {
                ExportBundle = new AdminAction.Types.ExportBundle { Name = name },
            },
            reload: false);
        if (!result.Succeeded)
        {
            Error = result.Error;
            return null;
        }
        var qr = result.Outcome!.BundleExported?.Qr;
        if (qr is null || BundleCode.From(name, qr) is not { } code)
        {
            Error = ProductInfo.Fill(Strings.ErrorRefused);
            return null;
        }
        if (Added == name)
        {
            Added = null;
        }
        return code;
    }

    [RelayCommand]
    private void DismissAdded() => Added = null;

    private async Task<AdminResult> RunAsync(AdminAction action, bool reload = true)
    {
        IsBusy = true;
        Error = null;
        try
        {
            var result = await _session.RunAsync(action);
            if (result.Succeeded && reload)
            {
                await LoadAsync();
            }
            return result;
        }
        finally
        {
            IsBusy = false;
        }
    }

    private void ShowOn(AddPeerForm form, AdminResult result)
    {
        switch (result.Refusal?.CodeCase)
        {
            case ApiError.CodeOneofCase.AddressTaken:
                form.Host.Error = result.Error;
                break;
            case ApiError.CodeOneofCase.NameTaken:
                var taken = result.Refusal.NameTaken.Name;
                var owner = Rows.FirstOrDefault(row => row.Has(taken))?.Name;
                form.ShowNameError(owner is null ? result.Error : Names.Used(taken, owner));
                break;
            default:
                form.Error = result.Error;
                break;
        }
    }

    private AdminPeerRow ToRow(PeerStatus status) =>
        new(
            status.Peer.Name,
            status.Peer.Kind,
            status.Peer.Host is { } host ? Names.For(host) : "",
            string.Join(", ", status.Peer.Subnets),
            status.Peer.GroupnApp)
        {
            PeerNames = [.. status.ManualNames],
            CanName = CanNamePeers,
        };
}

/// <summary>
/// A GrouPN phone's bundle as a QR code, ready to draw: <see cref="Size"/> rows of
/// <see cref="Size"/> modules, true for dark, with a light margin of
/// <see cref="QuietZone"/> modules. It holds the phone's keys: shown, never saved.
/// </summary>
public sealed record BundleCode(string Name, int Size, IReadOnlyList<bool> Modules)
{
    public const int QuietZone = 4;

    public static readonly TimeSpan ShownFor = TimeSpan.FromMinutes(2);

    public string Title => Names.Format(Strings.AdminCodeTitle, Name);

    public string ImageName => Names.Format(Strings.AdminCodeImage, Name);

    public bool IsDark(int row, int column) => Modules[(row * Size) + column];

    /// <summary>Null when the agent's code is not a square of 0 and 1 bytes.</summary>
    internal static BundleCode? From(string name, QrCode qr)
    {
        var size = (int)qr.Size;
        var modules = qr.Modules.ToByteArray();
        if (size <= 0 || modules.Length != size * size || modules.Any(module => module > 1))
        {
            return null;
        }
        return new(name, size, [.. modules.Select(module => module == 1)]);
    }
}
