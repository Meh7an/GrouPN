using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The Peers view: search, "7 peers on 2 hubs · 6 online" ("5 peers · 4 online" on a device with
/// one hub), what a hub that is not listed as usual needs said, and one row per device.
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

    /// <summary>
    /// The search text: a device matches by any of its names, ignoring case, by any address, or by
    /// a hub.
    /// </summary>
    [ObservableProperty]
    public partial string Query { get; set; } = "";

    [ObservableProperty]
    public partial IReadOnlyList<PeerRow> Rows { get; private set; } = [];

    /// <summary>
    /// What the view says about the hubs whose peers are not listed as they are now.
    /// </summary>
    [ObservableProperty]
    public partial IReadOnlyList<HubNotice> Notices { get; private set; } = [];

    [ObservableProperty]
    public partial string CountLine { get; private set; } = "";

    /// <summary>No hub has another peer yet, and none has anything to say about that.</summary>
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
        var shown = _lan.Shown;
        var query = Query.Trim();
        CountLine = shown?.CountLine ?? "";
        var rows = shown?.Rows(query) ?? [];
        // The same rows again would drop the list's focus and scroll position.
        if (!Rows.SequenceEqual(rows))
        {
            Rows = rows;
        }
        var notices = shown?.Notices ?? [];
        if (!Notices.SequenceEqual(notices))
        {
            Notices = notices;
        }
        IsEmpty = shown is { All.Count: 0 } && notices.Count == 0;
        IsNoMatch = shown?.All.Count > 0 && rows.Count == 0;
        NoMatchText = Names.Format(Strings.PeersNoMatch, query);
    }
}
