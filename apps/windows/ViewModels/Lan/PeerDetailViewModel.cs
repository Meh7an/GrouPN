using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// A peer's page: its presence, address, published subnets and services. It follows each new
/// read of the lists until it is closed.
/// </summary>
public sealed partial class PeerDetailViewModel : ObservableObject
{
    private readonly EventHandler _onSnapshot;
    private readonly string _address;

    internal PeerDetailViewModel(LanViewModel lan, string name, string address)
    {
        Lan = lan;
        Name = name;
        _address = address;
        SubnetHint = Names.Format(Strings.SubnetHint, name);
        NoServicesText = Names.Format(Strings.NoServicesAnnounced, name);
        _onSnapshot = (_, _) => Render();
        Lan.SnapshotChanged += _onSnapshot;
        Render();
    }

    /// <summary>The shared lists and their copy and open commands, for the page to bind.</summary>
    public LanViewModel Lan { get; }

    public string Name { get; }

    /// <summary>"Node · Online · seen 48 s ago".</summary>
    [ObservableProperty]
    public partial string Subtitle { get; private set; } = "";

    [ObservableProperty]
    public partial string Address { get; private set; } = "";

    /// <summary>"Local network, encrypted" or "Through home"; empty where no hub is named.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasPath))]
    public partial string Path { get; private set; } = "";

    public bool HasPath => Path.Length > 0;

    [ObservableProperty]
    public partial bool IsPhone { get; private set; }

    [ObservableProperty]
    public partial IReadOnlyList<string> Subnets { get; private set; } = [];

    [ObservableProperty]
    public partial bool HasSubnets { get; private set; }

    /// <summary>"Published subnet" or "Published subnets".</summary>
    [ObservableProperty]
    public partial string SubnetsLabel { get; private set; } = "";

    /// <summary>"Devices on nas-04's network, reached through nas-04".</summary>
    public string SubnetHint { get; }

    [ObservableProperty]
    public partial IReadOnlyList<ServiceRow> Services { get; private set; } = [];

    /// <summary>A node's services section shows; a phone gets the phone note instead.</summary>
    [ObservableProperty]
    public partial bool IsServicesVisible { get; private set; }

    [ObservableProperty]
    public partial bool IsNoServicesVisible { get; private set; }

    public string NoServicesText { get; }

    /// <summary>The latest read no longer lists the peer: re-addressed or revoked.</summary>
    [ObservableProperty]
    public partial bool IsGone { get; private set; }

    public string GoneText => Names.Format(Strings.PeerGone, Name);

    /// <summary>Stops following the lists; the page was left.</summary>
    internal void Close() => Lan.SnapshotChanged -= _onSnapshot;

    private void Render()
    {
        var snapshot = Lan.Snapshot;
        if (snapshot?.Find(Name, _address) is not { } status)
        {
            // Without a read (not connected), the page shows the LAN's own message instead.
            IsGone = snapshot is not null;
            return;
        }
        var peer = status.Peer;
        IsGone = false;
        Subtitle = string.Join(
            Strings.LineSeparator,
            LanText.KindName(peer.Kind),
            Lan.Text.DetailPresenceLine(status.Presence));
        Address = LanSnapshot.AddressOf(status);
        Path = Lan.PathOf(status);
        IsPhone = peer.Kind == DeviceKind.App;
        Subnets = [.. peer.Subnets];
        HasSubnets = Subnets.Count > 0;
        SubnetsLabel = Subnets.Count == 1
            ? Strings.PublishedSubnetOne
            : Strings.PublishedSubnetMany;
        Services = [.. snapshot.ServicesOf(Name)
            .Select(entry => snapshot.Row(entry, Lan.Text, Lan.HubName))];
        IsServicesVisible = !IsPhone;
        IsNoServicesVisible = !IsPhone && Services.Count == 0;
    }
}
