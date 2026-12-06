import AgentContract
import Foundation

public typealias PeerStatus = Groupn_Agent_V1_PeerStatus
public typealias ServiceEntry = Groupn_Agent_V1_ServiceEntry

/// A service row's one button.
public enum ServiceAction: Sendable, Equatable {
    /// Copies "address:port".
    case copy
    /// Opens a web service in the browser.
    case open
    /// Reads the lists again for a service the last check did not reach.
    case checkAgain
}

/// One row of the peers list.
public struct PeerRow: Sendable, Equatable, Identifiable {
    public var name: String
    public var address: String
    public var isOnline: Bool
    /// "Node · Online · 1 subnet · 2 services".
    public var line: String
    /// The row as a screen reader says it.
    public var accessibleName: String

    public var id: String { name }
}

/// One announced service, in the Services view or on a peer's page.
public struct ServiceRow: Sendable, Equatable, Identifiable {
    public var peer: String
    public var name: String
    /// "TCP 445 · Reachable".
    public var detail: String
    /// "No answer at 09:02" for a service the last check did not reach.
    public var note: String?
    public var reach: ReachabilityKind
    public var action: ServiceAction
    public var actionLabel: String
    public var actionName: String
    /// "10.66.0.24:445", what Copy puts on the clipboard.
    public var endpoint: String
    /// The browser link for a web service; nil otherwise.
    public var link: URL?
    public var accessibleName: String
    /// "TCP 445": a peer may announce the same port over TCP and UDP.
    public var port: String

    public var id: String { "\(peer) \(port)" }

    public var copyLabel: String {
        Strings.copyEndpoint(endpoint)
    }
}

/// A peer's services under its heading, "nas-04 · 10.66.0.24".
public struct ServiceGroup: Sendable, Equatable, Identifiable {
    public var peer: String
    public var heading: String
    public var rows: [ServiceRow]

    public var id: String { peer }
}

/// One read of the peers and services lists, without this device, and the rows built from it.
public struct LanSnapshot: Sendable {
    /// Every other peer: online first, then by name.
    public let peers: [PeerStatus]
    /// Every service the other peers announce, in the server's order.
    public let services: [ServiceEntry]
    private let byName: [String: PeerStatus]

    /// Builds a snapshot. This device is the peer at `ownAddress`; it and its own services are
    /// left out, since "my address" and "my services" have their own places.
    public init(
        peers: Groupn_Agent_V1_PeerList,
        services: Groupn_Agent_V1_ServiceList,
        ownAddress: String?
    ) {
        let own = Set(
            peers.peers
                .filter { $0.hasPeer && $0.peer.host.address == ownAddress }
                .map(\.peer.name)
        )
        self.peers = peers.peers
            .filter { $0.hasPeer && !own.contains($0.peer.name) }
            .sorted { left, right in
                let leftOnline = LanText.isOnline(left.presence)
                let rightOnline = LanText.isOnline(right.presence)
                if leftOnline != rightOnline {
                    return leftOnline
                }
                return left.peer.name.unicodeScalars.lexicographicallyPrecedes(
                    right.peer.name.unicodeScalars
                )
            }
        self.services = services.services.filter { $0.hasService && !own.contains($0.peer) }
        byName = Dictionary(self.peers.map { ($0.peer.name, $0) }) { first, _ in first }
    }

    public func find(_ name: String) -> PeerStatus? {
        byName[name]
    }

    public func servicesOf(_ peer: String) -> [ServiceEntry] {
        services.filter { $0.peer == peer }
    }

    public static func addressOf(_ status: PeerStatus) -> String {
        status.peer.host.address
    }

    /// A peer's row: "Node · Online · 1 subnet · 2 services" and its address.
    public func row(_ status: PeerStatus, _ text: LanText) -> PeerRow {
        let peer = status.peer
        var parts = [LanText.kindName(peer.kind), text.presenceLine(status.presence)]
        if !peer.subnets.isEmpty {
            parts.append(
                LanText.count(peer.subnets.count, Strings.subnetsOne, Strings.subnetsMany)
            )
        }
        let services = servicesOf(peer.name).count
        if services > 0 {
            parts.append(LanText.count(services, Strings.servicesOne, Strings.servicesMany))
        }
        let address = Self.addressOf(status)
        return PeerRow(
            name: peer.name,
            address: address,
            isOnline: LanText.isOnline(status.presence),
            line: parts.joined(separator: Strings.lineSeparator),
            accessibleName: ([peer.name] + parts + [address])
                .joined(separator: Strings.nameSeparator)
        )
    }

    /// A service's row, with the one action its state calls for.
    public func row(_ entry: ServiceEntry, _ text: LanText) -> ServiceRow {
        let service = entry.service
        let address = find(entry.peer).map(Self.addressOf) ?? ""
        let endpoint = LanText.endpoint(address, service.port)
        let reach = LanText.reachOf(entry.reachability)
        let link = LanText.webLink(service, address)
        let action: ServiceAction =
            if reach == .unreachable {
                .checkAgain
            } else if link != nil {
                .open
            } else {
                .copy
            }
        let (label, name) =
            switch action {
            case .checkAgain: (Strings.actionCheckAgain, Strings.checkAgainName(service.name))
            case .open: (Strings.actionOpen, Strings.openServiceName(service.name))
            case .copy: (Strings.actionCopy, Strings.copyEndpoint(endpoint))
            }
        let port = LanText.port(service.transport, service.port)
        let state = LanText.reachName(reach)
        let note = text.reachNote(entry.reachability)
        return ServiceRow(
            peer: entry.peer,
            name: service.name,
            detail: [port, state].joined(separator: Strings.lineSeparator),
            note: note,
            reach: reach,
            action: action,
            actionLabel: label,
            actionName: name,
            endpoint: endpoint,
            link: link,
            accessibleName: ([service.name, port, state] + [note].compactMap { $0 })
                .joined(separator: Strings.nameSeparator),
            port: port
        )
    }
}
