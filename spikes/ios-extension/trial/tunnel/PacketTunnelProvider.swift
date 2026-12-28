import Network
import NetworkExtension
import UserNotifications
import WidgetKit
import os

/// The trial's Packet Tunnel: the core in the extension, driven by `Setup` and the app's messages.
final class PacketTunnelProvider: NEPacketTunnelProvider {
    /// The core's calls block, so they stay off the queue iOS calls the provider on.
    let work = DispatchQueue(label: "trial.work")
    let early = Early()
    private let watch = DispatchQueue(label: "trial.watch")
    private let paths = NWPathMonitor(prohibitedInterfaceTypes: [.other, .loopback])
    private let network = OSAllocatedUnfairLock<PhysicalNetwork?>(uncheckedState: nil)
    var core: Core?
    private var bridge: Bridge?
    private var pulse: DispatchSourceTimer?
    private var pressure: DispatchSourceMemoryPressure?
    private var ballast: [UnsafeMutableRawPointer] = []
    private var highest: UInt64 = 0
    private var beats = 0

    override func startTunnel(options: [String: NSObject]?, completionHandler: @escaping (Error?) -> Void) {
        TrialLog.prepare()
        tellLastEnd()
        let setup = Setup.read()
        log("start, options \(options?.keys.sorted() ?? []), packets \(setup.packets), profile \(setup.profile), "
            + "\(setup.bufferKiB) KiB x \(setup.maxFlows), chunks \(setup.chunkKiB) KiB x \(setup.depth), second hub \(setup.secondHub), "
            + ProcessInfo.processInfo.operatingSystemVersionString)
        log("before the core: \(Memory.now().text)")
        log("\(Early.process), \(Early.files())")
        startPulse()
        if let way = Early.nextWay() {
            work.async { [self] in startEarly(way, setup, completionHandler) }
            return
        }
        work.async { [self] in
            do {
                if let off = early.core {
                    off.shutdown()
                    early.core = nil
                    log("closed the core of the messages, \(Early.process)")
                }
                try startCore(setup)
                log("started: \(Memory.now().text)")
                completionHandler(nil)
            } catch {
                log("start failed: \(error)")
                completionHandler(error)
            }
        }
    }

    override func stopTunnel(with reason: NEProviderStopReason, completionHandler: @escaping () -> Void) {
        log("stop, reason \(reason.rawValue), \(Early.process), \(Memory.now().text)")
        bridge?.stop()
        work.async { [self] in
            early.waiting?.cancel()
            core?.shutdown()
            core = nil
            paths.cancel()
            pulse?.cancel()
            try? Data("stopped".utf8).write(to: pulseURL, options: .noFileProtection)
            log("stopped")
            completionHandler()
        }
    }

    override func sleep(completionHandler: @escaping () -> Void) {
        log("sleep, \(Memory.now().text)")
        work.async { [self] in
            core?.setScreenOn(on: false)
            completionHandler()
        }
    }

    override func wake() {
        log("wake, \(Memory.now().text)")
        work.async { [self] in core?.setScreenOn(on: true) }
    }

    override func handleAppMessage(_ messageData: Data, completionHandler: ((Data?) -> Void)?) {
        guard let command = try? JSONDecoder().decode(Command.self, from: messageData) else {
            completionHandler?(Data("not a command".utf8))
            return
        }
        // Memory and the ballast answer while the core is busy.
        let queue = ["memory", "ballast"].contains(command.name) ? watch : work
        queue.async { [self] in
            let answer = answer(command)
            if command.name != "memory" { log("\(command.name) \(command.value): \(answer)") }
            completionHandler?(Data(answer.utf8))
        }
    }

    // MARK: - The core

    func startCore(_ setup: Setup) throws {
        let bridge = Bridge(provider: self, packets: setup.packets)
        self.bridge = bridge
        let state = Trial.folder.appending(path: setup.state)
        try FileManager.default.createDirectory(
            at: state, withIntermediateDirectories: true,
            attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        let limits = StackLimits(
            tcpBufferKib: setup.bufferKiB, maxFlows: setup.maxFlows, chunkKib: setup.chunkKiB, depth: setup.depth)
        let core = try Core(stateDir: state.path, host: bridge, limits: limits)
        self.core = core
        log("core made: \(Memory.now().text)")
        // The core reconnects when it learns of a network after connecting, so it hears first.
        let known = DispatchSemaphore(value: 0)
        followPaths { known.signal() }
        _ = known.wait(timeout: .now() + 2)
        try core.setNetwork(network: network.withLock { $0 })

        let selection = Selection(profile: profile(setup.profile), exit: .reality)
        for name in ["laba", "labb"] where !core.status().hubs.contains(where: { $0.name == name }) {
            let bundle = try Data(contentsOf: Trial.folder.appending(path: "\(name).groupn"))
            let imported = try core.importHub(bundle: bundle, selection: selection, name: name)
            log("imported \(imported.name)")
        }
        try core.releaseHubs()
        try core.connect(selection: selection)
        if let second = core.status().hubs.first(where: { !$0.selected }) {
            if setup.secondHub {
                try core.connectHub(id: second.id)
            } else {
                try core.disconnectHub(id: second.id)
            }
        }
        core.setStatusListener(listener: StatusLog())
    }

    private func profile(_ name: String) -> Profile {
        switch name {
        case "full": .full
        case "internet": .internet
        default: .lan
        }
    }

    /// Tells the core which network the iPhone is on. iOS gives no resolvers here, so the gateway
    /// stands in; only names outside the peers' zone would ask it.
    private func followPaths(_ first: @escaping @Sendable () -> Void) {
        paths.pathUpdateHandler = { [weak self] path in
            guard let self else { return }
            defer { first() }
            guard path.status == .satisfied, let interface = path.availableInterfaces.first else {
                log("no network")
                self.network.withLock { $0 = nil }
                work.async { try? self.core?.setNetwork(network: nil) }
                return
            }
            let seen = path.gateways.compactMap { endpoint -> String? in
                if case let .hostPort(.ipv4(address), _) = endpoint { return "\(address)" }
                return nil
            }.first.map { String($0.prefix { $0 != "%" }) }
            // With the tunnel's default route iOS shows no gateway for the Wi-Fi any more.
            let before = self.network.withLock { $0 }
            let gateway = seen ?? (before?.interface == interface.name ? before?.gateway : nil)
            let network = PhysicalNetwork(
                interface: interface.name, index: UInt32(interface.index),
                resolvers: gateway.map { [$0] } ?? [], gateway: gateway,
                addresses: Addresses.ipv4(of: interface.name), isLan: interface.type != .cellular)
            log("network \(interface.name) \(interface.type), gateway seen \(seen != nil), "
                + "\(network.addresses.count) IPv4")
            guard network != before else { return }
            self.network.withLock { $0 = network }
            work.async {
                do { try self.core?.setNetwork(network: network) } catch { self.log("network refused: \(error)") }
            }
        }
        paths.start(queue: watch)
    }

    // MARK: - The app's commands

    private func answer(_ command: Command) -> String {
        if command.name == "memory" { return Memory.now().text }
        if command.name == "ballast" { return grow(by: Int(command.value) ?? 0) }
        if command.name == "off" { return offCommand(command.value) }
        guard let core else { return "no core" }
        do {
            switch command.name {
            case "status": return describe(core.status())
            case "names":
                let list = try core.peerNames()
                let names = list.entries.map { "\($0.name)=\($0.fullName)\($0.active ? "" : " (waits)")" }
                return "support \(list.support), zone \(list.zone): " + names.joined(separator: ", ")
            case "devices":
                // Asks each hub's companion over the core's own sockets: the point is that they get in.
                let started = ContinuousClock.now
                let list = try core.devices()
                let hubs = list.hubs.map { "\($0.name) \($0.state)" }.joined(separator: ", ")
                return "\(list.devices.count) devices, \(hubs), \(ContinuousClock.now - started)"
            case "way":
                setInsideWay(way: command.value == "free" ? .free : .bound)
                return "set"
            case "inside": return inside(core)
            case "profile":
                try core.select(selection: Selection(profile: profile(command.value), exit: .reality))
                return "selected"
            case "hubs":
                if command.value == "off" {
                    try core.holdHubs(withSelected: true)
                } else {
                    try core.releaseHubs()
                    try core.connect(selection: nil)
                }
                return describe(core.status())
            case "rule":
                try core.addRule(list: .always, value: command.value, subdomains: false, hub: nil)
                return "added"
            case "wifi": return wifiName()
            case "alert": return alert()
            case "control":
                ControlCenter.shared.reloadControls(ofKind: Trial.controlKind)
                return "asked for a reload"
            default: return "unknown"
            }
        } catch {
            return "failed: \(error)"
        }
    }

    private func describe(_ status: Status) -> String {
        let hubs = status.hubs.map { hub in
            "\(hub.name) \(hub.connection) direct \(hub.directPeers.count)\(hub.refused.map { " refused \($0)" } ?? "")"
        }
        return hubs.joined(separator: "; ") + "; counters " + (bridge?.counters ?? "none")
    }

    /// Every way for a socket of this process to reach the first hub's own address inside the tunnel.
    private func inside(_ core: Core) -> String {
        guard let hub = core.status().hubs.first(where: \.selected) else { return "no hub" }
        let target = Addresses.first(in: hub.overlay)
        let source = String(hub.address.prefix { $0 != "/" })
        let index = UInt32(virtualInterface?.index ?? 0)
        let endpoint = "\(target):5201"
        func probe(_ name: String, _ index: UInt32, _ source: String?) -> String {
            do {
                return try name + " " + probeInside(target: endpoint, index: index, source: source, limitMs: 3000)
            } catch {
                return "\(name) \(error)"
            }
        }
        return [
            "tunnel \(virtualInterface?.name ?? "none") index \(index)",
            probe("bound", index, nil), probe("bound+source", index, source),
            probe("source", 0, source), probe("free", 0, nil),
            "Network.framework " + required(target),
        ].joined(separator: "; ")
    }

    private func required(_ target: String) -> String {
        let parameters = NWParameters.tcp
        parameters.requiredInterface = virtualInterface
        let connection = NWConnection(host: .init(target), port: 5201, using: parameters)
        let done = DispatchSemaphore(value: 0)
        let result = OSAllocatedUnfairLock(initialState: "timed out")
        connection.stateUpdateHandler = { state in
            switch state {
            case .ready: result.withLock { $0 = "ready" }
            case let .waiting(error): result.withLock { $0 = "waiting \(error)" }; return
            case let .failed(error): result.withLock { $0 = "failed \(error)" }
            default: return
            }
            done.signal()
        }
        connection.start(queue: watch)
        _ = done.wait(timeout: .now() + 3)
        connection.cancel()
        return result.withLock { $0 }
    }

    private func wifiName() -> String {
        let done = DispatchSemaphore(value: 0)
        let result = OSAllocatedUnfairLock(initialState: "no answer")
        NEHotspotNetwork.fetchCurrent { network in
            // Whether there is a name is the point; the name itself stays out of the log.
            result.withLock { $0 = network.map { "a name of \($0.ssid.count) characters" } ?? "nil" }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 5)
        return result.withLock { $0 }
    }

    private func alert() -> String {
        let content = UNMutableNotificationContent()
        content.title = "Trial: VPN down"
        content.body = "Sent by the VPN extension."
        content.interruptionLevel = .passive
        let done = DispatchSemaphore(value: 0)
        let result = OSAllocatedUnfairLock(initialState: "no answer")
        let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(request) { error in
            result.withLock { $0 = error.map { "refused: \($0)" } ?? "accepted" }
            done.signal()
        }
        _ = done.wait(timeout: .now() + 5)
        return result.withLock { $0 }
    }

    // MARK: - Memory

    /// Takes and touches memory, so that iOS counts it, until iOS ends the extension.
    private func grow(by mebibytes: Int) -> String {
        for _ in 0..<mebibytes {
            guard let block = malloc(1_048_576) else { return "malloc refused" }
            memset(block, Int32.random(in: 1...255), 1_048_576)
            ballast.append(block)
        }
        return "ballast \(ballast.count) MiB, \(Memory.now().text)"
    }

    private var pulseURL: URL { Trial.folder.appending(path: "pulse.txt") }

    /// The last sign of life, written each second: after iOS ends the extension it says when, and
    /// at how much memory.
    private func startPulse() {
        let timer = DispatchSource.makeTimerSource(queue: watch)
        timer.schedule(deadline: .now(), repeating: 1)
        timer.setEventHandler { [self] in
            let memory = Memory.now()
            let text = "\(Date.now.formatted(.iso8601)) \(memory.text)"
            try? Data(text.utf8).write(to: pulseURL, options: .noFileProtection)
            beats += 1
            // Beats stand still while the iPhone sleeps, so their number shows how long it did.
            if beats % 300 == 0 { log("alive, beat \(beats), \(memory.text)") }
            if memory.footprint > highest + 1_048_576 {
                highest = memory.footprint
                log("memory grew: \(memory.text)")
            }
        }
        timer.resume()
        pulse = timer
        let pressure = DispatchSource.makeMemoryPressureSource(eventMask: [.warning, .critical], queue: watch)
        pressure.setEventHandler { [weak self] in
            self?.log("memory pressure \(pressure.data.rawValue), \(Memory.now().text)")
        }
        pressure.resume()
        self.pressure = pressure
    }

    private func tellLastEnd() {
        guard let last = try? String(contentsOf: pulseURL, encoding: .utf8), last != "stopped" else { return }
        log("THE LAST RUN DID NOT STOP BY ITSELF. Its last sign: \(last)")
    }

    func log(_ text: String) { TrialLog.add("tunnel", text) }
}

private final class StatusLog: StatusListener {
    private let last = OSAllocatedUnfairLock(initialState: "")

    func onStatus(status: Status) {
        let text = status.hubs.map { "\($0.name) \($0.connection)" }.joined(separator: "; ")
        let isNew = last.withLock { last in
            defer { last = text }
            return last != text
        }
        if isNew { TrialLog.add("core", text) }
    }
}
