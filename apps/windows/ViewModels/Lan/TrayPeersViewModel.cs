using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// One peer in the tray menu: "nas-04 · Online · Local network · 10.66.0.24", which copies its
/// address.
/// </summary>
public sealed record TrayPeer(string Name, string Address, string Label)
{
    public bool CanCopy => Address.Length > 0;
}

/// <summary>
/// The tray menu's peers: the first <see cref="Limit"/> in the Peers view's order (online first,
/// then by name), and "All 14 peers…" when there are more.
/// </summary>
public sealed partial class TrayPeersViewModel : ObservableObject
{
    public const int Limit = 10;

    private readonly LanViewModel _lan;

    internal TrayPeersViewModel(LanViewModel lan)
    {
        _lan = lan;
        _lan.SnapshotChanged += (_, _) => Render();
        Render();
    }

    [ObservableProperty]
    public partial IReadOnlyList<TrayPeer> Items { get; private set; } = [];

    /// <summary>"All 14 peers…" when the LAN holds more peers than the menu lists; else null.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasMore))]
    public partial string? MoreLabel { get; private set; }

    public bool HasMore => MoreLabel is not null;

    private void Render()
    {
        var snapshot = _lan.Snapshot;
        var peers = snapshot?.Peers ?? [];
        Items = snapshot is null
            ? []
            : [.. peers.Take(Limit).Select(Item)];
        MoreLabel = peers.Count > Limit ? Names.Format(Strings.MenuAllPeers, peers.Count) : null;
    }

    private TrayPeer Item(PeerStatus status)
    {
        var name = status.Peer.Name;
        var address = LanSnapshot.AddressOf(status);
        var parts = new List<string> { name, _lan.Text.PresenceLine(status.Presence) };
        if (_lan.IsLocal(status))
        {
            parts.Add(Strings.PeerLocal);
        }
        if (address.Length > 0)
        {
            parts.Add(address);
        }
        return new TrayPeer(name, address, string.Join(Strings.LineSeparator, parts));
    }
}
