import Foundation

/// What the app and its VPN extension have in common. Both have the app group; the extension alone
/// writes into its folder.
public enum Shared {
    public static let group = "group.tech.mehran.groupn"
    public static let extensionID = "tech.mehran.groupn.tunnel"
    /// The empty signal the extension sends when something changed that the app may show.
    public static let changed = "tech.mehran.groupn.changed"

    static func folder() throws -> URL {
        let folder = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        guard let folder else { throw CocoaError(.fileNoSuchFile) }
        return folder
    }

    static func tellChanged() {
        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(changed as CFString), nil, nil, true)
    }
}

/// "Use GrouPN on": all networks, or only the Wi-Fi names and mobile data chosen.
public struct NetworkChoice: Codable, Equatable, Sendable {
    public var onlyChosen: Bool
    public var wifi: Set<String>
    public var mobile: Bool

    public init(onlyChosen: Bool = false, wifi: Set<String> = [], mobile: Bool = true) {
        self.onlyChosen = onlyChosen
        self.wifi = wifi
        self.mobile = mobile
    }

    /// Whether GrouPN runs on `now`. A Wi-Fi whose name can't be read leaves it on, as does no
    /// network at all: there is nothing to decide yet.
    public func allows(_ now: NetworkNow) -> Bool {
        guard onlyChosen else { return true }
        return switch now {
        case let .wifi(name): name.map(wifi.contains) ?? true
        case .mobile: mobile
        case .other, .none: true
        }
    }
}

public enum NetworkNow: Codable, Equatable, Sendable {
    /// `name` is nil when iOS doesn't tell it.
    case wifi(name: String?)
    case mobile
    /// Ethernet and the rest: GrouPN never turns itself off on them.
    case other
    case none
}

/// Why the VPN last stopped, for the app to tell its own Disconnect from the others.
public enum StopCause: String, Codable, Sendable {
    /// The app stopped it.
    case app
    /// The user turned it off in iOS's Settings.
    case settings
    /// Another VPN took over, or GrouPN's entry was removed.
    case otherVPN
    /// iOS or the extension ended it: an update, a failure.
    case system
}

/// What the extension keeps beside the core's state. None of it is secret. A field added later has to
/// be optional, or a file from before it is not read.
struct TunnelSettings: Codable, Equatable, Sendable {
    var choice = NetworkChoice()
    var alerts = true
    /// The Wi-Fi names seen with when, newest first, for the list to choose from.
    var seen: [SeenNetwork] = []
    var lastStop: StopCause?
    /// The app said that it stops the VPN now.
    var appStops = false
    /// When iOS ended the extension within the last day, in Unix seconds.
    var endedByIOS: [Int64] = []

    static let mostSeen = 20

    mutating func saw(_ name: String, at time: Date) {
        seen.removeAll { $0.name == name }
        seen.insert(SeenNetwork(name: name, at: Int64(time.timeIntervalSince1970)), at: 0)
        seen = Array(seen.prefix(Self.mostSeen))
    }
}

public struct SeenNetwork: Codable, Equatable, Sendable {
    public var name: String
    /// Unix seconds.
    public var at: Int64
}
