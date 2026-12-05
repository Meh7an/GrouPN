import AgentContract
import Foundation
import GrouPNCore
import SwiftProtobuf
import Synchronization
import Testing

/// An agent in memory: tests push statuses and set each call's answer.
final class FakeGateway: AgentGateway {
    struct State {
        var stream = AsyncThrowingStream<AgentStatus, any Error>.makeStream()
        var unavailable = false
        var watches = 0
        var connects = 0
        var disconnects = 0
        var previews = 0
        var lastImport: (profile: Profile, connect: Bool)?
        var connectReply: @Sendable () throws(AgentCallError) -> Groupn_Agent_V1_ConnectResponse = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var disconnectReply: @Sendable () -> Groupn_Agent_V1_DisconnectResponse = {
            .with { $0.done = Groupn_Agent_V1_Done() }
        }
        var previewReply: @Sendable () throws(AgentCallError)
            -> Groupn_Agent_V1_PreviewBundleResponse = {
                .with { $0.summary = Bundles.node() }
            }
        var importReply: @Sendable () -> Groupn_Agent_V1_ImportBundleResponse = {
            .with { $0.summary = Bundles.node() }
        }
    }

    let state = Mutex(State())

    /// While set, every watch fails at once, as with no agent on the socket.
    var unavailable: Bool {
        get { state.withLock { $0.unavailable } }
        set { state.withLock { $0.unavailable = newValue } }
    }

    var watches: Int { state.withLock { $0.watches } }
    var connects: Int { state.withLock { $0.connects } }
    var disconnects: Int { state.withLock { $0.disconnects } }
    var previews: Int { state.withLock { $0.previews } }

    var lastImport: (profile: Profile, connect: Bool)? {
        state.withLock { $0.lastImport }
    }

    func push(_ status: AgentStatus) {
        state.withLock { _ = $0.stream.continuation.yield(status) }
    }

    /// Ends the current stream, with an error or as the agent closing it.
    func endStream(_ error: (any Error)? = nil) {
        state.withLock {
            $0.stream.continuation.finish(throwing: error)
            $0.stream = AsyncThrowingStream.makeStream()
        }
    }

    func watchStatus(_ onStatus: @escaping @Sendable (AgentStatus) async -> Void) async throws {
        let (stream, unavailable) = state.withLock {
            $0.watches += 1
            return ($0.stream.stream, $0.unavailable)
        }
        if unavailable {
            throw AgentCallError.unavailable("no agent")
        }
        for try await status in stream {
            await onStatus(status)
        }
    }

    func connect() async throws(AgentCallError) -> Groupn_Agent_V1_ConnectResponse {
        let reply = state.withLock {
            $0.connects += 1
            return $0.connectReply
        }
        return try reply()
    }

    func disconnect() async throws(AgentCallError) -> Groupn_Agent_V1_DisconnectResponse {
        state.withLock {
            $0.disconnects += 1
            return $0.disconnectReply
        }()
    }

    func previewBundle(_ bundle: [UInt8]) async throws(AgentCallError)
        -> Groupn_Agent_V1_PreviewBundleResponse
    {
        let reply = state.withLock {
            $0.previews += 1
            return $0.previewReply
        }
        return try reply()
    }

    func importBundle(_ bundle: [UInt8], startProfile: Profile, connect: Bool)
        async throws(AgentCallError) -> Groupn_Agent_V1_ImportBundleResponse
    {
        state.withLock {
            $0.lastImport = (startProfile, connect)
            return $0.importReply
        }()
    }
}

@MainActor
final class FakeClipboard: Clipboard {
    var text: String?

    func setText(_ text: String) {
        self.text = text
    }
}

/// A delay that ends only when the test releases it, or its task is cancelled.
final class ManualDelay: Sendable {
    private struct Waits {
        var next = 0
        var pending: [Int: CheckedContinuation<Void, any Error>] = [:]
        var cancelled: Set<Int> = []
    }

    private let waits = Mutex(Waits())

    var pending: Int {
        waits.withLock { $0.pending.count }
    }

    var delay: Delay {
        { [self] _ in try await wait() }
    }

    func releaseAll() {
        let all = waits.withLock {
            let all = $0.pending
            $0.pending = [:]
            return all
        }
        for continuation in all.values {
            continuation.resume()
        }
    }

    private func wait() async throws {
        let id = waits.withLock {
            $0.next += 1
            return $0.next
        }
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let cancelled = waits.withLock {
                    if $0.cancelled.contains(id) {
                        return true
                    }
                    $0.pending[id] = continuation
                    return false
                }
                if cancelled {
                    continuation.resume(throwing: CancellationError())
                }
            }
        } onCancel: {
            let continuation = waits.withLock {
                $0.cancelled.insert(id)
                return $0.pending.removeValue(forKey: id)
            }
            continuation?.resume(throwing: CancellationError())
        }
    }
}

/// A clock stopped at 2026-11-28 09:30 UTC, formatting in UTC with British English.
enum FixedTime {
    static let now = utc(2026, 11, 28, 9, 30)

    static let clock = StatusClock(
        now: { now },
        timeZone: TimeZone(identifier: "UTC")!,
        locale: Locale(identifier: "en_GB")
    )

    /// 09:14 as this system's formatter writes it ("09:14" or "9:14" depending on its data).
    static let at0914 = clock.describe(utc(2026, 11, 28, 9, 14))

    static func utc(_ year: Int, _ month: Int, _ day: Int, _ hour: Int, _ minute: Int) -> Date {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        return calendar.date(
            from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute)
        )!
    }
}

/// Statuses as the agent sends them, with the design's sample values.
enum Statuses {
    static let at0914 = Google_Protobuf_Timestamp(date: FixedTime.utc(2026, 11, 28, 9, 14))

    static var full: Groupn_Agent_V1_Selection {
        .with {
            $0.profile = .full
            $0.exit = .reality
        }
    }

    static func firstRun() -> AgentStatus {
        .with {
            $0.connection.off = Groupn_Agent_V1_ConnectionState.Off()
            $0.routes = Groupn_Agent_V1_Routes()
            $0.rules = Groupn_Agent_V1_RuleCounts()
        }
    }

    static func off(always: UInt32 = 0, never: UInt32 = 0) -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.internet = .direct
        if always > 0 {
            routes.always = .through
        }
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.off = Groupn_Agent_V1_ConnectionState.Off()
        return withProfile(connection, routes, always, never)
    }

    static func connecting() -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .waiting
        routes.internet = .waiting
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.connecting.selection = full
        return withProfile(connection, routes, 0, 0)
    }

    static func connected(
        always: UInt32 = 3,
        never: UInt32 = 2,
        since: Google_Protobuf_Timestamp = at0914
    ) -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .through
        routes.internet = .through
        if always > 0 {
            routes.always = .through
        }
        if never > 0 {
            routes.never = .direct
        }
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.connected.selection = full
        connection.connected.since = since
        return withProfile(connection, routes, always, never)
    }

    static func down(always: UInt32 = 3, never: UInt32 = 2) -> AgentStatus {
        var routes = Groupn_Agent_V1_Routes()
        routes.lan = .unreachable
        routes.internet = .waiting
        if always > 0 {
            routes.always = .bypassed
        }
        if never > 0 {
            routes.never = .direct
        }
        var connection = Groupn_Agent_V1_ConnectionState()
        connection.down.selection = full
        connection.down.since = at0914
        return withProfile(connection, routes, always, never)
    }

    private static func withProfile(
        _ connection: Groupn_Agent_V1_ConnectionState,
        _ routes: Groupn_Agent_V1_Routes,
        _ always: UInt32,
        _ never: UInt32
    ) -> AgentStatus {
        .with {
            $0.connection = connection
            $0.selection = full
            $0.exits = [.reality]
            $0.routes = routes
            $0.rules.always = always
            $0.rules.never = never
            $0.address = "10.66.0.21"
        }
    }
}

enum Bundles {
    static func node() -> Groupn_Agent_V1_BundleSummary {
        .with {
            $0.peer.name = "laptop-07"
            $0.peer.kind = .node
            $0.peer.host.number = 21
            $0.peer.host.address = "10.66.0.21"
            $0.exits = [.reality]
        }
    }

    static func agentError(_ kind: Groupn_Agent_V1_AgentError.OneOf_Kind) -> ResponseError {
        .with { $0.agent.kind = kind }
    }
}

/// Waits until a condition holds, failing the test after two seconds.
@MainActor
func waitUntil(
    _ condition: () -> Bool,
    sourceLocation: SourceLocation = #_sourceLocation
) async {
    let deadline = ContinuousClock.now + .seconds(2)
    while !condition() {
        if ContinuousClock.now > deadline {
            Issue.record("the condition did not hold within two seconds", sourceLocation: sourceLocation)
            return
        }
        try? await Task.sleep(for: .milliseconds(10))
    }
}
