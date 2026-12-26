using System.Globalization;
using Google.Protobuf.WellKnownTypes;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// The wording of peers, presence and services, from one clock and culture. Pure, so the macOS
/// and Linux apps can port the same rules and tests.
/// </summary>
public sealed class LanText(TimeProvider time, CultureInfo culture)
{
    private const int SecondsPerMinute = 60;
    private const int SecondsPerHour = 60 * SecondsPerMinute;
    private const int SecondsPerDay = 24 * SecondsPerHour;

    /// <summary>TCP ports a browser opens over plain HTTP.</summary>
    private static readonly HashSet<uint> HttpPorts = [80, 3000, 5000, 8000, 8008, 8080, 8888];

    /// <summary>TCP ports a browser opens over HTTPS.</summary>
    private static readonly HashSet<uint> HttpsPorts = [443, 8443];

    public static string KindName(DeviceKind kind) =>
        kind == DeviceKind.App ? Strings.KindPhone : Strings.KindNode;

    public static bool IsOnline(Presence? presence) =>
        presence?.StateCase == Presence.StateOneofCase.Online;

    /// <summary>"Online", "Last seen 2 h ago" or "Never seen", as the peers list says.</summary>
    public string PresenceLine(Presence? presence)
    {
        if (IsOnline(presence))
        {
            return Strings.PresenceOnline;
        }
        var lastSeen = presence?.Offline?.LastSeen;
        return lastSeen is null
            ? Strings.PresenceNeverSeen
            : Names.Format(Strings.PresenceLastSeen, Ago(lastSeen));
    }

    /// <summary>The detail page's presence: "Online · seen 48 s ago" while online.</summary>
    public string DetailPresenceLine(Presence? presence) =>
        presence?.StateCase == Presence.StateOneofCase.Online
            ? Names.Format(Strings.PresenceOnlineSeen, Ago(presence.Online.LastHandshake))
            : PresenceLine(presence);

    /// <summary>
    /// <see cref="PresenceLine"/>, or "Unknown" for a device whose hub does not answer.
    /// </summary>
    public string DevicePresenceLine(Presence? presence) =>
        presence is null ? Strings.PresenceUnknown : PresenceLine(presence);

    /// <summary>
    /// <see cref="DetailPresenceLine"/>, or "Unknown" for a device whose hub does not answer.
    /// </summary>
    public string DeviceDetailLine(Presence? presence) =>
        presence is null ? Strings.PresenceUnknown : DetailPresenceLine(presence);

    /// <summary>
    /// How long ago <paramref name="at"/> was: seconds, minutes or hours under a day, then the
    /// date in this device's time zone.
    /// </summary>
    public string Ago(Timestamp? at)
    {
        if (at is null)
        {
            return "";
        }
        var then = at.ToDateTimeOffset();
        var seconds = Math.Max(0, (long)(time.GetUtcNow() - then).TotalSeconds);
        return seconds switch
        {
            < SecondsPerMinute => Names.Format(Strings.AgoSeconds, seconds),
            < SecondsPerHour => Names.Format(Strings.AgoMinutes, seconds / SecondsPerMinute),
            < SecondsPerDay => Names.Format(Strings.AgoHours, seconds / SecondsPerHour),
            _ => TimeZoneInfo.ConvertTime(then, time.LocalTimeZone).ToString("M", culture),
        };
    }

    /// <summary>A clock time for today, otherwise the day, in this device's time zone.</summary>
    public string When(Timestamp at)
    {
        var zone = time.LocalTimeZone;
        var local = TimeZoneInfo.ConvertTime(at.ToDateTimeOffset(), zone);
        var today = TimeZoneInfo.ConvertTime(time.GetUtcNow(), zone).Date;
        return local.Date == today ? local.ToString("t", culture) : local.ToString("M", culture);
    }

    public static string Count(int count, string one, string many) =>
        count == 1 ? one : Names.Format(many, count);

    /// <summary>A no-break space, by its number since it looks like any other.</summary>
    private const char NoBreak = (char)0xA0;

    /// <summary>
    /// The parts of a row's line, which wraps between two of them and never inside one.
    /// </summary>
    public static string WrappingLine(IEnumerable<string> parts) =>
        string.Join(
            NoBreak + Strings.LineSeparator.TrimStart(),
            parts.Select(part => part.Replace(' ', NoBreak)));

    /// <summary>"10.66.0.24:445", as a copy puts it on the clipboard.</summary>
    public static string Endpoint(string address, uint port) =>
        string.Create(CultureInfo.InvariantCulture, $"{address}:{port}");

    /// <summary>
    /// The link a browser opens for a TCP service on a web port; null for every other service,
    /// since a service carries no scheme of its own (Mehran, M5.2).
    /// </summary>
    public static Uri? WebLink(ServiceSpec service, string address)
    {
        if (service.Transport != Transport.Tcp)
        {
            return null;
        }
        var scheme = HttpPorts.Contains(service.Port) ? "http"
            : HttpsPorts.Contains(service.Port) ? "https"
            : null;
        if (scheme is null)
        {
            return null;
        }
        var standard = service.Port is 80 or 443;
        var authority = standard ? address : Endpoint(address, service.Port);
        return new Uri($"{scheme}://{authority}/");
    }

    public static string TransportName(Transport transport) =>
        transport == Transport.Udp ? Strings.TransportUdp : Strings.TransportTcp;

    public static ReachabilityKind ReachOf(Reachability? reachability) =>
        reachability?.StateCase switch
        {
            Reachability.StateOneofCase.Reachable => ReachabilityKind.Reachable,
            Reachability.StateOneofCase.Unreachable => ReachabilityKind.Unreachable,
            Reachability.StateOneofCase.Checking => ReachabilityKind.Checking,
            _ => ReachabilityKind.NotChecked,
        };

    public static string ReachName(ReachabilityKind kind) =>
        kind switch
        {
            ReachabilityKind.Reachable => Strings.ReachReachable,
            ReachabilityKind.Unreachable => Strings.ReachUnreachable,
            ReachabilityKind.Checking => Strings.ReachChecking,
            _ => Strings.ReachNotChecked,
        };

    /// <summary>"No answer at 09:02" for a service the last check did not reach.</summary>
    public string? ReachNote(Reachability? reachability) =>
        reachability?.StateCase == Reachability.StateOneofCase.Unreachable
            ? Names.Format(Strings.NoAnswerAt, When(reachability.Unreachable.CheckedAt))
            : null;
}
