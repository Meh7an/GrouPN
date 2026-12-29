#if GROUPN_CHECKS
    import Darwin
    import GrouPNKit
    import MobileCore
    import Network
    import NetworkExtension
    import SwiftUI
    import os

    /// v0.3 M7.3's checks on an iPhone against two lab hubs. Only a build with `GROUPN_CHECKS` has them. The
    /// bundles `laba.groupn` and `labc.groupn` lie in Documents, where the report goes too.
    @MainActor
    @Observable
    final class Checks {
        private(set) var step = "Ready"
        private(set) var isRunning = false
        @ObservationIgnored private let vpn: VPN

        /// An address only hub a's exit reaches, and one only hub c's does.
        private static let throughA = "198.51.100.1"
        private static let throughC = "198.51.100.2"
        /// A public DNS server, for whether IPv6 leaves the iPhone.
        private static let ipv6 = "2606:4700:4700::1111"

        init(vpn: VPN) { self.vpn = vpn }

        // MARK: - The runs

        /// Changes while the VPN is off, in a process iOS made for them, and what they do to the VPN.
        func whileOff() async {
            await run("OFF") { [self] in
                note("IPV6 without the VPN: \(await Probe.tcp(Self.ipv6, 443, limit: 5))")
                try await bring("laba")
                try await vpn.send(rule(.never, "192.0.2.1"))
                note("RULES at rest: \(try await rules())")
                try await pause(90, "until iOS has ended the extension's process")
                note("RULES in another process: \(try await rules())")

                try await vpn.send(rule(.always, Self.throughA))
                try await until(.connected, 20)
                try await pause(5, "with an always rule")
                note("RULE alone: \(state), reach \(await Probe.tcp(Self.throughA, 5201, limit: 5))")
                try await vpn.send(.removeRule(try await find(Self.throughA)))
                try await until(.disconnected, 20)
                note("RULE removed: \(state)")

                try await bring("labc")
                note("TWO HUBS at rest: \(state)")
            }
        }

        /// Both hubs on: one connect each, peers over sockets into the tunnel, and names.
        func twoHubs() async {
            await run("HUBS") { [self] in
                try await vpn.refresh()
                let second = try hub("labc").id
                try await vpn.send(.select(Selection(profile: .lan, exit: .reality)))
                let watch = Task { await transitions(for: 20) }
                try await vpn.connect()
                try await vpn.connectHub(second)
                await watch.value
                note("STATE: \(state)")
                for _ in 1...2 { note("DEVICES: \(try await devices())") }
                let names = ["nas-04", "work-nas", "nas-04.laba.groupn.internal", "work-nas.labc.groupn.internal"]
                for name in names + ["nobody.laba.groupn.internal", "example.com"] {
                    note("NAME \(name): \(await Probe.name(name))")
                }
                note("IPV6 in LAN: \(await Probe.tcp(Self.ipv6, 443, limit: 5))")
            }
        }

        /// Full: IPv6 must be refused at once, and the extension must live through every load.
        func load() async {
            await run("LOAD") { [self] in
                try await vpn.send(.select(Selection(profile: .full, exit: .reality)))
                let second = try hub("labc").id
                if try await !rules().contains(Self.throughC) {
                    try await vpn.send(.addRule(list: .always, value: Self.throughC, subdomains: false, hub: second))
                }
                try await pause(10, "at rest in Full")
                note("FULL at rest: \(state)")
                note("IPV6 in Full: \(await Probe.tcp(Self.ipv6, 443, limit: 5))")
                for (name, hosts, tcp, udp) in [
                    ("the hubs' LANs", ["10.201.0.1", "10.203.0.1"], 50, 0),
                    ("TCP", [Self.throughA], 200, 0), ("UDP", [Self.throughA], 0, 200),
                    ("TCP and UDP", [Self.throughA], 200, 200),
                    ("both hubs", [Self.throughA, Self.throughC], 100, 100),
                ] {
                    step = name
                    let load = await Load.open(hosts, tcp: tcp, udp: udp)
                    try await pause(15, "\(name): \(load.ready) of \(tcp * hosts.count) TCP open, nobody reads")
                    try await vpn.refresh()
                    note("LOAD \(name), \(load.ready) TCP open, \(load.answers) UDP answers: \(state)")
                    load.close()
                    try await pause(10, "after \(name)")
                    try await vpn.refresh()
                    note("AFTER \(name): \(state)")
                    note("REACH after \(name): \(await Probe.tcp(Self.throughA, 5201, limit: 5))")
                }
                guard case let .diagnostics(report) = try await vpn.send(.diagnostics(client: "checks")) else { return }
                note("ANSWER of \(report.text.utf8.count) bytes came through")
                try await vpn.send(.select(Selection(profile: .lan, exit: .reality)))
            }
        }

        /// The VPN off and on ten times, with questions to the extension all the while: none may hang.
        func starts() async {
            await run("STARTS") { [self] in
                for hub in vpn.snapshot?.status.hubs ?? [] where !hub.selected {
                    try await vpn.send(.disconnectHub(id: hub.id))
                }
                for rule in try await records() where rule.list == .always { try await vpn.send(.removeRule(rule)) }
                try await vpn.disconnect()
                try await until(.disconnected, 20)
                for round in 1...10 {
                    step = "start \(round) of 10"
                    let asking = Task { while !Task.isCancelled { _ = try? await vpn.refresh() } }
                    defer { asking.cancel() }
                    let started = ContinuousClock.now
                    try await vpn.connect()
                    try? await until(.connected, 40)
                    note("START \(round): \(ContinuousClock.now - started), \(state)")
                    try await Task.sleep(for: .seconds(round % 2 == 0 ? 0 : 2))
                    try await vpn.disconnect()
                    try await until(.disconnected, 20)
                }
            }
        }

        /// A change while the iPhone is locked. iOS hides data about 10 s after the lock.
        func locked() async {
            await run("LOCKED") { [self] in
                let task = UIApplication.shared.beginBackgroundTask()
                defer { UIApplication.shared.endBackgroundTask(task) }
                step = "LOCK THE IPHONE NOW, and unlock it after 40 s"
                try await Task.sleep(for: .seconds(25))
                let isLocked = !UIApplication.shared.isProtectedDataAvailable
                try await vpn.send(rule(.never, "192.0.2.2"))
                note("CHANGED while locked: \(isLocked), rules \(try await rules())")
            }
        }

        /// How it stands now, with the core's own report: after a change of network, a restart, a night.
        func look() async {
            await run("LOOK") { [self] in
                try await vpn.refresh()
                note("STATE: \(state)")
                note("DEVICES: \(try await devices())")
                guard case let .diagnostics(report) = try await vpn.send(.diagnostics(client: "checks")) else { return }
                let name = "report-\(Int(Date.now.timeIntervalSince1970)).txt"
                try Data(report.text.utf8).write(to: URL.documentsDirectory.appending(path: name))
                note("REPORT \(name)")
            }
        }

        // MARK: - Helpers

        private func run(_ name: String, _ work: @MainActor () async throws -> Void) async {
            isRunning = true
            UIApplication.shared.isIdleTimerDisabled = true
            note("=== \(name) begins, iOS \(UIDevice.current.systemVersion)")
            do {
                try await work()
                note("=== \(name) ends")
                step = "\(name) is done"
            } catch {
                note("=== \(name) FAILED: \(error), \(state)")
                step = "\(name) failed: \(error)"
            }
            UIApplication.shared.isIdleTimerDisabled = false
            isRunning = false
        }

        private func pause(_ seconds: Int, _ why: String) async throws {
            for left in stride(from: seconds, to: 0, by: -1) {
                step = "\(why), \(left) s"
                try await Task.sleep(for: .seconds(1))
            }
        }

        private func until(_ wanted: NEVPNStatus, _ seconds: Int) async throws {
            for _ in 0..<(seconds * 10) where vpn.system != wanted { try await Task.sleep(for: .milliseconds(100)) }
            guard vpn.system == wanted else { throw Failure.failed("the VPN is \(vpn.system.rawValue)") }
        }

        private func bring(_ name: String) async throws {
            let bundle = try Data(contentsOf: URL.documentsDirectory.appending(path: "\(name).groupn"))
            let selection = Selection(profile: .lan, exit: .reality)
            try await vpn.send(.importHub(bundle: bundle, selection: selection, name: name))
        }

        private func rule(_ list: RuleList, _ value: String) -> Call {
            .addRule(list: list, value: value, subdomains: false, hub: nil)
        }

        private func records() async throws -> [RuleRecord] {
            guard case let .rules(rules) = try await vpn.send(.rules) else { return [] }
            return rules
        }

        private func rules() async throws -> [String] { try await records().map(\.value) }

        private func find(_ value: String) async throws -> RuleRecord {
            guard let rule = try await records().first(where: { $0.value.hasPrefix(value) }) else {
                throw Failure.failed("no rule \(value)")
            }
            return rule
        }

        private func hub(_ name: String) throws -> HubRecord {
            guard let hub = vpn.snapshot?.status.hubs.first(where: { $0.name == name }) else {
                throw Failure.failed("no hub \(name)")
            }
            return hub
        }

        private func devices() async throws -> String {
            let started = ContinuousClock.now
            guard case let .devices(list) = try await vpn.send(.devices) else { return "none" }
            let hubs = list.hubs.map { "\($0.name) \($0.state)" }.joined(separator: ", ")
            return "\(list.devices.count) devices, \(hubs), \(ContinuousClock.now - started)"
        }

        /// Every change of a hub's connection, so that a second connect shows.
        private func transitions(for seconds: Int) async {
            var last = ""
            for _ in 0..<(seconds * 5) {
                try? await Task.sleep(for: .milliseconds(200))
                _ = try? await vpn.refresh()
                let now = hubs
                if now != last { note("HUBS \(now)") }
                last = now
            }
        }

        private var hubs: String {
            (vpn.snapshot?.status.hubs ?? []).map { hub in
                let text = "\(hub.connection)"
                return "\(hub.name) \(text.prefix { $0 != "(" }) direct \(hub.directPeers.count)"
            }.joined(separator: "; ")
        }

        private var state: String {
            guard let snapshot = vpn.snapshot else { return "nothing known" }
            let memory = snapshot.memory.map { "\(mebibytes($0.used)) MiB, most \(mebibytes($0.peak)), left \(mebibytes($0.left))" }
            return "VPN \(vpn.system.rawValue), awake \(snapshot.runs), \(hubs); \(snapshot.status.alwaysRules) always; "
                + "\(memory ?? "no memory"); ended by iOS \(snapshot.endedByIOS.count); last stop \(snapshot.lastStop?.rawValue ?? "none")"
        }

        private func mebibytes(_ bytes: UInt64) -> String { String(format: "%.1f", Double(bytes) / 1_048_576) }

        private func note(_ text: String) {
            let line = Data("\(Date.now.formatted(.iso8601)) \(text)\n".utf8)
            let file = URL.documentsDirectory.appending(path: "checks.log")
            if let handle = try? FileHandle(forWritingTo: file) {
                defer { try? handle.close() }
                _ = try? handle.seekToEnd()
                try? handle.write(contentsOf: line)
            } else {
                try? line.write(to: file)
            }
        }
    }

    struct ChecksSection: View {
        let checks: Checks

        var body: some View {
            Section("Checks") {
                Text(checks.step).font(.footnote)
                Group {
                    Button("1. While Off") { Task { await checks.whileOff() } }
                    Button("2. Two Hubs") { Task { await checks.twoHubs() } }
                    Button("3. Full and Load") { Task { await checks.load() } }
                    Button("4. Change While Locked") { Task { await checks.locked() } }
                    Button("5. Look") { Task { await checks.look() } }
                    Button("6. Ten Starts") { Task { await checks.starts() } }
                }
                .disabled(checks.isRunning)
            }
        }
    }

    /// Single questions to the network, as any app would ask them.
    enum Probe {
        /// Whether a TCP connection opens, how it ends otherwise, and how long that took.
        nonisolated static func tcp(_ host: String, _ port: UInt16, limit: Double) async -> String {
            await Task.detached {
                var hints = addrinfo()
                hints.ai_flags = AI_NUMERICHOST
                hints.ai_socktype = SOCK_STREAM
                var list: UnsafeMutablePointer<addrinfo>?
                guard getaddrinfo(host, "\(port)", &hints, &list) == 0, let address = list?.pointee else { return "no address" }
                defer { freeaddrinfo(list) }
                let descriptor = socket(address.ai_family, SOCK_STREAM, 0)
                defer { close(descriptor) }
                _ = fcntl(descriptor, F_SETFL, O_NONBLOCK)
                let started = ContinuousClock.now
                var code: Int32 = 0
                if connect(descriptor, address.ai_addr, address.ai_addrlen) != 0 {
                    code = errno
                    if code == EINPROGRESS {
                        var waiting = pollfd(fd: descriptor, events: Int16(POLLOUT), revents: 0)
                        code = ETIMEDOUT
                        if poll(&waiting, 1, Int32(limit * 1000)) == 1 {
                            var length = socklen_t(MemoryLayout<Int32>.size)
                            getsockopt(descriptor, SOL_SOCKET, SO_ERROR, &code, &length)
                        }
                    }
                }
                return "\(code == 0 ? "open" : String(cString: strerror(code))) after \(ContinuousClock.now - started)"
            }.value
        }

        nonisolated static func name(_ name: String) async -> String {
            await Task.detached {
                var hints = addrinfo()
                hints.ai_family = AF_INET
                hints.ai_socktype = SOCK_STREAM
                var list: UnsafeMutablePointer<addrinfo>?
                let started = ContinuousClock.now
                let code = getaddrinfo(name, nil, &hints, &list)
                let took = ContinuousClock.now - started
                guard code == 0, let first = list?.pointee else { return "\(String(cString: gai_strerror(code))) after \(took)" }
                defer { freeaddrinfo(list) }
                var text = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                getnameinfo(first.ai_addr, first.ai_addrlen, &text, socklen_t(text.count), nil, 0, NI_NUMERICHOST)
                return "\(String(cString: text)) after \(took)"
            }.value
        }
    }

    /// TCP connections whose data nobody reads, so that the extension's buffers fill, and UDP flows that ask
    /// and are answered all the time.
    nonisolated final class Load: Sendable {
        let ready: Int
        private let connections: [NWConnection]
        private let timer: any DispatchSourceTimer
        private let received: OSAllocatedUnfairLock<Int>

        var answers: Int { received.withLock { $0 } }

        private init(
            ready: Int, connections: [NWConnection], timer: any DispatchSourceTimer, received: OSAllocatedUnfairLock<Int>
        ) {
            self.ready = ready
            self.connections = connections
            self.timer = timer
            self.received = received
        }

        static func open(_ hosts: [String], tcp: Int, udp: Int) async -> Load {
            let queue = DispatchQueue(label: "checks.load")
            let make = { (count: Int, port: NWEndpoint.Port, parameters: NWParameters) in
                hosts.flatMap { host in
                    (0..<count).map { _ in NWConnection(host: .init(host), port: port, using: parameters) }
                }
            }
            let streams = make(tcp, 5201, .tcp)
            let flows = make(udp, 5202, .udp)
            let received = OSAllocatedUnfairLock(initialState: 0)
            for flow in flows {
                flow.start(queue: queue)
                count(flow, received)
            }
            let question = Data(repeating: 1, count: 1200)
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now(), repeating: .milliseconds(100))
            timer.setEventHandler { for flow in flows { flow.send(content: question, completion: .idempotent) } }
            timer.activate()
            let ready = await withTaskGroup(of: Bool.self) { group in
                for stream in streams { group.addTask { await opens(stream, on: queue) } }
                return await group.reduce(0) { $0 + ($1 ? 1 : 0) }
            }
            return Load(ready: ready, connections: streams + flows, timer: timer, received: received)
        }

        func close() {
            timer.cancel()
            for connection in connections { connection.cancel() }
        }

        private static func count(_ flow: NWConnection, _ received: OSAllocatedUnfairLock<Int>) {
            flow.receiveMessage { data, _, _, error in
                if data != nil { received.withLock { $0 += 1 } }
                if error == nil { count(flow, received) }
            }
        }

        /// Opens `stream` and asks for data without end.
        private static func opens(_ stream: NWConnection, on queue: DispatchQueue) async -> Bool {
            let waits = OSAllocatedUnfairLock(initialState: true)
            return await withCheckedContinuation { continuation in
                let finish: @Sendable (Bool) -> Void = { isOpen in
                    let isFirst = waits.withLock { waits in
                        defer { waits = false }
                        return waits
                    }
                    if isFirst { continuation.resume(returning: isOpen) }
                }
                stream.stateUpdateHandler = { state in
                    switch state {
                    case .ready:
                        stream.send(content: Data("d".utf8), completion: .idempotent)
                        finish(true)
                    case .failed, .cancelled: finish(false)
                    default: break
                    }
                }
                stream.start(queue: queue)
                queue.asyncAfter(deadline: .now() + 10) { finish(false) }
            }
        }
    }
#endif
