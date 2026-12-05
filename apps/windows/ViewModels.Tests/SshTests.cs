using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class SshTests
{
    private const string Namespace = "groupn-admin-v1";

    private static byte[] Field(byte[] bytes)
    {
        var length = new byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(length, (uint)bytes.Length);
        return [.. length, .. bytes];
    }

    private static byte[] Field(string text) => Field(Encoding.UTF8.GetBytes(text));

    [TestMethod]
    public void Signed_data_follows_the_sshsig_layout()
    {
        const string message = "GrouPN admin challenge v1\nnonce: abc\n";
        byte[] expected =
        [
            .. "SSHSIG"u8.ToArray(),
            .. Field(Namespace),
            .. Field([]),
            .. Field("sha512"),
            .. Field(SHA512.HashData(Encoding.UTF8.GetBytes(message))),
        ];

        CollectionAssert.AreEqual(expected, SshSignature.SignedData(Namespace, message));
    }

    [TestMethod]
    public void Armor_wraps_the_blob_at_70_columns_between_the_markers()
    {
        var key = FakeSshAgent.Ed25519;
        var armored = SshSignature.Armor(key.Blob, Namespace, FakeSshAgent.Signature);

        var lines = armored.Split('\n');
        Assert.AreEqual("-----BEGIN SSH SIGNATURE-----", lines[0]);
        Assert.AreEqual("-----END SSH SIGNATURE-----", lines[^2]);
        Assert.AreEqual("", lines[^1], "the text ends with a line feed");
        Assert.IsFalse(armored.Contains('\r'));
        var body = lines[1..^2];
        Assert.IsTrue(body.All(line => line.Length <= 70));
        Assert.IsTrue(body[..^1].All(line => line.Length == 70));

        byte[] expected =
        [
            .. "SSHSIG"u8.ToArray(),
            0, 0, 0, 1,
            .. Field(key.Blob),
            .. Field(Namespace),
            .. Field([]),
            .. Field("sha512"),
            .. Field(FakeSshAgent.Signature),
        ];
        CollectionAssert.AreEqual(expected, Convert.FromBase64String(string.Concat(body)));
    }

    [TestMethod]
    public void Keys_other_than_ed25519_are_left_out()
    {
        var rsa = new SshWriter().String("ssh-rsa").String([1, 0, 1]).ToArray();
        Assert.IsNull(SshKey.FromBlob(rsa, "old"));
        Assert.IsNull(SshKey.FromBlob([0, 0], "broken"));

        var key = FakeSshAgent.Ed25519;
        Assert.AreEqual(AdminKeyAlgorithm.Ed25519, key.Algorithm);
        StringAssert.StartsWith(key.Fingerprint, "SHA256:");
        Assert.AreEqual(7 + 43, key.Fingerprint.Length);
        Assert.IsTrue(FakeSshAgent.Hardware.IsSecurityKey);
    }

    [TestMethod]
    public async Task The_agent_lists_only_keys_the_server_accepts()
    {
        var rsa = new SshWriter().String("ssh-rsa").String([1, 0, 1]).ToArray();
        var answer = new SshWriter()
            .Byte(12)
            .UInt32(2)
            .String(rsa)
            .String("old")
            .String(FakeSshAgent.Ed25519.Blob)
            .String("you@laptop-07")
            .ToArray();
        var stream = new ScriptedStream(answer);
        var client = new SshAgentClient(_ => Task.FromResult<Stream>(stream));

        var keys = await client.ListKeysAsync(CancellationToken.None);

        Assert.AreEqual(1, keys.Count);
        Assert.AreEqual("you@laptop-07", keys[0].Comment);
        CollectionAssert.AreEqual(new byte[] { 0, 0, 0, 1, 11 }, stream.Written);
    }

    [TestMethod]
    public async Task A_sign_request_names_the_key_and_data_with_no_flags()
    {
        var answer = new SshWriter().Byte(14).String(FakeSshAgent.Signature).ToArray();
        var stream = new ScriptedStream(answer);
        var client = new SshAgentClient(_ => Task.FromResult<Stream>(stream));
        byte[] data = [1, 2, 3];

        var signature = await client.SignAsync(FakeSshAgent.Ed25519, data, CancellationToken.None);

        CollectionAssert.AreEqual(FakeSshAgent.Signature, signature);
        var request = new SshWriter()
            .Byte(13)
            .String(FakeSshAgent.Ed25519.Blob)
            .String(data)
            .UInt32(0)
            .ToArray();
        CollectionAssert.AreEqual(Field(request), stream.Written);
    }

    [TestMethod]
    public async Task A_refusal_or_a_missing_agent_throws_with_which_it_was()
    {
        var refusing = new SshAgentClient(_ => Task.FromResult<Stream>(new ScriptedStream([5])));
        var refused = await Assert.ThrowsExactlyAsync<SshAgentException>(
            () => refusing.SignAsync(FakeSshAgent.Ed25519, [1], CancellationToken.None));
        Assert.IsFalse(refused.Unavailable);

        var missing = new SshAgentClient(_ => throw new TimeoutException());
        var absent = await Assert.ThrowsExactlyAsync<SshAgentException>(
            () => missing.ListKeysAsync(CancellationToken.None));
        Assert.IsTrue(absent.Unavailable);
    }

    /// <summary>A stream that answers one framed reply and keeps what was written.</summary>
    private sealed class ScriptedStream(byte[] reply) : Stream
    {
        private readonly MemoryStream _input = new(Field(reply));
        private readonly MemoryStream _output = new();

        public byte[] Written => _output.ToArray();

        public override bool CanRead => true;

        public override bool CanSeek => false;

        public override bool CanWrite => true;

        public override long Length => throw new NotSupportedException();

        public override long Position
        {
            get => throw new NotSupportedException();
            set => throw new NotSupportedException();
        }

        public override void Flush()
        {
        }

        public override int Read(byte[] buffer, int offset, int count) =>
            _input.Read(buffer, offset, count);

        public override long Seek(long offset, SeekOrigin origin) =>
            throw new NotSupportedException();

        public override void SetLength(long value) => throw new NotSupportedException();

        public override void Write(byte[] buffer, int offset, int count) =>
            _output.Write(buffer, offset, count);
    }
}
