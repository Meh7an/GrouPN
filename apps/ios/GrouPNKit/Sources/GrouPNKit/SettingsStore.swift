import Darwin
import Foundation

/// The extension's own settings in one file beside the state, and the sign of life that tells an end by
/// iOS: it ends an extension that takes too much memory without a word to it. Used on the tunnel's
/// queue alone.
final class SettingsStore {
    private let file: URL
    private let sign: URL
    private var read: TunnelSettings?
    private var failure: (any Error)?

    init(folder: URL) {
        file = folder.appending(path: "settings.json")
        sign = folder.appending(path: "running")
    }

    /// The settings; the first ones while the file can't be read, as before the first unlock.
    var settings: TunnelSettings {
        if let read { return read }
        guard let data = try? Data(contentsOf: file) else { return TunnelSettings() }
        let settings = (try? JSONDecoder().decode(TunnelSettings.self, from: data)) ?? TunnelSettings()
        read = settings
        return settings
    }

    func change(_ change: (inout TunnelSettings) -> Void) {
        var changed = settings
        change(&changed)
        guard changed != settings else { return }
        read = changed
        do {
            let options: Data.WritingOptions = [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
            try JSONEncoder().encode(changed).write(to: file, options: options)
            failure = nil
        } catch {
            failure = error
            log.error("saving the settings failed: \(error)")
        }
    }

    /// Throws when the last change is not on the disk.
    func check() throws {
        if let failure { throw Failure.failed("the change could not be saved: \(failure.localizedDescription)") }
    }

    /// Notes that the tunnel runs. A sign still there from before, of the same start of the iPhone, is
    /// of a run that iOS ended.
    func markStarted(at now: Date = .now) {
        let boot = Self.bootTime()
        let left = try? String(contentsOf: sign, encoding: .utf8)
        change { settings in
            settings.appStops = false
            let day = Int64(now.timeIntervalSince1970) - 24 * 3600
            settings.endedByIOS.removeAll { $0 < day }
            if left == boot { settings.endedByIOS.append(Int64(now.timeIntervalSince1970)) }
        }
        try? Data(boot.utf8).write(to: sign)
    }

    func markStopped() {
        change { $0.appStops = false }
        try? FileManager.default.removeItem(at: sign)
    }

    private static func bootTime() -> String {
        var time = timeval()
        var size = MemoryLayout<timeval>.size
        sysctlbyname("kern.boottime", &time, &size, nil, 0)
        return "\(time.tv_sec)"
    }
}
