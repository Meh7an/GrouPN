using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The Peers view: search, "5 peers · 4 online" (or "5 peers on home · 4 online" where there are
/// several hubs), and one row per peer.
/// </summary>
public sealed partial class PeersViewModel : ObservableObject
{
    private readonly LanViewModel _lan;

    internal PeersViewModel(LanViewModel lan)
    {
        _lan = lan;
        _lan.SnapshotChanged += (_, _) => Render();
        Render();
    }

    /// <summary>The search text: a peer matches by name or address, ignoring case.</summary>
    [ObservableProperty]
    public partial string Query { get; set; } = "";

    [ObservableProperty]
    public partial IReadOnlyList<PeerRow> Rows { get; private set; } = [];

    [ObservableProperty]
    public partial string CountLine { get; private set; } = "";

    /// <summary>The LAN holds no other peer yet.</summary>
    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    /// <summary>Peers exist, but none matches the search.</summary>
    [ObservableProperty]
    public partial bool IsNoMatch { get; private set; }

    [ObservableProperty]
    public partial string NoMatchText { get; private set; } = "";

    partial void OnQueryChanged(string value) => Render();

    private void Render()
    {
        var snapshot = _lan.Snapshot;
        var peers = snapshot?.Peers ?? [];
        var online = peers.Count(status => LanText.IsOnline(status.Presence));
        CountLine = Names.Format(
            Strings.PeersCount,
            _lan.OnHub(LanText.Count(peers.Count, Strings.PeersOne, Strings.PeersMany)),
            Names.Format(Strings.OnlineCount, online));
        var query = Query.Trim();
        Rows = snapshot is null
            ? []
            : [.. peers.Select(status => snapshot.Row(status, _lan.Text, _lan.IsLocal(status)))
                .Where(row => Matches(row, query))];
        IsEmpty = snapshot is not null && peers.Count == 0;
        IsNoMatch = peers.Count > 0 && Rows.Count == 0;
        NoMatchText = Names.Format(Strings.PeersNoMatch, query);
    }

    private static bool Matches(PeerRow row, string query) =>
        query.Length == 0
        || row.Name.Contains(query, StringComparison.OrdinalIgnoreCase)
        || row.Address.Contains(query, StringComparison.Ordinal);
}
