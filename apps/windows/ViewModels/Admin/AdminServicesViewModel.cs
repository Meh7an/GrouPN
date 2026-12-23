using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Local;

namespace GrouPN.ViewModels.Admin;

/// <summary>A peer on admin's Services page, with how many services it announces.</summary>
public sealed record AdminServicesPeerRow(string Name, DeviceKind Kind, string Address, int Count)
{
    public string KindLabel => Kind == DeviceKind.App ? Strings.KindPhone : Strings.KindNode;

    /// <summary>" · Node", after the name on the row's first line.</summary>
    public string KindSuffix => $" · {KindLabel}";

    /// <summary>"10.66.0.24 · 3 services", the row's second line.</summary>
    public string Detail => string.Join(
        Strings.LineSeparator,
        Address,
        LanText.Count(Count, Strings.ServicesOne, Strings.ServicesMany));

    public string AccessibleName => Names.Format(
        Strings.AdminPeerRowName,
        Name,
        KindLabel,
        Detail);
}

/// <summary>One service of the peer admin is editing.</summary>
/// <param name="Index">Its place in the peer's list, which every change sends whole.</param>
public sealed record AdminServiceRow(int Index, ServiceSpec Spec)
{
    public string Name => Spec.Name;

    /// <summary>"TCP 445".</summary>
    public string Endpoint => LocalServiceRow.Endpoint(Spec.Transport, Spec.Port);

    public string AccessibleName => string.Join(Strings.NameSeparator, Name, Endpoint);

    public string OptionsName => Names.Format(Strings.ServiceOptions, Name);
}

/// <summary>
/// Admin's Services area: every peer with its services, then one peer's list with add, edit
/// and remove. Each change sends the peer's whole list as one signed SetPeerServices, one at a
/// time, and the lists are read again after it. A node that runs the app announces its own list
/// again within a minute, so its page says so.
/// </summary>
public sealed partial class AdminServicesViewModel : ObservableObject
{
    private readonly IAgentGateway _gateway;
    private readonly AdminSession _session;
    private IReadOnlyList<ServiceEntry> _services = [];

    public AdminServicesViewModel(IAgentGateway gateway, AdminSession session)
    {
        _gateway = gateway;
        _session = session;
    }

    [ObservableProperty]
    public partial IReadOnlyList<AdminServicesPeerRow> Rows { get; private set; } = [];

    /// <summary>The peer whose services are open; null on the list of peers.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(
        nameof(Title),
        nameof(NodeNote),
        nameof(HasNodeNote),
        nameof(EmptyText),
        nameof(CanAdd),
        nameof(IsFull))]
    public partial AdminServicesPeerRow? OpenPeer { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsEmpty), nameof(CanAdd), nameof(IsFull))]
    public partial IReadOnlyList<AdminServiceRow> ServiceRows { get; private set; } = [];

    /// <summary>"Admin · Services of nas-04" while a peer is open.</summary>
    public string Title => OpenPeer is { } peer
        ? Names.Format(Strings.AdminPeerServicesTitle, peer.Name)
        : Strings.AdminServicesTitle;

    /// <summary>Why a change to a node's list may not last.</summary>
    public string NodeNote => OpenPeer is { Kind: DeviceKind.Node } node
        ? Names.Format(Strings.AdminServicesNodeNote, ProductInfo.Name, node.Name)
        : "";

    public bool HasNodeNote => NodeNote.Length > 0;

    public bool IsEmpty => OpenPeer is not null && ServiceRows.Count == 0;

    public string EmptyText => OpenPeer is { } peer
        ? Names.Format(Strings.NoServicesAnnounced, peer.Name)
        : "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChange), nameof(CanAdd))]
    [NotifyCanExecuteChangedFor(nameof(RemoveCommand))]
    public partial bool IsBusy { get; private set; }

    public bool CanChange => !IsBusy;

    public bool CanAdd => CanChange && OpenPeer is not null && !IsFull;

    /// <summary>Says why Add is off when the peer's list is full.</summary>
    public bool IsFull =>
        OpenPeer is not null && ServiceRows.Count >= LocalServicesViewModel.MaxServices;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>What the last change did: "Changed the services of nas-04".</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNotice))]
    public partial string? Notice { get; private set; }

    public bool HasNotice => Notice is not null;

    /// <summary>Another hub was selected: forgets the services of the one before.</summary>
    internal void Reset()
    {
        _services = [];
        Rows = [];
        OpenPeer = null;
        Notice = null;
        Error = null;
        Render();
    }

    /// <summary>Reads the peers and every announced service.</summary>
    [RelayCommand]
    public async Task LoadAsync()
    {
        var hub = _session.HubTurn;
        try
        {
            var peers = await _gateway.ListPeersAsync(CancellationToken.None);
            if (hub != _session.HubTurn)
            {
                return;
            }
            if (peers.Error is { } peersError)
            {
                Error = Names.For(peersError);
                return;
            }
            var services = await _gateway.ListServicesAsync(CancellationToken.None);
            if (hub != _session.HubTurn)
            {
                return;
            }
            if (services.Error is { } servicesError)
            {
                Error = Names.For(servicesError);
                return;
            }
            _services = [.. services.Services.Services];
            Rows = [.. peers.Peers.Peers
                .Select(status => status.Peer)
                .OrderBy(peer => peer.Host?.Number ?? 0)
                .Select(peer => new AdminServicesPeerRow(
                    peer.Name,
                    peer.Kind,
                    peer.Host is { } host ? Names.For(host) : "",
                    _services.Count(entry => entry.Peer == peer.Name)))];
            Error = null;
            Render();
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
    }

    /// <summary>Opens one peer's services.</summary>
    public void Open(AdminServicesPeerRow row)
    {
        OpenPeer = row;
        Notice = null;
        Error = null;
        Render();
    }

    /// <summary>Goes back to the list of peers; false when no peer was open.</summary>
    public bool Close()
    {
        if (OpenPeer is null)
        {
            return false;
        }
        OpenPeer = null;
        Notice = null;
        Render();
        return true;
    }

    /// <summary>The add dialog, or the edit dialog for <paramref name="row"/>.</summary>
    public LocalServiceEditor CreateEditor(AdminServiceRow? row) =>
        new(
            row?.Spec,
            [.. ServiceRows.Where(other => other.Index != row?.Index).Select(other => other.Spec)]);

    /// <summary>
    /// Signs the dialog's service, added or in place of <paramref name="row"/>. Returns true once
    /// the server took it; otherwise the dialog shows why and stays open.
    /// </summary>
    public async Task<bool> SaveEditorAsync(LocalServiceEditor editor, AdminServiceRow? row)
    {
        if (editor.BuildSpec() is not { } spec)
        {
            return false;
        }
        List<ServiceSpec> list = row is null
            ? [.. Specs(), spec]
            : [.. Specs().Select((old, index) => index == row.Index ? spec : old)];
        editor.IsSaving = true;
        editor.SaveError = null;
        var saved = await SetAsync(list);
        editor.IsSaving = false;
        editor.SaveError = saved ? null : Error;
        return saved;
    }

    private bool CanRemove(AdminServiceRow? row) => CanChange && row is not null;

    [RelayCommand(CanExecute = nameof(CanRemove))]
    private Task RemoveAsync(AdminServiceRow? row) =>
        row is null
            ? Task.CompletedTask
            : SetAsync([.. Specs().Where((_, index) => index != row.Index)]);

    private List<ServiceSpec> Specs() => [.. ServiceRows.Select(row => row.Spec)];

    private async Task<bool> SetAsync(IReadOnlyList<ServiceSpec> services)
    {
        if (OpenPeer is not { } peer || IsBusy)
        {
            return false;
        }
        IsBusy = true;
        Error = null;
        Notice = null;
        try
        {
            var result = await _session.RunAsync(new AdminAction
            {
                SetPeerServices = new AdminAction.Types.SetPeerServices
                {
                    Name = peer.Name,
                    Services = { services },
                },
            });
            if (!result.Succeeded)
            {
                Error = result.Error;
                return false;
            }
            Notice = Names.Format(Strings.AuditServicesChanged, peer.Name);
            await LoadAsync();
            return true;
        }
        finally
        {
            IsBusy = false;
        }
    }

    /// <summary>The open peer's row and services, as last read.</summary>
    private void Render()
    {
        if (OpenPeer is { } open)
        {
            OpenPeer = Rows.FirstOrDefault(row => row.Name == open.Name) ?? open;
        }
        ServiceRows = OpenPeer is { } peer
            ? [.. _services
                .Where(entry => entry.Peer == peer.Name && entry.Service is not null)
                .Select((entry, index) => new AdminServiceRow(index, entry.Service))]
            : [];
    }
}
