import Darwin
import Foundation
import os

/// What the app, the extension and the control share. Copied into each target's folder.
enum Trial {
    static let group = "group.tech.mehran.groupn.trial"
    static let extensionID = "tech.mehran.groupn.trial.tunnel"
    static let controlKind = "tech.mehran.groupn.trial.vpn"

    static var folder: URL {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
            ?? FileManager.default.temporaryDirectory
    }
}

/// How the extension runs. The app writes it, the extension reads it at each start, on demand too.
struct Setup: Codable {
    enum Packets: String, Codable, CaseIterable { case flow, descriptor }

    var packets = Packets.flow
    // What stayed inside iOS's 50 MiB under load; Android's are 128, 512, 128 and 8.
    var bufferKiB: UInt32 = 64
    var maxFlows: UInt32 = 128
    var chunkKiB: UInt32 = 16
    var depth: UInt32 = 4
    var profile = "lan"
    var secondHub = false
    /// The folder of the core's state; `early` is the one the messages change while the VPN is off.
    var state = "core"

    private static var url: URL { Trial.folder.appending(path: "setup.json") }

    static func read() -> Setup {
        (try? JSONDecoder().decode(Setup.self, from: Data(contentsOf: url))) ?? Setup()
    }

    func save() throws {
        try JSONEncoder().encode(self).write(to: Self.url, options: .noFileProtection)
    }
}

/// How a start before the first unlock waits. Each such start takes the next way, so one restart
/// of the iPhone tries all three. The file is readable while locked, the probe is not.
enum EarlyWay: String {
    /// Says nothing until the unlock, to see when iOS gives up.
    case hold
    /// Says "started" at once, without settings.
    case finish
    /// Says "started" with an address and no routes.
    case bare

    private static var url: URL { Trial.folder.appending(path: "early-way.txt") }
    static var probe: URL { Trial.folder.appending(path: "early-probe.txt") }

    var next: EarlyWay { self == .hold ? .finish : .bare }

    static func read() -> EarlyWay? {
        (try? String(contentsOf: url, encoding: .utf8)).flatMap(EarlyWay.init)
    }

    func save() {
        try? Data(rawValue.utf8).write(to: Self.url, options: .noFileProtection)
    }

    /// Readies the check: the first way, and a probe with the protection of the core's state.
    static func arm() throws {
        try Data("probe".utf8).write(to: probe, options: .completeFileProtectionUntilFirstUserAuthentication)
        hold.save()
    }

    static func disarm() { try? Data().write(to: url, options: .noFileProtection) }
}

struct Command: Codable {
    var name: String
    var value = ""
}

/// One text file both processes add lines to. It is readable before the first unlock, so that a
/// start then leaves a trace; it holds no keys.
enum TrialLog {
    static var url: URL { Trial.folder.appending(path: "trial.log") }
    private static let lock = NSLock()

    static func add(_ source: String, _ text: String) {
        let stamp = Date.now.formatted(Date.ISO8601FormatStyle(includingFractionalSeconds: true))
        let line = Data("\(stamp) \(source): \(text)\n".utf8)
        lock.withLock {
            let descriptor = open(url.path, O_WRONLY | O_APPEND | O_CREAT, 0o644)
            guard descriptor >= 0 else { return }
            defer { close(descriptor) }
            _ = line.withUnsafeBytes { write(descriptor, $0.baseAddress, $0.count) }
        }
    }

    static func prepare() {
        if !FileManager.default.fileExists(atPath: url.path) {
            FileManager.default.createFile(
                atPath: url.path, contents: nil, attributes: [.protectionKey: FileProtectionType.none])
        }
    }
}

/// The memory iOS counts against this process, and what it says is left.
struct Memory {
    let footprint: UInt64
    let peak: Int64
    let available: Int

    static func now() -> Memory {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return Memory(footprint: 0, peak: 0, available: -1) }
        return Memory(
            footprint: info.phys_footprint, peak: info.ledger_phys_footprint_peak,
            available: os_proc_available_memory())
    }

    var text: String {
        "\(Self.mib(Double(footprint))) MiB, peak \(Self.mib(Double(peak))), left \(Self.mib(Double(available)))"
    }

    private static func mib(_ bytes: Double) -> String { String(format: "%.1f", bytes / 1_048_576) }
}
