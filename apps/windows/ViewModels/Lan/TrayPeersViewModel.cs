using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// One device in the tray menu: "nas-04 · Online · Local network · 10.66.0.24 on home", which
/// copies its first address.
/// </summary>
public sealed record TrayPeer(string Name, string Address, string Label)
{
    public bool CanCopy => Address.Length > 0;
}

/// <summary>One peer's name in the tray menu: "nas-04 · Online", which copies the name.</summary>
public sealed record TrayName(string Name, string Label);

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

    /// <summary>The names of the same peers; null where no name works.</summary>
    [ObservableProperty]
    public partial IReadOnlyList<TrayName>? PeerNames { get; private set; }

    /// <summary>"All 14 peers…" when the LAN holds more peers than the menu lists; else null.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasMore))]
    public partial string? MoreLabel { get; private set; }

    public bool HasMore => MoreLabel is not null;

    private void Render()
    {
        var shown = _lan.Shown;
        var count = shown?.All.Count ?? 0;
        Items = shown is null ? [] : [.. shown.All.Take(Limit).Select(shown.TrayPeer)];
        PeerNames = !_lan.HasPeerNames ? null
            : shown is null ? []
            : [.. shown.All.Take(Limit).Select(shown.TrayName).OfType<TrayName>()];
        MoreLabel = count > Limit ? Names.Format(Strings.MenuAllPeers, count) : null;
    }
}
