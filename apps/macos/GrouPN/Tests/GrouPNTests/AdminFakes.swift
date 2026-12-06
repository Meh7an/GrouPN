import AgentContract
import Foundation
import GrouPNCore
import Synchronization

/// An SSH agent in memory: two usable keys, and a switch for a missing or refusing agent.
final class FakeSshAgent: SshAgent {
    struct State {
        var keys = [FakeSshAgent.ed25519, FakeSshAgent.hardware]
        /// Keys of a kind the server refuses, such as Secure Enclave ECDSA keys.
        var others = 0
        /// While set, every request fails as with no agent on the socket.
        var unavailable = false
        /// While set, every signature is refused, as when a touch never came.
        var refuses = false
        /// The data each signature was asked over, in order.
        var signed: [[UInt8]] = []
    }

    static let ed25519 = key(SshKey.ed25519Name, 1, "you@laptop-07")
    static let hardware = key(SshKey.skEd25519Name, 2, "")
    static let signature = SshWriter()
        .string(SshKey.ed25519Name)
        .string([UInt8](repeating: 0, count: 64))
        .bytes

    let state = Mutex(State())

    var signed: [[UInt8]] { state.withLock { $0.signed } }

    func set(_ change: (inout State) -> Void) {
        state.withLock { change(&$0) }
    }

    func listKeys() async throws(SshAgentError) -> SshAgentKeys {
        let (keys, others, unavailable) = state.withLock { ($0.keys, $0.others, $0.unavailable) }
        if unavailable {
            throw SshAgentError("no agent", unavailable: true)
        }
        return SshAgentKeys(usable: keys, others: others)
    }

    func sign(_ data: [UInt8], with key: SshKey) async throws(SshAgentError) -> [UInt8] {
        let refused = state.withLock {
            if $0.unavailable || $0.refuses {
                return true
            }
            $0.signed.append(data)
            return false
        }
        if refused {
            throw SshAgentError("refused", unavailable: false)
        }
        return Self.signature
    }

    /// A key blob of the right shape: the algorithm name and a 32-byte key.
    static func key(_ algorithm: String, _ fill: UInt8, _ comment: String) -> SshKey {
        var blob = SshWriter().string(algorithm).string([UInt8](repeating: fill, count: 32))
        if algorithm == SshKey.skEd25519Name {
            blob = blob.string("ssh:")
        }
        guard let key = SshKey.fromBlob(blob.bytes, comment: comment) else {
            preconditionFailure("not an admin key: \(algorithm)")
        }
        return key
    }
}

/// A clock the test moves forward, in UTC with British English.
final class MovableTime: Sendable {
    private let current = Mutex(FixedTime.now)

    var now: Date {
        get { current.withLock { $0 } }
        set { current.withLock { $0 = newValue } }
    }

    var clock: StatusClock {
        StatusClock(
            now: { [self] in now },
            timeZone: TimeZone(identifier: "UTC")!,
            locale: Locale(identifier: "en_GB")
        )
    }
}

/// Builds the Admin page on fakes, and unlocks it as a user would.
@MainActor
struct AdminFixture {
    let gateway = FakeGateway()
    let agent = FakeSshAgent()
    let saver = FakeSaver()
    let time = MovableTime()

    func newAdmin() -> AdminModel {
        AdminModel(gateway: gateway, agent: agent, saver: saver, clock: time.clock)
    }

    /// Connected in Full, the page open, unlocked with the first key: the hub.
    func unlockedAdmin() async -> AdminModel {
        let admin = newAdmin()
        admin.apply(Statuses.connected())
        await admin.open()
        await admin.unlock()
        return admin
    }
}

/// Admin challenges and outcomes as the agent relays them.
enum Admins {
    static func challenge(_ action: AdminAction, _ number: Int)
        -> Groupn_Agent_V1_CreateAdminChallengeResponse
    {
        .with {
            $0.challenge.nonce = "nonce-\(number)"
            $0.challenge.action = action
            $0.challenge.message = "GrouPN admin challenge v1\nnonce: nonce-\(number)\n"
        }
    }

    static func outcome(_ action: AdminAction) -> AdminOutcome {
        switch action.action {
        case .addPeer(let add):
            .with { $0.peerAdded.peer = add.peer }
        case .revokePeer(let revoke):
            .with { $0.peerRevoked.name = revoke.name }
        case .readdressPeer(let move):
            .with {
                $0.peerReaddressed.lease.peer = move.name
                $0.peerReaddressed.lease.host = move.host
            }
        case .exportBundle(let export):
            .with {
                $0.bundleExported.files = [
                    .with {
                        $0.name = "\(export.name).groupn"
                        $0.content = Data("fake".utf8)
                    },
                ]
            }
        default:
            .with { $0.unlocked = AdminOutcome.Unlocked() }
        }
    }

    /// A phone's bundle: its three sing-box profiles.
    static func phoneBundle(_ name: String) -> AdminOutcome {
        .with {
            $0.bundleExported.files = ["lan", "internet", "full"].map { profile in
                .with {
                    $0.name = "\(name)-\(profile).json"
                    $0.content = Data("{}".utf8)
                }
            }
        }
    }

    static func refused(_ reason: ApiError) -> ResponseError {
        .with { $0.server = reason }
    }

    static func keyNotAdmin() -> ResponseError {
        refused(.with { $0.keyNotAdmin = ApiError.KeyNotAdmin() })
    }
}
