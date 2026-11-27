import Foundation
import os
import SpikeClient

/// The spike's Swift command line: `watch` holds a server stream and checks it for gaps,
/// `whoami` prints the identity the daemon saw, and `window` drives the menu-bar app's test
/// hook.
@main
struct SpikeWatch {
    static let usage = "usage: spike-watch watch SOCKET SECONDS [INTERVAL_MS] | whoami SOCKET | "
        + "window open|open-plain|close|status"
    static let defaultIntervalMs: UInt32 = 1000
    static let windowCommand = Notification.Name("groupn.spike.window")
    static let windowResult = Notification.Name("groupn.spike.window.result")
    static let windowReplyTimeout: TimeInterval = 5

    static func main() async {
        do {
            try await run(Array(CommandLine.arguments.dropFirst()))
        } catch {
            FileHandle.standardError.write(Data("error: \(error)\n".utf8))
            exit(EXIT_FAILURE)
        }
    }

    static func run(_ args: [String]) async throws {
        switch args.first {
        case "watch" where args.count == 3 || args.count == 4:
            guard let seconds = UInt64(args[2]),
                  let intervalMs = args.count == 4 ? UInt32(args[3]) : defaultIntervalMs
            else { throw WatchError.usage }
            try await watch(socket: args[1], seconds: seconds, intervalMs: intervalMs)
        case "whoami" where args.count == 2:
            let caller = try await SpikeConnection(socketPath: args[1]).whoAmI()
            print(
                "user \(caller.user) pid \(caller.pid) admin \(caller.admin) "
                    + "(\(caller.detail)); my pid \(getpid())"
            )
        case "window" where args.count == 2:
            print(try await sendWindowCommand(args[1]))
        default:
            throw WatchError.usage
        }
    }

    /// Posts `command` to the running app and waits for its report. Distributed notifications
    /// arrive through the main run loop, which an async main does not run on its own.
    @MainActor
    static func sendWindowCommand(_ command: String) throws -> String {
        let center = DistributedNotificationCenter.default()
        let reply = OSAllocatedUnfairLock<String?>(initialState: nil)
        let observer = center.addObserver(forName: windowResult, object: nil, queue: nil) {
            let text = $0.object as? String ?? ""
            reply.withLock { $0 = text }
        }
        defer { center.removeObserver(observer) }
        center.postNotificationName(
            windowCommand,
            object: command,
            userInfo: nil,
            deliverImmediately: true
        )
        let deadline = Date(timeIntervalSinceNow: windowReplyTimeout)
        while Date() < deadline {
            if let text = reply.withLock({ $0 }) {
                return text
            }
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05))
        }
        throw WatchError.noReply
    }

    static func watch(socket: String, seconds: UInt64, intervalMs: UInt32) async throws {
        let connection = SpikeConnection(socketPath: socket)
        let counter = TickCounter()
        let clock = ContinuousClock()
        let start = clock.now
        try await withThrowingTaskGroup(of: Void.self) { group in
            group.addTask {
                try await connection.watch(intervalMs: intervalMs) { tick in
                    try await counter.record(tick)
                }
                throw WatchError.ended(after: await counter.count)
            }
            group.addTask {
                try await Task.sleep(for: .seconds(seconds))
            }
            // The first child to finish decides: the timer ends the hold, a gap or an early
            // end of the stream fails it. The cancelled stream's own error is discarded.
            try await group.next()
            group.cancelAll()
        }
        let elapsed = clock.now - start
        let span = await counter.serverSpanMs
        print(
            "held the stream for \(seconds) s: \(await counter.count) ticks, no gaps; "
                + "\(elapsed.components.seconds) s by this clock, "
                + "\(span / 1000) s from the first to the last tick by the server's"
        )
    }
}

/// Checks that ticks arrive in order with no gaps.
actor TickCounter {
    private(set) var count: UInt64 = 0
    private var firstUnixMs: Int64?
    private var lastUnixMs: Int64 = 0

    /// Server wall-clock time from the first tick to the last.
    var serverSpanMs: Int64 {
        firstUnixMs.map { lastUnixMs - $0 } ?? 0
    }

    func record(_ tick: Tick) throws {
        guard tick.seq == count else {
            throw WatchError.gap(expected: count, got: tick.seq)
        }
        count += 1
        firstUnixMs = firstUnixMs ?? tick.unixMs
        lastUnixMs = tick.unixMs
    }
}

enum WatchError: Error, CustomStringConvertible {
    case usage
    case gap(expected: UInt64, got: UInt64)
    case ended(after: UInt64)
    case noReply

    var description: String {
        switch self {
        case .usage: SpikeWatch.usage
        case let .gap(expected, got): "tick gap: expected \(expected), got \(got)"
        case let .ended(count): "the server ended the stream after \(count) ticks"
        case .noReply: "the menu-bar app did not answer; is it running?"
        }
    }
}
