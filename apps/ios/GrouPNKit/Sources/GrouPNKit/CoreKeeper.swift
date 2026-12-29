import Foundation
import MobileCore
import os

let log = Logger(subsystem: "tech.mehran.groupn", category: "tunnel")

/// Holds the process's one core: awake while the VPN runs, at rest for the app's messages while it is
/// off. Used on the tunnel's queue alone.
final class CoreKeeper {
    /// How long a core at rest stays open without a message. iOS ends the process within 80 seconds
    /// of silence.
    static let restTime: TimeInterval = 20

    private let door: StateDoor
    private let queue: DispatchQueue
    private(set) var awake: Core?
    private var resting: Core?
    private var closing: DispatchWorkItem?
    /// Calls that run beside the queue on the core at rest, which stays open for them.
    private var calls = 0

    init(door: StateDoor, queue: DispatchQueue) {
        self.door = door
        self.queue = queue
    }

    /// The core to ask: the one awake, or one at rest, opened if need be.
    func core() throws(Failure) -> Core {
        if let awake { return awake }
        let core: Core
        if let resting {
            core = resting
        } else {
            core = try open(atRest: true, host: RestingHost())
            resting = core
        }
        closeLater()
        return core
    }

    /// Opens the core for the VPN. One at rest is closed first: the state has one core at a time.
    func wake(host: any Host) throws(Failure) -> Core {
        close()
        let core = try open(atRest: false, host: host)
        awake = core
        return core
    }

    func close() {
        closing?.cancel()
        closing = nil
        for core in [awake, resting].compactMap(\.self) { core.shutdown() }
        awake = nil
        resting = nil
    }

    func startOver() throws(Failure) {
        close()
        do { try door.startOver() } catch { throw Failure(error) }
    }

    func began() { calls += 1 }

    func ended() {
        calls -= 1
        if resting != nil { closeLater() }
    }

    private func open(atRest: Bool, host: any Host) throws(Failure) -> Core {
        let state = try door.find().get()
        do {
            return try Core.open(state: state, atRest: atRest, host: host)
        } catch {
            throw Failure(error)
        }
    }

    private func closeLater() {
        closing?.cancel()
        let item = DispatchWorkItem { [weak self] in
            guard let self, calls == 0 else { return }
            resting?.shutdown()
            resting = nil
        }
        closing = item
        queue.asyncAfter(deadline: .now() + Self.restTime, execute: item)
    }
}

/// The host of a core at rest, which asks for nothing but its log.
private final class RestingHost: Host {
    func protect(fd: Int32) -> Bool { true }
    func openTun(request: TunRequest) -> Int32 { -1 }
    func closeTun() {}
    func log(level: LogLevel, target: String, message: String) { writeLog(level, target, message) }
}

func writeLog(_ level: LogLevel, _ target: String, _ message: String) {
    let type: OSLogType = switch level {
    case .error: .error
    case .warn: .default
    case .info: .info
    case .debug: .debug
    }
    // The core's lines can name peers and sites, so iOS's log shows them on this device's own only.
    log.log(level: type, "\(target, privacy: .public): \(message, privacy: .private)")
}
