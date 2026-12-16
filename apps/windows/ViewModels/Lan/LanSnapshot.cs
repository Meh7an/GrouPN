using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// One read of the peers and services lists, without this device, and the rows built from it.
/// </summary>
public sealed class LanSnapshot
{
    private readonly Dictionary<string, PeerStatus> _byName;

    private LanSnapshot(IReadOnlyList<PeerStatus> peers, IReadOnlyList<ServiceEntry> services)
    {
        Peers = peers;
        Services = services;
        _byName = peers.ToDictionary(status => status.Peer.Name, StringComparer.Ordinal);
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
            .Where(status => status.Peer?.Host?.Address == ownAddress)
            .Select(status => status.Peer.Name)
            .ToHashSet(StringComparer.Ordinal);
        var others = peers.Peers
            .Where(status => status.Peer is not null && !own.Contains(status.Peer.Name))
            .OrderByDescending(status => LanText.IsOnline(status.Presence))
            .ThenBy(status => status.Peer.Name, StringComparer.Ordinal)
            .ToList();
        var offered = services.Services
            .Where(entry => entry.Service is not null && !own.Contains(entry.Peer))
            .ToList();
        return new LanSnapshot(others, offered);
    }

    public PeerStatus? Find(string name) => _byName.GetValueOrDefault(name);

    public IEnumerable<ServiceEntry> ServicesOf(string peer) =>
        Services.Where(entry => entry.Peer == peer);

    /// <summary>A peer's row: "Node · Online · 1 subnet · 2 services" and its address.</summary>
    public PeerRow Row(PeerStatus status, LanText text)
    {
        var peer = status.Peer;
        var parts = new List<string>
        {
            LanText.KindName(peer.Kind),
            text.PresenceLine(status.Presence),
        };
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
            string.Join(Strings.LineSeparator, parts),
            string.Join(Strings.NameSeparator, parts.Prepend(peer.Name).Append(address)));
    }

    /// <summary>A service's row, with the one action its state calls for.</summary>
    public ServiceRow Row(ServiceEntry entry, LanText text)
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
        var access = LevelText.AccessLine(entry);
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
            LevelText.DefaultChoice(entry));
    }

    /// <summary>
    /// A service's row from the list saved at the last sync, while off or in the Internet
    /// profile: whether its level keeps it reachable now, and Copy only then, and only with its
    /// peer's address known.
    /// </summary>
    public ServiceRow SavedRow(ServiceEntry entry, bool off)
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
        var access = LevelText.AccessLine(entry);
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
            kept);
    }

    public static string AddressOf(PeerStatus status) => status.Peer?.Host?.Address ?? "";
}
