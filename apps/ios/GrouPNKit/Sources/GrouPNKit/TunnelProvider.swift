import Foundation
import NetworkExtension
import UserNotifications
import os

/// GrouPN's Packet Tunnel; the extension's own class only names it. iOS may make more than one in a
/// process, one for the app's messages and one for a start, and drop either. So the tunnel is the
/// process's, not the provider's, and it holds on to the provider it was started with.
open class TunnelProvider: NEPacketTunnelProvider, @unchecked Sendable {
    private struct Process {
        var tunnel: Tunnel?
        let system = ProviderSystem()
    }

    private static let process = OSAllocatedUnfairLock(uncheckedState: Process())

    public override init() {
        super.init()
        log.notice("provider \(self.name, privacy: .public) made")
    }

    deinit { log.notice("provider \(self.name, privacy: .public) dropped") }

    private nonisolated var name: String { String(UInt(bitPattern: ObjectIdentifier(self).hashValue), radix: 16) }

    private func tunnel() throws -> Tunnel {
        try Self.process.withLockUnchecked { process in
            if let tunnel = process.tunnel { return tunnel }
            let tunnel = Tunnel(system: process.system, door: try .system(), alerter: Notifications())
            process.tunnel = tunnel
            return tunnel
        }
    }

    open override func startTunnel(
        options: [String: NSObject]?, completionHandler: @escaping @Sendable ((any Error)?) -> Void
    ) {
        log.notice("provider \(self.name, privacy: .public) starts, options \(options?.count ?? 0)")
        do {
            let tunnel = try tunnel()
            Self.process.withLockUnchecked { $0.system }.use(self)
            tunnel.start(completionHandler)
        } catch {
            completionHandler(error)
        }
    }

    open override func stopTunnel(
        with reason: NEProviderStopReason, completionHandler: @escaping @Sendable () -> Void
    ) {
        log.notice("provider \(self.name, privacy: .public) stops")
        guard let tunnel = try? tunnel() else { return completionHandler() }
        tunnel.stop(reason) {
            Self.process.withLockUnchecked { $0.system }.use(nil)
            completionHandler()
        }
    }

    open override func handleAppMessage(_ messageData: Data, completionHandler: (@Sendable (Data?) -> Void)?) {
        do {
            try tunnel().answer(messageData) { completionHandler?($0) }
        } catch {
            completionHandler?(Answer(failure: Failure(error)).encoded())
        }
    }

    open override func sleep(completionHandler: @escaping @Sendable () -> Void) {
        guard let tunnel = try? tunnel() else { return completionHandler() }
        tunnel.sleep(completionHandler)
    }

    open override func wake() { try? tunnel().wakeUp() }
}

/// iOS's tunnel through the provider that was started. Apple's header says that a provider is thread
/// safe.
private final class ProviderSystem: TunnelSystem {
    private let provider = OSAllocatedUnfairLock<NEPacketTunnelProvider?>(uncheckedState: nil)

    func use(_ started: NEPacketTunnelProvider?) { provider.withLockUnchecked { $0 = started } }

    var packets: (any PacketFlow)? { provider.withLockUnchecked { $0?.packetFlow } }

    func apply(_ settings: NEPacketTunnelNetworkSettings, _ done: @escaping @Sendable ((any Error)?) -> Void) {
        guard let provider = provider.withLockUnchecked({ $0 }) else {
            return done(Failure.failed("the VPN does not run"))
        }
        provider.setTunnelNetworkSettings(settings, completionHandler: done)
    }
}

protocol Alerter: Sendable {
    /// Shows an alert, in place of one with the same `id`.
    func show(id: String, title: String, body: String)
    func remove(id: String)
}

/// Alerts without sound: in the list, with the screen left dark.
struct Notifications: Alerter {
    func show(id: String, title: String, body: String) {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.interruptionLevel = .passive
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
    }

    func remove(id: String) {
        let center = UNUserNotificationCenter.current()
        center.removePendingNotificationRequests(withIdentifiers: [id])
        center.removeDeliveredNotifications(withIdentifiers: [id])
    }
}
