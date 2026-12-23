using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The Services view: the peers' services grouped by peer, with an All or Reachable filter and
/// each service's access level. While off or in the Internet profile it shows the list the
/// agent saved, marking the services their level keeps reachable now.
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
        _lan.PropertyChanged += (_, changed) =>
        {
            if (changed.PropertyName == nameof(LanViewModel.State))
            {
                Render();
            }
        };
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

    /// <summary>"3 services on home", over the list where there are several hubs.</summary>
    [ObservableProperty]
    public partial string CountLine { get; private set; } = "";

    [ObservableProperty]
    public partial IReadOnlyList<ServiceGroup> Groups { get; private set; } = [];

    /// <summary>No peer announces a service: "No services yet".</summary>
    [ObservableProperty]
    public partial bool IsEmpty { get; private set; }

    /// <summary>Services exist, but none answered the last check.</summary>
    [ObservableProperty]
    public partial bool IsNoneReachable { get; private set; }

    /// <summary>The list shown is the agent's saved one, under its note.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsMessageVisible), nameof(IsListVisible))]
    public partial bool IsSavedList { get; private set; }

    /// <summary>The view shows the LAN message page instead of a list.</summary>
    public bool IsMessageVisible => _lan.IsMessageVisible && !IsSavedList;

    public bool IsListVisible => _lan.IsReady || IsSavedList;

    partial void OnFilterIndexChanged(int value) => Render();

    private void Render()
    {
        var live = _lan.Snapshot;
        var saved = _lan.IsReady ? null : _lan.SavedSnapshot;
        var rows = live is not null && _lan.IsReady
            ? live.Services.Select(entry => live.Row(entry, _lan.Text, _lan.HubName)).ToList()
            : saved is not null
                ? saved.Services
                    .Select(entry => saved.SavedRow(entry, _lan.IsSavedOff, _lan.HubName))
                    .ToList()
                : [];
        CountLine = _lan.OnHub(
            LanText.Count(rows.Count, Strings.ServicesOne, Strings.ServicesMany));
        var snapshot = _lan.IsReady ? live : saved;
        IsSavedList = !_lan.IsReady && saved is not null;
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
        OnPropertyChanged(nameof(IsMessageVisible));
        OnPropertyChanged(nameof(IsListVisible));
    }

    private static string Heading(LanSnapshot snapshot, string peer) =>
        snapshot.Find(peer) is { } status
            ? Names.Format(Strings.ServiceGroupHeading, peer, LanSnapshot.AddressOf(status))
            : peer;
}
