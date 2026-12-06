import AgentContract
import CryptoKit
import Foundation

public typealias AdminKeyAlgorithm = Groupn_Agent_V1_AdminKeyAlgorithm

/// A public key the SSH agent holds, of a kind the server accepts as an admin key. Only the
/// public blob is kept; the private key never leaves the agent.
public struct SshKey: Sendable, Hashable {
    public static let ed25519Name = "ssh-ed25519"
    public static let skEd25519Name = "sk-ssh-ed25519@openssh.com"

    public let algorithm: AdminKeyAlgorithm
    public let blob: [UInt8]
    public let comment: String
    /// "SHA256:" and the unpadded base64 digest, as ssh-keygen -l prints it.
    public let fingerprint: String

    private init(algorithm: AdminKeyAlgorithm, blob: [UInt8], comment: String) {
        self.algorithm = algorithm
        self.blob = blob
        self.comment = comment
        let digest = Data(SHA256.hash(data: blob)).base64EncodedString()
        fingerprint = "SHA256:" + digest.trimmingCharacters(in: CharacterSet(charactersIn: "="))
    }

    public var isSecurityKey: Bool {
        algorithm == .skEd25519
    }

    /// Reads a key blob from the agent, or returns nil for a kind the server refuses (RSA,
    /// ECDSA and the rest).
    public static func fromBlob(_ blob: [UInt8], comment: String) -> SshKey? {
        var reader = SshReader(blob)
        let algorithm: AdminKeyAlgorithm
        switch try? reader.text() {
        case ed25519Name: algorithm = .ed25519
        case skEd25519Name: algorithm = .skEd25519
        default: return nil
        }
        return SshKey(algorithm: algorithm, blob: blob, comment: comment)
    }

    public static func == (left: SshKey, right: SshKey) -> Bool {
        left.blob == right.blob
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(blob)
    }
}
