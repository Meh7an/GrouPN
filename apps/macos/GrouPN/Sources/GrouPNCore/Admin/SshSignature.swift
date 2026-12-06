import CryptoKit
import Foundation

/// The SSHSIG format (OpenSSH's PROTOCOL.sshsig), built around a signature the SSH agent made,
/// so the result reads as `ssh-keygen -Y sign` writes it.
public enum SshSignature {
    /// The namespace the server verifies admin signatures in.
    public static let adminNamespace = "groupn-admin-v1"

    private static let magic = Array("SSHSIG".utf8)
    private static let version: UInt32 = 1
    private static let hashAlgorithm = "sha512"
    private static let lineWidth = 70
    private static let begin = "-----BEGIN SSH SIGNATURE-----"
    private static let end = "-----END SSH SIGNATURE-----"

    /// The bytes the key signs: the preamble, the namespace and the message's SHA-512.
    public static func signedData(namespace: String, message: String) -> [UInt8] {
        SshWriter()
            .raw(magic)
            .string(namespace)
            .string([])
            .string(hashAlgorithm)
            .string(Array(SHA512.hash(data: Data(message.utf8))))
            .bytes
    }

    /// Wraps the agent's signature blob with the key and namespace, armored with LF line ends.
    public static func armor(publicKey: [UInt8], namespace: String, signature: [UInt8]) -> String {
        let blob = SshWriter()
            .raw(magic)
            .uint32(version)
            .string(publicKey)
            .string(namespace)
            .string([])
            .string(hashAlgorithm)
            .string(signature)
            .bytes
        let base64 = Array(Data(blob).base64EncodedString())
        let lines = stride(from: 0, to: base64.count, by: lineWidth).map { start in
            String(base64[start..<min(start + lineWidth, base64.count)])
        }
        return ([begin] + lines + [end]).map { $0 + "\n" }.joined()
    }
}
