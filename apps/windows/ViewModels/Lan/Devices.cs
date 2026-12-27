using GrouPN.Agent.V1;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// Which device a row or a page is about: a hub that lists it, and its name and address there. Two
/// hubs can give one name to two devices, and one hub can for a moment, as while one is renamed.
/// </summary>
public sealed record DeviceKey(string Hub, string Name, string Address)
{
    internal static DeviceKey Of(DeviceAddress place) =>
        new(place.Hub, place.Peer?.Name ?? "", place.Peer?.Host?.Address ?? "");
}

/// <summary>A row's dot. The row's text says it too.</summary>
public enum PresenceKind
{
    /// <summary>A filled dot.</summary>
    Online,
    /// <summary>
    /// A dotted ring: no hub that answers has the device online, and one that lists it does not
    /// answer.
    /// </summary>
    Unknown,
    /// <summary>A solid ring.</summary>
    Offline,
}

/// <summary>One of the addresses a row shows.</summary>
/// <param name="Hub">Its hub's name where several hubs list peers; empty with one.</param>
public sealed record RowAddress(string Address, string Hub)
{
    public bool HasHub => Hub.Length > 0;
}

/// <summary>One row of the peers list.</summary>
/// <param name="More">"2 more", for the addresses the row leaves out; empty without any.</param>
/// <param name="Line">
/// "Node · Online · Local network · 1 subnet · 2 services", which wraps between its parts only.
/// </param>
/// <param name="Also">
/// "Also bank, files", for a device with names set by hand; else empty.
/// </param>
/// <param name="AccessibleName">The row as a screen reader says it.</param>
public sealed record PeerRow(
    DeviceKey Key,
    string Name,
    IReadOnlyList<RowAddress> Addresses,
    string More,
    PresenceKind Presence,
    string Line,
    string Also,
    string AccessibleName)
{
    public bool HasMore => More.Length > 0;

    public bool HasAlso => Also.Length > 0;

    public bool IsOnline => Presence == PresenceKind.Online;

    public bool IsUnknown => Presence == PresenceKind.Unknown;

    public bool IsOffline => Presence == PresenceKind.Offline;

    public bool Equals(PeerRow? other) =>
        other is not null
        && Key == other.Key
        && Name == other.Name
        && More == other.More
        && Presence == other.Presence
        && Line == other.Line
        && AccessibleName == other.AccessibleName
        && Addresses.SequenceEqual(other.Addresses);

    public override int GetHashCode() => HashCode.Combine(Key, AccessibleName);
}

/// <summary>
/// What the Peers view says about a hub whose peers are not listed as they are now.
/// </summary>
/// <param name="IsWarning">
/// The hub does not answer; otherwise its peers are left out on purpose.
/// </param>
public sealed record HubNotice(string Title, string Body, bool IsWarning)
{
    /// <summary>The notice as a screen reader says it.</summary>
    public string Spoken => $"{Title}. {Body}";
}

/// <summary>One address on a peer's page, where several hubs list peers.</summary>
/// <param name="Label">
/// "On office", or "On office, as work-phone" under another name there.
/// </param>
/// <param name="State">
/// "Online · Through office", "Unknown · office can't be reached" or "Last seen 2 h ago".
/// </param>
/// <param name="CopyName">"Copy 10.67.0.24, On office".</param>
/// <param name="IsFirst">No line is drawn above it.</param>
public sealed record AddressEntry(
    string Label,
    string Address,
    string State,
    string CopyName,
    bool IsFirst);

/// <summary>The subnets a peer publishes on one hub.</summary>
/// <param name="Label">
/// "Published subnet", with "on home" where several hubs list peers.
/// </param>
/// <param name="Hint">"Devices on nas-04's network, reached through nas-04".</param>
public sealed record SubnetGroup(string Label, IReadOnlyList<string> Subnets, string Hint)
{
    /// <summary>The subnets, one on each line.</summary>
    public string Lines => string.Join(Environment.NewLine, Subnets);
}

/// <summary>What a peer's page shows about a device that is still listed.</summary>
internal sealed record PeerPage(
    string Subtitle,
    string Address,
    string Path,
    IReadOnlyList<AddressEntry> Entries,
    PeerNamesPart Names,
    IReadOnlyList<SubnetGroup> Subnets,
    string ServicesTitle,
    IReadOnlyList<ServiceRow> Services,
    bool IsServicesVisible,
    string NoServicesText,
    string ServicesNote,
    bool IsPhoneNoteVisible);

/// <summary>
/// The peers of every connected hub (design/screens/ScreenAllPeers.dc.html), with what the rows, a
/// peer's page and the tray need around them. A list with one hub in it names no hub, so it reads
/// as it did before a device could join several.
/// </summary>
/// <param name="hubs">The hubs as the last status has them.</param>
/// <param name="snapshot">
/// The selected hub's own lists, for its services; null while its LAN can't be read.
/// </param>
/// <param name="names">
/// The names of every hub's peers; null where none works, and before a read.
/// </param>
internal sealed class Devices(
    DeviceList list,
    IReadOnlyList<ProfileStatus> hubs,
    LanSnapshot? snapshot,
    PeerNames? names,
    LanText text)
{
    /// <summary>How many of a device's addresses its row shows.</summary>
    private const int RowAddresses = 2;

    public IReadOnlyList<Device> All => list.Devices;

    private ProfileStatus? Selected => hubs.FirstOrDefault(hub => hub.Selected);

    private List<ListedHub> ListingHubs =>
        [.. list.Hubs.Where(hub => hub.Listing is HubListing.Current or HubListing.LastKnown)];

    /// <summary>Hub names stand beside addresses once two hubs list peers.</summary>
    private bool NamesHubs => ListingHubs.Count > 1;

    /// <summary>
    /// The selected hub's peers as a list of devices: what an agent that lists one hub answers,
    /// and what every agent answers while only that hub is connected.
    /// </summary>
    public static DeviceList SelectedOnly(LanSnapshot snapshot, ProfileStatus? hub)
    {
        var list = new DeviceList();
        if (hub is not null)
        {
            list.Hubs.Add(
                new ListedHub { Id = hub.Id, Name = hub.Name, Listing = HubListing.Current });
        }
        foreach (var status in snapshot.Peers)
        {
            var device = new Device
            {
                Name = status.Peer.Name,
                Kind = status.Peer.Kind,
                Presence = PresenceOf(status),
            };
            device.Addresses.Add(new DeviceAddress
            {
                Hub = hub?.Id ?? "",
                Peer = status.Peer,
                Presence = PresenceOf(status),
            });
            list.Devices.Add(device);
        }
        return list;
    }

    /// <summary>One hub's own list has no peer it does not know about: unset is never seen.</summary>
    private static Presence PresenceOf(PeerStatus status) =>
        status.Presence ?? new Presence { Offline = new Presence.Types.Offline() };

    /// <summary>The device the first of the keys that is still listed stands for.</summary>
    public Device? Find(IEnumerable<DeviceKey> keys) =>
        keys.Select(key => All.FirstOrDefault(device => KeysOf(device).Contains(key)))
            .FirstOrDefault(device => device is not null);

    public static IReadOnlyList<DeviceKey> KeysOf(Device device) =>
        [.. device.Addresses.Select(DeviceKey.Of)];

    /// <summary>The status's name for a hub, which follows a rename at once, else the list's.</summary>
    private string? HubName(string id) =>
        hubs.FirstOrDefault(hub => hub.Id == id)?.Name
        ?? list.Hubs.FirstOrDefault(hub => hub.Id == id)?.Name;

    /// <summary>The hub's name for an address, where hubs are named.</summary>
    private string? NamedHub(string id) => NamesHubs ? HubName(id) : null;

    private static string AddressOf(DeviceAddress place) => place.Peer?.Host?.Address ?? "";

    private static PresenceKind KindOf(Presence? presence) =>
        presence is null ? PresenceKind.Unknown
            : LanText.IsOnline(presence) ? PresenceKind.Online
            : PresenceKind.Offline;

    /// <summary>
    /// Whether an address that its hub has as online is reached over the local network now. The
    /// status says it as it changes, and the lists are up to
    /// <see cref="LanViewModel.RefreshInterval"/> old.
    /// </summary>
    private bool IsLocal(DeviceAddress place) =>
        KindOf(place.Presence) == PresenceKind.Online
        && hubs.FirstOrDefault(hub => hub.Id == place.Hub)?.LanDirect?.Peers
            .Contains(AddressOf(place)) == true;

    /// <summary>
    /// "7 peers on 2 hubs · 6 online", "5 peers on home · 4 online", or "5 peers · 4 online" on a
    /// device with one hub. Empty while no hub lists its peers.
    /// </summary>
    public string CountLine
    {
        get
        {
            var listing = ListingHubs;
            if (listing.Count == 0 && list.Hubs.Count > 0)
            {
                return "";
            }
            var count = LanText.Count(All.Count, Strings.PeersOne, Strings.PeersMany);
            var peers = listing.Count > 1 ? Names.Format(Strings.OnHubs, count, listing.Count)
                : listing.Count == 1 && hubs.Count > 1
                    ? Names.Format(Strings.OnHub, count, HubName(listing[0].Id) ?? "")
                : count;
            var online = All.Count(device => KindOf(device.Presence) == PresenceKind.Online);
            return Names.Format(
                Strings.PeersCount, peers, Names.Format(Strings.OnlineCount, online));
        }
    }

    /// <summary>
    /// One notice per hub whose peers are not listed as they are now, in the hubs' order. A hub
    /// this device is still connecting to is about to answer and gets none.
    /// </summary>
    public IReadOnlyList<HubNotice> Notices =>
        [.. list.Hubs.Select(hub => NoticeOf(hub.Listing, HubName(hub.Id) ?? hub.Name))
            .OfType<HubNotice>()];

    private static HubNotice? NoticeOf(HubListing listing, string hub) =>
        listing switch
        {
            HubListing.LastKnown => new HubNotice(
                Names.Format(Strings.HubUnreachable, hub), Strings.HubPeersUnknown, true),
            HubListing.Unanswered => new HubNotice(
                Names.Format(Strings.HubUnreachable, hub), Strings.HubPeersLater, true),
            HubListing.Unused => new HubNotice(
                Names.Format(Strings.HubPeersUnusedTitle, hub),
                Names.Format(Strings.HubPeersUnusedBody, hub),
                false),
            _ => null,
        };

    public IReadOnlyList<PeerRow> Rows(string query) =>
        [.. All.Where(device => Matches(device, query)).Select(device => Row(device, query))];

    /// <summary>
    /// By any name, ignoring case, by any address, and by a hub where hubs are named.
    /// </summary>
    private bool Matches(Device device, string query) =>
        query.Length == 0
        || device.Name.Contains(query, StringComparison.OrdinalIgnoreCase)
        || device.Addresses.Any(place =>
            (place.Peer?.Name ?? "").Contains(query, StringComparison.OrdinalIgnoreCase)
            || AddressOf(place).Contains(query, StringComparison.Ordinal)
            || (NamedHub(place.Hub) ?? "").Contains(query, StringComparison.OrdinalIgnoreCase))
        || names?.Matches(device, query) == true;

    private PeerRow Row(Device device, string query)
    {
        var first = device.Addresses[0];
        var parts = new List<string>
        {
            LanText.KindName(device.Kind),
            text.DevicePresenceLine(device.Presence),
        };
        if (IsLocal(first))
        {
            parts.Add(Strings.PeerLocal);
        }
        var subnets = device.Addresses
            .SelectMany(place => place.Peer?.Subnets ?? [])
            .Distinct(StringComparer.Ordinal)
            .Count();
        if (subnets > 0)
        {
            parts.Add(LanText.Count(subnets, Strings.SubnetsOne, Strings.SubnetsMany));
        }
        var services = ServicesOf(device).Count;
        if (services > 0)
        {
            parts.Add(LanText.Count(services, Strings.ServicesOne, Strings.ServicesMany));
        }
        IReadOnlyList<RowAddress> addresses =
            [.. device.Addresses.Take(RowAddresses)
                .Select(place => new RowAddress(AddressOf(place), NamedHub(place.Hub) ?? ""))];
        var leftOut = device.Addresses.Count - addresses.Count;
        var also = names is null ? "" : PeerNames.AlsoLine(names.Also(device, query));
        IEnumerable<string> named = also.Length > 0 ? [device.Name, also] : [device.Name];
        var spoken = named.Concat(parts).Concat(addresses.Select(
            place => place.HasHub
                ? Names.Format(Strings.OnHub, place.Address, place.Hub)
                : place.Address));
        if (leftOut > 0)
        {
            spoken = spoken.Append(LanText.Count(
                leftOut, Strings.MoreAddressesSpokenOne, Strings.MoreAddressesSpoken));
        }
        return new PeerRow(
            DeviceKey.Of(first),
            device.Name,
            addresses,
            leftOut > 0 ? Names.Format(Strings.MoreAddresses, leftOut) : "",
            KindOf(device.Presence),
            LanText.WrappingLine(parts),
            also,
            string.Join(Strings.NameSeparator, spoken));
    }

    /// <summary>
    /// The device's place on the selected hub. A list from an agent that names no hub is that
    /// hub's.
    /// </summary>
    private DeviceAddress? SelectedPlace(Device device) =>
        Selected is { } selected
            ? device.Addresses.FirstOrDefault(place => place.Hub == selected.Id)
            : device.Addresses.FirstOrDefault();

    /// <summary>What the device announces on the selected hub, by its name there.</summary>
    private List<ServiceEntry> ServicesOf(Device device) =>
        snapshot is not null && SelectedPlace(device)?.Peer?.Name is { } name
            ? [.. snapshot.ServicesOf(name)]
            : [];

    /// <summary>
    /// "nas-04 · Online · Local network · 10.66.0.24 on home", which copies the first address.
    /// </summary>
    public TrayPeer TrayPeer(Device device)
    {
        var first = device.Addresses[0];
        var address = AddressOf(first);
        var parts = new List<string> { device.Name, text.DevicePresenceLine(device.Presence) };
        if (IsLocal(first))
        {
            parts.Add(Strings.PeerLocal);
        }
        if (address.Length > 0)
        {
            parts.Add(NamedHub(first.Hub) is { } hub
                ? Names.Format(Strings.OnHub, address, hub)
                : address);
        }
        return new TrayPeer(device.Name, address, string.Join(Strings.LineSeparator, parts));
    }

    /// <summary>
    /// "nas-04 · Online", which copies the name; null for a device without one that answers.
    /// </summary>
    public TrayName? TrayName(Device device) =>
        names?.First(device) is { } name
            ? new TrayName(
                name,
                string.Join(
                    Strings.LineSeparator, name, text.DevicePresenceLine(device.Presence)))
            : null;

    // A peer's page

    public PeerPage Page(Device device)
    {
        var first = device.Addresses[0];
        var isPhone = device.Kind == DeviceKind.App;
        var hasGroupnApp = device.Addresses.Any(place => place.Peer?.GroupnApp == true);
        var place = SelectedPlace(device);
        var named = NamesHubs ? Selected?.Name : null;
        var hub = hubs.Count > 1 ? Selected?.Name : null;
        IReadOnlyList<ServiceRow> services = snapshot is null
            ? []
            : [.. ServicesOf(device).Select(entry => snapshot.Row(entry, text, hub))];
        return new PeerPage(
            string.Join(
                Strings.LineSeparator,
                LanText.KindName(device.Kind),
                NamesHubs
                    ? text.DevicePresenceLine(device.Presence)
                    : text.DeviceDetailLine(device.Presence)),
            AddressOf(first),
            first.Presence is null ? "" : PathOf(first),
            NamesHubs
                ? [.. device.Addresses.Select((at, index) => Entry(device, at, index == 0))]
                : [],
            names?.Page(device) ?? PeerNamesPart.None,
            [.. device.Addresses.Where(at => at.Peer?.Subnets.Count > 0).Select(Subnets)],
            place is not null && named is not null
                ? Names.Format(Strings.OnHub, Strings.PeerServices, named)
                : Strings.PeerServices,
            services,
            place is not null && snapshot is not null
                && (!isPhone || (hasGroupnApp && services.Count > 0)),
            named is null
                ? Names.Format(Strings.NoServicesAnnounced, device.Name)
                : Names.Format(Strings.NoServicesAnnouncedOn, device.Name, named),
            place is null && !isPhone && Selected is { } selected
                ? Names.Format(Strings.ServicesOfSelected, selected.Name)
                : "",
            isPhone && !hasGroupnApp);
    }

    /// <summary>
    /// "Local network, encrypted" or "Through home"; empty from an agent that names no hub.
    /// </summary>
    private string PathOf(DeviceAddress place) =>
        IsLocal(place) ? Strings.PeerPathLocal
            : HubName(place.Hub) is { } hub ? Names.Format(Strings.PeerPathHub, hub)
            : "";

    private AddressEntry Entry(Device device, DeviceAddress place, bool isFirst)
    {
        var hub = HubName(place.Hub) ?? "";
        var label = place.Peer?.Name == device.Name
            ? Names.Format(Strings.AddressOn, hub)
            : Names.Format(Strings.AddressOnAs, hub, place.Peer?.Name ?? "");
        var presence = text.DevicePresenceLine(place.Presence);
        var reason = KindOf(place.Presence) switch
        {
            PresenceKind.Online => PathOf(place),
            PresenceKind.Unknown => Names.Format(Strings.HubUnreachable, hub),
            _ => "",
        };
        var address = AddressOf(place);
        return new AddressEntry(
            label,
            address,
            reason.Length == 0 ? presence : string.Join(Strings.LineSeparator, presence, reason),
            Names.Format(Strings.CopyAddressNamed, address, label),
            isFirst);
    }

    private SubnetGroup Subnets(DeviceAddress place)
    {
        var label = place.Peer.Subnets.Count == 1
            ? Strings.PublishedSubnetOne
            : Strings.PublishedSubnetMany;
        return new SubnetGroup(
            NamedHub(place.Hub) is { } hub ? Names.Format(Strings.OnHub, label, hub) : label,
            [.. place.Peer.Subnets],
            Names.Format(Strings.SubnetHint, place.Peer.Name));
    }
}
