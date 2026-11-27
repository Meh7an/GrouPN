import Foundation
import Observation
import SpikeClient

/// The daemon's tick stream as the app shows it, reconnecting whenever the stream fails.
@MainActor
@Observable
final class TickModel {
    static let shared = TickModel()

    private static let retryDelay = Duration.seconds(2)
    private static let intervalMs: UInt32 = 1000

    private(set) var lastSeq: UInt64?
    private(set) var ticks: UInt64 = 0
    private(set) var statusLine = "connecting"

    /// `-socket PATH` on the command line points the app at a development server.
    let socketPath = UserDefaults.standard.string(forKey: "socket") ?? SpikeConnection.daemonSocket
    private var task: Task<Void, Never>?

    var menuTitle: String {
        lastSeq.map { "GrouPN \($0)" } ?? "GrouPN"
    }

    func start() {
        guard task == nil else { return }
        task = Task { await run() }
    }

    private func run() async {
        let connection = SpikeConnection(socketPath: socketPath)
        while !Task.isCancelled {
            statusLine = "streaming from \(socketPath)"
            do {
                try await connection.watch(intervalMs: Self.intervalMs) { tick in
                    await self.record(tick)
                }
                statusLine = "the daemon ended the stream"
            } catch {
                statusLine = "no daemon: \(error)"
            }
            try? await Task.sleep(for: Self.retryDelay)
        }
    }

    private func record(_ tick: Tick) {
        lastSeq = tick.seq
        ticks += 1
    }
}
