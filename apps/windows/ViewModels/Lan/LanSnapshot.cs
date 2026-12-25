using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// One read of the peers and services lists, without this device, and the rows built from it.
/// </summary>
public sealed class LanSnapshot
{
    private LanSnapshot(IReadOnlyList<PeerStatus> peers, IReadOnlyList<ServiceEntry> services)
    {
        Peers = peers;
        Services = services;
    }

    /// <summary>Every other peer: online first, then by name.</summary>
    public IReadOnlyList<PeerStatus> Peers { get; }

    /// <summary>Every service the other peers announce, in the server's order.</summary>
    public IReadOnlyList<ServiceEntry> Services { get; }

    /// <summary>
    /// Builds a snapshot. This device is the peer at <paramref name="ownAddress"/>; it and its
    /// own services are left out, since "my address" and "my services" have their own places.
    /// </summary>
    public static LanSnapshot From(PeerList peers, ServiceList services, string? ownAddress)
    {
        var own = peers.Peers
            .Where(status => status.Peer is not null && AddressOf(status) == ownAddress)
            .Select(status => status.Peer.Name)
            .ToHashSet(StringComparer.Ordinal);
        var others = peers.Peers
            .Where(status => status.Peer is not null && AddressOf(status) != ownAddress)
            .OrderByDescending(status => LanText.IsOnline(status.Presence))
            .ThenBy(status => status.Peer.Name, StringComparer.Ordinal)
            .ToList();
        var offered = services.Services
            .Where(entry => entry.Service is not null && !own.Contains(entry.Peer))
            .ToList();
        return new LanSnapshot(others, offered);
    }

    /// <summary>
    /// The peer a service names; the first by address order of the list when two share a name
    /// for a moment, as while one is renamed.
    /// </summary>
    public PeerStatus? Find(string name) =>
        Peers.FirstOrDefault(status => status.Peer.Name == name);

    /// <summary>The peer at <paramref name="address"/>, while it is still the same one.</summary>
    public PeerStatus? Find(string name, string address) =>
        Peers.FirstOrDefault(status =>
            AddressOf(status) == address && status.Peer.Name == name);

    public IEnumerable<ServiceEntry> ServicesOf(string peer) =>
        Services.Where(entry => entry.Peer == peer);

    /// <summary>
    /// A peer's row: "Node · Online · 1 subnet · 2 services" and its address, with "Local
    /// network" after "Online" where <paramref name="isLocal"/>.
    /// </summary>
    public PeerRow Row(PeerStatus status, LanText text, bool isLocal)
    {
        var peer = status.Peer;
        var parts = new List<string>
        {
            LanText.KindName(peer.Kind),
            text.PresenceLine(status.Presence),
        };
        if (isLocal)
        {
            parts.Add(Strings.PeerLocal);
        }
        if (peer.Subnets.Count > 0)
        {
            parts.Add(LanText.Count(peer.Subnets.Count, Strings.SubnetsOne, Strings.SubnetsMany));
        }
        var services = ServicesOf(peer.Name).Count();
        if (services > 0)
        {
            parts.Add(LanText.Count(services, Strings.ServicesOne, Strings.ServicesMany));
        }
        var address = AddressOf(status);
        return new PeerRow(
            peer.Name,
            address,
            LanText.IsOnline(status.Presence),
            LanText.WrappingLine(parts),
            string.Join(Strings.NameSeparator, parts.Prepend(peer.Name).Append(address)));
    }

    /// <summary>
    /// A service's row, with the one action its state calls for. <paramref name="hub"/> names
    /// the selected hub where there are several.
    /// </summary>
    public ServiceRow Row(ServiceEntry entry, LanText text, string? hub)
    {
        var service = entry.Service;
        var address = Find(entry.Peer) is { } status ? AddressOf(status) : "";
        var endpoint = LanText.Endpoint(address, service.Port);
        var reach = LanText.ReachOf(entry.Reachability);
        var link = LanText.WebLink(service, address);
        var action = reach == ReachabilityKind.Unreachable ? ServiceAction.CheckAgain
            : link is not null ? ServiceAction.Open
            : ServiceAction.Copy;
        var (label, name) = action switch
        {
            ServiceAction.CheckAgain => (
                Strings.ActionCheckAgain,
                Names.Format(Strings.CheckAgainName, service.Name)),
            ServiceAction.Open => (
                Strings.ActionOpen,
                Names.Format(Strings.OpenServiceName, service.Name)),
            _ => (Strings.ActionCopy, Names.Format(Strings.CopyEndpoint, endpoint)),
        };
        var port = Names.Format(
            Strings.ServicePort,
            LanText.TransportName(service.Transport),
            service.Port);
        var state = LanText.ReachName(reach);
        var note = text.ReachNote(entry.Reachability);
        List<string> spoken = [service.Name, port, state];
        if (note is not null)
        {
            spoken.Add(note);
        }
        var access = LevelText.AccessLine(entry, hub);
        spoken.Add(access);
        return new ServiceRow(
            entry.Peer,
            service.Name,
            string.Join(Strings.LineSeparator, port, state),
            note,
            reach,
            action,
            label,
            name,
            endpoint,
            link,
            string.Join(Strings.NameSeparator, spoken),
            service.Transport,
            service.Port,
            access,
            LevelText.IndexOf(entry),
            LevelText.DefaultChoice(entry),
            IsForHub: entry.LocalLevelForProfile,
            Hub: hub);
    }

    /// <summary>
    /// A service's row from the list saved at the last sync, while off or in the Internet
    /// profile: whether its level keeps it reachable now, and Copy only then, and only with its
    /// peer's address known.
    /// </summary>
    public ServiceRow SavedRow(ServiceEntry entry, bool off, string? hub)
    {
        var service = entry.Service;
        var address = Find(entry.Peer) is { } status ? AddressOf(status) : "";
        var endpoint = LanText.Endpoint(address, service.Port);
        var kept = LevelText.Reaches(entry.EffectiveLevel, off);
        var port = Names.Format(
            Strings.ServicePort,
            LanText.TransportName(service.Transport),
            service.Port);
        var state = kept ? Strings.ServiceKept
            : off ? ProductInfo.Fill(Strings.ServiceNotWhileOff)
            : Strings.ServiceNotInProfile;
        var action = kept && address.Length > 0 ? ServiceAction.Copy : ServiceAction.None;
        var access = LevelText.AccessLine(entry, hub);
        return new ServiceRow(
            entry.Peer,
            service.Name,
            string.Join(Strings.LineSeparator, port, state),
            null,
            kept ? ReachabilityKind.Reachable : ReachabilityKind.NotChecked,
            action,
            Strings.ActionCopy,
            Names.Format(Strings.CopyEndpoint, endpoint),
            endpoint,
            null,
            string.Join(Strings.NameSeparator, service.Name, port, state, access),
            service.Transport,
            service.Port,
            access,
            LevelText.IndexOf(entry),
            LevelText.DefaultChoice(entry),
            kept,
            entry.LocalLevelForProfile,
            hub);
    }

    public static string AddressOf(PeerStatus status) => status.Peer?.Host?.Address ?? "";
}
