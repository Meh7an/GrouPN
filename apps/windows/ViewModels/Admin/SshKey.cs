using System.Security.Cryptography;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// A public key the SSH agent holds, of a kind the server accepts as an admin key. Only the
/// public blob is kept; the private key never leaves the agent.
/// </summary>
public sealed record SshKey(AdminKeyAlgorithm Algorithm, byte[] Blob, string Comment)
{
    public const string Ed25519Name = "ssh-ed25519";
    public const string SkEd25519Name = "sk-ssh-ed25519@openssh.com";

    /// <summary>"SHA256:" and the unpadded base64 digest, as ssh-keygen -l prints it.</summary>
    public string Fingerprint { get; } =
        "SHA256:" + Convert.ToBase64String(SHA256.HashData(Blob)).TrimEnd('=');

    public bool IsSecurityKey => Algorithm == AdminKeyAlgorithm.SkEd25519;

    /// <summary>
    /// Reads a key blob from the agent, or returns null for a kind the server refuses (RSA,
    /// ECDSA and the rest).
    /// </summary>
    public static SshKey? FromBlob(byte[] blob, string comment)
    {
        try
        {
            var algorithm = new SshReader(blob).Text() switch
            {
                Ed25519Name => AdminKeyAlgorithm.Ed25519,
                SkEd25519Name => AdminKeyAlgorithm.SkEd25519,
                _ => AdminKeyAlgorithm.Unspecified,
            };
            return algorithm == AdminKeyAlgorithm.Unspecified
                ? null
                : new SshKey(algorithm, blob, comment);
        }
        catch (FormatException)
        {
            return null;
        }
    }

    public bool Equals(SshKey? other) =>
        other is not null && Blob.AsSpan().SequenceEqual(other.Blob);

    public override int GetHashCode() => Fingerprint.GetHashCode(StringComparison.Ordinal);
}
