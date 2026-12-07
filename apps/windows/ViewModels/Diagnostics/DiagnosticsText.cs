using System.Globalization;
using Google.Protobuf.WellKnownTypes;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Lan;
using State = GrouPN.Agent.V1.ConnectionState.StateOneofCase;

namespace GrouPN.ViewModels.Diagnostics;

/// <summary>One line of the Diagnostics list: a label and its value.</summary>
public sealed record DiagnosticsRow(string Label, string Value);

/// <summary>
/// The wording of the Diagnostics list, from one clock and culture. Technical terms are allowed
/// here (design D018). Pure, so the macOS and Linux apps can port the same rules and tests.
/// </summary>
public sealed class DiagnosticsText(TimeProvider time, CultureInfo culture)
{
    /// <summary>wgframe's UDP endpoint, which the health check's frame port describes.</summary>
    public const string FrameEndpoint = "127.0.0.1:51821";

    private const double BytesPerUnit = 1024;

    private readonly LanText _lan = new(time, culture);

    /// <summary>Every row the status gives, in the design's order.</summary>
    public IReadOnlyList<DiagnosticsRow> Rows(AgentStatus status)
    {
        var connection = status.Connection ?? new ConnectionState();
        var rows = new List<DiagnosticsRow> { new(Strings.DiagConnection, Connection(connection)) };
        if ((ActiveSelection(connection) ?? status.Selection) is { } selection)
        {
            rows.Add(new DiagnosticsRow(
                Strings.DiagSelection,
                string.Join(
                    Strings.LineSeparator,
                    Names.For(selection.Profile),
                    Names.For(selection.Exit))));
        }
        if (status.Health is not { } health)
        {
            rows.Add(new DiagnosticsRow(Strings.DiagHealth, Strings.DiagNoCheck));
            return rows;
        }
        if (health.Tunnel is { } tunnel)
        {
            rows.Add(new DiagnosticsRow(Strings.DiagInterface, InterfaceLine(tunnel)));
            var handshake = tunnel.LatestHandshake is { } at ? _lan.Ago(at) : Strings.DiagNoneYet;
            rows.Add(new DiagnosticsRow(Strings.DiagHandshake, handshake));
            if (tunnel.Stream is { } stream)
            {
                rows.Add(new DiagnosticsRow(Strings.DiagStream, StreamLine(stream)));
            }
        }
        if (health.FramePort is { } port)
        {
            rows.Add(new DiagnosticsRow(Strings.DiagFramePort, PortLine(port)));
        }
        if (health.Exit is { } exit)
        {
            rows.Add(new DiagnosticsRow(Strings.DiagExit, ExitLine(exit)));
        }
        if (health.HasRouterTunUp)
        {
            rows.Add(new DiagnosticsRow(
                Strings.DiagRouterTun,
                health.RouterTunUp ? Strings.DiagUp : Strings.DiagDown));
        }
        rows.AddRange(
            health.Processes.Select(part => new DiagnosticsRow(part.Name, PartLine(part.Health))));
        if (health.Tunnel is { } counted)
        {
            rows.Add(new DiagnosticsRow(
                Strings.DiagTransfer,
                Names.Format(
                    Strings.TransferLine,
                    Size(counted.ReceivedBytes),
                    Size(counted.SentBytes))));
        }
        if (health.CheckedAt is { } checkedAt)
        {
            rows.Add(new DiagnosticsRow(Strings.DiagChecked, Clock(checkedAt)));
        }
        return rows;
    }

    /// <summary>The old stealth-lan services' warning; null when none were found.</summary>
    public static string? LegacyWarning(AgentStatus status) =>
        status.Health is { LegacyServices.Count: > 0 } health
            ? Names.Format(
                Strings.LegacyServices,
                ProductInfo.Name,
                string.Join(Strings.NameSeparator, health.LegacyServices))
            : null;

    /// <summary>
    /// A byte count in binary units, as Windows shows file sizes: "1.2 GB", "384 MB".
    /// </summary>
    public string Size(ulong bytes)
    {
        if (bytes < BytesPerUnit)
        {
            return Names.Format(Strings.SizeBytes, bytes);
        }
        string[] units = [Strings.SizeKb, Strings.SizeMb, Strings.SizeGb];
        var value = bytes / BytesPerUnit;
        var unit = 0;
        while (value >= BytesPerUnit && unit < units.Length - 1)
        {
            value /= BytesPerUnit;
            unit++;
        }
        var number = value.ToString(value >= 100 ? "0" : "0.#", culture);
        return Names.Format(units[unit], number);
    }

    private string Connection(ConnectionState connection) =>
        connection.StateCase switch
        {
            State.Connecting => Strings.DiagConnecting,
            State.Connected =>
                Names.Format(Strings.DiagConnected, When(connection.Connected.Since)),
            State.Reconnecting => Reconnecting(connection.Reconnecting),
            State.Down => Names.Format(Strings.DiagDownSince, When(connection.Down.Since)),
            _ => Strings.DiagOff,
        };

    private string Reconnecting(ConnectionState.Types.Reconnecting reconnecting)
    {
        var since = When(reconnecting.Since);
        var cause = reconnecting.HasCause ? Cause(reconnecting.Cause) : null;
        return cause is null
            ? Names.Format(Strings.DiagReconnecting, since)
            : Names.Format(Strings.DiagReconnectingCause, since, cause);
    }

    private static string? Cause(ReconnectCause cause) =>
        cause switch
        {
            ReconnectCause.Exit => Strings.CauseExit,
            ReconnectCause.Stream => Strings.CauseStream,
            ReconnectCause.Tunnel => Strings.CauseTunnel,
            ReconnectCause.Network => Strings.CauseNetwork,
            _ => null,
        };

    private static Selection? ActiveSelection(ConnectionState connection) =>
        connection.StateCase switch
        {
            State.Connecting => connection.Connecting.Selection,
            State.Connected => connection.Connected.Selection,
            State.Reconnecting => connection.Reconnecting.Selection,
            State.Down => connection.Down.Selection,
            _ => null,
        };

    private static string InterfaceLine(TunnelHealth tunnel) =>
        !tunnel.Up ? Strings.DiagDown
            : tunnel.HasMtu ? Names.Format(Strings.DiagUpMtu, tunnel.Mtu)
            : Strings.DiagUp;

    private string StreamLine(StreamHealth stream) =>
        stream.StateCase switch
        {
            StreamHealth.StateOneofCase.Flowing => Strings.StreamFlowing,
            StreamHealth.StateOneofCase.SendOnly =>
                Names.Format(Strings.StreamSendOnly, When(stream.SendOnly.Since)),
            StreamHealth.StateOneofCase.Idle => Strings.StreamIdle,
            _ => Strings.StreamClosed,
        };

    private static string PortLine(PortHealth port) =>
        port.StateCase switch
        {
            PortHealth.StateOneofCase.Listening =>
                Names.Format(Strings.PortListening, FrameEndpoint),
            PortHealth.StateOneofCase.InUse when port.InUse.HasBy =>
                Names.Format(Strings.PortHeldBy, FrameEndpoint, port.InUse.By),
            PortHealth.StateOneofCase.InUse => Names.Format(Strings.PortHeld, FrameEndpoint),
            _ => Names.Format(Strings.PortNotListening, FrameEndpoint),
        };

    private string ExitLine(ExitHealth exit)
    {
        var parts = new List<string>
        {
            Names.For(exit.Exit),
            exit.LastSuccess is { } success
                ? Names.Format(Strings.ExitLastSuccess, _lan.Ago(success))
                : Strings.ExitNoSuccess,
        };
        if (exit.Failures > 0)
        {
            parts.Add(LanText.Count(
                (int)exit.Failures,
                Strings.ExitFailuresOne,
                Strings.ExitFailuresMany));
        }
        if (exit.HasLastFailure)
        {
            parts.Add(Names.Format(Strings.ExitLastFailure, Failure(exit.LastFailure)));
        }
        return string.Join(Strings.NameSeparator, parts);
    }

    private static string Failure(ExitFailure failure) =>
        failure switch
        {
            ExitFailure.Refused => Strings.FailureRefused,
            ExitFailure.Timeout => Strings.FailureTimeout,
            ExitFailure.Tls => Strings.FailureTls,
            ExitFailure.Auth => Strings.FailureAuth,
            _ => Strings.FailureOther,
        };

    private static string PartLine(ProcessHealth? health) =>
        health?.StateCase switch
        {
            ProcessHealth.StateOneofCase.Running => LanText.Count(
                (int)health.Running.Restarts24H,
                Strings.PartRunningOne,
                Strings.PartRunningMany),
            ProcessHealth.StateOneofCase.CrashLoop => LanText.Count(
                (int)health.CrashLoop.Restarts24H,
                Strings.PartCrashLoopOne,
                Strings.PartCrashLoopMany),
            _ => Strings.PartStopped,
        };

    private string When(Timestamp? at) => at is null ? "" : _lan.When(at);

    /// <summary>A clock time with seconds in this device's time zone: "09:14:05".</summary>
    private string Clock(Timestamp at) =>
        TimeZoneInfo.ConvertTime(at.ToDateTimeOffset(), time.LocalTimeZone).ToString("T", culture);
}
