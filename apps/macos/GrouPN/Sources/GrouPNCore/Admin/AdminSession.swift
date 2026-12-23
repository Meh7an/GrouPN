import AgentContract
import Foundation
import Observation

/// How an admin action ended: the server's outcome, or why it did not run.
public struct AdminResult: Sendable {
    /// What the action did; nil when it did not run.
    public var outcome: AdminOutcome?
    /// Why it did not run, worded for the page; nil when it ran.
    public var error: String?
    /// The server's refusal, when it gave one.
    public var refusal: ApiError?

    public var succeeded: Bool {
        outcome != nil
    }

    static func failed(_ error: String, _ refusal: ApiError? = nil) -> AdminResult {
        AdminResult(outcome: nil, error: error, refusal: refusal)
    }
}

/// Admin mode's lock and its signing. Every action asks the server for a challenge, has the SSH
/// agent sign the challenge's text with the unlocked key, and sends the signature back. The
/// server forgets an Unlock after 15 minutes for the audit log, so the session locks then too.
@MainActor
@Observable
public final class AdminSession {
    /// How long an Unlock lasts, as the server reads the audit log.
    public static let unlockLifetime: TimeInterval = 15 * 60
    /// How long the VPN may be out of LAN or Full before admin locks. Every add or revoke reloads
    /// the hub's sing-box, which drops this device's own stream for a few seconds.
    public static let reconnectGrace: TimeInterval = 30

    @ObservationIgnored private let gateway: any AgentGateway
    @ObservationIgnored private let clock: StatusClock
    @ObservationIgnored private var unlockedAt = Date.distantPast
    @ObservationIgnored private var leftAt: Date?
    /// Counts the hubs admin was on, so that what one of them answers late is not taken for the
    /// next one's answer.
    @ObservationIgnored private(set) var hubVisit = 0
    /// Called after the key changes, so the page follows an unlock or a lock.
    @ObservationIgnored var onKeyChanged: (() -> Void)?

    public let agent: any SshAgent

    /// The key admin is unlocked with; nil while locked.
    public private(set) var key: SshKey? {
        didSet {
            if key != oldValue {
                onKeyChanged?()
            }
        }
    }

    /// Why the session locked by itself; nil after Unlock or the Lock button.
    public private(set) var lockReason: String?

    public init(gateway: any AgentGateway, agent: any SshAgent, clock: StatusClock) {
        self.gateway = gateway
        self.agent = agent
        self.clock = clock
    }

    public var isUnlocked: Bool {
        key != nil
    }

    /// Proves `key` with the Unlock action. On success the session is unlocked with it; a key
    /// the server does not list is refused as KeyNotAdmin.
    public func unlock(with key: SshKey) async -> AdminResult {
        let result = await signAndRun(key, .with { $0.unlock = AdminAction.Unlock() })
        if result.succeeded {
            unlockedAt = clock.now()
            leftAt = nil
            lockReason = nil
            self.key = key
        }
        return result
    }

    /// The VPN left LAN or Full; admin stays unlocked for now.
    public func suspend() {
        if leftAt == nil {
            leftAt = clock.now()
        }
    }

    /// The VPN is back in LAN or Full: locks when it was away longer than `reconnectGrace`.
    public func resume() {
        if isUnlocked, let leftAt, clock.now().timeIntervalSince(leftAt) > Self.reconnectGrace {
            lock(reason: Strings.adminLockedDisconnected)
        }
        leftAt = nil
    }

    /// Another hub was selected, with admins of its own: locks at once.
    func leaveHub() {
        hubVisit += 1
        if isUnlocked {
            lock(reason: Strings.adminLockedHub)
        }
    }

    /// Locks admin mode; `reason` tells the unlock page why.
    public func lock(reason: String? = nil) {
        // Pages react to the key; the reason must be there when they do.
        lockReason = reason
        key = nil
    }

    /// Locks once the Unlock is older than `unlockLifetime`; returns whether it is unlocked.
    @discardableResult
    public func checkExpiry() -> Bool {
        if isUnlocked && clock.now().timeIntervalSince(unlockedAt) >= Self.unlockLifetime {
            lock(reason: Strings.adminLockedExpired)
        }
        return isUnlocked
    }

    /// Runs `action`, signed with the unlocked key. A refusal of the key itself locks the
    /// session, since every later action would be refused too.
    public func run(_ action: AdminAction) async -> AdminResult {
        guard checkExpiry(), let key else {
            return .failed(lockReason ?? Strings.adminLocked)
        }
        let result = await signAndRun(key, action)
        if case .keyNotAdmin? = result.refusal?.code {
            lock(reason: result.error)
        }
        return result
    }

    /// Reads the audit log.
    public func readAuditLog(limit: UInt32) async -> (log: AuditLog?, error: String?) {
        await read { [gateway] () async throws(AgentCallError) -> Answer<AuditLog> in
            switch try await gateway.getAuditLog(limit: limit).result {
            case .log(let log): (log, nil)
            case .error(let refusal): (nil, refusal)
            case nil: (nil, nil)
            }
        }
    }

    /// Reads the server's REALITY SNI and CDN fallback.
    public func readServerSettings() async -> (settings: ServerSettings?, error: String?) {
        await read { [gateway] () async throws(AgentCallError) -> Answer<ServerSettings> in
            switch try await gateway.getServerSettings().result {
            case .settings(let settings): (settings, nil)
            case .error(let refusal): (nil, refusal)
            case nil: (nil, nil)
            }
        }
    }

    /// A read's value, or the server's refusal; neither when the answer was empty.
    private typealias Answer<Value> = (Value?, ResponseError?)

    /// Reads what the server shows only after a recent Unlock; an answer that admin is needed
    /// means its Unlock window passed, so the session locks.
    private func read<Value>(
        _ call: () async throws(AgentCallError) -> Answer<Value>
    ) async -> (Value?, String?) {
        guard checkExpiry() else {
            return (nil, lockReason ?? Strings.adminLocked)
        }
        let visit = hubVisit
        let answer: Answer<Value>
        do {
            answer = try await call()
        } catch {
            return (nil, Strings.errorUnavailable)
        }
        guard visit == hubVisit else {
            return (nil, Strings.adminLockedHub)
        }
        switch answer {
        case (let value?, _):
            return (value, nil)
        case (nil, let refusal?):
            if case .server(let server)? = refusal.kind, case .adminOnly? = server.code {
                lock(reason: Strings.adminLockedExpired)
                return (nil, Strings.adminLockedExpired)
            }
            return (nil, Names.describe(refusal))
        case (nil, nil):
            return (nil, Strings.errorRefused)
        }
    }

    /// Runs a signed action; one that ends after another hub was selected did not run for that
    /// hub, so it counts as failed.
    private func signAndRun(_ key: SshKey, _ action: AdminAction) async -> AdminResult {
        let visit = hubVisit
        let result = await sign(key, action, visit)
        return visit == hubVisit ? result : .failed(Strings.adminLockedHub)
    }

    private func sign(_ key: SshKey, _ action: AdminAction, _ visit: Int) async -> AdminResult {
        let challenge: Groupn_Agent_V1_AdminChallenge
        do {
            switch try await gateway.createAdminChallenge(action).result {
            case .challenge(let issued):
                challenge = issued
            case .error(let refusal):
                return .failed(Names.describe(refusal), Self.serverRefusal(refusal))
            case nil:
                return .failed(Strings.errorRefused)
            }
        } catch {
            return .failed(Strings.errorUnavailable)
        }
        let signature: String
        do {
            let data = SshSignature.signedData(
                namespace: SshSignature.adminNamespace,
                message: challenge.message
            )
            let signed = try await agent.sign(data, with: key)
            signature = SshSignature.armor(
                publicKey: key.blob,
                namespace: SshSignature.adminNamespace,
                signature: signed
            )
        } catch {
            return .failed(Strings.adminNotSigned)
        }
        // The signature is for the hub that asked for it.
        guard visit == hubVisit else {
            return .failed(Strings.adminLockedHub)
        }
        do {
            switch try await gateway.runAdminAction(nonce: challenge.nonce, signature: signature)
                .result
            {
            case .outcome(let outcome):
                return AdminResult(outcome: outcome, error: nil, refusal: nil)
            case .error(let refusal):
                return .failed(Names.describe(refusal), Self.serverRefusal(refusal))
            case nil:
                return .failed(Strings.errorRefused)
            }
        } catch {
            return .failed(Strings.errorUnavailable)
        }
    }

    private static func serverRefusal(_ error: ResponseError) -> ApiError? {
        if case .server(let server)? = error.kind {
            return server
        }
        return nil
    }
}
