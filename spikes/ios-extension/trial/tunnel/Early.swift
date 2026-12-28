import Darwin
import Foundation
import NetworkExtension

/// M7.3's early check: the core opened by a message while the VPN is off, and a start before the
/// first unlock.
final class Early: @unchecked Sendable {
    /// When this process first ran the trial's code, to tell it from the one before.
    private static let born = Date.now

    static var process: String {
        "pid \(getpid()), \(String(format: "%.1f", Date.now.timeIntervalSince(born))) s old"
    }

    var core: Core?
    var waiting: DispatchSourceTimer?

    /// The way the next start before the first unlock takes, or nil when the state can be read or
    /// the check is off.
    static func nextWay() -> EarlyWay? {
        guard let way = EarlyWay.read(), (try? Data(contentsOf: EarlyWay.probe)) == nil else { return nil }
        way.next.save()
        return way
    }

    /// The soft and hard limit for open files, before and after asking for more.
    static func files() -> String {
        var limit = rlimit()
        getrlimit(RLIMIT_NOFILE, &limit)
        let before = "\(limit.rlim_cur) of \(limit.rlim_max)"
        limit.rlim_cur = min(4096, limit.rlim_max)
        let raised = setrlimit(RLIMIT_NOFILE, &limit) == 0
        getrlimit(RLIMIT_NOFILE, &limit)
        return "open files \(before), raised \(raised) to \(limit.rlim_cur)"
    }
}

extension PacketTunnelProvider {
    /// Answers `never ADDRESS`, `always ADDRESS`, `read`, `who` and `close` with the running core, or
    /// with one opened for it while the VPN is off.
    func offCommand(_ value: String) -> String {
        let words = value.split(separator: " ").map(String.init)
        if words.first == "who" { return "\(Early.process), VPN core \(core != nil), off core \(early.core != nil)" }
        if words.first == "close" {
            early.core?.shutdown()
            early.core = nil
            return "closed, \(Early.process)"
        }
        let started = ContinuousClock.now
        do {
            let core = try core ?? early.core ?? openWhileOff()
            let opened = ContinuousClock.now - started
            if words.count == 2 {
                try core.addRule(
                    list: words[0] == "always" ? .always : .never, value: words[1], subdomains: false, hub: nil)
            }
            let rules = try core.rules().map(\.value).joined(separator: ",")
            return "rules [\(rules)], opened in \(opened), all in \(ContinuousClock.now - started), "
                + "\(Early.process), \(Memory.now().text)"
        } catch {
            return "failed: \(error), \(Early.process)"
        }
    }

    private func openWhileOff() throws -> Core {
        let bridge = Bridge(provider: self, packets: .flow)
        bridge.isOff = true
        let state = Trial.folder.appending(path: "early")
        try FileManager.default.createDirectory(
            at: state, withIntermediateDirectories: true,
            attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        let limits = StackLimits(tcpBufferKib: 64, maxFlows: 128, chunkKib: 16, depth: 4)
        let core = try Core(stateDir: state.path, host: bridge, limits: limits)
        if core.status().hubs.isEmpty {
            let bundle = try Data(contentsOf: Trial.folder.appending(path: "laba.groupn"))
            _ = try core.importHub(bundle: bundle, selection: Selection(profile: .lan, exit: .reality), name: "laba")
        }
        early.core = core
        return core
    }

    /// Waits for the first unlock the way `way` says and then starts the core.
    func startEarly(_ way: EarlyWay, _ setup: Setup, _ completionHandler: @escaping (Error?) -> Void) {
        log("EARLY \(way), \(Early.process)")
        var finish: ((Error?) -> Void)? = completionHandler
        switch way {
        case .hold: break
        case .finish:
            finish = nil
            completionHandler(nil)
            log("EARLY said started, without settings")
        case .bare:
            finish = nil
            let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "192.0.2.1")
            settings.ipv4Settings = NEIPv4Settings(addresses: ["198.19.0.1"], subnetMasks: ["255.255.255.252"])
            setTunnelNetworkSettings(settings) { [self] error in
                log("EARLY bare settings: \(error.map { "\($0)" } ?? "taken")")
                completionHandler(error)
            }
        }
        var seconds = 0
        let timer = DispatchSource.makeTimerSource(queue: work)
        timer.schedule(deadline: .now() + 1, repeating: 1)
        timer.setEventHandler { [self] in
            seconds += 1
            guard (try? Data(contentsOf: EarlyWay.probe)) != nil else {
                log("EARLY \(way) waits \(seconds) s")
                return
            }
            timer.cancel()
            early.waiting = nil
            log("EARLY \(way) unlocked after \(seconds) s, interface \(virtualInterface?.name ?? "none")")
            do {
                try startCore(setup)
                log("EARLY core started: \(Memory.now().text)")
                finish?(nil)
            } catch {
                log("EARLY start failed: \(error)")
                finish?(error)
            }
            finish = nil
        }
        timer.resume()
        early.waiting = timer
    }
}
