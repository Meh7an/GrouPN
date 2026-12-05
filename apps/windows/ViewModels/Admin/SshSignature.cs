using System.Security.Cryptography;
using System.Text;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// The SSHSIG format (OpenSSH's PROTOCOL.sshsig), built around a signature the SSH agent made,
/// so the result reads as <c>ssh-keygen -Y sign</c> writes it.
/// </summary>
public static class SshSignature
{
    /// <summary>The namespace the server verifies admin signatures in.</summary>
    public const string AdminNamespace = "groupn-admin-v1";

    private const string Magic = "SSHSIG";
    private const uint Version = 1;
    private const string HashAlgorithm = "sha512";
    private const int LineWidth = 70;
    private const string Begin = "-----BEGIN SSH SIGNATURE-----";
    private const string End = "-----END SSH SIGNATURE-----";

    /// <summary>
    /// The bytes the key signs: the preamble, the namespace and the message's SHA-512.
    /// </summary>
    public static byte[] SignedData(string ns, string message) =>
        new SshWriter()
            .Raw(Encoding.ASCII.GetBytes(Magic))
            .String(ns)
            .String(ReadOnlySpan<byte>.Empty)
            .String(HashAlgorithm)
            .String(SHA512.HashData(Encoding.UTF8.GetBytes(message)))
            .ToArray();

    /// <summary>
    /// Wraps the agent's signature blob with the key and namespace, armored with LF line ends.
    /// </summary>
    public static string Armor(byte[] publicKey, string ns, byte[] signature)
    {
        var blob = new SshWriter()
            .Raw(Encoding.ASCII.GetBytes(Magic))
            .UInt32(Version)
            .String(publicKey)
            .String(ns)
            .String(ReadOnlySpan<byte>.Empty)
            .String(HashAlgorithm)
            .String(signature)
            .ToArray();
        var base64 = Convert.ToBase64String(blob);
        var text = new StringBuilder(Begin).Append('\n');
        for (var start = 0; start < base64.Length; start += LineWidth)
        {
            text.Append(base64, start, Math.Min(LineWidth, base64.Length - start)).Append('\n');
        }
        return text.Append(End).Append('\n').ToString();
    }
}
