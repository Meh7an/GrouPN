using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The Services view: the peers' services grouped by peer, with an All or Reachable filter.
/// This device's own services are M5.3's.
/// </summary>
public sealed partial class ServicesViewModel : ObservableObject
{
    /// <summary>The filter's choices, as picker indexes.</summary>
    public const int ShowAll = 0;

    public const int ShowReachable = 1;

    private readonly LanViewModel _lan;

    internal ServicesViewModel(LanViewModel lan)
    {
        _lan = lan;
        _lan.SnapshotChanged += (_, _) => Render();
        Render();
    }

    [ObservableProperty]
    public partial int FilterIndex { get; set; } = ShowAll;

    /// <summary>"All · 5".</summary>
    [ObservableProperty]
    public partial string AllLabel { get; private set; } = "";

    /// <summary>"Reachable · 3".</summary>
    [ObservableProperty]
    public partial string ReachableLabel { get; private set; } = "";

    [ObservableProperty]
    public partial IReadOnlyList<ServiceGroup> Groups { get; private set; } = [];

    /// <summary>No peer announces a service: "No services yet".</summary>
    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    /// <summary>Services exist, but none answered the last check.</summary>
    [ObservableProperty]
    public partial bool IsNoneReachable { get; private set; }

    partial void OnFilterIndexChanged(int value) => Render();

    private void Render()
    {
        var snapshot = _lan.Snapshot;
        var rows = snapshot is null
            ? []
            : snapshot.Services.Select(entry => snapshot.Row(entry, _lan.Text)).ToList();
        var reachable = rows.Count(row => row.Reach == ReachabilityKind.Reachable);
        AllLabel = Names.Format(Strings.FilterAll, rows.Count);
        ReachableLabel = Names.Format(Strings.FilterReachable, reachable);
        var shown = FilterIndex == ShowReachable
            ? rows.Where(row => row.Reach == ReachabilityKind.Reachable)
            : rows;
        Groups = [.. shown
            .GroupBy(row => row.Peer, StringComparer.Ordinal)
            .OrderBy(group => group.Key, StringComparer.Ordinal)
            .Select(group => new ServiceGroup(Heading(snapshot!, group.Key), [.. group]))];
        IsEmpty = snapshot is not null && rows.Count == 0;
        IsNoneReachable = rows.Count > 0 && Groups.Count == 0;
    }

    private static string Heading(LanSnapshot snapshot, string peer) =>
        snapshot.Find(peer) is { } status
            ? Names.Format(Strings.ServiceGroupHeading, peer, LanSnapshot.AddressOf(status))
            : peer;
}
