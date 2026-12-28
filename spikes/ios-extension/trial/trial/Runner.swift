import Network
import NetworkExtension
import SwiftUI
import UserNotifications

/// Drives the trial's rounds from the app and writes every number to the log.
@MainActor @Observable
final class Runner {
    private(set) var state = "not installed"
    private(set) var step = "Ready"
    private(set) var memory = ""
    private(set) var busy = false
    private var manager: NETunnelProviderManager?
    private var watching: Task<Void, Never>?
    private var listener: NWListener?

    /// On the first hub: its own address inside the tunnel, and one that only its exit reaches.
    private let overlayPeer = "10.201.0.1"
    private let exitPeer = "198.51.100.1"
    private let secondPeer = "10.202.0.1"

    // MARK: - The VPN's entry

    func load() async {
        TrialLog.prepare()
        copyLog()
        offerService()
        if let host = ProcessInfo.processInfo.environment["TRIAL_SELFTEST"] { await selfTest(host) }
        manager = try? await NETunnelProviderManager.loadAllFromPreferences().first
        watching = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refresh()
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    private func refresh() async {
        guard let manager else {
            state = "not installed"
            return
        }
        state = Self.name(manager.connection.status) + (manager.isOnDemandEnabled ? ", on demand" : "")
        memory = manager.connection.status == .connected ? await ask("memory") : ""
    }

    /// Point 12: what iOS asks and what a No gives back.
    func install() async {
        await run("install") { [self] in
            let folder = Trial.folder
            for name in ["laba", "labb"] {
                guard let bundle = Bundle.main.url(forResource: name, withExtension: "groupn") else {
                    throw Failure("no bundle \(name) in the app")
                }
                try Data(contentsOf: bundle).write(to: folder.appending(path: "\(name).groupn"))
            }
            let manager = manager ?? NETunnelProviderManager()
            let settings = NETunnelProviderProtocol()
            settings.providerBundleIdentifier = Trial.extensionID
            settings.serverAddress = "GrouPN trial"
            manager.protocolConfiguration = settings
            manager.localizedDescription = "GrouPN trial"
            manager.isEnabled = true
            do {
                try await manager.saveToPreferences()
            } catch {
                let error = error as NSError
                note("PERMISSION refused: \(error.domain) \(error.code) \(error.localizedDescription)")
                throw error
            }
            try await manager.loadFromPreferences()
            self.manager = manager
            note("PERMISSION given")
            let alerts = try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert])
            note("alerts allowed: \(alerts)")
        }
    }

    func start(_ setup: Setup) async throws {
        guard let manager else { throw Failure("install first") }
        try setup.save()
        try manager.connection.startVPNTunnel()
        try await wait(for: .connected, seconds: 40)
    }

    func stop() async throws {
        guard let manager else { return }
        manager.connection.stopVPNTunnel()
        try await wait(for: .disconnected, seconds: 20)
    }

    func disconnect() async {
        await run("disconnect") { [self] in
            try await setOnDemand(false)
            try await stop()
        }
    }

    private func setOnDemand(_ on: Bool) async throws {
        guard let manager else { throw Failure("install first") }
        try await manager.loadFromPreferences()
        manager.onDemandRules = [NEOnDemandRuleConnect()]
        manager.isOnDemandEnabled = on
        try await manager.saveToPreferences()
        note("on demand \(on)")
    }

    // MARK: - Round 1

    func roundOne() async {
        await run("round 1") { [self] in
            for packets in Setup.Packets.allCases {
                note("PACKETS \(packets)")
                do {
                    try await start(Setup(packets: packets, profile: "lan"))
                    try await pause(20, "at rest in LAN")
                    note("REST lan \(packets): \(await ask("memory"))")
                    try await speed("overlay \(packets)", to: overlayPeer)
                    note("STATUS: \(await ask("status"))")
                    try await stop()

                    try await start(Setup(packets: packets, profile: "full"))
                    try await pause(10, "at rest in Full")
                    note("REST full \(packets): \(await ask("memory"))")
                    try await speed("exit \(packets)", to: exitPeer)
                    try await stop()
                } catch {
                    note("PACKETS \(packets) FAILED: \(error)")
                    try? await stop()
                }
            }

            note("TWO HUBS")
            try await start(Setup(profile: "lan", secondHub: true))
            try await pause(20, "with two hubs")
            note("REST two hubs: \(await ask("memory"))")
            note("STATUS: \(await ask("status"))")
            for peer in [overlayPeer, secondPeer] {
                note("REACH \(peer): \(await Bench.run(host: peer, mode: .down, seconds: 3).text)")
            }

            note("INTO THE TUNNEL")
            note("INSIDE: \(await ask("inside"))")
            for way in ["bound", "free"] {
                _ = await ask("way", way)
                note("DEVICES \(way): \(await ask("devices"))")
            }
            _ = await ask("way", "bound")

            note("NAMES: \(await ask("names"))")
            let full = ["nas-04.laba.groupn.internal", "build-01.labb.groupn.internal"]
            for name in ["nas-04", "work-nas"] + full + ["example.com"] {
                note("NAME \(name): \(await Names.look(up: name))")
            }
            note("WIFI NAME: \(await ask("wifi"))")
            try await stop()

            for (buffer, flows, connections) in [(UInt32(128), UInt32(512), 100), (64, 256, 200), (32, 256, 200)] {
                note("LOAD \(buffer) KiB x \(flows), \(connections) connections")
                do {
                    try await start(Setup(bufferKiB: buffer, maxFlows: flows, profile: "full"))
                    try await pause(5, "before the load")
                    note("LOAD before: \(await ask("memory"))")
                    let load = await Load.open(connections, to: exitPeer)
                    try await pause(10, "\(load.ready) connections, nobody reads")
                    note("LOAD held, \(load.ready) ready: \(await ask("memory"))")
                    load.close()
                    try await pause(5, "after the load")
                    note("LOAD after: \(await ask("memory"))")
                    try await speed("exit \(buffer) KiB", to: exitPeer)
                    try await stop()
                } catch {
                    note("LOAD \(buffer) KiB FAILED: \(error)")
                    try? await stop()
                }
            }
            step = "Round 1 is done. Next: Memory limit."
        }
    }

    /// Full and many connections once more: the first round's lab refused connections that came at
    /// once.
    func fullAndLoad() async {
        await run("Full and load") { [self] in
            for packets in Setup.Packets.allCases {
                do {
                    try await start(Setup(packets: packets, profile: "full"))
                    try await pause(10, "at rest in Full")
                    note("REST2 full \(packets): \(await ask("memory"))")
                    try await speed("exit2 \(packets)", to: exitPeer)
                    note("STATUS: \(await ask("status"))")
                    try await stop()
                } catch {
                    note("FULL \(packets) FAILED: \(error)")
                    try? await stop()
                }
            }
            let runs: [(UInt32, UInt32, Int)] = [(128, 512, 100), (128, 512, 200), (64, 512, 400), (32, 512, 400)]
            for (buffer, flows, connections) in runs {
                note("LOAD2 \(buffer) KiB x \(flows), \(connections) connections")
                do {
                    try await start(Setup(bufferKiB: buffer, maxFlows: flows, profile: "full"))
                    try await pause(5, "before the load")
                    let load = await Load.open(connections, to: exitPeer)
                    try await pause(10, "\(load.ready) connections, nobody reads")
                    note("LOAD2 held, \(load.ready) ready: \(await ask("memory")), \(state)")
                    load.close()
                    try await pause(5, "after the load")
                    note("LOAD2 after: \(await ask("memory"))")
                    try await speed("exit2 \(buffer) KiB", to: exitPeer)
                    try await stop()
                } catch {
                    note("LOAD2 \(buffer) KiB FAILED: \(error)")
                    try? await stop()
                }
            }
        }
    }

    /// Which sizes keep Full inside iOS's limit: the pieces and queues of each connection hold far
    /// more than the stack's own buffers.
    func sizes() async {
        await run("sizes") { [self] in
            struct Case {
                let buffer, flows, chunk, depth: UInt32
                let connections: Int
            }
            let cases = [
                Case(buffer: 128, flows: 512, chunk: 16, depth: 4, connections: 100),
                Case(buffer: 64, flows: 256, chunk: 16, depth: 4, connections: 200),
                Case(buffer: 64, flows: 256, chunk: 16, depth: 4, connections: 400),
                Case(buffer: 32, flows: 256, chunk: 16, depth: 2, connections: 400),
                Case(buffer: 64, flows: 128, chunk: 32, depth: 4, connections: 400),
            ]
            for item in cases {
                let name = "\(item.buffer) KiB x \(item.flows), chunks \(item.chunk) KiB x \(item.depth), \(item.connections)"
                note("SIZE \(name)")
                do {
                    try await start(
                        Setup(
                            bufferKiB: item.buffer, maxFlows: item.flows, chunkKiB: item.chunk, depth: item.depth,
                            profile: "full"))
                    try await pause(5, "before the load")
                    let load = await Load.open(item.connections, to: exitPeer)
                    try await pause(10, "\(load.ready) connections, nobody reads")
                    let alive = await ask("status") != "no core"
                    note("SIZE held, \(load.ready) ready: \(alive ? "ALIVE" : "ENDED BY IOS"), \(await ask("memory"))")
                    load.close()
                    try await pause(5, "after the load")
                    if alive { try await speed("size \(name)", to: exitPeer) }
                    try await stop()
                } catch {
                    note("SIZE FAILED: \(error)")
                    try? await stop()
                }
            }
            try await pause(3, "off")
            note("ASKED WHILE OFF: \(state), \(await ask("status")), \(await ask("memory"))")
            step = "sizes"
        }
    }

    /// Point 12 once more: without its entry the VPN has to be allowed anew.
    func remove() async {
        await run("remove") { [self] in
            try await stop()
            try await manager?.removeFromPreferences()
            manager = nil
            note("REMOVED")
        }
    }

    /// Takes memory in the extension until iOS ends it. The last answer is the measured limit.
    func memoryLimit() async {
        await run("memory limit") { [self] in
            try await start(Setup(profile: "lan"))
            try await pause(5, "before the ballast")
            note("LIMIT start: \(await ask("memory"))")
            for _ in 0..<400 {
                let answer = await ask("ballast", "1")
                guard answer.hasPrefix("ballast") else {
                    note("LIMIT the extension stopped answering: \(answer)")
                    break
                }
                try await Task.sleep(for: .milliseconds(150))
            }
            try await pause(3, "after the end")
            note("LIMIT state after: \(Self.name(manager?.connection.status ?? .invalid))")
            try? await stop()
        }
    }

    // MARK: - Round 2

    func onDemand() async {
        await run("on demand") { [self] in
            try Setup(profile: "lan").save()
            try await setOnDemand(true)
            step = "On demand is on. Follow the steps."
        }
    }

    /// Off with always rules: both hubs' profiles off, one rule keeps a narrow set of routes.
    func offWithRule() async {
        await run("off with a rule") { [self] in
            if manager?.connection.status != .connected { try await start(Setup(profile: "lan")) }
            note("RULE: \(await ask("rule", exitPeer))")
            note("OFF: \(await ask("hubs", "off"))")
            try await pause(5, "off with a rule")
            note("RULE reach \(exitPeer): \(await Bench.run(host: exitPeer, mode: .down, seconds: 3).text)")
            note("OFF reach \(overlayPeer): \(await Bench.run(host: overlayPeer, mode: .down, seconds: 3).text)")
            note("REST narrow: \(await ask("memory"))")
        }
    }

    // MARK: - M7.3's early check

    /// Whether a message can open, change and save the core's state while the VPN is off, how long
    /// that process lives, and whether the next start finds the change.
    func changeWhileOff() async {
        await run("change while off") { [self] in
            guard manager != nil else { throw Failure("install first") }
            try await setOnDemand(false)
            try await stop()
            try await pause(3, "the VPN is off")
            note("EARLY off, \(state): \(await ask("off", "who"))")
            note("EARLY write: \(await ask("off", "never 192.0.2.1"))")
            note("EARLY read: \(await ask("off", "read"))")
            for seconds in [5, 10, 20, 40, 80] {
                try await pause(seconds, "how long the extension lives")
                note("EARLY after \(seconds) s more: \(await ask("off", "who"))")
            }
            note("EARLY read again: \(await ask("off", "read"))")
            note("EARLY always rule: \(await ask("off", "always 192.0.2.2"))")
            try await pause(5, "with an always rule")
            note("EARLY after the always rule: \(await ask("off", "read"))")

            for round in 1...3 {
                do {
                    try await start(Setup(state: "early"))
                } catch {
                    note("EARLY start \(round) FAILED: \(error)")
                }
                note("EARLY on \(round), \(state): \(await ask("off", "never 192.0.2.\(10 + round)"))")
                manager?.connection.stopVPNTunnel()
                note("EARLY asked during the stop \(round): \(await ask("off", "who"))")
                try await wait(for: .disconnected, seconds: 20)
                note("EARLY off again \(round): \(await ask("off", "read"))")
            }

            let task = UIApplication.shared.beginBackgroundTask()
            try await pause(12, "LOCK THE IPHONE NOW, unlock it after 20 s")
            note("EARLY locked \(!UIApplication.shared.isProtectedDataAvailable): \(await ask("off", "never 192.0.2.4"))")
            note("EARLY close: \(await ask("off", "close"))")
            UIApplication.shared.endBackgroundTask(task)
            step = "change while off: done"
        }
    }

    func readyForRestart() async {
        await run("ready for the restart") { [self] in
            try EarlyWay.arm()
            try Setup(state: "early").save()
            try await setOnDemand(true)
            step = "Restart the iPhone now. Leave it locked for 4 minutes."
        }
    }

    func afterRestart() async {
        await run("after the restart") { [self] in
            EarlyWay.disarm()
            note("EARLY after the restart, \(state): \(await ask("off", "read"))")
            note("EARLY status: \(await ask("status"))")
            try await setOnDemand(false)
            try await stop()
            step = "after the restart: done"
        }
    }

    /// Points 7 and 9 once more, in LAN and in Full.
    func names() async {
        await run("names") { [self] in
            for profile in ["lan", "full"] {
                try await start(Setup(profile: profile, secondHub: true))
                try await pause(8, "two hubs, \(profile)")
                note("REST2 two hubs \(profile): \(await ask("memory"))")
                let full = ["nas-04.laba.groupn.internal", "build-01.labb.groupn.internal"]
                for name in ["nas-04", "work-nas", "viewer"] + full + ["nobody.laba.groupn.internal", "example.com"] {
                    step = "name \(name)"
                    note("NAME2 \(profile) \(name): \(await Names.look(up: name))")
                }
                note("STATUS: \(await ask("status"))")
                try await stop()
            }
            step = "names"
        }
    }

    /// Point 8: a peer on the same Wi-Fi, past the hub. The extension opens the socket to it, so the
    /// app must never be asked for the local network.
    func direct() async {
        await run("direct path") { [self] in
            try await start(Setup(profile: "lan"))
            for second in stride(from: 5, through: 40, by: 5) {
                try await pause(5, "waiting for the direct path, \(second) s")
                let status = await ask("status")
                note("DIRECT after \(second) s: \(status)")
                if status.contains("direct 1") { break }
            }
            try await speed("nas-04 past the hub", to: "10.201.0.14")
            note("DIRECT memory: \(await ask("memory"))")
            step = "direct path"
        }
    }

    func smallThings() async {
        await run("alert, control, Wi-Fi name") { [self] in
            note("ALERT: \(await ask("alert"))")
            note("CONTROL: \(await ask("control"))")
            note("WIFI NAME: \(await ask("wifi"))")
            note("STATUS: \(await ask("status"))")
        }
    }

    /// Point 13: a service of this app on port 8080, which a hub asks for while the app is in the
    /// background.
    private func offerService() {
        guard listener == nil, let listener = try? NWListener(using: .tcp, on: 8080) else { return }
        listener.newConnectionHandler = { connection in
            TrialLog.add("app", "SERVICE asked from \(connection.endpoint)")
            connection.start(queue: .global())
            connection.send(content: Data("hello from the trial\n".utf8), isComplete: true, completion: .contentProcessed { _ in
                connection.cancel()
            })
        }
        listener.stateUpdateHandler = { TrialLog.add("app", "service \($0)") }
        listener.start(queue: .global())
        self.listener = listener
    }

    /// The bench and the load against `host`, without a VPN: whether they measure at all.
    private func selfTest(_ host: String) async {
        for mode in [Bench.Mode.down, .up] {
            note("SELFTEST \(mode): \(await Bench.run(host: host, mode: mode, seconds: 2).text)")
        }
        let load = await Load.open(100, to: host)
        note("SELFTEST load: \(load.ready) of 100 ready")
        load.close()
        note("SELFTEST nobody there: \(await Bench.run(host: "127.0.0.2", mode: .down, seconds: 1).text)")
        note("SELFTEST name: \(await Names.look(up: "localhost")), none: \(await Names.look(up: "nas-04.laba.groupn.internal"))")
    }

    // MARK: - Parts

    struct Failure: Error, CustomStringConvertible {
        let description: String
        init(_ description: String) { self.description = description }
    }

    private func run(_ name: String, _ body: @escaping () async throws -> Void) async {
        guard !busy else { return }
        busy = true
        UIApplication.shared.isIdleTimerDisabled = true
        step = name
        note("BEGIN \(name)")
        do {
            try await body()
            note("END \(name)")
            if step == name || step.hasPrefix("speed") { step = "\(name): done" }
        } catch {
            note("END \(name), FAILED: \(error)")
            step = "\(name) failed: \(error)"
        }
        UIApplication.shared.isIdleTimerDisabled = false
        busy = false
        copyLog()
    }

    /// Notes when the app comes and goes, and the battery, for the long run.
    func scene(_ phase: ScenePhase) {
        UIDevice.current.isBatteryMonitoringEnabled = true
        let device = UIDevice.current
        let battery = "\(Int(device.batteryLevel * 100)) %, \(device.batteryState == .unplugged ? "on battery" : "charging")"
        note("SCENE \(phase), battery \(battery), VPN \(state)")
        copyLog()
    }

    /// The cable reaches the app's own Documents, not the app group's folder.
    func copyLog() {
        let copy = URL.documentsDirectory.appending(path: "trial.log")
        try? Data(contentsOf: TrialLog.url).write(to: copy)
    }

    private func speed(_ name: String, to host: String) async throws {
        for mode in [Bench.Mode.down, .up] {
            step = "speed, \(name), \(mode)"
            let result = await Bench.run(host: host, mode: mode, seconds: 8)
            note("SPEED \(name) \(mode): \(result.text); \(await ask("memory"))")
        }
    }

    private func pause(_ seconds: Int, _ why: String) async throws {
        step = "\(why), \(seconds) s"
        try await Task.sleep(for: .seconds(seconds))
    }

    private func wait(for wanted: NEVPNStatus, seconds: Int) async throws {
        for _ in 0..<(seconds * 5) {
            if manager?.connection.status == wanted { return }
            try await Task.sleep(for: .milliseconds(200))
        }
        throw Failure("still \(Self.name(manager?.connection.status ?? .invalid)) after \(seconds) s")
    }

    /// Sends a command to the extension; at most 30 s, since an ended extension never answers.
    func ask(_ name: String, _ value: String = "") async -> String {
        guard let session = manager?.connection as? NETunnelProviderSession,
            let message = try? JSONEncoder().encode(Command(name: name, value: value))
        else { return "no session" }
        let once = Once()
        return await withCheckedContinuation { continuation in
            let finish: @Sendable (String) -> Void = { text in
                if once.first() { continuation.resume(returning: text) }
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + 30) { finish("no answer in 30 s") }
            do {
                try session.sendProviderMessage(message) { answer in
                    finish(answer.map { String(decoding: $0, as: UTF8.self) } ?? "an empty answer")
                }
            } catch {
                finish("not sent: \(error)")
            }
        }
    }

    private func note(_ text: String) { TrialLog.add("app", text) }

    static func name(_ status: NEVPNStatus) -> String {
        switch status {
        case .invalid: "invalid"
        case .disconnected: "disconnected"
        case .connecting: "connecting"
        case .connected: "connected"
        case .reasserting: "reasserting"
        case .disconnecting: "disconnecting"
        @unknown default: "unknown"
        }
    }
}
