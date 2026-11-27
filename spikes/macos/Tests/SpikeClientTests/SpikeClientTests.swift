import Foundation
import SpikeClient
import Testing

/// The Rust spike server on a fresh socket in /tmp, stopped when the test drops it.
/// `IPC_SPIKE_BIN` names the server binary (`target/debug/ipc-spike`).
final class RustServer {
    static let binary = ProcessInfo.processInfo.environment["IPC_SPIKE_BIN"]

    let socketPath: String
    private let directory: URL
    private let process = Process()

    private init(binary: String) throws {
        directory = URL(fileURLWithPath: "/tmp", isDirectory: true)
            .appendingPathComponent("groupn-swift-\(getpid())-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        socketPath = directory.appendingPathComponent("agent.sock").path
        process.executableURL = URL(fileURLWithPath: binary)
        process.arguments = ["serve", socketPath, String(getegid())]
        process.standardOutput = FileHandle.nullDevice
        try process.run()
    }

    static func start() async throws -> RustServer {
        let server = try RustServer(binary: try #require(binary))
        for _ in 0..<100 where !FileManager.default.fileExists(atPath: server.socketPath) {
            try await Task.sleep(for: .milliseconds(50))
        }
        return server
    }

    deinit {
        process.terminate()
        process.waitUntilExit()
        try? FileManager.default.removeItem(at: directory)
    }
}

/// Collects ticks and stops the stream once it has enough.
actor TickCollector {
    private(set) var seqs: [UInt64] = []
    let limit: Int

    init(limit: Int) {
        self.limit = limit
    }

    func record(_ tick: Tick) throws {
        seqs.append(tick.seq)
        if seqs.count == limit {
            throw CancellationError()
        }
    }
}

@Suite(
    .enabled(if: RustServer.binary != nil, "set IPC_SPIKE_BIN to the ipc-spike binary"),
    .timeLimit(.minutes(1))
)
struct SpikeConnectionTests {
    @Test func whoAmIReportsOwnUidAndPid() async throws {
        let server = try await RustServer.start()
        let caller = try await SpikeConnection(socketPath: server.socketPath).whoAmI()
        #expect(caller.user == String(getuid()))
        #expect(caller.pid == UInt32(getpid()))
        #expect(caller.admin == (getuid() == 0))
    }

    @Test func watchStreamsTicksInOrder() async throws {
        let server = try await RustServer.start()
        let collector = TickCollector(limit: 20)
        do {
            try await SpikeConnection(socketPath: server.socketPath).watch(intervalMs: 10) {
                try await collector.record($0)
            }
        } catch {
            // The collector ends the stream by throwing once it has 20 ticks.
        }
        #expect(await collector.seqs == Array(0..<20))
    }

    @Test func missingSocketFailsToConnect() async throws {
        let connection = SpikeConnection(socketPath: "/tmp/groupn-swift-no-such.sock")
        await #expect(throws: (any Error).self) {
            _ = try await connection.whoAmI()
        }
    }
}
