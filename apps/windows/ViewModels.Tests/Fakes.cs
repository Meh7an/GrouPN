using System.Runtime.CompilerServices;
using System.Threading.Channels;
using Google.Protobuf.WellKnownTypes;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Tests;

/// <summary>An agent in memory: tests push statuses and set each call's answer.</summary>
internal sealed class FakeGateway : IAgentGateway
{
    private Channel<AgentStatus> _stream = Channel.CreateUnbounded<AgentStatus>();

    /// <summary>While set, every watch fails at once, as with no agent on the pipe.</summary>
    public bool Unavailable { get; set; }

    public int Watches { get; private set; }

    public int Connects { get; private set; }

    public int Disconnects { get; private set; }

    public Func<ConnectResponse> ConnectReply { get; set; } =
        () => new ConnectResponse { Done = new Done() };

    public Func<DisconnectResponse> DisconnectReply { get; set; } =
        () => new DisconnectResponse { Done = new Done() };

    /// <summary>Answers SetProfile; a task the test holds keeps the switch in flight.</summary>
    public Func<Task<SetProfileResponse>> SetProfileReply { get; set; } =
        () => Task.FromResult(new SetProfileResponse { Done = new Done() });

    public Func<Task<SetExitResponse>> SetExitReply { get; set; } =
        () => Task.FromResult(new SetExitResponse { Done = new Done() });

    public List<Profile> ProfilesSet { get; } = [];

    public List<Exit> ExitsSet { get; } = [];

    public Func<byte[], PreviewBundleResponse> PreviewReply { get; set; } =
        _ => new PreviewBundleResponse { Summary = Bundles.Node() };

    public Func<ImportBundleResponse> ImportReply { get; set; } =
        () => new ImportBundleResponse { Summary = Bundles.Node() };

    public int Previews { get; private set; }

    public (Profile Profile, bool Connect)? LastImport { get; private set; }

    public void Push(AgentStatus status) => _stream.Writer.TryWrite(status);

    /// <summary>Ends the current stream, with an error or as the agent closing it.</summary>
    public void EndStream(Exception? error = null)
    {
        _stream.Writer.TryComplete(error);
        _stream = Channel.CreateUnbounded<AgentStatus>();
    }

    public async IAsyncEnumerable<AgentStatus> WatchStatusAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        Watches++;
        if (Unavailable)
        {
            throw new AgentUnavailableException("no agent", null);
        }
        var stream = _stream;
        await foreach (var status in stream.Reader.ReadAllAsync(cancellationToken))
        {
            yield return status;
        }
    }

    public Task<ConnectResponse> ConnectAsync(CancellationToken cancellationToken)
    {
        Connects++;
        return Task.FromResult(ConnectReply());
    }

    public Task<DisconnectResponse> DisconnectAsync(CancellationToken cancellationToken)
    {
        Disconnects++;
        return Task.FromResult(DisconnectReply());
    }

    public Task<SetProfileResponse> SetProfileAsync(
        Profile profile,
        CancellationToken cancellationToken)
    {
        ProfilesSet.Add(profile);
        return SetProfileReply();
    }

    public Task<SetExitResponse> SetExitAsync(Exit exit, CancellationToken cancellationToken)
    {
        ExitsSet.Add(exit);
        return SetExitReply();
    }

    public Task<PreviewBundleResponse> PreviewBundleAsync(
        ReadOnlyMemory<byte> bundle,
        CancellationToken cancellationToken)
    {
        Previews++;
        return Task.FromResult(PreviewReply(bundle.ToArray()));
    }

    public Task<ImportBundleResponse> ImportBundleAsync(
        ReadOnlyMemory<byte> bundle,
        Profile startProfile,
        bool connect,
        CancellationToken cancellationToken)
    {
        LastImport = (startProfile, connect);
        return Task.FromResult(ImportReply());
    }
}

internal sealed class FakeClipboard : IClipboard
{
    public string? Text { get; private set; }

    public void SetText(string text) => Text = text;
}

/// <summary>A delay that ends only when the test releases it, or its token is cancelled.</summary>
internal sealed class ManualDelay
{
    private readonly List<TaskCompletionSource> _waits = [];

    public int Pending
    {
        get
        {
            lock (_waits)
            {
                return _waits.Count(wait => !wait.Task.IsCompleted);
            }
        }
    }

    public Task Wait(TimeSpan duration, CancellationToken cancellationToken)
    {
        var wait = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        cancellationToken.Register(() => wait.TrySetCanceled(cancellationToken));
        lock (_waits)
        {
            _waits.Add(wait);
        }
        return wait.Task;
    }

    public void ReleaseAll()
    {
        lock (_waits)
        {
            foreach (var wait in _waits)
            {
                wait.TrySetResult();
            }
        }
    }
}

/// <summary>A clock stopped at 2026-11-28 09:30 UTC, in UTC.</summary>
internal sealed class FixedTime : TimeProvider
{
    public static readonly DateTimeOffset Now = new(2026, 11, 28, 9, 30, 0, TimeSpan.Zero);

    public override DateTimeOffset GetUtcNow() => Now;

    public override TimeZoneInfo LocalTimeZone => TimeZoneInfo.Utc;
}

/// <summary>Statuses as the agent sends them, with the design's sample values.</summary>
internal static class Statuses
{
    public static readonly Timestamp At0914 =
        Timestamp.FromDateTimeOffset(new DateTimeOffset(2026, 11, 28, 9, 14, 0, TimeSpan.Zero));

    public static Selection Full => new() { Profile = Profile.Full, Exit = Exit.Reality };

    public static AgentStatus FirstRun() =>
        new()
        {
            Connection = new ConnectionState { Off = new ConnectionState.Types.Off() },
            Routes = new Routes(),
            Rules = new RuleCounts(),
        };

    public static AgentStatus Off(uint always = 0, uint never = 0)
    {
        var routes = new Routes { Internet = RouteState.Direct };
        if (always > 0)
        {
            routes.Always = RouteState.Through;
        }
        return WithProfile(
            new ConnectionState { Off = new ConnectionState.Types.Off() },
            routes,
            always,
            never);
    }

    public static AgentStatus Connecting() =>
        WithProfile(
            new ConnectionState
            {
                Connecting = new ConnectionState.Types.Connecting { Selection = Full },
            },
            new Routes { Lan = RouteState.Waiting, Internet = RouteState.Waiting },
            0,
            0);

    public static AgentStatus Connected(uint always = 3, uint never = 2, Timestamp? since = null)
    {
        var routes = new Routes { Lan = RouteState.Through, Internet = RouteState.Through };
        if (always > 0)
        {
            routes.Always = RouteState.Through;
        }
        if (never > 0)
        {
            routes.Never = RouteState.Direct;
        }
        return WithProfile(
            new ConnectionState
            {
                Connected = new ConnectionState.Types.Connected
                {
                    Selection = Full,
                    Since = since ?? At0914,
                },
            },
            routes,
            always,
            never);
    }

    public static AgentStatus Reconnecting() =>
        WithProfile(
            new ConnectionState
            {
                Reconnecting = new ConnectionState.Types.Reconnecting
                {
                    Selection = Full,
                    Since = At0914,
                },
            },
            new Routes { Lan = RouteState.Waiting, Internet = RouteState.Waiting },
            0,
            0);

    /// <summary>The status with the CDN exit route offered as well as REALITY.</summary>
    public static AgentStatus WithCdn(AgentStatus status)
    {
        status.Exits.Add(Exit.Cdn);
        return status;
    }

    /// <summary>The status with another profile and exit route, wherever it names them.</summary>
    public static AgentStatus Selecting(AgentStatus status, Profile profile, Exit exit)
    {
        var selection = new Selection { Profile = profile, Exit = exit };
        status.Selection = selection;
        var connection = status.Connection;
        switch (connection.StateCase)
        {
            case ConnectionState.StateOneofCase.Connecting:
                connection.Connecting.Selection = selection;
                break;
            case ConnectionState.StateOneofCase.Connected:
                connection.Connected.Selection = selection;
                break;
            case ConnectionState.StateOneofCase.Reconnecting:
                connection.Reconnecting.Selection = selection;
                break;
            case ConnectionState.StateOneofCase.Down:
                connection.Down.Selection = selection;
                break;
        }
        return status;
    }

    public static AgentStatus Down(uint always = 3, uint never = 2)
    {
        var routes = new Routes { Lan = RouteState.Unreachable, Internet = RouteState.Waiting };
        if (always > 0)
        {
            routes.Always = RouteState.Bypassed;
        }
        if (never > 0)
        {
            routes.Never = RouteState.Direct;
        }
        return WithProfile(
            new ConnectionState
            {
                Down = new ConnectionState.Types.Down { Selection = Full, Since = At0914 },
            },
            routes,
            always,
            never);
    }

    private static AgentStatus WithProfile(
        ConnectionState connection,
        Routes routes,
        uint always,
        uint never) =>
        new()
        {
            Connection = connection,
            Selection = Full,
            Exits = { Exit.Reality },
            Routes = routes,
            Rules = new RuleCounts { Always = always, Never = never },
            Address = "10.66.0.21",
        };
}

internal static class Bundles
{
    public static BundleSummary Node() =>
        new()
        {
            Peer = new Peer
            {
                Name = "laptop-07",
                Kind = DeviceKind.Node,
                Host = new OverlayHost { Number = 21, Address = "10.66.0.21" },
            },
            Exits = { Exit.Reality },
        };

    public static Error AgentError(AgentError error) => new() { Agent = error };
}

internal static class Wait
{
    /// <summary>Waits until a condition holds, failing the test after two seconds.</summary>
    public static async Task Until(Func<bool> condition)
    {
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(2);
        while (!condition())
        {
            if (DateTime.UtcNow > deadline)
            {
                Assert.Fail("the condition did not hold within two seconds");
            }
            await Task.Delay(10);
        }
    }
}
