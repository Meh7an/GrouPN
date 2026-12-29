import Foundation
import MobileCore
import NetworkExtension
import os

/// What the tunnel needs of iOS's provider; a test has its own.
protocol TunnelSystem: AnyObject, Sendable {
    /// Nil while no provider is started.
    var packets: (any PacketFlow)? { get }
    func apply(_ settings: NEPacketTunnelNetworkSettings, _ done: @escaping @Sendable ((any Error)?) -> Void)
}

/// The VPN extension without iOS around it: starts and stops the core, follows the network, answers the
/// app, and says when the VPN goes down. The core's calls block, so all of it runs on one queue of its
/// own, but for what must not wait: the state, the network, and calls that a hub answers.
final class Tunnel: @unchecked Sendable {
    /// How long a start waits for the first word about the network before it goes on without.
    private static let networkWait: TimeInterval = 2
    /// How long a start that can't open the state takes to fail: iOS repeats it about every second.
    private static let failureWait: TimeInterval = 30
    private static let connectAttempts = 3
    private static let connectPause: TimeInterval = 3

    typealias Started = @Sendable ((any Error)?) -> Void

    private let queue = DispatchQueue(label: "groupn.tunnel")
    private let hubCalls = DispatchQueue(label: "groupn.hub-calls", attributes: .concurrent)
    private let host: TunnelHost
    private let keeper: CoreKeeper
    private let store: SettingsStore
    private let alerter: any Alerter

    /// What other queues may read while the tunnel's is busy, as it is while a hub is dialed.
    private struct Open {
        var core: Core?
        var leftOn = HubsLeftOn(selected: false, others: false)
        var paused = false
        var settings = TunnelSettings()
        var isStopping = false
    }

    private let open = OSAllocatedUnfairLock(uncheckedState: Open())

    // On the queue alone.
    private var network: NetworkWatch?
    private var now = NetworkNow.none
    private var starting: Started?
    private var isHeld = false
    private var alerts = AlertWatch()

    init(system: any TunnelSystem, door: StateDoor, alerter: any Alerter) {
        host = TunnelHost(system: system)
        keeper = CoreKeeper(door: door, queue: queue)
        store = SettingsStore(folder: door.state)
        self.alerter = alerter
    }

    // MARK: - Start and stop

    func start(_ done: @escaping Started) {
        open.withLock { $0.isStopping = false }
        host.isStopping = false
        queue.async { [self] in
            log.notice("start")
            // A start that iOS gave up on and repeats: only the last one is waited for.
            started(Failure.failed("started again"))
            endRun()
            starting = done
            wake()
        }
    }

    func stop(_ reason: NEProviderStopReason, _ done: @escaping @Sendable () -> Void) {
        log.notice("stop, reason \(reason.rawValue)")
        // iOS answers no change of the settings from here on.
        host.isStopping = true
        open.withLock { $0.isStopping = true }
        queue.async { [self] in
            started(Failure.failed("stopped"))
            store.change { $0.lastStop = StopCause(reason, byApp: $0.appStops) }
            store.markStopped()
            endRun()
            log.notice("stopped")
            Shared.tellChanged()
            done()
        }
    }

    private func endRun() {
        network?.stop()
        network = nil
        now = .none
        isHeld = false
        publish(nil)
        keeper.close()
        host.reset()
    }

    /// Opens the core, once a second until the iPhone was unlocked. Traffic goes without GrouPN until
    /// then.
    private func wake() {
        guard starting != nil, !open.withLock({ $0.isStopping }) else { return }
        do {
            let core = try keeper.wake(host: host)
            store.markStarted()
            publish(core)
            let network = NetworkWatch()
            self.network = network
            network.start { [weak self] seen in self?.saw(seen) }
            queue.asyncAfter(deadline: .now() + Self.networkWait) { [weak self] in self?.begin() }
        } catch .locked {
            log.notice("waiting for the first unlock")
            queue.asyncAfter(deadline: .now() + 1) { [weak self] in self?.wake() }
        } catch {
            log.error("the state did not open: \(String(describing: error), privacy: .public)")
            queue.asyncAfter(deadline: .now() + Self.failureWait) { [weak self] in self?.started(error) }
        }
    }

    /// Turns on what the user left on, once the network is known: the core connects anew when it learns
    /// of one afterwards.
    private func begin() {
        guard starting != nil, let core = keeper.awake else { return }
        bringBack(core)
        core.setStatusListener(listener: Listener { [weak self] in self?.changed($0) })
        if !host.hasInterface { host.closeTun() }
        started(nil)
    }

    private func started(_ error: (any Error)?) {
        guard let done = starting else { return }
        starting = nil
        done(error)
    }

    func sleep(_ done: @escaping @Sendable () -> Void) {
        open.withLock { $0.core }?.setScreenOn(on: false)
        done()
    }

    func wakeUp() { open.withLock { $0.core }?.setScreenOn(on: true) }

    // MARK: - Hubs and networks

    private func saw(_ seen: NetworkWatch.Seen) {
        let core = open.withLock { $0.core }
        do {
            try core?.setNetwork(network: seen.physical)
        } catch {
            log.error("the core refused the network: \(error)")
        }
        queue.async { [self] in
            now = seen.now
            if case let .wifi(name?) = seen.now { store.change { $0.saw(name, at: .now) } }
            if starting == nil {
                followChoice()
            } else if seen.now != .none {
                begin()
            }
        }
    }

    /// Turns the hubs off on a network that isn't chosen, and on again on a chosen one. *Always* rules
    /// go on either way.
    private func followChoice() {
        guard let core = keeper.awake else { return }
        let leftOn = open.withLock { $0.leftOn }
        let waits = leftOn.selected || leftOn.others
        if isHeld, !waits { isHeld = false }
        switch HubRun.step(now, store.settings.choice, waits: waits, held: isHeld) {
        case .hold: hold(core)
        case .comeBack: bringBack(core)
        case .stay: break
        }
        publish(core)
    }

    private func hold(_ core: Core) {
        log.notice("not a chosen network; the hubs go off until one is back")
        isHeld = true
        do { try core.holdHubs(withSelected: true) } catch { log.error("turning the hubs off failed: \(error)") }
        publish(core)
    }

    private func bringBack(_ core: Core) {
        let leftOn = (try? core.hubsLeftOn()) ?? HubsLeftOn(selected: false, others: false)
        guard leftOn.selected || leftOn.others else { return }
        guard store.settings.choice.allows(now) else { return hold(core) }
        isHeld = false
        publish(core)
        if leftOn.selected { connect(core, attempt: 1) }
        do { try core.releaseHubs() } catch { log.error("turning the other hubs on failed: \(error)") }
    }

    private func connect(_ core: Core, attempt: Int) {
        do {
            try core.connect(selection: nil)
        } catch {
            log.error("connect attempt \(attempt) failed: \(error)")
            guard attempt < Self.connectAttempts else { return }
            queue.asyncAfter(deadline: .now() + Self.connectPause) { [weak self] in
                guard let self, let core = keeper.awake, !isHeld, open.withLock({ $0.leftOn.selected }) else { return }
                connect(core, attempt: attempt + 1)
            }
        }
    }

    /// Notes for the other queues how it stands with `core`; nil while the VPN is off.
    private func publish(_ core: Core?) {
        let leftOn = core.flatMap { try? $0.hubsLeftOn() }
        let (settings, paused) = (store.settings, isHeld)
        open.withLock { open in
            open.core = core
            if let leftOn { open.leftOn = leftOn }
            open.paused = core != nil && paused
            open.settings = settings
        }
    }

    // MARK: - The app's messages

    func answer(_ data: Data, _ done: @escaping @Sendable (Data) -> Void) {
        let question: Question
        switch Answer.read(data) {
        case let .success(read): question = read
        case let .failure(refusal): return done(refusal.answer.encoded())
        }
        let (id, call) = (question.id, question.call)
        if call == .state, let snapshot = snapshotNow() {
            return done(Answer(id: id, reply: .done, snapshot: snapshot).encoded())
        }
        queue.async { [self] in
            do {
                if call.asksHub {
                    askHub(id, call, try keeper.core(), done)
                } else {
                    let reply = try run(call)
                    done(Answer(id: id, reply: reply, snapshot: try snapshot()).encoded())
                }
            } catch {
                let failure = Failure(error)
                log.error("\(String(describing: failure), privacy: .private)")
                done(Answer(id: id, failure: failure, snapshot: try? snapshot()).encoded())
            }
        }
    }

    private func askHub(_ id: UUID, _ call: Call, _ core: Core, _ done: @escaping @Sendable (Data) -> Void) {
        keeper.began()
        hubCalls.async { [self] in
            let answer: Answer
            do {
                answer = Answer(id: id, reply: try call.run(on: core))
            } catch {
                answer = Answer(id: id, failure: Failure(error))
            }
            queue.async { [self] in
                keeper.ended()
                var answer = answer
                answer.snapshot = try? snapshot()
                done(answer.encoded())
            }
        }
    }

    private func run(_ call: Call) throws -> Reply {
        if call == .startOver {
            guard keeper.awake == nil else { throw Failure.busy }
            try keeper.startOver()
            return .done
        }
        let core = try keeper.core()
        let isAwake = keeper.awake != nil
        switch call {
        case let .connect(selection):
            if let selection { try core.select(selection: selection) }
            try core.leaveOn()
            if isAwake { bringBack(core) }
        case let .connectHub(id) where core.status().hubs.contains { $0.selected && $0.id == id }:
            return try run(.connect(selection: nil))
        case let .setNetworkChoice(choice):
            store.change { $0.choice = choice }
            try store.check()
        case let .setAlerts(on):
            store.change { $0.alerts = on }
            try store.check()
        case .stopping: store.change { $0.appStops = true }
        default:
            guard let reply = try call.run(on: core) else { throw Failure.unknownCall }
            // The core takes a hub that ran off when its bundle is replaced.
            if isAwake, case let .hubImport(hub) = reply, hub.selected, hub.wasOn { try core.leaveOn() }
            if isAwake, call.isChange { settle(core) }
            return reply
        }
        if isAwake { settle(core) }
        return .done
    }

    /// Follows a change: a hub left on may be off, or the other way round.
    private func settle(_ core: Core) {
        publish(core)
        followChoice()
        let leftOn = open.withLock { $0.leftOn }
        if leftOn.selected, !isHeld, core.status().connection == .off { bringBack(core) }
    }

    private func snapshotNow() -> Snapshot? {
        let open = open.withLockUnchecked { $0 }
        return open.core.map { Snapshot(status: $0.status(), leftOn: open.leftOn, runs: true, paused: open.paused, open.settings) }
    }

    private func snapshot() throws -> Snapshot {
        if let core = keeper.awake {
            publish(core)
            if let snapshot = snapshotNow() { return snapshot }
        }
        let core = try keeper.core()
        return Snapshot(
            status: core.status(), leftOn: try core.hubsLeftOn(), runs: false, paused: false, store.settings)
    }

    // MARK: - The status

    /// On the core's thread, which must not wait.
    private func changed(_ status: Status) {
        Shared.tellChanged()
        queue.async { [self] in alert(status) }
    }

    private func alert(_ status: Status) {
        let vpn = alerts.vpn(status)
        let others = alerts.others(status.hubs)
        guard store.settings.alerts else { return }
        switch vpn {
        case .down: alerter.show(id: "vpn", title: "VPN down", body: "Always rules go direct until it is back.")
        case .back: alerter.show(id: "vpn", title: "VPN is back", body: "Always rules use the VPN again.")
        case .gone: alerter.remove(id: "vpn")
        case nil: break
        }
        guard !others.isEmpty else { return }
        let rules = (try? keeper.awake?.rules()) ?? []
        let connected = status.hubs.first(where: \.selected).flatMap { hub in
            if case .connected = hub.connection { hub.name } else { nil }
        }
        for alert in others {
            let id = "hub-\(alert.id)"
            if alert.change == .gone {
                alerter.remove(id: id)
            } else {
                let text = alert.text(connected: connected, rules: rules.count { $0.hub == alert.id })
                alerter.show(id: id, title: text.title, body: text.body)
            }
        }
    }
}

extension Snapshot {
    init(status: Status, leftOn: HubsLeftOn, runs: Bool, paused: Bool, _ settings: TunnelSettings) {
        self.init(
            status: status, leftOn: leftOn, runs: runs, paused: paused, choice: settings.choice,
            alerts: settings.alerts, seen: settings.seen, lastStop: settings.lastStop,
            endedByIOS: settings.endedByIOS, memory: .now())
    }
}

extension StopCause {
    init(_ reason: NEProviderStopReason, byApp: Bool) {
        self = switch reason {
        case _ where byApp: .app
        case .userInitiated: .settings
        case .superceded, .configurationDisabled, .configurationRemoved: .otherVPN
        default: .system
        }
    }
}

private final class Listener: StatusListener {
    private let told: @Sendable (Status) -> Void

    init(_ told: @escaping @Sendable (Status) -> Void) { self.told = told }

    func onStatus(status: Status) { told(status) }
}

/// The core's host while the VPN runs: one tunnel for the life of the extension, whose settings change.
final class TunnelHost: Host {
    private static let settingsWait: TimeInterval = 10

    private struct State {
        var pump: PacketPump?
        var hasInterface = false
        var isStopping = false
    }

    private let system: any TunnelSystem
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(system: any TunnelSystem) { self.system = system }

    var hasInterface: Bool { state.withLock { $0.hasInterface } }

    /// iOS never answers a change of the settings once it stops the tunnel.
    var isStopping: Bool {
        get { state.withLock { $0.isStopping } }
        set { state.withLock { $0.isStopping = newValue } }
    }

    /// The extension's own sockets leave outside its tunnel by themselves.
    func protect(fd: Int32) -> Bool { true }

    func openTun(request: TunRequest) -> Int32 {
        guard isStopping || apply(NEPacketTunnelNetworkSettings(request)) else { return -1 }
        return state.withLock { state in
            state.hasInterface = true
            if state.pump == nil { state.pump = system.packets.flatMap(PacketPump.init) }
            return state.pump?.descriptor() ?? -1
        }
    }

    /// Lets go of a run that has ended: the next one has a provider, and so packets, of its own.
    func reset() { state.withLock { $0 = State(isStopping: $0.isStopping) } }

    func closeTun() {
        state.withLock { $0.hasInterface = false }
        if !isStopping { _ = apply(.idle()) }
    }

    func log(level: LogLevel, target: String, message: String) { writeLog(level, target, message) }

    private func apply(_ settings: NEPacketTunnelNetworkSettings) -> Bool {
        let done = DispatchSemaphore(value: 0)
        let refusal = OSAllocatedUnfairLock<String?>(initialState: nil)
        system.apply(settings) { error in
            refusal.withLock { $0 = error.map { "\($0)" } }
            done.signal()
        }
        guard done.wait(timeout: .now() + Self.settingsWait) == .success else {
            GrouPNKit.log.error("iOS did not answer the tunnel's settings")
            return false
        }
        guard let refusal = refusal.withLock({ $0 }) else { return true }
        GrouPNKit.log.error("iOS refused the tunnel's settings: \(refusal, privacy: .public)")
        return false
    }
}
