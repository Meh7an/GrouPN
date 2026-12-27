using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>A name on a peer's page.</summary>
/// <param name="Name">
/// What shows and is copied: the shortest form that leads to the device.
/// </param>
/// <param name="Note">
/// "Its own name", "Its name on office", "Set by hand", or why the full name shows.
/// </param>
/// <param name="CopyName">"Copy bank".</param>
/// <param name="IsFirst">No line is drawn above it.</param>
public sealed record PeerNameRow(string Name, string Note, string CopyName, bool IsFirst);

/// <summary>The Names part of a peer's page.</summary>
/// <param name="Intro">
/// What they are for and, with several addresses, where they lead.
/// </param>
internal sealed record PeerNamesPart(string Intro, IReadOnlyList<PeerNameRow> Rows)
{
    public static readonly PeerNamesPart None = new("", []);
}

/// <summary>
/// The names a device is reached by (design/screens/ScreenPeerNames.dc.html), from the agent's
/// list of them: which ones a device has, the form that shows and is copied, and what stands under
/// each. A name that does not answer now is left out everywhere.
/// </summary>
internal sealed class PeerNames
{
    /// <summary>How many names set by hand a row shows before "6 more".</summary>
    private const int RowNames = 2;

    private readonly PeerNameList _list;

    private PeerNames(PeerNameList list) => _list = list;

    /// <summary>Null where no name works.</summary>
    public static PeerNames? Of(PeerNameList? list) =>
        list is { Support: NameSupport.Short or NameSupport.FullOnly } ? new(list) : null;

    /// <summary>
    /// The line under a row's state for its names: "Also bank, files", or "Also cache, docs, 6
    /// more". Empty without any.
    /// </summary>
    public static string AlsoLine(IReadOnlyList<string> names)
    {
        var shown = string.Join(Strings.NameSeparator, names.Take(RowNames));
        return names.Count == 0 ? ""
            : names.Count <= RowNames ? Names.Format(Strings.PeerAlso, shown)
            : Names.Format(Strings.PeerAlsoMore, shown, names.Count - RowNames);
    }

    private static bool IsManual(PeerNameEntry entry) => entry.Name != entry.Peer;

    /// <summary>Whether <paramref name="entry"/> names the peer that a device is there.</summary>
    private static bool IsAt(PeerNameEntry entry, DeviceAddress place) =>
        entry.Hub == place.Hub && entry.Peer == place.Peer?.Name;

    /// <summary>The form of a name that works, the shortest one.</summary>
    private string ShownOf(PeerNameEntry entry) =>
        !entry.Short ? $"{entry.Name}.{entry.HubName}.{_list.Zone}"
            : _list.Support == NameSupport.Short ? entry.Name
            : $"{entry.Name}.{_list.Zone}";

    /// <summary>
    /// The device's names that answer: its own on the first address's hub, its own on the others,
    /// then those set by hand in the list's order. A form shows once.
    /// </summary>
    private List<PeerNameEntry> EntriesOf(Device device)
    {
        var active = _list.Entries.Where(entry => entry.Active).ToList();
        var own = device.Addresses.SelectMany(place =>
            active.Where(entry => !IsManual(entry) && IsAt(entry, place)));
        var byHand = active.Where(entry =>
            IsManual(entry) && device.Addresses.Any(place => IsAt(entry, place)));
        return [.. own.Concat(byHand).DistinctBy(ShownOf, StringComparer.Ordinal)];
    }

    /// <summary>
    /// The names a row adds to the device's own: those set by hand. While searching, the ones that
    /// match come first, also a name of its own on another hub.
    /// </summary>
    public IReadOnlyList<string> Also(Device device, string query)
    {
        bool IsMatch(string name) =>
            query.Length > 0 && name.Contains(query, StringComparison.OrdinalIgnoreCase);
        var names = EntriesOf(device)
            .Where(entry => IsManual(entry) || IsMatch(entry.Name))
            .Select(entry => entry.Name)
            .Where(name => name != device.Name)
            .Distinct(StringComparer.Ordinal);
        // The sort keeps the order of names that are alike in this.
        return [.. names.OrderBy(name => IsMatch(name) ? 0 : 1)];
    }

    /// <summary>
    /// Whether a name set by hand holds <paramref name="query"/>; its own are on its addresses.
    /// </summary>
    public bool Matches(Device device, string query) =>
        EntriesOf(device).Any(
            entry => entry.Name.Contains(query, StringComparison.OrdinalIgnoreCase));

    /// <summary>The name the tray copies for the device: the first one; null without any.</summary>
    public string? First(Device device) =>
        EntriesOf(device).FirstOrDefault() is { } entry ? ShownOf(entry) : null;

    /// <summary>
    /// The name this device has at <paramref name="address"/> on the hub <paramref name="hub"/>.
    /// </summary>
    public string? Own(string hub, string address) =>
        _list.Entries.FirstOrDefault(entry =>
            entry.Active && !IsManual(entry) && entry.Hub == hub && entry.Address == address)
            is { } own ? ShownOf(own) : null;

    public PeerNamesPart Page(Device device)
    {
        var entries = EntriesOf(device);
        var hasOneName = device.Addresses.All(place => place.Peer?.Name == device.Name);
        // A full name leads to the address on its hub, not to the first one.
        var intro = device.Addresses.Count > 1 && entries.All(entry => entry.Short)
            ? Names.Format(
                Strings.PeerNamesLeadTo, device.Addresses[0].Peer?.Host?.Address ?? "")
            : Strings.PeerNamesUse;
        return entries.Count == 0
            ? PeerNamesPart.None
            : new PeerNamesPart(
                intro, [.. entries.Select((entry, index) => Row(entry, hasOneName, index == 0))]);
    }

    private PeerNameRow Row(PeerNameEntry entry, bool hasOneName, bool isFirst)
    {
        var name = ShownOf(entry);
        return new PeerNameRow(
            name, NoteOf(entry, hasOneName), Names.Format(Strings.CopyPeerName, name), isFirst);
    }

    private string NoteOf(PeerNameEntry entry, bool hasOneName)
    {
        if (!entry.Short
            && _list.Entries.FirstOrDefault(other => other.Short && other.Name == entry.Name)
                is { } taker)
        {
            return IsManual(taker)
                ? Names.Format(Strings.PeerNameShortAnother, taker.HubName)
                : Names.Format(Strings.PeerNameShortElsewhere, taker.Peer, taker.HubName);
        }
        return IsManual(entry) ? Strings.PeerNameByHand
            : hasOneName ? Strings.PeerNameOwn
            : Names.Format(Strings.PeerNameOn, entry.HubName);
    }
}
