import Darwin
import Foundation
import os

// The core's iOS build without a tunnel: a program for `simctl spawn` that plays the system. It
// hands the core a socket pair, sends a ping and a SYN into it, and reads the answers.
// Usage: check STATE_FOLDER BUNDLE_A BUNDLE_B WIFI_INTERFACE WIFI_ADDRESS/PREFIX GATEWAY

final class PairHost: Host, @unchecked Sendable {
    let requests = OSAllocatedUnfairLock<[TunRequest]>(initialState: [])
    let coreEnd: Int32
    let end: Int32

    init() {
        var ends: [Int32] = [-1, -1]
        precondition(socketpair(AF_UNIX, SOCK_DGRAM, 0, &ends) == 0)
        var size: Int32 = 512 * 1024
        for end in ends {
            setsockopt(end, SOL_SOCKET, SO_SNDBUF, &size, 4)
            setsockopt(end, SOL_SOCKET, SO_RCVBUF, &size, 4)
        }
        var wait = timeval(tv_sec: 1, tv_usec: 0)
        setsockopt(ends[1], SOL_SOCKET, SO_RCVTIMEO, &wait, socklen_t(MemoryLayout<timeval>.size))
        (coreEnd, end) = (ends[0], ends[1])
    }

    func protect(fd: Int32) -> Bool { true }
    func tunnelIndex() -> UInt32 { 0 }
    func openTun(request: TunRequest) -> Int32 {
        requests.withLock { $0.append(request) }
        print("  tun: addresses \(request.addresses), routes \(request.routes), dns \(request.dnsServers), "
            + "search \(request.searchDomains)")
        return dup(coreEnd)
    }
    func log(level: LogLevel, target: String, message: String) {
        if level == .warn || level == .error { print("  core \(level) \(target): \(message)") }
    }

    var source: [UInt8] {
        let first = requests.withLock { $0.last?.addresses.first } ?? "0.0.0.0/0"
        return bytes(first)
    }
}

func bytes(_ address: String) -> [UInt8] { address.prefix { $0 != "/" }.split(separator: ".").compactMap { UInt8($0) } }

func sum(_ data: [UInt8]) -> UInt16 {
    var total: UInt32 = 0
    for index in stride(from: 0, to: data.count, by: 2) {
        total += UInt32(data[index]) << 8 | (index + 1 < data.count ? UInt32(data[index + 1]) : 0)
    }
    while total >> 16 != 0 { total = total & 0xffff + total >> 16 }
    return ~UInt16(total)
}

func ip(_ proto: UInt8, _ source: [UInt8], _ target: [UInt8], _ body: [UInt8]) -> [UInt8] {
    let length = 20 + body.count
    var header: [UInt8] = [0x45, 0, UInt8(length >> 8), UInt8(length & 255), 0, 7, 0x40, 0, 64, proto, 0, 0]
    header += source + target
    let check = sum(header)
    (header[10], header[11]) = (UInt8(check >> 8), UInt8(check & 255))
    return header + body
}

func ping(_ source: [UInt8], _ target: [UInt8], _ sequence: UInt8) -> [UInt8] {
    var body: [UInt8] = [8, 0, 0, 0, 0x47, 0x50, 0, sequence] + Array("groupn trial".utf8)
    let check = sum(body)
    (body[2], body[3]) = (UInt8(check >> 8), UInt8(check & 255))
    return ip(1, source, target, body)
}

func syn(_ source: [UInt8], _ target: [UInt8], from port: UInt16) -> [UInt8] {
    tcp(source, target, from: port, number: [0, 0, 0, 1], answered: [0, 0, 0, 0], flags: 2, [])
}

/// Opens a connection to the bench server, asks for data, and counts what comes: only the hub's
/// exit can send any.
func download(_ host: PairHost, _ target: [UInt8], from port: UInt16) -> String {
    let source = host.source
    func send(_ packet: [UInt8]) { _ = packet.withUnsafeBytes { write(host.end, $0.baseAddress, $0.count) } }
    send(syn(source, target, from: port))
    let started = ContinuousClock.now
    while ContinuousClock.now - started < .seconds(8) {
        var buffer = [UInt8](repeating: 0, count: 9000)
        let count = read(host.end, &buffer, buffer.count)
        guard count > 40, Array(buffer[12..<16]) == target, buffer[9] == 6 else {
            if count >= 40, buffer[9] == 6, Array(buffer[12..<16]) == target, buffer[33] & 0x12 == 0x12 { acknowledge(buffer) }
            continue
        }
        if buffer[33] & 0x12 == 0x12 {
            acknowledge(buffer)
            continue
        }
        let header = 20 + Int(buffer[32] >> 4) * 4
        if count > header { return "\(count - header) BYTES from the hub's exit after \(ContinuousClock.now - started)" }
    }
    return "NO DATA in 8 s"

    func acknowledge(_ answer: [UInt8]) {
        var next = answer[24..<28].reduce(UInt32(0)) { $0 << 8 | UInt32($1) } &+ 1
        next = next.bigEndian
        let answered = withUnsafeBytes(of: next) { Array($0) }
        send(tcp(source, target, from: port, number: [0, 0, 0, 2], answered: answered, flags: 0x18, Array("d".utf8)))
    }
}

func tcp(
    _ source: [UInt8], _ target: [UInt8], from port: UInt16, number: [UInt8], answered: [UInt8], flags: UInt8,
    _ data: [UInt8]
) -> [UInt8] {
    // To port 5201, which is 0x1451.
    var body: [UInt8] = [UInt8(port >> 8), UInt8(port & 255), 0x14, 0x51]
    body += number + answered + [0x50, flags, 0xff, 0xff, 0, 0, 0, 0] + data
    let check = sum(source + target + [0, 6, 0, UInt8(body.count)] + body)
    (body[16], body[17]) = (UInt8(check >> 8), UInt8(check & 255))
    return ip(6, source, target, body)
}

/// Sends `packet` up to `tries` times and waits for an answer from `target` that `isAnswer` takes.
func exchange(_ host: PairHost, _ target: [UInt8], tries: Int, _ packet: (Int) -> [UInt8], _ isAnswer: ([UInt8]) -> Bool) -> String {
    for attempt in 1...tries {
        let out = packet(attempt)
        _ = out.withUnsafeBytes { write(host.end, $0.baseAddress, $0.count) }
        let started = ContinuousClock.now
        while ContinuousClock.now - started < .seconds(1) {
            var buffer = [UInt8](repeating: 0, count: 9000)
            let count = read(host.end, &buffer, buffer.count)
            guard count > 20 else { break }
            let answer = Array(buffer[..<count])
            if Array(answer[12..<16]) == target, isAnswer(answer) {
                return "ANSWER after \(ContinuousClock.now - started), try \(attempt)"
            }
        }
    }
    return "NO ANSWER in \(tries) tries"
}

func wait(_ core: Core, _ seconds: Int, _ done: (Status) -> Bool) -> Bool {
    for _ in 0..<(seconds * 10) {
        if done(core.status()) { return true }
        usleep(100_000)
    }
    return false
}

func isUp(_ connection: Connection) -> Bool {
    if case .connected = connection { return true }
    return false
}

setvbuf(stdout, nil, _IOLBF, 0)
let arguments = CommandLine.arguments
guard arguments.count == 7 else {
    print("usage: check STATE A B INTERFACE ADDRESS/PREFIX GATEWAY")
    exit(64)
}
print("before the core: \(Memory.now().text)")
let host = PairHost()
let core = try Core(stateDir: arguments[1], host: host, limits: StackLimits(tcpBufferKib: 128, maxFlows: 512, chunkKib: 128, depth: 8))
print("core made: \(Memory.now().text)")
try core.setNetwork(
    network: PhysicalNetwork(
        interface: arguments[4], index: if_nametoindex(arguments[4]), resolvers: [arguments[6]], gateway: arguments[6],
        addresses: [arguments[5]], isLan: true))
let full = Selection(profile: .full, exit: .reality)
for (name, path) in [("laba", arguments[2]), ("labb", arguments[3])] {
    let imported = try core.importHub(bundle: Data(contentsOf: URL(filePath: path)), selection: full, name: name)
    print("imported \(imported.name), selected \(imported.selected)")
}
try core.releaseHubs()
let started = ContinuousClock.now
try core.connect(selection: full)
print("first hub up: \(wait(core, 30) { $0.hubs.contains { $0.selected && isUp($0.connection) } }) in \(ContinuousClock.now - started)")
print("one hub, Full: \(Memory.now().text)")
let hubA: [UInt8] = [10, 201, 0, 1]
let hubB: [UInt8] = [10, 202, 0, 1]
let exitOnly: [UInt8] = [198, 51, 100, 1]
print("ping hub a: " + exchange(host, hubA, tries: 5, { ping(host.source, hubA, UInt8($0)) }, { $0[9] == 1 && $0[20] == 0 }))
print("tcp through the exit: " + download(host, exitOnly, from: 40001))

if let second = core.status().hubs.first(where: { !$0.selected }) {
    try core.connectHub(id: second.id)
    print("second hub up: \(wait(core, 30) { $0.hubs.allSatisfy { isUp($0.connection) } })")
    print("two hubs: \(Memory.now().text)")
    print("ping hub a: " + exchange(host, hubA, tries: 5, { ping(host.source, hubA, UInt8($0)) }, { $0[9] == 1 && $0[20] == 0 }))
    print("ping hub b: " + exchange(host, hubB, tries: 5, { ping(host.source, hubB, UInt8($0)) }, { $0[9] == 1 && $0[20] == 0 }))
}
let names = try core.peerNames()
print("names: \(names.support), zone \(names.zone), " + names.entries.map(\.fullName).joined(separator: " "))
core.shutdown()
print("after shutdown: \(Memory.now().text)")
