import Foundation
import MobileCore
import NetworkExtension
import Testing
import os

@testable import GrouPNKit

/// A Keychain in memory, which can be locked or lose its key.
final class FakeKeyring: Keyring {
    private let answer: OSAllocatedUnfairLock<KeyAnswer>
    private let made = OSAllocatedUnfairLock(initialState: 0)

    init(_ answer: KeyAnswer = .missing) { self.answer = OSAllocatedUnfairLock(initialState: answer) }

    var count: Int { made.withLock { $0 } }
    func set(_ new: KeyAnswer) { answer.withLock { $0 = new } }
    func read() -> KeyAnswer { answer.withLock { $0 } }

    func make() -> KeyAnswer {
        made.withLock { $0 += 1 }
        set(.found(Data((0..<Int(stateKeyLength())).map { _ in UInt8.random(in: 0...255) })))
        return read()
    }
}

final class FakeSystem: TunnelSystem, PacketFlow {
    private let applied = OSAllocatedUnfairLock<[[String]]>(initialState: [])

    var packets: (any PacketFlow)? { self }
    /// The routes of each change of the settings.
    var routes: [[String]] { applied.withLock { $0 } }

    func apply(_ settings: NEPacketTunnelNetworkSettings, _ done: @escaping @Sendable ((any Error)?) -> Void) {
        let routes = settings.ipv4Settings?.includedRoutes?.map(\.destinationAddress) ?? []
        applied.withLock { $0.append(routes) }
        done(nil)
    }

    func readPackets(completionHandler: @escaping @Sendable ([Data], [NSNumber]) -> Void) {}
    func writePackets(_ packets: [Data], withProtocols protocols: [NSNumber]) -> Bool { true }
}

struct NoAlerts: Alerter {
    func show(id: String, title: String, body: String) {}
    func remove(id: String) {}
}

/// An extension's process with folders of its own; a second one on them stands for the next process.
final class Phone: Sendable {
    let folder: URL
    let keyring: FakeKeyring
    let system = FakeSystem()
    let tunnel: Tunnel

    init(folder: URL? = nil, keyring: FakeKeyring = FakeKeyring()) throws {
        self.folder = folder ?? URL.temporaryDirectory.appending(path: UUID().uuidString)
        self.keyring = keyring
        let own = self.folder.appending(path: "own")
        try FileManager.default.createDirectory(at: own, withIntermediateDirectories: true)
        let door = StateDoor(state: self.folder.appending(path: "State"), own: own, keyring: keyring)
        tunnel = Tunnel(system: system, door: door, alerter: NoAlerts())
    }

    var state: URL { folder.appending(path: "State/state.sealed") }

    func ask(_ call: Call) async throws -> Answer {
        let question = try JSONEncoder().encode(Question(call: call))
        return try JSONDecoder().decode(Answer.self, from: await raw(question))
    }

    func raw(_ data: Data) async -> Data {
        await withCheckedContinuation { continuation in
            tunnel.answer(data) { continuation.resume(returning: $0) }
        }
    }

    func start() async -> (any Error)? {
        await withCheckedContinuation { continuation in tunnel.start { continuation.resume(returning: $0) } }
    }

    func stop(_ reason: NEProviderStopReason = .userInitiated) async {
        await withCheckedContinuation { continuation in tunnel.stop(reason) { continuation.resume() } }
    }
}

struct TunnelTests {
    private func rule(_ value: String, _ list: RuleList = .always) -> Call {
        .addRule(list: list, value: value, subdomains: false, hub: nil)
    }

    @Test func changesWhileTheVPNIsOffAreThereForTheNextProcess() async throws {
        let phone = try Phone()
        let imported = try await phone.ask(.importHub(bundle: sampleBundle, selection: lan, name: "home"))
        guard case let .hubImport(hub)? = imported.reply else { throw imported.failure ?? .noAnswer }
        #expect(hub.selected)
        #expect(try await phone.ask(rule("203.0.113.0/24")).snapshot?.needsVPN == true)
        #expect(phone.system.routes.isEmpty, "at rest it asks for no tunnel")
        await phone.stop()

        let next = try Phone(folder: phone.folder, keyring: phone.keyring)
        let answer = try await next.ask(.rules)
        guard case let .rules(rules)? = answer.reply else { throw answer.failure ?? .noAnswer }
        #expect(rules.map(\.value) == ["203.0.113.0/24"])
        #expect(answer.snapshot?.runs == false)
        #expect(answer.snapshot?.status.hubs.map(\.name) == ["home"])
        #expect(phone.keyring.count == 1)
        await next.stop()
    }

    @Test func aRulesTunnelComesWithTheStartAndGoesWithTheRule() async throws {
        let phone = try Phone()
        _ = try await phone.ask(.importHub(bundle: sampleBundle, selection: lan, name: "home"))
        _ = try await phone.ask(rule("203.0.113.0/24"))

        #expect(await phone.start() == nil)
        let running = try await phone.ask(.rules)
        #expect(running.snapshot?.runs == true)
        #expect(running.snapshot?.status.connection == .off)
        #expect(phone.system.routes.last?.contains("203.0.113.0") == true)

        guard case let .rules(rules)? = running.reply else { throw running.failure ?? .noAnswer }
        let removed = try await phone.ask(.removeRule(rules[0]))
        #expect(removed.snapshot?.needsVPN == false)
        #expect(phone.system.routes.last == [], "iOS would keep the routes and send their traffic nowhere")
        await phone.stop()
    }

    @Test func aStartWithNothingToRunHasATunnelWithoutRoutes() async throws {
        let phone = try Phone()
        #expect(await phone.start() == nil)
        #expect(phone.system.routes == [[]])
        await phone.stop()
        #expect(phone.system.routes == [[]], "no change of the settings once iOS stops the tunnel")
    }

    @Test func aStartThatIOSRepeatsEndsTheOneBefore() async throws {
        let phone = try Phone(keyring: FakeKeyring(.locked))
        async let first = phone.start()
        try await Task.sleep(for: .seconds(0.3))
        phone.keyring.set(.missing)
        #expect(await phone.start() == nil)
        #expect(await first as? Failure == .failed("started again"))
        #expect(try await phone.ask(.state).snapshot?.runs == true)
        await phone.stop()
        #expect(await phone.start() == nil, "the same process can run it once more")
        #expect(try await phone.ask(.state).snapshot?.runs == true)
        await phone.stop()
    }

    @Test func aStartWaitsForTheFirstUnlock() async throws {
        let phone = try Phone(keyring: FakeKeyring(.locked))
        #expect(try await phone.ask(.state).failure == .locked)
        async let started = phone.start()
        try await Task.sleep(for: .seconds(1.5))
        #expect(!FileManager.default.fileExists(atPath: phone.state.path))
        phone.keyring.set(.missing)
        #expect(await started == nil)
        await phone.stop()
    }

    @Test func aStateWithoutItsKeyStaysUntilTheUserStartsOver() async throws {
        let phone = try Phone()
        _ = try await phone.ask(rule("example.com", .never))
        await phone.stop()
        let before = try Data(contentsOf: phone.state)

        for lost in [KeyAnswer.missing, .found(Data(repeating: 1, count: Int(stateKeyLength())))] {
            let next = try Phone(folder: phone.folder, keyring: FakeKeyring(lost))
            let answer = try await next.ask(rule("example.org", .never))
            guard case .unopenable? = answer.failure else { throw answer.failure ?? .noAnswer }
            #expect(next.keyring.count == 0, "no key is made beside a state")
            #expect(try Data(contentsOf: phone.state) == before)
        }

        let next = try Phone(folder: phone.folder, keyring: FakeKeyring())
        let answer = try await next.ask(.startOver)
        #expect(answer.failure == nil)
        #expect(answer.snapshot?.status.neverRules == 0)
        #expect(try Data(contentsOf: phone.state.appendingPathExtension("old-1")) == before)
        await next.stop()
    }

    @Test func anotherContractAndAnUnknownCallChangeNothing() async throws {
        let phone = try Phone()
        let id = UUID()
        let read = { (text: String) in
            try JSONDecoder().decode(Answer.self, from: await phone.raw(Data(text.utf8)))
        }
        let newer = try await read(#"{"contract":2,"id":"\#(id)","call":{"state":{}}}"#)
        #expect(newer.failure == .contract(messageContract))
        #expect(newer.id == id)
        let unknown = try await read(#"{"contract":1,"id":"\#(id)","call":{"fly":{}}}"#)
        #expect(unknown.failure == .unknownCall)
        #expect(try await read("nothing").failure == .unknownCall)
        #expect(!FileManager.default.fileExists(atPath: phone.state.path))
    }

    @Test func theAppsOwnStopIsToldFromTheOthers() async throws {
        let phone = try Phone()
        let last = { try await phone.ask(.state).snapshot?.lastStop }
        for (reason, byApp, cause) in [
            (NEProviderStopReason.userInitiated, true, StopCause.app), (.userInitiated, false, .settings),
            (.superceded, false, .otherVPN), (.appUpdate, false, .system),
        ] {
            _ = await phone.start()
            if byApp { _ = try await phone.ask(.stopping) }
            await phone.stop(reason)
            #expect(try await last() == cause)
        }
    }

    @Test func aRunThatIOSEndedIsCountedAndACleanOneIsNot() async throws {
        let phone = try Phone()
        _ = await phone.start()
        await phone.stop()
        _ = await phone.start()
        #expect(try await phone.ask(.state).snapshot?.endedByIOS.isEmpty == true)
        let sign = phone.folder.appending(path: "State/running")
        let left = try Data(contentsOf: sign)
        await phone.stop()
        try left.write(to: sign)
        _ = await phone.start()
        #expect(try await phone.ask(.state).snapshot?.endedByIOS.count == 1)
        await phone.stop()
    }

    @Test func aSettingIsKeptAndAnHubLeftOnWaitsForTheStart() async throws {
        let phone = try Phone()
        _ = try await phone.ask(.importHub(bundle: sampleBundle, selection: lan, name: "home"))
        let choice = NetworkChoice(onlyChosen: true, wifi: ["home"], mobile: false)
        #expect(try await phone.ask(.setNetworkChoice(choice)).snapshot?.choice == choice)
        let left = try await phone.ask(.connect(selection: nil)).snapshot
        #expect(left?.leftOn.selected == true)
        #expect(left?.status.connection == .off)
        let off = try await phone.ask(.disconnect).snapshot
        #expect(off?.needsVPN == false)
        await phone.stop()
        let next = try Phone(folder: phone.folder, keyring: phone.keyring)
        #expect(try await next.ask(.state).snapshot?.choice == choice)
        await next.stop()
    }
}

struct PumpTests {
    /// Gives the core one packet and keeps what the core sends.
    final class Flow: PacketFlow {
        let sent = OSAllocatedUnfairLock<[Data]>(initialState: [])
        private let packet = OSAllocatedUnfairLock<Data?>(initialState: Data([0x45] + [UInt8](repeating: 7, count: 4063)))

        func readPackets(completionHandler: @escaping @Sendable ([Data], [NSNumber]) -> Void) {
            let next = packet.withLock { packet in
                defer { packet = nil }
                return packet
            }
            if let next { completionHandler([next], [2]) }
        }

        func writePackets(_ packets: [Data], withProtocols protocols: [NSNumber]) -> Bool {
            sent.withLock { $0 += packets }
            return true
        }
    }

    @Test func packetsPassWholeBothWaysAndOutliveADescriptor() async throws {
        let flow = Flow()
        let pump = try #require(PacketPump(flow: flow))
        close(pump.descriptor())
        let core = pump.descriptor()
        defer { close(core) }

        var buffer = [UInt8](repeating: 0, count: 9000)
        #expect(read(core, &buffer, buffer.count) == 4064)
        #expect(write(core, [UInt8](repeating: 0x60, count: 3000), 3000) == 3000)
        for _ in 0..<50 where flow.sent.withLock({ $0.isEmpty }) { try await Task.sleep(for: .milliseconds(20)) }
        #expect(flow.sent.withLock { $0.map(\.count) } == [3000])
    }
}
