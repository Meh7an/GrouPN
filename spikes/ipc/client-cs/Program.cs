// The M0.3 spike client: Grpc.Net.Client over the agent's named pipe. It prints who the server
// thinks it is, then holds one Watch stream for the given time and fails on any missing tick.
// Usage: IpcSpikeClient PIPE_NAME [SECONDS] [INTERVAL_MS], with PIPE_NAME as in \\.\pipe\NAME.

using System.IO.Pipes;
using System.Security.Principal;
using Grpc.Core;
using Grpc.Net.Client;
using GrouPN.Spike.V1;

const string PipePrefix = @"\\.\pipe\";

if (args.Length is < 1 or > 3)
{
    Console.Error.WriteLine("usage: IpcSpikeClient PIPE_NAME [SECONDS] [INTERVAL_MS]");
    return 2;
}

var pipeName = args[0].StartsWith(PipePrefix, StringComparison.OrdinalIgnoreCase)
    ? args[0][PipePrefix.Length..]
    : args[0];
var seconds = args.Length > 1 ? int.Parse(args[1]) : 600;
var intervalMs = args.Length > 2 ? uint.Parse(args[2]) : 1000u;

var handler = new SocketsHttpHandler
{
    ConnectCallback = async (_, cancellationToken) =>
    {
        // Identification lets the agent read this process's token without acting as it.
        var pipe = new NamedPipeClientStream(
            ".",
            pipeName,
            PipeDirection.InOut,
            PipeOptions.Asynchronous,
            TokenImpersonationLevel.Identification);
        try
        {
            await pipe.ConnectAsync(cancellationToken);
            return pipe;
        }
        catch
        {
            await pipe.DisposeAsync();
            throw;
        }
    },
};

// The authority is never resolved: every connection comes from ConnectCallback.
using var channel = GrpcChannel.ForAddress(
    "http://localhost",
    new GrpcChannelOptions { HttpHandler = handler });
var client = new Spike.SpikeClient(channel);

var caller = await client.WhoAmIAsync(new WhoAmIRequest());
Console.WriteLine(
    $"server sees user {caller.User} pid {caller.Pid} admin {caller.Admin} ({caller.Detail}); "
    + $"my pid {Environment.ProcessId}");

using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(seconds));
using var call = client.Watch(new WatchRequest { IntervalMs = intervalMs });
ulong expected = 0;
try
{
    await foreach (var tick in call.ResponseStream.ReadAllAsync(timeout.Token))
    {
        if (tick.Seq != expected)
        {
            Console.Error.WriteLine($"tick gap: expected {expected}, got {tick.Seq}");
            return 1;
        }
        expected++;
        if (expected % 60 == 0)
        {
            Console.WriteLine($"{DateTime.Now:HH:mm:ss} {expected} ticks");
        }
    }
    Console.Error.WriteLine($"the server ended the stream after {expected} ticks");
    return 1;
}
catch (Exception error) when (timeout.IsCancellationRequested
    && error is OperationCanceledException or RpcException { StatusCode: StatusCode.Cancelled })
{
    Console.WriteLine($"held the stream for {seconds} s: {expected} ticks, no gaps");
    return 0;
}
