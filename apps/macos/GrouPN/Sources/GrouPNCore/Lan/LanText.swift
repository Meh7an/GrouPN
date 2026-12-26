import AgentContract
import Foundation
import SwiftProtobuf

public typealias Presence = Groupn_Agent_V1_Presence
public typealias Reachability = Groupn_Agent_V1_Reachability
public typealias DeviceKind = Groupn_Agent_V1_DeviceKind

/// What the server's last check of a service found.
public enum ReachabilityKind: Sendable, Equatable {
    case notChecked
    case checking
    case reachable
    case unreachable
}

/// The wording of peers, presence and services, from one clock: the Windows app's `LanText`,
/// so both apps say the same.
public struct LanText: Sendable {
    private static let secondsPerMinute: Int64 = 60
    private static let secondsPerHour = 60 * secondsPerMinute
    private static let secondsPerDay = 24 * secondsPerHour

    /// TCP ports a browser opens over plain HTTP.
    private static let httpPorts: Set<UInt32> = [80, 3000, 5000, 8000, 8008, 8080, 8888]
    /// TCP ports a browser opens over HTTPS.
    private static let httpsPorts: Set<UInt32> = [443, 8443]

    public let clock: StatusClock

    public init(clock: StatusClock) {
        self.clock = clock
    }

    public static func kindName(_ kind: DeviceKind) -> String {
        kind == .app ? Strings.kindPhone : Strings.kindNode
    }

    public static func isOnline(_ presence: Presence) -> Bool {
        if case .online? = presence.state { true } else { false }
    }

    /// "Online", "Last seen 2 h ago" or "Never seen", as the peers list says.
    public func presenceLine(_ presence: Presence) -> String {
        switch presence.state {
        case .online: Strings.presenceOnline
        case .offline(let offline) where offline.hasLastSeen:
            Strings.presenceLastSeen(ago(offline.lastSeen))
        default: Strings.presenceNeverSeen
        }
    }

    /// The detail page's presence: "Online · seen 48 s ago" while online.
    public func detailPresenceLine(_ presence: Presence) -> String {
        if case .online(let online)? = presence.state {
            Strings.presenceOnlineSeen(ago(online.lastHandshake))
        } else {
            presenceLine(presence)
        }
    }

    /// `presenceLine`, or "Unknown" for a device whose hub does not answer.
    func presenceLine(_ presence: Presence?) -> String {
        presence.map(presenceLine) ?? Strings.presenceUnknown
    }

    /// `detailPresenceLine`, or "Unknown" for a device whose hub does not answer.
    func detailPresenceLine(_ presence: Presence?) -> String {
        presence.map(detailPresenceLine) ?? Strings.presenceUnknown
    }

    /// How long ago `at` was: seconds, minutes or hours under a day, then the date in this
    /// device's time zone.
    public func ago(_ at: Google_Protobuf_Timestamp) -> String {
        let then = at.date
        let seconds = max(0, Int64(clock.now().timeIntervalSince(then)))
        return switch seconds {
        case ..<Self.secondsPerMinute: Strings.agoSeconds(seconds)
        case ..<Self.secondsPerHour: Strings.agoMinutes(seconds / Self.secondsPerMinute)
        case ..<Self.secondsPerDay: Strings.agoHours(seconds / Self.secondsPerHour)
        default: clock.describe(then)
        }
    }

    /// A clock time for today, otherwise the day, in this device's time zone.
    public func when(_ at: Google_Protobuf_Timestamp) -> String {
        clock.describe(at.date)
    }

    public static func count(_ count: Int, _ one: String, _ many: (Int) -> String) -> String {
        count == 1 ? one : many(count)
    }

    /// A no-break space, by its number since it looks like any other.
    private static let noBreak = String(UnicodeScalar(0xA0 as UInt8))

    /// The parts of a row's line, which wraps between two of them and never inside one.
    static func wrappingLine(_ parts: [String]) -> String {
        parts
            .map { $0.replacingOccurrences(of: " ", with: noBreak) }
            .joined(separator: noBreak + Strings.lineSeparator.dropFirst())
    }

    /// "10.66.0.24:445", as a copy puts it on the clipboard.
    public static func endpoint(_ address: String, _ port: UInt32) -> String {
        "\(address):\(port)"
    }

    /// The link a browser opens for a TCP service on a web port; nil for every other service,
    /// since a service carries no scheme of its own (Mehran, M5.2).
    public static func webLink(_ service: ServiceSpec, _ address: String) -> URL? {
        guard service.transport == .tcp else { return nil }
        let scheme =
            if httpPorts.contains(service.port) {
                "http"
            } else if httpsPorts.contains(service.port) {
                "https"
            } else {
                String?.none
            }
        guard let scheme else { return nil }
        let standard = service.port == 80 || service.port == 443
        let authority = standard ? address : endpoint(address, service.port)
        return URL(string: "\(scheme)://\(authority)/")
    }

    public static func transportName(_ transport: Transport) -> String {
        transport == .udp ? Strings.transportUdp : Strings.transportTcp
    }

    public static func reachOf(_ reachability: Reachability) -> ReachabilityKind {
        switch reachability.state {
        case .reachable: .reachable
        case .unreachable: .unreachable
        case .checking: .checking
        default: .notChecked
        }
    }

    public static func reachName(_ kind: ReachabilityKind) -> String {
        switch kind {
        case .reachable: Strings.reachReachable
        case .unreachable: Strings.reachUnreachable
        case .checking: Strings.reachChecking
        case .notChecked: Strings.reachNotChecked
        }
    }

    /// "No answer at 09:02" for a service the last check did not reach.
    public func reachNote(_ reachability: Reachability) -> String? {
        if case .unreachable(let unreachable)? = reachability.state {
            Strings.noAnswerAt(when(unreachable.checkedAt))
        } else {
            nil
        }
    }

    /// "TCP 445".
    public static func port(_ transport: Transport, _ port: UInt32) -> String {
        Strings.servicePort(transportName(transport), port)
    }
}
