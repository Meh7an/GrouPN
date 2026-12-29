import Foundation
import MobileCore
import NetworkExtension
import Observation
import os

/// GrouPN's VPN as the app sees it: iOS's entry for it, the messages to the extension, and the state
/// the extension last told. Every change goes through [`send`](send(_:)), VPN on or off.
@MainActor
@Observable
public final class VPN {
    /// iOS's word on the VPN. "Connected" says that the extension runs, not that a hub is on.
    public private(set) var system = NEVPNStatus.invalid
    /// How everything stood at the extension's last answer.
    public private(set) var snapshot: Snapshot?
    /// Why the state can't be opened, until the user starts over.
    public private(set) var problem: Failure?
    /// Whether iOS starts GrouPN again after a restart, or if it stopped.
    public private(set) var keepsOn: Bool

    @ObservationIgnored private var manager: NETunnelProviderManager?
    @ObservationIgnored private var watching: [Task<Void, Never>] = []
    @ObservationIgnored private var rescue: Task<Void, Never>?
    private static let keepOnKey = "keepOn"
    /// A start takes 2 seconds, and some more while a hub doesn't answer.
    private static let startWait = Duration.seconds(10)

    public init() {
        keepsOn = UserDefaults.standard.object(forKey: Self.keepOnKey) as? Bool ?? true
    }

    /// Whether iOS has an entry for GrouPN, which the user allowed.
    public var isSetUp: Bool { manager != nil }

    /// Whether another VPN is the one iOS uses. Connecting GrouPN takes its place.
    public var isReplaced: Bool { manager.map { !$0.isEnabled } ?? false }

    /// Reads iOS's entry and the state, and follows both from then on.
    public func load() async throws {
        manager = try await NETunnelProviderManager.loadAllFromPreferences().first
        follow()
        if manager != nil { _ = try? await refresh() }
    }

    /// Asks iOS for the VPN; the user can refuse, and may be asked again.
    public func setUp() async throws {
        let manager = manager ?? NETunnelProviderManager()
        let tunnel = NETunnelProviderProtocol()
        tunnel.providerBundleIdentifier = Shared.extensionID
        tunnel.serverAddress = "GrouPN"
        manager.protocolConfiguration = tunnel
        manager.localizedDescription = "GrouPN"
        manager.isEnabled = true
        try await manager.saveToPreferences()
        try await manager.loadFromPreferences()
        self.manager = manager
        follow()
    }

    // MARK: - What the screens ask for

    /// Turns the selected hub on, and the VPN with it.
    public func connect(_ selection: Selection? = nil) async throws {
        try await exchange(.connect(selection: selection))
        try await start()
    }

    /// Turns the selected hub off; the VPN stays while a rule, a service or another hub needs it.
    public func disconnect() async throws { try await send(.disconnect) }

    public func connectHub(_ id: String) async throws {
        try await exchange(.connectHub(id: id))
        try await start()
    }

    public func setKeepsOn(_ on: Bool) async throws {
        UserDefaults.standard.set(on, forKey: Self.keepOnKey)
        keepsOn = on
        try await setOnDemand(on && snapshot?.needsVPN == true)
    }

    /// Asks the extension for the state alone.
    @discardableResult
    public func refresh() async throws -> Snapshot? {
        try await exchange(.state)
        return snapshot
    }

    /// Sends `call` and brings iOS's VPN in line with what the answer says is needed.
    @discardableResult
    public func send(_ call: Call) async throws -> Reply {
        let needed = snapshot?.needsVPN ?? false
        let reply = try await exchange(call)
        guard call.isChange, let snapshot else { return reply }
        if !snapshot.needsVPN {
            try await stop()
        } else if !needed, mayStart {
            try await start()
        } else if system == .connected {
            try await setOnDemand(keepsOn)
        }
        return reply
    }

    /// Whether a rule or a service may start the VPN by itself: not where the user turned it off in
    /// iOS's Settings, or uses another VPN.
    public var mayStart: Bool {
        guard manager?.isEnabled == true, let snapshot else { return false }
        return snapshot.lastStop != .settings && snapshot.lastStop != .otherVPN
    }

    /// Starts the VPN for what needs it, in place of another one.
    public func start() async throws {
        guard let manager else { throw Failure.failed("the VPN is not set up") }
        try await manager.loadFromPreferences()
        if !manager.isEnabled {
            manager.isEnabled = true
            try await manager.saveToPreferences()
            try await manager.loadFromPreferences()
        }
        try await setOnDemand(keepsOn)
        let session = try session()
        switch session.status {
        case .connected, .reasserting: return
        case .connecting:
            if await isStartLost() { try await restart() }
        default: try session.startTunnel()
        }
    }

    /// Whether iOS waits for a start that the extension knows nothing of. It then waits for good, and holds
    /// back all of the iPhone's traffic meanwhile (seen on iOS 27.2.1).
    private func isStartLost() async -> Bool {
        for _ in 0..<5 {
            _ = try? await refresh()
            guard system == .connecting, snapshot?.runs == false else { return false }
            try? await Task.sleep(for: .seconds(1))
        }
        return system == .connecting
    }

    /// Stops the VPN. On demand goes off first, or iOS would start it again at once.
    private func stop() async throws {
        try await setOnDemand(false)
        guard [.connected, .connecting, .reasserting].contains(system) else { return }
        try await exchange(.stopping)
        try session().stopTunnel()
    }

    private func setOnDemand(_ on: Bool) async throws {
        guard let manager, manager.isOnDemandEnabled != on else { return }
        manager.onDemandRules = [NEOnDemandRuleConnect()]
        manager.isOnDemandEnabled = on
        try await manager.saveToPreferences()
        try await manager.loadFromPreferences()
    }

    // MARK: - The messages

    @discardableResult
    private func exchange(_ call: Call) async throws -> Reply {
        do {
            return try await ask(call)
        } catch Failure.contract {
            // An update brought this app while the extension before it still runs. It did nothing.
            try await restart()
            return try await ask(call)
        }
    }

    private func ask(_ call: Call) async throws -> Reply {
        let question = Question(call: call)
        let data = try await Self.deliver(try JSONEncoder().encode(question), to: session(), within: call.patience)
        guard let answer = try? JSONDecoder().decode(Answer.self, from: data) else {
            // A newer or older one may be read this far only.
            let contract = try? JSONDecoder().decode(ContractOnly.self, from: data).contract
            throw contract.map(Failure.contract) ?? Failure.noAnswer
        }
        if let snapshot = answer.snapshot { self.snapshot = snapshot }
        if case .unopenable? = answer.failure { problem = answer.failure } else { problem = nil }
        if let failure = answer.failure { throw failure }
        guard let reply = answer.reply else { throw Failure.noAnswer }
        return reply
    }

    private struct ContractOnly: Decodable { var contract: Int }

    /// Sends `message` and waits for the answer. iOS may never answer: the extension can end meanwhile.
    private static func deliver(
        _ message: Data, to session: NETunnelProviderSession, within patience: Duration
    ) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            let waits = OSAllocatedUnfairLock(initialState: true)
            let finish: @Sendable (Result<Data, any Error>) -> Void = { result in
                let isFirst = waits.withLock { waits in
                    defer { waits = false }
                    return waits
                }
                if isFirst { continuation.resume(with: result) }
            }
            Task {
                try? await Task.sleep(for: patience)
                finish(.failure(Failure.noAnswer))
            }
            do {
                try session.sendProviderMessage(message) { answer in
                    finish(answer.map(Result.success) ?? .failure(Failure.noAnswer))
                }
            } catch {
                finish(.failure(error))
            }
        }
    }

    /// Stops the VPN and starts it again, if it ran or was to run.
    private func restart() async throws {
        guard let session = try? session(), session.status != .disconnected else { return }
        try await setOnDemand(false)
        session.stopTunnel()
        for _ in 0..<100 where session.status != .disconnected { try await Task.sleep(for: .milliseconds(100)) }
        try await setOnDemand(keepsOn)
        if session.status == .disconnected { try session.startTunnel() }
    }

    private func session() throws -> NETunnelProviderSession {
        guard let session = manager?.connection as? NETunnelProviderSession else {
            throw Failure.failed("the VPN is not set up")
        }
        return session
    }

    // MARK: - Following

    /// Starts anew what still starts after a while without the extension knowing of it.
    private func rescueLater() {
        rescue?.cancel()
        rescue = Task { [weak self] in
            try? await Task.sleep(for: Self.startWait)
            guard let self, !Task.isCancelled, system == .connecting, await isStartLost() else { return }
            try? await restart()
        }
    }

    private func follow() {
        for task in watching { task.cancel() }
        system = manager?.connection.status ?? .invalid
        if system == .connecting { rescueLater() }
        let center = NotificationCenter.default
        watching = [
            Task { [weak self] in
                for await _ in center.notifications(named: .NEVPNStatusDidChange).map({ _ in }) {
                    guard let self else { return }
                    system = manager?.connection.status ?? .invalid
                    if system == .connected || system == .disconnected { _ = try? await refresh() }
                    if system == .connecting { rescueLater() }
                }
            },
            Task { [weak self] in
                for await _ in DarwinSignal.sequence(Shared.changed) {
                    guard let self else { return }
                    // While the VPN is off a question would keep the extension's process awake.
                    if system == .connected { _ = try? await refresh() }
                }
            },
        ]
    }
}

/// iOS's notifications between processes, which carry nothing but their name.
enum DarwinSignal {
    static func sequence(_ name: String) -> AsyncStream<Void> {
        AsyncStream(bufferingPolicy: .bufferingNewest(1)) { continuation in
            let box = Unmanaged.passRetained(Box(continuation))
            let center = CFNotificationCenterGetDarwinNotifyCenter()
            let told: CFNotificationCallback = { _, observer, _, _, _ in
                guard let observer else { return }
                Unmanaged<Box>.fromOpaque(observer).takeUnretainedValue().continuation.yield()
            }
            CFNotificationCenterAddObserver(
                center, box.toOpaque(), told, name as CFString, nil, .deliverImmediately)
            let address = Int(bitPattern: box.toOpaque())
            continuation.onTermination = { _ in
                guard let observer = UnsafeRawPointer(bitPattern: address) else { return }
                CFNotificationCenterRemoveEveryObserver(CFNotificationCenterGetDarwinNotifyCenter(), observer)
                Unmanaged<Box>.fromOpaque(observer).release()
            }
        }
    }

    private final class Box: Sendable {
        let continuation: AsyncStream<Void>.Continuation
        init(_ continuation: AsyncStream<Void>.Continuation) { self.continuation = continuation }
    }
}
