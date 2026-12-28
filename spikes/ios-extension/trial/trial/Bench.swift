import Darwin
import Foundation
import Network
import os

/// True once, for a continuation that several callbacks may want to end.
final class Once: Sendable {
    private let used = OSAllocatedUnfairLock(initialState: false)

    func first() -> Bool {
        used.withLock { used in
            defer { used = true }
            return !used
        }
    }
}

/// One TCP connection to the lab hub's bench server (`lab/bench.py`), from the app, so that it
/// enters the VPN as any app's would.
enum Bench {
    enum Mode: String, Sendable { case down = "d", up = "u" }

    struct Result {
        let text: String
    }

    private static let chunk = 256 * 1024

    static func run(host: String, mode: Mode, seconds: Double) async -> Result {
        let connection = NWConnection(host: .init(host), port: 5201, using: .tcp)
        let queue = DispatchQueue(label: "trial.bench")
        let moved = OSAllocatedUnfairLock(initialState: 0)
        let opened = ContinuousClock.now
        guard await ready(connection, on: queue, limit: 5) else {
            connection.cancel()
            return Result(text: "no connection in 5 s")
        }
        let connected = ContinuousClock.now - opened
        connection.send(content: Data(mode.rawValue.utf8), completion: .idempotent)
        switch mode {
        case .down: receive(connection, moved)
        case .up: send(connection, Data(count: chunk), moved)
        }
        let started = ContinuousClock.now
        try? await Task.sleep(for: .seconds(seconds))
        let took = (ContinuousClock.now - started) / .seconds(1)
        let bytes = moved.withLock { $0 }
        connection.cancel()
        let rate = Double(bytes) * 8 / took / 1_000_000
        return Result(text: "\(String(format: "%.0f", rate)) Mbps, \(bytes) bytes, connected in \(connected)")
    }

    private static func receive(_ connection: NWConnection, _ moved: OSAllocatedUnfairLock<Int>) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: chunk) { data, _, ended, error in
            moved.withLock { $0 += data?.count ?? 0 }
            if !ended, error == nil { receive(connection, moved) }
        }
    }

    private static func send(_ connection: NWConnection, _ data: Data, _ moved: OSAllocatedUnfairLock<Int>) {
        connection.send(
            content: data,
            completion: .contentProcessed { error in
                guard error == nil else { return }
                moved.withLock { $0 += data.count }
                send(connection, data, moved)
            })
    }

    static func ready(_ connection: NWConnection, on queue: DispatchQueue, limit: Double) async -> Bool {
        let once = Once()
        return await withCheckedContinuation { continuation in
            connection.stateUpdateHandler = { state in
                switch state {
                case .ready: if once.first() { continuation.resume(returning: true) }
                case .failed, .cancelled: if once.first() { continuation.resume(returning: false) }
                default: break
                }
            }
            connection.start(queue: queue)
            queue.asyncAfter(deadline: .now() + limit) {
                if once.first() { continuation.resume(returning: false) }
            }
        }
    }
}

/// Many connections whose data nobody reads, so that the stack's buffers fill in the extension.
struct Load {
    let ready: Int
    private let connections: [NWConnection]

    static func open(_ count: Int, to host: String) async -> Load {
        let queue = DispatchQueue(label: "trial.load")
        let connections = (0..<count).map { _ in NWConnection(host: .init(host), port: 5201, using: .tcp) }
        let ready = await withTaskGroup(of: Bool.self) { group in
            for connection in connections {
                group.addTask {
                    let isReady = await Bench.ready(connection, on: queue, limit: 10)
                    if isReady { connection.send(content: Data("d".utf8), completion: .idempotent) }
                    return isReady
                }
            }
            return await group.reduce(0) { $0 + ($1 ? 1 : 0) }
        }
        return Load(ready: ready, connections: connections)
    }

    func close() { connections.forEach { $0.cancel() } }
}

enum Names {
    /// What the system's resolver says, as any app would ask it.
    static func look(up name: String) async -> String {
        await Task.detached {
            var hints = addrinfo()
            hints.ai_family = AF_INET
            hints.ai_socktype = SOCK_STREAM
            var list: UnsafeMutablePointer<addrinfo>?
            let started = ContinuousClock.now
            let code = getaddrinfo(name, nil, &hints, &list)
            let took = ContinuousClock.now - started
            defer { freeaddrinfo(list) }
            guard code == 0, let first = list?.pointee else {
                return "\(String(cString: gai_strerror(code))), \(took)"
            }
            var text = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            getnameinfo(first.ai_addr, first.ai_addrlen, &text, socklen_t(text.count), nil, 0, NI_NUMERICHOST)
            return "\(String(cString: text)), \(took)"
        }.value
    }
}
