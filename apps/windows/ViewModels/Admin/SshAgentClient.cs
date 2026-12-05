using System.Buffers.Binary;
using System.IO.Pipes;

namespace GrouPN.ViewModels.Admin;

/// <summary>The SSH agent as admin mode uses it: list its keys, and have one sign.</summary>
public interface ISshAgent
{
    /// <summary>
    /// Lists the agent's keys the server can accept, in the agent's order.
    /// Throws <see cref="SshAgentException"/> when no agent answers.
    /// </summary>
    Task<IReadOnlyList<SshKey>> ListKeysAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Has the agent sign <paramref name="data"/> with <paramref name="key"/> and returns its
    /// signature blob. A security key waits for a touch first. Throws
    /// <see cref="SshAgentException"/> when the agent refuses or no agent answers.
    /// </summary>
    Task<byte[]> SignAsync(SshKey key, byte[] data, CancellationToken cancellationToken);
}

/// <summary>No SSH agent answered, or it refused a request.</summary>
public sealed class SshAgentException(string message, bool unavailable, Exception? inner = null)
    : Exception(message, inner)
{
    /// <summary>True when no agent answered at all, rather than one refusing.</summary>
    public bool Unavailable { get; } = unavailable;
}

/// <summary>
/// The SSH agent protocol (draft-miller-ssh-agent) over a stream the caller opens, one request
/// per connection.
/// </summary>
public sealed class SshAgentClient(Func<CancellationToken, Task<Stream>> open) : ISshAgent
{
    /// <summary>Windows OpenSSH's agent pipe; 1Password's agent uses it too.</summary>
    public const string WindowsPipeName = "openssh-ssh-agent";

    private const byte Failure = 5;
    private const byte RequestIdentities = 11;
    private const byte IdentitiesAnswer = 12;
    private const byte SignRequest = 13;
    private const byte SignResponse = 14;
    private const int MaxReply = 256 * 1024;
    private static readonly TimeSpan PipeConnectTimeout = TimeSpan.FromSeconds(2);

    /// <summary>A client for Windows' OpenSSH agent pipe.</summary>
    public static SshAgentClient ForWindowsPipe() => new(async cancellationToken =>
    {
        var pipe = new NamedPipeClientStream(
            ".",
            WindowsPipeName,
            PipeDirection.InOut,
            PipeOptions.Asynchronous);
        try
        {
            await pipe.ConnectAsync(PipeConnectTimeout, cancellationToken);
            return pipe;
        }
        catch
        {
            await pipe.DisposeAsync();
            throw;
        }
    });

    public async Task<IReadOnlyList<SshKey>> ListKeysAsync(CancellationToken cancellationToken)
    {
        var reply = await RequestAsync([RequestIdentities], cancellationToken);
        return Parse(reply, IdentitiesAnswer, reader =>
        {
            var count = reader.UInt32();
            var keys = new List<SshKey>();
            for (var index = 0u; index < count; index++)
            {
                var blob = reader.String().ToArray();
                var comment = reader.Text();
                if (SshKey.FromBlob(blob, comment) is { } key)
                {
                    keys.Add(key);
                }
            }
            return keys;
        });
    }

    public async Task<byte[]> SignAsync(
        SshKey key,
        byte[] data,
        CancellationToken cancellationToken)
    {
        var request = new SshWriter()
            .Byte(SignRequest)
            .String(key.Blob)
            .String(data)
            .UInt32(0)
            .ToArray();
        var reply = await RequestAsync(request, cancellationToken);
        return Parse(reply, SignResponse, reader => reader.String().ToArray());
    }

    private static T Parse<T>(byte[] reply, byte type, Func<SshReader, T> read)
    {
        if (reply[0] != type)
        {
            throw new SshAgentException(
                reply[0] == Failure
                    ? "The SSH agent refused the request."
                    : "The SSH agent answered oddly.",
                unavailable: false);
        }
        try
        {
            return read(new SshReader(reply.AsMemory(1)));
        }
        catch (FormatException error)
        {
            throw new SshAgentException(error.Message, unavailable: false, error);
        }
    }

    private async Task<byte[]> RequestAsync(byte[] message, CancellationToken cancellationToken)
    {
        Stream stream;
        try
        {
            stream = await open(cancellationToken);
        }
        catch (Exception error) when (error is IOException or TimeoutException
            or UnauthorizedAccessException)
        {
            throw new SshAgentException(error.Message, unavailable: true, error);
        }
        await using (stream)
        {
            try
            {
                var frame = new byte[4 + message.Length];
                BinaryPrimitives.WriteUInt32BigEndian(frame, (uint)message.Length);
                message.CopyTo(frame, 4);
                await stream.WriteAsync(frame, cancellationToken);
                await stream.FlushAsync(cancellationToken);

                var header = new byte[4];
                await stream.ReadExactlyAsync(header, cancellationToken);
                var length = BinaryPrimitives.ReadUInt32BigEndian(header);
                if (length is 0 or > MaxReply)
                {
                    throw new SshAgentException(
                        "The SSH agent answered oddly.",
                        unavailable: false);
                }
                var reply = new byte[length];
                await stream.ReadExactlyAsync(reply, cancellationToken);
                return reply;
            }
            catch (IOException error)
            {
                throw new SshAgentException(error.Message, unavailable: false, error);
            }
        }
    }
}
